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
//! The wrapper reads the policy in force ([`InForce`]): a `<meta>` policy a script inserts later
//! applies to the loads and `frame-src` checks the next rendering update starts, and stays when
//! the `<meta>` is removed. Inline styles and `form-action` still follow the build-time policy.
//!
//! Deviation: a `<meta>` policy applies to the whole document, not only to what follows it in
//! tree order (the page is parsed before anything is loaded, so there is no earlier load). A
//! script-inserted one also applies to an image inserted earlier in the same task (its load
//! starts at the next rendering update).

use std::sync::{Arc, PoisonError, RwLock};

use lode_dom::{Document, NodeId};
use lode_net::{Csp, InlineStyle};

use crate::net::{ResourceDecision, ResourcePolicy, ResourceRequest};

/// The policy of `document`: the header policies, then the `<meta>` ones (in tree order, only
/// those that are a child of `<head>`, as the HTML Standard requires, and not in a template).
pub(crate) fn document_csp(document: &Document, header: Csp) -> Csp {
    let mut csp = header;
    for n in document.descendants(document.root()) {
        let Some(el) = document.element(n) else {
            continue;
        };
        if el.name != "meta"
            || document.in_template_contents(n)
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

/// The policy a document enforces now: what it was built with, plus every `<meta>` policy seen
/// among the children of its `<head>` since and what its scripts were checked under (`observed`,
/// see `ScriptHost::refresh_policy`). It only gets stricter: a policy whose `<meta>` was removed
/// stays. Frames it creates inherit it (`about:blank`, `srcdoc` and `blob:` documents), and its
/// wrapped resource policy ([`wrap_reporting`]) checks its later subresource loads and `frame-src`
/// against it.
///
/// Cached: the head is looked at again only when the document's tree revision changed, and its
/// `<meta>` policies are parsed again only when their `content` changed; `observed` is folded in
/// only when its version changed. `observed` is `None` while the script host is leased out (a
/// frame synchronised by a script's scroll); it is folded in at the next update that has it.
pub(crate) struct InForce {
    csp: Arc<Csp>,
    /// What the wrapped resource policy reads; `None` when the document has no wrapper.
    live: Option<LiveCsp>,
    revision: Option<u64>,
    observed: Option<u64>,
    /// The `content` of each `<meta>` policy among the head's children at the last look.
    metas: Vec<String>,
    /// How often the `<meta>` policies were parsed.
    #[cfg(test)]
    parses: usize,
}

impl InForce {
    pub(crate) fn unrestricted(&self) -> bool {
        self.csp.is_empty()
    }

    /// `built` is the document's policy at its build, `live` the cell its resource policy reads.
    pub(crate) fn new(built: Arc<Csp>, live: Option<LiveCsp>) -> Self {
        InForce {
            csp: built,
            live,
            revision: None,
            observed: None,
            metas: Vec::new(),
            #[cfg(test)]
            parses: 0,
        }
    }

    /// The policy in force now for `document`, `observed` the policy its scripts were checked
    /// under and that policy's version (it changes whenever the policy does).
    pub(crate) fn update(
        &mut self,
        observed: Option<(&Csp, u64)>,
        document: &Document,
    ) -> &Arc<Csp> {
        let mut next: Option<Csp> = None;
        let revision = document.tree_revision();
        if self.revision != Some(revision) {
            self.revision = Some(revision);
            let head = document.head();
            let mut now = head
                .into_iter()
                .flat_map(|h| document.children(h))
                .filter_map(|n| meta_policy(document, n));
            let mut seen = self.metas.iter();
            let same =
                now.by_ref().all(|c| seen.next().is_some_and(|m| m == c)) && seen.next().is_none();
            if !same {
                #[cfg(test)]
                {
                    self.parses += 1;
                }
                let metas = csp_so_far(document, &Csp::default());
                next.get_or_insert_with(|| (*self.csp).clone())
                    .retain_constraints(&metas);
                self.metas = head
                    .into_iter()
                    .flat_map(|h| document.children(h))
                    .filter_map(|n| meta_policy(document, n))
                    .map(str::to_owned)
                    .collect();
            }
        }
        if let Some((observed, version)) = observed
            && self.observed != Some(version)
        {
            self.observed = Some(version);
            if !observed.is_empty() || observed.has_trusted_types() {
                next.get_or_insert_with(|| (*self.csp).clone())
                    .retain_constraints(observed);
            }
        }
        if let Some(next) = next
            && next != *self.csp
        {
            self.csp = Arc::new(next);
            if let Some(live) = &self.live {
                live.set(Arc::clone(&self.csp));
            }
        }
        &self.csp
    }
}

/// The `content` of `node` if it is a `<meta http-equiv="Content-Security-Policy">` element.
pub(crate) fn meta_policy(document: &Document, node: NodeId) -> Option<&str> {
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
    let hashes = &element_hashes(csp, document, node);
    csp.allows_inline(InlineStyle::Element { nonce, hashes })
}

/// The digests of the text of the `<style>` element `node`, when `csp` has hashes to compare.
fn element_hashes(csp: &Csp, document: &Document, node: NodeId) -> Vec<String> {
    if !csp.has_style_hashes() {
        return Vec::new();
    }
    let text: String = document
        .children(node)
        .filter_map(|n| match document.data(n) {
            lode_dom::NodeData::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    crate::script_integrity::style_hashes(&text)
}

/// Applies the inline-style rules of `csp` to the document: `style` attributes are ignored
/// unless the policy allows them or script wrote them through the CSSOM.
pub(crate) fn apply_to_document(csp: &Csp, document: &mut Document) {
    let blocked = !csp.allows_inline(InlineStyle::Attribute);
    document.set_inline_styles_blocked(blocked);
}

/// The CSP a document's wrapped resource policy checks against, swapped when a later `<meta>`
/// makes it stricter (see [`InForce`]). Every clone of the wrapper (the image, font and sheet
/// loaders, the pool workers) sees the swap.
#[derive(Clone)]
pub(crate) struct LiveCsp(Arc<RwLock<Arc<Csp>>>);

impl LiveCsp {
    fn get(&self) -> Arc<Csp> {
        Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    fn set(&self, csp: Arc<Csp>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = csp;
    }
}

/// The embedder's policy with the page's CSP in front of it, and the cell that CSP is read from.
/// Without a CSP and unless `live` (the document can run scripts, so a `<meta>` can come later)
/// the embedder's policy is returned unchanged (`None` stays `None`) and there is no cell.
pub(crate) fn wrap(
    csp: &Arc<Csp>,
    inner: Option<Arc<dyn ResourcePolicy>>,
    live: bool,
) -> (Option<Arc<dyn ResourcePolicy>>, Option<LiveCsp>) {
    wrap_reporting(csp, inner, Reports::default(), live)
}
pub(crate) fn wrap_reporting(
    csp: &Arc<Csp>,
    inner: Option<Arc<dyn ResourcePolicy>>,
    reports: Reports,
    live: bool,
) -> (Option<Arc<dyn ResourcePolicy>>, Option<LiveCsp>) {
    if csp.is_empty() && !csp.monitors_resources() && !live {
        return (inner, None);
    }
    let cell = LiveCsp(Arc::new(RwLock::new(Arc::clone(csp))));
    let policy: Arc<dyn ResourcePolicy> = Arc::new(CspPolicy {
        reports,
        csp: cell.clone(),
        inner,
    });
    (Some(policy), Some(cell))
}

struct CspPolicy {
    reports: Reports,
    csp: LiveCsp,
    inner: Option<Arc<dyn ResourcePolicy>>,
}

impl ResourcePolicy for CspPolicy {
    fn resource_request(&self, request: &ResourceRequest) -> ResourceDecision {
        let csp = self.csp.get();
        self.reports.monitor(
            &csp,
            request.destination,
            &request.url,
            &request.document_url,
            request.redirected,
        );
        if !csp.allows_url(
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
                csp.refused_url(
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
                row.report_only = m.report_only;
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
            if let Some(style) = el.attrs.iter().find(|a| a.matches("style"))
                && !style.from_cssom
            {
                let mode = InlineStyle::Attribute;
                for meta in csp
                    .refused_style(mode)
                    .into_iter()
                    .chain(csp.style_reports(mode))
                {
                    self.inline("style-src-attr", Some(meta), &style.value);
                }
            }
        } else if doc.is_element(node, "style") {
            let hashes = &element_hashes(csp, doc, node);
            let mode = InlineStyle::Element {
                nonce: el.attr("nonce"),
                hashes,
            };
            for meta in csp
                .refused_style(mode)
                .into_iter()
                .chain(csp.style_reports(mode))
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
    pub(crate) fn monitor(
        &self,
        csp: &Csp,
        d: lode_net::Destination,
        url: &lode_net::Url,
        source: &lode_net::Url,
        redirected: bool,
    ) {
        for meta in csp.resource_reports(d, url, source, redirected) {
            self.denied(d, url, source, redirected, Some(meta));
        }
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
        let uri = if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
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

pub(crate) fn compilation_reports(js: &mut lode_js::JsCtx<'_>, csp: &Csp) {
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
pub(crate) fn trusted_types(js: &mut lode_js::JsCtx<'_>, csp: &Csp) {
    let policy: Option<std::rc::Rc<dyn lode_js::dom::TrustedTypesPolicy>> = csp
        .has_trusted_types()
        .then(|| std::rc::Rc::new(TrustedTypes(csp.clone())) as _);
    js.set_trusted_types(policy);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_net::Destination;
    use url::Url;

    fn image_allowed(csp: &Csp) -> bool {
        let doc = Url::parse("https://a.test/").unwrap();
        let img = Url::parse("https://a.test/i.png").unwrap();
        csp.allows_url(Destination::Image, &img, &doc, false)
    }

    #[test]
    fn the_policy_in_force_is_cached_and_never_gets_weaker() {
        let mut doc = lode_html::parse("<head><title>t</title></head><body><p>x</p>");
        doc.enable_mutation_log();
        let built = Arc::new(Csp::default());
        let (policy, live) = wrap(&built, None, true);
        assert!(policy.is_some());
        let live = live.expect("a scripted document has a cell");
        let mut in_force = InForce::new(built, Some(live.clone()));
        assert!(image_allowed(in_force.update(None, &doc)));
        let parses = in_force.parses;
        // Repaints with no change to the tree look at nothing again.
        for _ in 0..3 {
            in_force.update(Some((&Csp::default(), 0)), &doc);
        }
        assert_eq!(in_force.parses, parses);
        // A change elsewhere in the tree does not parse the head's policies again.
        let body = doc.body().unwrap();
        let p = doc.create_element("p", Vec::new());
        doc.append_child(body, p).unwrap();
        in_force.update(None, &doc);
        assert_eq!(in_force.parses, parses);
        // A `<meta>` in the head is parsed once and swapped into the resource policy.
        let head = doc.head().unwrap();
        let meta = doc.create_element("meta", Vec::new());
        doc.set_attribute(meta, "http-equiv", "Content-Security-Policy");
        doc.set_attribute(meta, "content", "img-src 'none'");
        doc.append_child(head, meta).unwrap();
        assert!(!image_allowed(in_force.update(None, &doc)));
        assert!(!image_allowed(&live.get()));
        assert_eq!(in_force.parses, parses + 1);
        in_force.update(None, &doc);
        assert_eq!(in_force.parses, parses + 1);
        // Removed, it stays in force.
        doc.detach(meta);
        assert!(!image_allowed(in_force.update(None, &doc)));
        assert!(!image_allowed(&live.get()));
    }

    #[test]
    fn a_document_without_scripts_or_policy_keeps_the_embedders_policy() {
        let (policy, live) = wrap(&Arc::new(Csp::default()), None, false);
        assert!(policy.is_none() && live.is_none());
    }
}
