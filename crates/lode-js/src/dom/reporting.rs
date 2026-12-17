//! Bound a whole batch of rejection events by one normal evaluation.
//! No pending data is accessible to event handlers during delivery.
use super::{illegal, lazy};
use boa_engine::{Context, JsObject, JsResult, JsValue, object::builtins::JsArray};
use std::cell::RefCell;
type Row = (JsObject, JsValue, bool, usize);
struct Pending(RefCell<Vec<Row>>, RefCell<Vec<usize>>);

fn batch(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(p) = ctx.get_data::<Pending>() else {
        return Ok(JsValue::undefined());
    };
    let rows = p.0.take();
    if rows.is_empty() {
        return Ok(JsValue::undefined());
    }
    let mut args = Vec::with_capacity(rows.len() * 4);
    for (promise, reason, handled, index) in rows {
        args.extend([JsValue::from(promise), reason, handled.into(), index.into()]);
    }
    Ok(JsArray::from_iter(args, ctx).into())
}
fn canceled(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let p = ctx.get_data::<Pending>().ok_or_else(illegal)?;
    if let Some(i) = args.first().and_then(JsValue::as_number) {
        p.1.borrow_mut().push(i as usize)
    }
    Ok(JsValue::undefined())
}
impl crate::JsContext {
    pub(crate) fn notify_rejections(&mut self, rows: Vec<Row>) -> Vec<usize> {
        self.ctx
            .insert_data(Pending(RefCell::new(rows), RefCell::default()));
        let _ = self.eval("__lodeRejections()");
        self.ctx
            .remove_data::<Pending>()
            .map(|p| p.1.take())
            .unwrap_or_default()
    }
}
pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("reporting.js"),
    hooks: &[batch, canceled],
};

pub(super) fn install(ctx: &mut Context, lazy: &lazy::Lazy) -> JsResult<()> {
    ctx.insert_data(Violations::default());
    let global = ctx.global_object();
    let ensure = lazy.defer(
        ctx,
        &BINDING,
        &[(&global, "PromiseRejectionEvent", lazy::HIDDEN)],
    )?;
    lazy::delivery(ctx, "__lodeRejections", ensure)
}

/// One local CSP refusal. The enforcement side supplies the exact refusing
/// policy. No request headers, cookies or response bytes cross this interface.
#[derive(Clone, Debug, Default)]
pub struct PolicyViolation {
    pub directive: &'static str,
    pub blocked: String,
    pub original: std::sync::Arc<str>,
    pub sample: String,
    pub source: String,
    pub line: u32,
    pub column: u32,
    /// Reported for a `Content-Security-Policy-Report-Only` policy (disposition `report`):
    /// nothing was refused.
    pub report_only: bool,
}

#[derive(Default)]
struct Violations {
    rows: RefCell<Vec<PolicyViolation>>,
    eval: RefCell<Option<(std::sync::Arc<str>, bool)>>,
    handler: RefCell<Option<(std::sync::Arc<str>, bool)>>,
}

pub(super) fn deprecated_exec(ctx: &Context) {
    if let Some(q) = ctx.get_data::<Violations>()
        && q.rows.borrow().len() < 64
    {
        q.rows.borrow_mut().push(PolicyViolation {
            directive: "deprecation",
            blocked: "DocumentExecCommand".into(),
            ..Default::default()
        });
    }
}

pub(super) fn handler_denied(ctx: &Context, src: &str) {
    let Some(q) = ctx.get_data::<Violations>() else {
        return;
    };
    if q.rows.borrow().len() >= 64 {
        return;
    }
    let mut row = PolicyViolation {
        directive: "script-src-attr",
        blocked: "inline".into(),
        ..Default::default()
    };
    if let Some((original, sample)) = q.handler.borrow().as_ref() {
        row.original = original.clone();
        if *sample {
            row.sample = src.chars().take(40).collect()
        }
    }
    q.rows.borrow_mut().push(row);
}

/// Whether the code that made the call is the page's: a page location is in effect and every
/// script frame on the stack is the page's ([`crate::origin::stack_is_page`]). Only then may a
/// report carry a sample of what was passed, or a position (the rule of [`eval_denied`]). The
/// location in effect alone is not enough: page script can call a muted script's function
/// directly, and the frame that makes the call is then the muted script's.
pub(super) fn attributed(ctx: &Context) -> bool {
    crate::origin::stack_is_page(ctx)
}

/// Queues one violation found inside the context (Trusted Types), within the queue cap.
pub(super) fn push_violation(ctx: &Context, row: PolicyViolation) {
    let Some(q) = ctx.get_data::<Violations>() else {
        return;
    };
    if q.rows.borrow().len() < 64 && row.blocked.len() <= 4096 && row.sample.len() <= 160 {
        q.rows.borrow_mut().push(row);
    }
}

pub(crate) fn eval_denied(ctx: &Context, body: &boa_engine::JsString) {
    let Some(q) = ctx.get_data::<Violations>() else {
        return;
    };
    if q.rows.borrow().len() >= 64 {
        return;
    }
    let mut row = PolicyViolation {
        directive: "script-src",
        blocked: "eval".into(),
        ..Default::default()
    };
    let mut sample = false;
    if let Some((original, opted_in)) = q.eval.borrow().as_ref() {
        row.original = original.clone();
        sample = *opted_in;
    }
    // Code that may be a muted script's (a muted or unattributed task, or a muted frame anywhere
    // on the stack, such as a muted function the page called directly) discloses no source
    // file, position or sample, even if the document asked for samples: the report keeps only
    // the directive and the policy. Do not convert an entire eval body.
    if attributed(ctx)
        && let Some(loc) = crate::origin::current(ctx)
    {
        if loc.filename.len() <= 4096
            && let Ok(mut url) = url::Url::parse(&loc.filename)
            && matches!(url.scheme(), "https" | "http")
        {
            url.set_fragment(None);
            let _ = url.set_username("");
            let _ = url.set_password(None);
            row.source = url.to_string();
        }
        // Skip the host's base frame (line 1 of its own source), so a report never names it.
        if let Some(pos) = ctx.stack_trace().find_map(|f| {
            let loc = f.position();
            (!crate::base_frame::is_base(&loc.path)).then_some(loc.position)?
        }) {
            row.line = pos.line_number();
            row.column = pos.column_number();
        }
        if sample {
            row.sample = char::decode_utf16(body.iter())
                .take(40)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect();
        }
    }
    q.rows.borrow_mut().push(row);
}

impl crate::JsContext {
    /// Set only the data used by the passive report queue. This never enables compilation.
    pub fn set_compilation_reporting(
        &mut self,
        policy: Option<(std::sync::Arc<str>, bool)>,
        handler: Option<(std::sync::Arc<str>, bool)>,
    ) {
        if let Some(q) = self.ctx.get_data::<Violations>() {
            q.eval.replace(policy);
            q.handler.replace(handler);
        }
    }

    pub fn flush_policy_reports(
        &mut self,
        rows: Vec<(&'static str, String)>,
    ) -> Option<Result<crate::Value, crate::JsError>> {
        self.flush_policy_batch(
            rows.into_iter()
                .take(64)
                .map(|(directive, blocked)| PolicyViolation {
                    directive,
                    blocked,
                    ..Default::default()
                })
                .collect(),
            0,
        )
    }

    pub fn flush_policy_batch(
        &mut self,
        rows: Vec<PolicyViolation>,
        status: u16,
    ) -> Option<Result<crate::Value, crate::JsError>> {
        let q = self.ctx.get_data::<Violations>()?;
        let room = 64usize.saturating_sub(q.rows.borrow().len());
        q.rows.borrow_mut().extend(
            rows.into_iter()
                .filter(|r| {
                    r.directive.len() <= 64
                        && r.blocked.len() <= 4096
                        && r.original.len() <= 16384
                        && r.source.len() <= 4096
                        && r.sample.len() <= 160
                })
                .take(room),
        );
        if q.rows.borrow().is_empty() {
            return None;
        }
        self.ctx.insert_data(DocumentStatus(status));
        Some(self.eval("__lodePolicy()"))
    }
}
struct DocumentStatus(u16);

pub(super) fn take_reports(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let rows = ctx
        .get_data::<Violations>()
        .ok_or_else(illegal)?
        .rows
        .take();
    let status = ctx.get_data::<DocumentStatus>().map_or(0, |s| s.0);
    let mut out: Vec<JsValue> = Vec::with_capacity(2 + rows.len() * 9);
    let shared = super::events::shared_of(ctx)?;
    let url = super::navigation::document_url(&shared)
        .and_then(|mut url| {
            if !matches!(url.scheme(), "http" | "https") {
                return Some(url.scheme().to_owned());
            }
            if url.as_str().len() > 4096 {
                return None;
            }
            url.set_fragment(None);
            let _ = url.set_password(None);
            let _ = url.set_username("");
            Some(url.to_string())
        })
        .unwrap_or_default();
    out.push(boa_engine::JsString::from(url.as_str()).into());
    let referrer = shared.referrer.borrow();
    out.push(
        boa_engine::JsString::from(if referrer.len() <= 4096 {
            referrer.as_str()
        } else {
            ""
        })
        .into(),
    );
    drop(referrer);
    for row in rows {
        for s in [
            row.directive,
            &row.blocked,
            &row.original,
            &row.sample,
            &row.source,
        ] {
            out.push(boa_engine::JsString::from(s).into());
        }
        out.extend([
            JsValue::from(row.line),
            row.column.into(),
            u32::from(status).into(),
            row.report_only.into(),
        ]);
    }
    Ok(JsArray::from_iter(out, ctx).into())
}
