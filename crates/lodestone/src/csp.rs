//! Content Security Policy of a page (see `lode_net::csp` for the parser and the matcher).
//!
//! The policy of a document is the `Content-Security-Policy` header of its response plus its
//! `<meta http-equiv="Content-Security-Policy">` elements. Subresource loads (stylesheets,
//! images, fonts) are checked by wrapping the embedder's [`ResourcePolicy`]: every load, `data:`
//! and `file:` ones included, and every redirect hop already asks it, on whatever thread the load
//! runs on, and a "no" already means "no request, a failed load, a `ResourceBlocked` event".
//! Inline `<style>` elements are filtered when the author sheets are collected, and `style`
//! attributes by [`lode_dom::Document::set_inline_styles_blocked`].
//!
//! Deviation: a `<meta>` policy applies to the whole document, not only to what follows it in
//! tree order (the page is parsed before anything is loaded, so there is no earlier load).

use std::{borrow::Cow, sync::Arc};

use lode_dom::{Document, NodeId};
use lode_net::{Csp, InlineStyle};

use crate::net::{ResourceDecision, ResourcePolicy, ResourceRequest};

/// The policy of `document`: the header policies, then the `<meta>` ones (in tree order, only
/// those that are a child of `<head>`, as the HTML Standard requires, and not in a template).
pub(crate) fn document_csp(document: &Document, header: Csp) -> Csp {
    let mut csp = header;
    for n in document.descendants(document.root()) {
        if document.in_template_contents(n) {
            continue;
        }
        let Some(el) = document.element(n) else {
            continue;
        };
        if el.name != "meta"
            || !el
                .attr("http-equiv")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("content-security-policy"))
        {
            continue;
        }
        if !document
            .node(n)
            .parent()
            .is_some_and(|p| document.is_element(p, "head"))
        {
            continue;
        }
        if let Some(content) = el.attr("content") {
            csp.extend(Csp::parse_meta(content));
        }
    }
    csp
}

/// The policy as far as the parser has built `document`: the header policies plus the `<meta>`
/// policies among the children of `<head>` so far (the only place one counts, so the walk is the
/// head's children, not the tree). Scripts that run during parsing are checked against this: a
/// `<meta>` policy after the script does not apply to it, as in a browser.
pub(crate) fn csp_so_far(document: &Document, header: &Csp) -> Csp {
    let mut csp = header.clone();
    let Some(head) = document.head() else {
        return csp;
    };
    for n in document.children(head) {
        if let Some(content) = meta_policy(document, n) {
            csp.extend(Csp::parse_meta(content));
        }
    }
    csp
}

/// The policy `document` enforces now, which a frame it creates inherits (`about:blank`,
/// `srcdoc` and `blob:` documents): `built`, its policy when it was built, plus what its scripts
/// observed since (`observed`, see `ScriptHost::refresh_policy`) and the `<meta>` policies among
/// the children of its `<head>` now (one a script inserted in the task that creates the frame).
/// Never weaker than `built`; a policy whose `<meta>` was removed is kept once a script was
/// checked under it, as the document itself keeps it. `observed` is `None` while the page's
/// script host is leased out (a frame synchronised by a script's scroll): then only a removed
/// `<meta>` policy is missed.
pub(crate) fn current<'a>(
    built: &'a Csp,
    observed: Option<&Csp>,
    document: &Document,
) -> Cow<'a, Csp> {
    let mut csp = Cow::Borrowed(built);
    let metas = document.head().is_some_and(|head| {
        document
            .children(head)
            .any(|n| meta_policy(document, n).is_some())
    });
    if metas {
        csp.to_mut()
            .retain_constraints(&csp_so_far(document, &Csp::default()));
    }
    if let Some(observed) = observed.filter(|o| !o.is_empty() || o.has_trusted_types()) {
        csp.to_mut().retain_constraints(observed);
    }
    csp
}

/// The `content` of `node` if it is a `<meta http-equiv="Content-Security-Policy">` element.
fn meta_policy(document: &Document, node: NodeId) -> Option<&str> {
    let el = document.element(node)?;
    if el.name != "meta"
        || !el
            .attr("http-equiv")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("content-security-policy"))
    {
        return None;
    }
    el.attr("content")
}

/// Whether the `<style>` element `node` may be applied under `csp`.
pub(crate) fn style_element_allowed(csp: &Csp, document: &Document, node: NodeId) -> bool {
    let nonce = document.element(node).and_then(|e| e.attr("nonce"));
    csp.allows_inline(InlineStyle::Element { nonce })
}

/// Applies the inline-style rules of `csp` to the document: `style` attributes are ignored
/// unless the policy allows them.
pub(crate) fn apply_to_document(csp: &Csp, document: &mut Document) {
    let blocked = !csp.allows_inline(InlineStyle::Attribute);
    document.set_inline_styles_blocked(blocked);
}

/// The embedder's policy with the page's CSP in front of it. `None` (no CSP, no embedder policy)
/// stays `None`; without a CSP the embedder's policy is returned unchanged.
pub(crate) fn wrap(
    csp: &Arc<Csp>,
    inner: Option<Arc<dyn ResourcePolicy>>,
) -> Option<Arc<dyn ResourcePolicy>> {
    wrap_reporting(csp, inner, Reports::default())
}
pub(crate) fn wrap_reporting(
    csp: &Arc<Csp>,
    inner: Option<Arc<dyn ResourcePolicy>>,
    reports: Reports,
) -> Option<Arc<dyn ResourcePolicy>> {
    if csp.is_empty() {
        return inner;
    }
    Some(Arc::new(CspPolicy {
        reports,
        csp: Arc::clone(csp),
        inner,
    }))
}

struct CspPolicy {
    reports: Reports,
    csp: Arc<Csp>,
    inner: Option<Arc<dyn ResourcePolicy>>,
}

impl ResourcePolicy for CspPolicy {
    fn resource_request(&self, request: &ResourceRequest) -> ResourceDecision {
        if !self.csp.allows_url(
            request.destination,
            &request.url,
            &request.document_url,
            request.redirected,
        ) {
            self.reports.denied(
                request.destination,
                &request.url,
                &request.document_url,
                request.redirected,
                self.csp.refused_url(
                    request.destination,
                    &request.url,
                    &request.document_url,
                    request.redirected,
                ),
            );
            return ResourceDecision::Block;
        }
        match &self.inner {
            Some(inner) => inner.resource_request(request),
            None => ResourceDecision::Allow,
        }
    }
}

/// A passive, per-document log. Observation passes the core's answer through unchanged.
/// Never report embedder vetoes, or a redirect path at a different origin.
use lode_js::dom::PolicyViolation as Violation;
use lode_net::csp::Refusal;
#[derive(Default, Clone)]
pub(crate) struct Reports(Arc<std::sync::Mutex<Vec<Violation>>>);
impl Reports {
    fn push(
        &self,
        kind: &'static str,
        value: String,
        metadata: Option<&Refusal>,
        sample: impl FnOnce() -> String,
    ) {
        if value.len() <= 4096
            && let Ok(mut q) = self.0.lock()
            && q.len() < 64
        {
            let mut row = Violation {
                directive: kind,
                blocked: value,
                ..Default::default()
            };
            if let Some(m) = metadata {
                row.original = m.original_policy.clone();
                if m.report_sample {
                    row.sample = sample()
                }
            }
            q.push(row)
        }
    }
    pub(crate) fn inline(&self, kind: &'static str, metadata: Option<&Refusal>, source: &str) {
        self.push(kind, "inline".into(), metadata, || {
            source.chars().take(40).collect()
        })
    }
    pub(crate) fn style(&self, csp: &Csp, doc: &Document, node: NodeId, attribute: bool) {
        let Some(el) = doc.element(node) else { return };
        if attribute {
            if let Some(text) = el.attr("style")
                && let Some(meta) = csp.refused_style(InlineStyle::Attribute)
            {
                self.inline("style-src-attr", Some(meta), text);
            }
        } else if doc.is_element(node, "style")
            && let Some(meta) = csp.refused_style(InlineStyle::Element {
                nonce: el.attr("nonce"),
            })
        {
            self.push("style-src-elem", "inline".into(), Some(meta), || {
                doc.children(node)
                    .filter_map(|n| match doc.data(n) {
                        lode_dom::NodeData::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .flat_map(str::chars)
                    .take(40)
                    .collect()
            });
        }
    }
    /// Match the mutation batch the renderer just consumed. Report the final
    /// connected value once, even when a new style and its text were logged
    /// separately or a script wrote the same attribute several times.
    pub(crate) fn changed_styles(
        &self,
        csp: &Csp,
        doc: &Document,
        batch: &lode_dom::MutationBatch,
    ) {
        use lode_dom::Mutation;
        let mut seen = std::collections::HashSet::new();
        let mut visits = 0;
        let mut visit = |n, attr| {
            visits += 1;
            if visits > 4096 {
                return false;
            }
            if seen.insert((n, attr))
                && doc.get(n).is_some()
                && doc.is_inclusive_ancestor(doc.root(), n)
                && !doc.in_template_contents(n)
            {
                self.style(csp, doc, n, attr);
            }
            true
        };
        for change in &batch.records {
            match change {
                Mutation::Attribute { node, name } if name == "style" || name == "nonce" => {
                    if !visit(*node, name == "style") {
                        return;
                    }
                }
                Mutation::Text { node } => {
                    if let Some(p) = doc.get(*node).and_then(|n| n.parent())
                        && !visit(p, false)
                    {
                        return;
                    }
                }
                Mutation::Children { parent, added, .. } => {
                    if !visit(*parent, false) {
                        return;
                    }
                    for &id in added {
                        if doc.get(id).is_none() {
                            continue;
                        }
                        for n in std::iter::once(id).chain(doc.descendants(id)) {
                            if !visit(n, false) || !visit(n, true) {
                                return;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    pub(crate) fn observe<'a>(
        &self,
        d: lode_net::Destination,
        url: &lode_net::Url,
        source: &lode_net::Url,
        redirected: bool,
        allowed: bool,
        metadata: impl FnOnce() -> Option<&'a Refusal>,
    ) -> bool {
        if !allowed {
            self.denied(d, url, source, redirected, metadata())
        }
        allowed
    }
    pub(crate) fn denied(
        &self,
        d: lode_net::Destination,
        url: &lode_net::Url,
        source: &lode_net::Url,
        redirected: bool,
        metadata: Option<&Refusal>,
    ) {
        use lode_net::Destination::*;
        let kind = match d {
            Script => "script-src-elem",
            Image => "img-src",
            Style => "style-src-elem",
            Connect => "connect-src",
            Font => "font-src",
            _ => return,
        };
        let uri = if !matches!(url.scheme(), "http" | "https") {
            url.scheme().to_owned()
        } else if redirected && url.origin() != source.origin() {
            url.origin().ascii_serialization()
        } else {
            if url.as_str().len() > 4096 {
                return;
            }
            let mut u = url.clone();
            u.set_fragment(None);
            let _ = u.set_password(None);
            let _ = u.set_username("");
            u.to_string()
        };
        self.push(kind, uri, metadata, String::new)
    }
    pub(crate) fn take(&self) -> Vec<Violation> {
        self.0
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

pub(crate) fn compilation_reports(js: &mut lode_js::JsContext, csp: &Csp) {
    let report = |handler| {
        csp.script_reporting(handler)
            .map(|r| (r.original_policy.clone(), r.report_sample))
    };
    js.set_compilation_reporting(report(false), report(true));
}

/// The page's Trusted Types decisions for `lode-js`, answered by the CSP core (`lode_net::csp`).
struct TrustedTypes(Csp);

fn tt_reports(v: Vec<lode_net::TrustedTypesViolation>) -> Vec<lode_js::dom::TrustedTypesReport> {
    v.into_iter()
        .map(|v| lode_js::dom::TrustedTypesReport {
            original: v.refusal.original_policy,
            report_sample: v.refusal.report_sample,
            report_only: v.report_only,
        })
        .collect()
}

impl lode_js::dom::TrustedTypesPolicy for TrustedTypes {
    fn sink_violations(&self) -> Vec<lode_js::dom::TrustedTypesReport> {
        tt_reports(self.0.trusted_types_sink_violations())
    }
    fn creation_violations(
        &self,
        name: &str,
        created: bool,
    ) -> Vec<lode_js::dom::TrustedTypesReport> {
        tt_reports(self.0.trusted_types_policy_violations(name, created))
    }
}

/// Hands the Trusted Types part of `csp` to the context (next to `set_eval_allowed`): sink checks
/// and policy creation. Without a Trusted Types directive nothing is checked.
pub(crate) fn trusted_types(js: &mut lode_js::JsContext, csp: &Csp) {
    let policy: Option<std::rc::Rc<dyn lode_js::dom::TrustedTypesPolicy>> = csp
        .has_trusted_types()
        .then(|| std::rc::Rc::new(TrustedTypes(csp.clone())) as _);
    js.set_trusted_types(policy);
}
