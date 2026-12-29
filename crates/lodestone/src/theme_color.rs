//! `<meta name="theme-color">` discovery (HTML Living Standard §4.2.5.3, "Standard metadata
//! names").
//!
//! The theme colour of the page document is the colour of the first `<meta
//! name="theme-color">` element outside `<template>` contents in tree order whose `content` is
//! a valid CSS colour and whose `media` attribute, when present, is a valid media query list
//! that matches the current media. Media query lists are evaluated like an `@media` prelude
//! (see [`lode_css::MediaCondition`]): a malformed or over-cap list matches nothing and the
//! empty list matches everything. The `name` attribute is matched ASCII case-insensitively
//! after trimming ASCII white space. Colours are parsed with the bounded CSS declaration
//! colour grammar ([`lode_css::canvas_color`]); a `content` over 1024 bytes is ignored (a
//! deliberate cap) and `currentcolor` resolves to black.
//!
//! Only the page document is scanned: a frame document's `<meta>` does not change the page's
//! theme colour. The pick is reported through [`crate::ViewEvent::ThemeColorChanged`] when it
//! differs from the one last reported by the view (`None` after a page that had a colour; a
//! view that never had one gets no event for an uncoloured page), at a commit, on a mutation
//! that can change the pick (an inserted or removed node, or a changed `name`, `content` or
//! `media`), and when a viewport, zoom or safe-area change flips a media query.

use lode_css::{Color, Environment, MediaCondition, Viewport};
use lode_dom::{Document, Mutation, MutationBatch};

/// The theme colour of `doc` for `viewport` and `environment`.
pub(crate) fn pick(doc: &Document, viewport: Viewport, env: &Environment) -> Option<Color> {
    for n in doc.tree_descendants(doc.root()) {
        if !doc.is_element(n, "meta") || doc.in_template_contents(n) {
            continue;
        }
        let Some(el) = doc.element(n) else { continue };
        let Some(name) = el.attr("name") else {
            continue;
        };
        if !name.trim_ascii().eq_ignore_ascii_case("theme-color") {
            continue;
        }
        let Some(content) = el.attr("content") else {
            continue;
        };
        let Some(color) = lode_css::canvas_color(content) else {
            continue;
        };
        if let Some(media) = el.attr("media")
            && !MediaCondition::parse(media).matches_with_environment(viewport, env)
        {
            continue;
        }
        return Some(color);
    }
    None
}

/// Whether the mutations in `batch` can change the pick.
pub(crate) fn affects(batch: &MutationBatch) -> bool {
    batch.overflowed
        || batch.records.iter().any(|m| match m {
            Mutation::Attribute { name, .. } => {
                matches!(name.as_str(), "name" | "content" | "media")
            }
            Mutation::Text { .. }
            | Mutation::State { .. }
            | Mutation::Canvas { .. }
            | Mutation::Editing { .. }
            | Mutation::DesignMode { .. } => false,
            _ => true,
        })
}
