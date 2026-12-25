//! Trusted Types enforcement at the sinks (the core under `trusted.js`).
//!
//! The host's CSP core decides; this module asks it ([`TrustedTypesPolicy`], set with
//! [`crate::JsContext::set_trusted_types`]) and applies the answer at every sink the bindings
//! have:
//!
//! - [`compliant`]: "Get Trusted Type compliant string". The HTML sinks (`innerHTML`,
//!   `outerHTML`, `insertAdjacentHTML`, `setHTMLUnsafe`, `DOMParser.parseFromString`,
//!   `Document.parseHTMLUnsafe`), the script text sinks (`HTMLScriptElement.text`, `textContent`
//!   of an HTML `<script>`), the script URL sink (`HTMLScriptElement.src`) and string timer
//!   handlers call it before they convert their argument. A trusted value of the expected type
//!   gives its data; otherwise, when a policy requires Trusted Types for `'script'`, the string
//!   goes through the default policy, and without a conversion the violation is reported and an
//!   enforced policy throws a `TypeError`. Without any requirement the caller converts the value
//!   as it always did, so enforcement only adds refusals.
//! - [`compilation`]: the Trusted Types half of `eval` and `Function` ("Ensure CSP does not block
//!   string compilation"), called by the compilation host hook after the `'unsafe-eval'` check
//!   and the size limits, which keep refusing whatever the source is.
//! - policy creation: `trustedTypes.createPolicy` asks [`policy_name`] (every `trusted-types`
//!   directive must allow the name, duplicates need `'allow-duplicates'`).
//!
//! A trusted value is only ever accepted as input: what a sink then does with it (load a script
//! URL, compile a script) is decided by the CSP checks of that operation, as for a string.
//!
//! `eval(trustedScript)` runs the data of the value ([`code_for_eval`], HostGetCodeForEval). The
//! compilation hook gets strings, not the arguments of `Function`, so `Function` is trusted when
//! every source string it compiles is the data of a `TrustedScript` a policy created in this context (the newest
//! [`MAX_TRUSTED_SCRIPTS`] values, at most [`MAX_TRUSTED_SCRIPT_BYTES`] in all; an older or
//! larger one goes through the default policy as a string). The default policy sees the body,
//! with the sink `eval`, for a compilation without parameters.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use boa_engine::{Context, JsNativeError, JsObject, JsResult, JsString, JsValue, js_string};

use super::illegal;

/// Most policy names a context remembers as created (the factory makes at most 64 policies).
pub const MAX_CREATED_POLICIES: usize = 64;
/// Most `TrustedScript` values, and most `TrustedScriptURL` values, a context remembers for
/// `Function` and script-inserted scripts (see the module documentation).
pub const MAX_TRUSTED_SCRIPTS: usize = 64;
/// Most UTF-16 code units of remembered values of one type, in all.
pub const MAX_TRUSTED_SCRIPT_BYTES: usize = 1 << 20;

/// One policy with a Trusted Types directive that a check violated.
#[derive(Clone, Debug, Default)]
pub struct TrustedTypesReport {
    /// The serialized policy.
    pub original: Arc<str>,
    /// The policy's script source list has `'report-sample'`: the report may carry a sample.
    pub report_sample: bool,
    /// A report-only policy: the violation is reported and nothing is refused.
    pub report_only: bool,
}

/// The page's Trusted Types decisions, answered by the host's CSP core. Implementations are
/// pure: they look at the policy, never at the page.
pub trait TrustedTypesPolicy {
    /// The policies whose `require-trusted-types-for 'script'` a plain string at a sink violates
    /// (enforced and report-only). Empty: no policy requires Trusted Types.
    fn sink_violations(&self) -> Vec<TrustedTypesReport>;
    /// The policies whose `trusted-types` directive forbids creating a policy called `name`
    /// (`created`: one of that name was already created in this context).
    fn creation_violations(&self, name: &str, created: bool) -> Vec<TrustedTypesReport>;
}

/// The sink name of `HTMLScriptElement.text` and `textContent` of a script.
pub(crate) const SCRIPT_TEXT: &str = "HTMLScriptElement text";
/// The sink name of `HTMLScriptElement.src`.
pub(crate) const SCRIPT_SRC: &str = "HTMLScriptElement src";

/// The trusted type a sink expects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Html = 0,
    Script = 1,
    ScriptUrl = 2,
}

#[derive(Default)]
struct Inner {
    policy: Option<Rc<dyn TrustedTypesPolicy>>,
    created: Vec<String>,
    /// What `trusted.js` returned to Rust when it installed: `unwrap` and `apply`.
    record: Option<JsObject>,
    /// `TrustedScript` data (policy-made or default-policy conversions), for compilation and
    /// script-inserted scripts.
    scripts: Values,
    /// The data of the `TrustedScript` that `eval` is about to compile.
    evaluated: Option<JsString>,
    /// `TrustedScriptURL` data, for script-inserted scripts.
    urls: Values,
    /// Default-policy conversions at the script text and script URL sinks: they count for a
    /// script element's source only, never for compilation or another sink.
    converted_text: Values,
    converted_urls: Values,
}

/// The newest trusted values of one type, bounded by [`MAX_TRUSTED_SCRIPTS`] and
/// [`MAX_TRUSTED_SCRIPT_BYTES`]. Forgetting a value only makes a later check fail.
#[derive(Default)]
struct Values {
    list: VecDeque<JsString>,
    units: usize,
}

impl Values {
    fn contains(&self, value: &JsString) -> bool {
        self.list.iter().any(|t| t == value)
    }

    fn add(&mut self, value: JsString) {
        if value.len() > MAX_TRUSTED_SCRIPT_BYTES || self.contains(&value) {
            return;
        }
        while self.list.len() >= MAX_TRUSTED_SCRIPTS
            || self.units + value.len() > MAX_TRUSTED_SCRIPT_BYTES
        {
            let Some(old) = self.list.pop_front() else {
                break;
            };
            self.units -= old.len();
        }
        self.units += value.len();
        self.list.push_back(value);
    }
}

/// Remembers a trusted value of `kind` that a sink accepted or a policy made.
fn remember(ctx: &mut Context, kind: Kind, value: &JsString) {
    let s = state(ctx);
    let mut inner = s.0.borrow_mut();
    match kind {
        Kind::Script => inner.scripts.add(value.clone()),
        Kind::ScriptUrl => inner.urls.add(value.clone()),
        Kind::Html => {}
    }
}

#[derive(Default, Clone)]
struct State(Rc<RefCell<Inner>>);

fn state(ctx: &mut Context) -> State {
    if let Some(s) = ctx.get_data::<State>() {
        return s.clone();
    }
    let s = State::default();
    ctx.insert_data(s.clone());
    s
}

impl crate::JsCtx<'_> {
    /// Sets the page's Trusted Types policy (`None`: no CSP). Call it whenever the CSP grows (a
    /// `<meta>` policy), next to `set_eval_allowed`. Policy names already created stay created.
    pub fn set_trusted_types(&mut self, policy: Option<Rc<dyn TrustedTypesPolicy>>) {
        state(&mut self.ctx).0.borrow_mut().policy = policy;
    }
}

fn record(ctx: &mut Context) -> Option<JsObject> {
    ctx.get_data::<State>()
        .and_then(|s| s.0.borrow().record.clone())
}

fn call(
    ctx: &mut Context,
    record: &JsObject,
    name: JsString,
    args: &[JsValue],
) -> JsResult<JsValue> {
    let f = record.get(name, ctx)?.as_callable().ok_or_else(illegal)?;
    f.call(&JsValue::undefined(), args, ctx)
}

/// The data of `value` if it is a trusted value of type `kind` (made by a policy of this
/// context), without reading anything the page can change.
fn unwrap(ctx: &mut Context, value: &JsValue, kind: Kind) -> JsResult<Option<JsString>> {
    if !value.is_object() {
        return Ok(None);
    }
    let Some(record) = record(ctx) else {
        return Ok(None);
    };
    let out = call(
        ctx,
        &record,
        js_string!("unwrap"),
        &[(kind as u32).into(), value.clone()],
    )?;
    Ok(out.as_string())
}

/// The sink violations of the current policy.
fn sink_violations(ctx: &mut Context) -> Vec<TrustedTypesReport> {
    let policy = ctx
        .get_data::<State>()
        .and_then(|s| s.0.borrow().policy.clone());
    policy.map(|p| p.sink_violations()).unwrap_or_default()
}

/// Whether a policy in force wants trusted values at the sinks for script.
pub(super) fn required(ctx: &mut Context) -> bool {
    !sink_violations(ctx).is_empty()
}

/// "Process value with a default policy": the default policy's conversion of `input`, or `None`
/// (no default policy, no function for `kind`, or a null or undefined result). Its exceptions
/// propagate.
fn default_policy(
    ctx: &mut Context,
    kind: Kind,
    input: &JsString,
    sink: &str,
) -> JsResult<Option<JsString>> {
    let Some(record) = record(ctx) else {
        return Ok(None);
    };
    let out = call(
        ctx,
        &record,
        js_string!("apply"),
        &[
            (kind as u32).into(),
            input.clone().into(),
            JsString::from(sink).into(),
        ],
    )?;
    Ok(out.as_string())
}

/// Reports a violation for each of `reports` (in the page only) and tells whether one of them is
/// enforced.
fn report(
    ctx: &mut Context,
    directive: &'static str,
    blocked: &str,
    reports: &[TrustedTypesReport],
    sample: impl Fn() -> String,
) -> bool {
    // A muted or unattributed caller discloses no sample, whatever the policy asks.
    let attributed = super::reporting::attributed(ctx);
    for r in reports {
        super::reporting::push_violation(
            ctx,
            super::PolicyViolation {
                directive,
                blocked: blocked.into(),
                original: r.original.clone(),
                sample: if r.report_sample && attributed {
                    sample()
                } else {
                    String::new()
                },
                report_only: r.report_only,
                ..Default::default()
            },
        );
    }
    reports.iter().any(|r| !r.report_only)
}

/// `sink|` and the first 40 characters of `value`, within the report queue's 160 bytes.
fn sample(sink: &str, value: &JsString) -> String {
    let mut out = format!("{sink}|");
    for c in char::decode_utf16(value.iter().take(40)) {
        let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
        if out.len() + c.len_utf8() > 160 {
            break;
        }
        out.push(c);
    }
    out
}

/// "Get Trusted Type compliant string" for a sink that expects `kind`. `Ok(None)`: no policy
/// requires Trusted Types and `value` is not a trusted value, so the caller converts `value`
/// exactly as it did before. `Ok(Some(s))`: use `s`. A refusal is a `TypeError`. Call it before
/// borrowing the document: the default policy is page code.
pub(crate) fn compliant(
    ctx: &mut Context,
    value: &JsValue,
    kind: Kind,
    sink: &str,
) -> JsResult<Option<JsString>> {
    if let Some(data) = unwrap(ctx, value, kind)? {
        remember(ctx, kind, &data);
        return Ok(Some(data));
    }
    let violations = sink_violations(ctx);
    if violations.is_empty() {
        return Ok(None);
    }
    let input = value.to_string(ctx)?;
    if let Some(converted) = default_policy(ctx, kind, &input, sink)? {
        // A conversion at a script element sink lets that element's source run; one at any
        // other sink (a string timer, HTML) is trusted for that sink alone.
        let s = state(ctx);
        let mut inner = s.0.borrow_mut();
        match sink {
            SCRIPT_TEXT => inner.converted_text.add(converted.clone()),
            SCRIPT_SRC => inner.converted_urls.add(converted.clone()),
            _ => {}
        }
        return Ok(Some(converted));
    }
    if report(
        ctx,
        "require-trusted-types-for",
        "trusted-types-sink",
        &violations,
        || sample(sink, &input),
    ) {
        return Err(JsNativeError::typ()
            .with_message(format!(
                "This document requires a Trusted Type for the {sink} sink"
            ))
            .into());
    }
    Ok(Some(input))
}

/// HostGetCodeForEval: the code of a `TrustedScript`, which the compilation that follows then
/// accepts. Any other object is what `eval` returns.
pub(crate) fn code_for_eval(ctx: &mut Context, value: &JsValue) -> JsResult<Option<JsString>> {
    let data = unwrap(ctx, value, Kind::Script)?;
    if let Some(data) = &data {
        state(ctx).0.borrow_mut().evaluated = Some(data.clone());
    }
    Ok(data)
}

/// The Trusted Types check of a string compilation (`eval`, `Function`, after the
/// `'unsafe-eval'` check passed). Refused with an `EvalError`.
pub(crate) fn compilation(
    ctx: &mut Context,
    parameters: &[JsString],
    body: &JsString,
) -> JsResult<()> {
    let evaluated = ctx
        .get_data::<State>()
        .and_then(|s| s.0.borrow_mut().evaluated.take());
    let violations = sink_violations(ctx);
    if violations.is_empty() || (parameters.is_empty() && evaluated.as_ref() == Some(body)) {
        return Ok(());
    }
    let s = state(ctx);
    let trusted = {
        let inner = s.0.borrow();
        parameters
            .iter()
            .chain(std::iter::once(body))
            .all(|text| inner.scripts.contains(text))
    };
    if trusted {
        return Ok(());
    }
    let (sink, code) = if parameters.is_empty() {
        ("eval", body.clone())
    } else {
        let mut code = String::from("function anonymous(");
        for (i, p) in parameters.iter().enumerate() {
            if i > 0 {
                code.push(',');
            }
            code.push_str(&p.to_std_string_lossy());
        }
        code.push_str("\n) {\n");
        code.push_str(&body.to_std_string_lossy());
        code.push_str("\n}");
        ("Function", JsString::from(code))
    };
    if default_policy(ctx, Kind::Script, &code, sink)?.is_some_and(|c| c == code) {
        return Ok(());
    }
    if report(
        ctx,
        "require-trusted-types-for",
        "trusted-types-sink",
        &violations,
        || sample(sink, body),
    ) {
        return Err(JsNativeError::eval()
            .with_message("This document requires a TrustedScript for dynamic code compilation")
            .into());
    }
    Ok(())
}

// ---- hooks of trusted.js ----

/// `policyName(name, commit)`: without `commit`, whether CSP allows creating a policy called
/// `name` (reporting each violation); with it, records `name` as created.
pub(super) fn policy_name(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let name = args
        .first()
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_lossy();
    let commit = args.get(1).is_some_and(JsValue::to_boolean);
    let s = state(ctx);
    if commit {
        let mut inner = s.0.borrow_mut();
        if !inner.created.contains(&name) && inner.created.len() < MAX_CREATED_POLICIES {
            inner.created.push(name);
        }
        return Ok(JsValue::undefined());
    }
    let (policy, created) = {
        let inner = s.0.borrow();
        let created = inner.created.contains(&name)
            // Past the cap every name counts as a duplicate (fail closed).
            || inner.created.len() >= MAX_CREATED_POLICIES;
        (inner.policy.clone(), created)
    };
    let Some(policy) = policy else {
        return Ok(true.into());
    };
    let violations = policy.creation_violations(&name, created);
    let blocked = report(
        ctx,
        "trusted-types",
        "trusted-types-policy",
        &violations,
        || name.chars().take(40).collect(),
    );
    Ok((!blocked).into())
}

/// `attach(record)`: the binding's private record, at install.
pub(super) fn attach(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let record = args
        .first()
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    // An install that failed after this call runs again with new brands and a new default
    // policy slot: the newest record is the live one (no value of a failed install escaped).
    state(ctx).0.borrow_mut().record = Some(record.clone());
    Ok(JsValue::undefined())
}

/// `madeScript(kind, data)`: a policy created a `TrustedScript` (kind 1) or `TrustedScriptURL`
/// (kind 2) with `data` (see the module documentation for what it is used for).
pub(super) fn made_script(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let kind = match args.first().and_then(JsValue::as_number) {
        Some(1.0) => Kind::Script,
        Some(2.0) => Kind::ScriptUrl,
        _ => return Err(illegal()),
    };
    let data = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?;
    remember(ctx, kind, &data);
    Ok(JsValue::undefined())
}

impl crate::JsCtx<'_> {
    /// The Trusted Types check of a script-inserted `<script>` before the host prepares it:
    /// under an enforced `require-trusted-types-for 'script'` its `src` (when present) must be
    /// the data of a `TrustedScriptURL`, and otherwise its text that of a `TrustedScript`, made
    /// by a policy or by the default policy at a sink in this context. This catches the paths
    /// that are not sinks of their own (`setAttribute("src")`, text nodes appended to the
    /// script). The default policy is not called here (the host holds the document): a value
    /// that never went through a sink or a policy is refused (fail closed). A violation is
    /// reported for each requiring policy; report-only policies refuse nothing.
    pub fn inserted_script_allowed(&mut self, text: &str, src: Option<&str>) -> bool {
        let violations = sink_violations(&mut self.ctx);
        if violations.is_empty() {
            return true;
        }
        let s = state(&mut self.ctx);
        let (sink, value, trusted) = {
            let inner = s.0.borrow();
            match src {
                Some(url) => {
                    let url = JsString::from(url);
                    let ok = inner.urls.contains(&url) || inner.converted_urls.contains(&url);
                    (SCRIPT_SRC, url, ok)
                }
                None => {
                    let text = JsString::from(text);
                    let ok = inner.scripts.contains(&text) || inner.converted_text.contains(&text);
                    (SCRIPT_TEXT, text, ok)
                }
            }
        };
        trusted
            || !report(
                &mut self.ctx,
                "require-trusted-types-for",
                "trusted-types-sink",
                &violations,
                || sample(sink, &value),
            )
    }
}
