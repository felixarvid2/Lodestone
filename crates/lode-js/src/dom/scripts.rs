//! Only explicit createElement calls in the active document and
//! Range.createContextualFragment produce fresh scripts or module preload links. Other parsed fragments and inert documents never enter this registry.
//! A classic script with its text in it runs as part of the operation that inserts it, if the
//! host lets it (see [`InlineGate`]). The host takes the other newly connected elements at the
//! end of a script turn.

use std::rc::Rc;

use boa_engine::{Context, JsObject, JsResult, JsString, JsValue, Script, Source};
use lode_dom::{Document, NodeData, NodeId};

use super::{
    Builder, Shared, accessor, arg_string, illegal, navigation, node, read, this_element, tree,
    trusted,
};

const MAX_CREATED: usize = 1000;
/// Most scripts that run inside one another, each inserted by the one around it. The host runs a
/// deeper one at the end of the turn.
const MAX_NESTED: usize = 8;

/// What a script that was inserted runs as.
#[derive(Debug)]
pub struct InlineScript {
    pub source: String,
    /// The URL that its errors are reported with: the document's.
    pub url: String,
}

/// Says whether the classic inline script that script just inserted may run at once. With `None`
/// nothing happens to it now: the host gets it with [`crate::JsContext::take_inserted_scripts`]
/// and refuses it, or loads it, there. The flag is `false` for one that a parser made of what was
/// written.
pub type InlineGate = Rc<dyn Fn(&Document, NodeId, bool) -> Option<InlineScript>>;

/// How a script or module preload link that the host gets came into the document.
#[derive(Clone, Copy, Debug)]
pub struct Inserted {
    /// The force-async flag of a script.
    pub force_async: bool,
    /// By the parser of a document that script writes. The trust that `'strict-dynamic'` passes
    /// on does not reach it.
    pub written: bool,
}

/// The function of the event driver that runs the script in `Created::next`.
pub(super) struct Runner(pub(super) JsObject);

#[derive(Default)]
pub(super) struct Created {
    // Force-async until the author sets the async IDL attribute.
    fresh: lode_dom::NodeSet,
    pub(super) forced: lode_dom::NodeSet,
    pub(super) current: Option<NodeId>,
    queued: Vec<(NodeId, Inserted)>,
    /// So many of the first of `queued` are the host's to run: they were looked at.
    left: usize,
    count: usize,
    links: usize,
    /// With the limits of a script, and what runs it (see [`Runner`]).
    gate: Option<(InlineGate, crate::Limits, JsObject)>,
    next: Option<String>,
    nested: usize,
}

/// Runs the scripts that the operation before inserted, in order, until it is done with all.
pub(super) fn run_inserted(ctx: &mut Context) -> JsResult<()> {
    let Ok(shared) = super::events::shared_of(ctx) else {
        return Ok(());
    };
    let (gate, limits, runner, at, queued) = {
        let Ok(mut created) = shared.scripts.try_borrow_mut() else {
            return Ok(());
        };
        if created.queued.len() == created.left || created.nested >= MAX_NESTED {
            return Ok(());
        }
        let Some((gate, limits, runner)) = created.gate.clone() else {
            return Ok(());
        };
        let at = created.left;
        (gate, limits, runner, at, created.queued.split_off(at))
    };
    let mut later = Vec::new();
    let mut result = Ok(());
    for (id, inserted) in queued {
        let trusted = trusted::required(ctx);
        let script = {
            let doc = shared.doc()?;
            if doc.get(id).is_none() {
                continue;
            }
            let script = doc.is_element(id, "script");
            // A script before it can have taken this one out again: it runs once it is back.
            if script && !doc.ancestors(id).any(|p| p == doc.root()) {
                shared.scripts.borrow_mut().fresh.insert(id);
                continue;
            }
            // Or have changed the policy.
            match script && result.is_ok() && !trusted {
                true => gate(&doc, id, !inserted.written),
                false => None,
            }
        };
        match script {
            Some(s) => result = run(&shared, &limits, &runner, id, s, ctx),
            None => later.push((id, inserted)),
        }
    }
    let mut created = shared.scripts.borrow_mut();
    // Before what the scripts that ran inserted.
    let at = at.min(created.queued.len());
    let seen = later.len();
    created.queued.splice(at..at, later);
    created.left = match result {
        Ok(()) => created.left.max(at) + seen,
        Err(_) => at,
    };
    result
}

pub(super) fn run(
    shared: &Rc<Shared>,
    limits: &crate::Limits,
    runner: &JsObject,
    id: NodeId,
    script: InlineScript,
    ctx: &mut Context,
) -> JsResult<()> {
    let location = crate::event_loop::ScriptLocation {
        filename: script.url.into(),
        muted: false,
    };
    let outer = shared.events.swap_location(Some(location));
    let too_much = script.source.len() > limits.max_source_bytes
        || !crate::nests_within(&script.source, limits, false);
    let current = {
        let mut created = shared.scripts.borrow_mut();
        created.nested += 1;
        created.next = (!too_much).then_some(script.source);
        created.current.replace(id)
    };
    let result = runner.call(&JsValue::undefined(), &[], ctx);
    {
        let mut created = shared.scripts.borrow_mut();
        created.nested -= 1;
        created.next = None;
        created.current = current;
    }
    shared.events.swap_location(outer);
    result.map(drop)
}

/// `evaluate()` in the event driver: the script in `Created::next`, under the limits of the
/// script that runs.
pub(super) fn evaluate(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let shared = super::events::shared_of(ctx)?;
    let next = shared.scripts.borrow_mut().next.take();
    let Some(source) = next else {
        return Err(super::type_error("the inserted script is too large"));
    };
    let path = crate::origin::script_path(ctx);
    let source = Source::from_bytes(source.as_bytes());
    let script = match &path {
        Some(p) => Script::parse(source.with_path(p), None, ctx),
        None => Script::parse(source, None, ctx),
    }?;
    script.evaluate(ctx)?;
    Ok(JsValue::undefined())
}

impl Created {
    /// What to run the script `id` with that a parser of a written document made, if it may run
    /// at once.
    pub(super) fn start(
        &self,
        doc: &Document,
        id: NodeId,
    ) -> Option<(InlineScript, crate::Limits, JsObject)> {
        if self.nested >= MAX_NESTED {
            return None;
        }
        let (gate, limits, runner) = self.gate.as_ref()?;
        Some((gate(doc, id, false)?, *limits, runner.clone()))
    }

    /// The host is to load the script or the link that such a parser made.
    pub(super) fn hand_over(&mut self, id: NodeId) {
        let inserted = Inserted {
            force_async: false,
            written: true,
        };
        self.queued.push((id, inserted));
    }

    pub(super) fn created(&mut self, id: NodeId, link: bool) {
        if link {
            if self.links < MAX_CREATED {
                self.fresh.insert(id);
                self.links += 1;
            }
        } else if self.count < MAX_CREATED {
            self.fresh.insert(id);
            self.forced.insert(id);
            self.count += 1;
        }
    }

    /// `copy` is a copy of `of`: it runs when inserted if `of` did not run yet and can.
    pub(super) fn copied(&mut self, doc: &Document, of: NodeId, copy: NodeId) {
        if self.fresh.contains(&of) {
            self.created(copy, doc.is_element(copy, "link"));
        }
    }

    /// An element of a contextual fragment: runs when inserted, and is async only if it says so.
    pub(super) fn parsed(&mut self, id: NodeId, link: bool) {
        self.created(id, link);
        self.forced.remove(&id);
    }

    pub(super) fn consider(&mut self, doc: &Document, id: NodeId) {
        if !self.fresh.contains(&id)
            || !doc.ancestors(id).any(|p| p == doc.root())
            || doc.in_template_contents(id)
        {
            return;
        }
        let Some(el) = doc.element(id) else { return };
        if doc.is_element(id, "link") {
            if !el.attr("href").is_some_and(|s| !s.trim().is_empty())
                || !el.attr("rel").is_some_and(|s| {
                    s.split_ascii_whitespace()
                        .any(|t| t.eq_ignore_ascii_case("modulepreload"))
                })
            {
                return;
            }
        } else if el.attr("src").is_none()
            && !doc
                .children(id)
                .any(|n| matches!(doc.data(n), NodeData::Text(t) if !t.is_empty()))
        {
            return;
        }
        if self.fresh.remove(&id) {
            let inserted = Inserted {
                force_async: self.forced.contains(&id),
                written: false,
            };
            self.queued.push((id, inserted));
        }
    }

    pub(super) fn inserted(&mut self, doc: &Document, parent: NodeId, node: NodeId) {
        if self.fresh.is_empty() {
            return;
        }
        self.consider(doc, parent);
        for id in doc.descendants(node) {
            self.consider(doc, id);
            if self.fresh.is_empty() {
                break;
            }
        }
    }
}

impl crate::JsCtx<'_> {
    pub(crate) fn set_current_script(&self, script: Option<NodeId>) {
        if let Some(s) = &self.dom {
            s.scripts.borrow_mut().current = script;
        }
    }

    /// Lets classic inline scripts that script inserts run at once, those that `gate` gives.
    pub fn set_inline_gate(&mut self, gate: InlineGate) {
        let limits = self.limits;
        let runner = self.ctx.get_data::<Runner>().map(|r| r.0.clone());
        if let (Some(s), Some(runner)) = (&self.dom, runner) {
            s.scripts.borrow_mut().gate = Some((gate, limits, runner));
        }
    }

    /// Scripts and module preload links newly connected by script.
    /// Each element is handed off only once, even when moved or reattached.
    pub fn take_inserted_scripts(&self) -> Vec<(NodeId, Inserted)> {
        self.dom.as_ref().map_or_else(Vec::new, |s| {
            let mut created = s.scripts.borrow_mut();
            created.left = 0;
            std::mem::take(&mut created.queued)
        })
    }
}

fn script(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    resource(this, "script")
}

fn resource(this: &JsValue, tag: &str) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, s) = this_element(this)?;
    if !read(&s, id, |d| d.is_html_element(id) && d.is_element(id, tag))? {
        return Err(illegal());
    }
    Ok((id, s))
}

fn get(this: &JsValue, tag: &str, attr: &str) -> JsResult<Option<String>> {
    let (id, s) = resource(this, tag)?;
    read(&s, id, |doc| {
        doc.element(id)
            .and_then(|el| el.attr(attr))
            .map(str::to_owned)
    })
}

macro_rules! reflect {
    ($b:ident, $tag:literal, $name:literal, $attr:literal) => {
        accessor(
            $b,
            $name,
            |this, _, _| {
                let value = get(this, $tag, $attr)?;
                if $attr == "crossorigin" && value.is_none() {
                    return Ok(JsValue::null());
                }
                let given = value.is_some();
                let mut value = value.unwrap_or_default();
                if $attr == "crossorigin" {
                    value = if value.eq_ignore_ascii_case("use-credentials") {
                        "use-credentials"
                    } else {
                        "anonymous"
                    }
                    .into();
                } else if $attr == "referrerpolicy" {
                    value.make_ascii_lowercase();
                    if !matches!(
                        value.as_str(),
                        "no-referrer"
                            | "no-referrer-when-downgrade"
                            | "same-origin"
                            | "origin"
                            | "strict-origin"
                            | "origin-when-cross-origin"
                            | "strict-origin-when-cross-origin"
                            | "unsafe-url"
                    ) {
                        value.clear();
                    }
                }
                // An empty URL is that of the document.
                if matches!($attr, "src" | "href") && given {
                    let (_, shared) = resource(this, $tag)?;
                    if let Ok(url) = navigation::request_url(&shared, &value) {
                        value = url.into();
                    }
                }
                Ok(JsString::from(value).into())
            },
            |this, args, ctx| {
                if $tag == "script" && $attr == "src" {
                    resource(this, $tag)?;
                    let value = args.first().cloned().unwrap_or_default();
                    let checked = trusted::compliant(
                        ctx,
                        &value,
                        trusted::Kind::ScriptUrl,
                        trusted::SCRIPT_SRC,
                    )?;
                    let value = match checked {
                        Some(s) => s.to_std_string_lossy(),
                        None => arg_string(args, 0, ctx)?,
                    };
                    // The default policy is page code: resolve the receiver again.
                    let (id, shared) = resource(this, $tag)?;
                    node::set_named_attribute(&shared, id, $attr, &value)?;
                    return Ok(JsValue::undefined());
                }
                let (id, shared) = resource(this, $tag)?;
                if $attr == "crossorigin" && args.first().is_some_and(JsValue::is_null) {
                    shared.doc_mut()?.remove_attribute(id, $attr);
                } else {
                    node::set_named_attribute(&shared, id, $attr, &arg_string(args, 0, ctx)?)?;
                }
                Ok(JsValue::undefined())
            },
        );
    };
}
macro_rules! common {
    ($b:ident, $tag:literal) => {
        reflect!($b, $tag, "type", "type");
        reflect!($b, $tag, "nonce", "nonce");
        reflect!($b, $tag, "integrity", "integrity");
        reflect!($b, $tag, "crossOrigin", "crossorigin");
        reflect!($b, $tag, "referrerPolicy", "referrerpolicy");
    };
}

macro_rules! hyperlink {
    ($b:ident,$tag:literal) => {
        reflect!($b, $tag, "rel", "rel");
        reflect!($b, $tag, "referrerPolicy", "referrerpolicy");
        reflect!($b, $tag, "hreflang", "hreflang");
        reflect!($b, $tag, "type", "type");
        reflect!($b, $tag, "ping", "ping");
        reflect!($b, $tag, "download", "download");
        reflect!($b, $tag, "target", "target");
        accessor(
            $b,
            "href",
            |this, _, _| {
                let (_, s) = resource(this, $tag)?;
                let Some(raw) = get(this, $tag, "href")? else {
                    return Ok(JsString::from("").into());
                };
                let href = super::web::hyperlink(&raw, navigation::base_uri(&s), s.charset.get())
                    .unwrap_or(raw);
                Ok(JsString::from(href).into())
            },
            |this, args, ctx| {
                let (id, s) = resource(this, $tag)?;
                let value = args.first().cloned().unwrap_or_default().to_string(ctx)?;
                node::set_named_attribute(&s, id, "href", &value.to_std_string_lossy())?;
                Ok(JsValue::undefined())
            },
        );
    };
}
pub(super) fn anchor_members(b: &mut Builder<'_>) {
    hyperlink!(b, "a");
}
pub(super) fn area_members(b: &mut Builder<'_>) {
    hyperlink!(b, "area");
}

pub(super) fn link_members(b: &mut Builder<'_>) {
    common!(b, "link");
    reflect!(b, "link", "href", "href");
    reflect!(b, "link", "rel", "rel");
    reflect!(b, "link", "as", "as");
    reflect!(b, "link", "media", "media");
}

pub(super) fn members(b: &mut Builder<'_>) {
    common!(b, "script");
    reflect!(b, "script", "src", "src");
    macro_rules! boolean {
        ($name:literal, $attr:literal) => {
            accessor(
                b,
                $name,
                |this, _, _| {
                    let (id, s) = script(this)?;
                    let forced = $name == "async" && s.scripts.borrow().forced.contains(&id);
                    Ok((forced || get(this, "script", $attr)?.is_some()).into())
                },
                |this, args, _| {
                    let (id, s) = script(this)?;
                    if $name == "async" {
                        s.scripts.borrow_mut().forced.remove(&id);
                    }
                    if args.first().is_some_and(JsValue::to_boolean) {
                        node::set_named_attribute(&s, id, $attr, "")?;
                    } else {
                        s.doc_mut()?.remove_attribute(id, $attr);
                    }
                    Ok(JsValue::undefined())
                },
            );
        };
    }
    boolean!("async", "async");
    boolean!("defer", "defer");
    boolean!("noModule", "nomodule");
    accessor(
        b,
        "text",
        |this, _, _| {
            let (id, s) = script(this)?;
            s.texts.get(&s, id)
        },
        |this, args, ctx| {
            script(this)?;
            tree::set_text_content(this, args, ctx)
        },
    );
}
