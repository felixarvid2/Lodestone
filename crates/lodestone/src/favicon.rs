//! Favicon discovery: which `<link rel=icon>` a page asks for. The engine only reports the URL
//! ([`crate::ViewEvent::FaviconChanged`]); it fetches and decodes nothing.
//!
//! Candidates are the `<link>` elements (outside `<template>` contents) in tree order whose `rel`
//! has the token `icon` (so also `shortcut icon`) or `apple-touch-icon` (ASCII case-insensitive),
//! with an `href` that resolves against the document base URL. A candidate whose URL the policy
//! blocks as an image (`check_request` for `Destination::Image`, an upgrade is followed, and the
//! embedder's resource policy) is dropped before choosing. The pick: the first candidate whose
//! `sizes` has the token `any` or `32x32`, else the first candidate. No `<link>` gives `None`;
//! the embedder may then try `/favicon.ico` itself, the engine does not.
//!
//! Reported when a page is committed and the pick differs from the one last reported by the view
//! (`None` after an icon clears it; a view that never had an icon gets no event for a page without
//! one, which keeps the established event sequences) and again when a mutation batch could change the choice (an inserted or removed node, or a changed
//! `rel`, `href` or `sizes`) and the pick is different. A `<base>` change is not tracked on its own.

use lode_dom::{Document, Mutation, MutationBatch};
use lode_net::Verdict;
use lode_net::policy::{Initiator, check_request};
use url::Url;

use crate::Destination;

fn has_token(value: &str, wanted: &str) -> bool {
    value
        .split(|c: char| c.is_ascii_whitespace())
        .any(|t| t.eq_ignore_ascii_case(wanted))
}

/// The favicon URL of `doc`. `allow` is the embedder's resource policy for an image URL.
pub(crate) fn pick(
    doc: &Document,
    document_url: &Url,
    base: &Url,
    allow: &dyn Fn(&Url) -> bool,
) -> Option<Url> {
    let mut first: Option<Url> = None;
    for n in doc.tree_descendants(doc.root()) {
        if !doc.is_element(n, "link") || doc.in_template_contents(n) {
            continue;
        }
        let Some(el) = doc.element(n) else { continue };
        let Some(rel) = el.attr("rel") else { continue };
        if !has_token(rel, "icon") && !has_token(rel, "apple-touch-icon") {
            continue;
        }
        let Some(href) = el.attr("href") else {
            continue;
        };
        let href = href.trim_matches(|c: char| c.is_ascii_whitespace());
        let Some(mut url) = lode_net::join_url(base, href) else {
            continue;
        };
        url.set_fragment(None);
        let url = match check_request(&url, Destination::Image, Initiator::Document(document_url)) {
            Verdict::Allow => url,
            Verdict::Upgrade(u) => u,
            _ => continue,
        };
        if !allow(&url) {
            continue;
        }
        let sized = el
            .attr("sizes")
            .is_some_and(|s| has_token(s, "any") || has_token(s, "32x32"));
        if sized {
            return Some(url);
        }
        first.get_or_insert(url);
    }
    first
}

/// Whether the mutations in `batch` can change the pick.
pub(crate) fn affects(batch: &MutationBatch) -> bool {
    batch.overflowed
        || batch.records.iter().any(|m| match m {
            Mutation::Attribute { name, .. } => matches!(name.as_str(), "rel" | "href" | "sizes"),
            Mutation::Text { .. }
            | Mutation::State { .. }
            | Mutation::Canvas { .. }
            | Mutation::Editing { .. } => false,
            _ => true,
        })
}
