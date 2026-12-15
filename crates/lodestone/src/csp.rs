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

use std::sync::Arc;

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
type Violation = (&'static str, String);
#[derive(Default, Clone)]
pub(crate) struct Reports(Arc<std::sync::Mutex<Vec<Violation>>>);
impl Reports {
    fn push(&self, kind: &'static str, value: String) {
        if value.len() <= 4096
            && let Ok(mut q) = self.0.lock()
            && q.len() < 64
        {
            q.push((kind, value))
        }
    }
    pub(crate) fn inline(&self, kind: &'static str) {
        self.push(kind, "inline".into())
    }
    pub(crate) fn observe(
        &self,
        d: lode_net::Destination,
        url: &lode_net::Url,
        source: &lode_net::Url,
        redirected: bool,
        allowed: bool,
    ) -> bool {
        if !allowed {
            self.denied(d, url, source, redirected)
        }
        allowed
    }
    pub(crate) fn denied(
        &self,
        d: lode_net::Destination,
        url: &lode_net::Url,
        source: &lode_net::Url,
        redirected: bool,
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
        self.push(kind, uri)
    }
    pub(crate) fn take(&self) -> Vec<Violation> {
        self.0
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}
