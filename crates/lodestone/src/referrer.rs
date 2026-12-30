//! Referrer Policy of a page (see `lode_net::referrer` for the algorithm).
//!
//! - The document policy starts as the `Referrer-Policy` response header of the document (a
//!   comma-separated list, last recognised token wins), then every `<meta name=referrer
//!   content=...>` in tree order replaces it: the last valid one wins (this is what the
//!   specification's "insert" steps do, each element setting the policy as it is processed).
//!   The legacy values `never`, `default`, `always` and `origin-when-crossorigin` are accepted
//!   by `<meta>` only. An invalid `content` changes nothing. The policy is read once, when the
//!   page is built: a script-less engine has no later change except DOM mutations, which are
//!   not tracked.
//! - `referrerpolicy` on `<a>`, `<area>`, `<img>` and `<link rel=stylesheet>` overrides the
//!   document policy for that request (an unknown or empty value is ignored). `<form>` has no
//!   such attribute in HTML and ignores it. `<link rel=icon>` is never fetched by the engine.
//! - `rel=noreferrer` on `<a>`, `<area>` and `<form>` sends no referrer for the navigation. In
//!   browsers it also implies `noopener`; the engine has no `window.opener`, so there is
//!   nothing more to do.
//! - Navigations (link click, form submission, URL `Refresh`) carry a [`NavReferrer`] on their
//!   history entry; it is dropped when the entry commits, so reload, back and forward send no
//!   referrer. The address bar, `load_url` and `load_html` send none.

use lode_dom::{Document, ElementData, NodeId};
use lode_net::{ReferrerPolicy, Url};

/// The referrer source (a document or stylesheet URL) and the policy for one request.
#[derive(Clone, Debug)]
pub(crate) struct NavReferrer {
    pub source: Url,
    pub policy: ReferrerPolicy,
}

/// The policy of `document`: `header` (the parsed response header, `Default` if none), replaced
/// by every valid `<meta name=referrer>`.
pub(crate) fn document_policy(document: &Document, header: ReferrerPolicy) -> ReferrerPolicy {
    let mut policy = header;
    for id in document.tree_descendants(document.root()) {
        let Some(el) = document.element(id) else {
            continue;
        };
        if el.name != "meta"
            || !el.attr("name").is_some_and(|n| {
                n.trim_matches(|c: char| c.is_ascii_whitespace())
                    .eq_ignore_ascii_case("referrer")
            })
        {
            continue;
        }
        if let Some(p) = el.attr("content").and_then(ReferrerPolicy::parse_meta) {
            policy = p;
        }
    }
    policy
}

/// The policy of a request caused by `el`: its `referrerpolicy` attribute, else `document`.
pub(crate) fn element_policy(el: &ElementData, document: ReferrerPolicy) -> ReferrerPolicy {
    el.attr("referrerpolicy")
        .and_then(ReferrerPolicy::parse_attribute)
        .unwrap_or(document)
}

/// HTML "determine the iframe element referrer policy" for `el`: the keyword of its
/// `referrerpolicy` attribute's state, the empty default ([`ReferrerPolicy::Default`]) when the
/// attribute is absent or invalid. Used for masking `location.ancestorOrigins` when a document is
/// created, not for request referrers (which fall back to the document policy).
pub(crate) fn iframe_element_policy(el: &ElementData) -> ReferrerPolicy {
    el.attr("referrerpolicy")
        .and_then(ReferrerPolicy::parse_attribute)
        .unwrap_or(ReferrerPolicy::Default)
}

/// Whether `el` has the `noreferrer` link type in `rel`.
pub(crate) fn has_noreferrer(el: &ElementData) -> bool {
    el.attr("rel").is_some_and(|rel| {
        rel.split(|c: char| c.is_ascii_whitespace())
            .any(|t| t.eq_ignore_ascii_case("noreferrer"))
    })
}

/// The referrer of a navigation caused by the element `node` of the page at `page_url` (a link
/// or a form). `None` when it sends none by construction (`rel=noreferrer`).
pub(crate) fn navigation_referrer(
    document: &Document,
    node: NodeId,
    page_url: &Url,
    document_policy: ReferrerPolicy,
) -> Option<Box<NavReferrer>> {
    let el = document.element(node)?;
    if matches!(el.name.as_str(), "a" | "area" | "form") && has_noreferrer(el) {
        return None;
    }
    let policy = match el.name.as_str() {
        "a" | "area" => element_policy(el, document_policy),
        _ => document_policy,
    };
    Some(Box::new(NavReferrer {
        source: page_url.clone(),
        policy,
    }))
}
