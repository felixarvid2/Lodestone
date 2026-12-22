//! Updating a finished layout for a style change that cannot move anything.
//!
//! Boxes carry a copy of their element's computed style, and the painter reads the colours from
//! it, so a change of `background-color` on a block-level box only needs that copy replaced. Most
//! other paint properties are copied into line fragments (text colour, decorations, shadows,
//! inline boxes) or resolved against neighbours (collapsed table borders), so they are not
//! patched: [`patch_background`] refuses and the caller lays out again.

use std::collections::HashSet;

use lode_dom::{Document, NodeId};

use crate::{LayoutBox, LayoutTree};

/// Replaces the `background-color` of the boxes of `nodes` with the one in `styles`, so that the
/// tree equals a fresh [`crate::layout`] of the restyled document, without laying out.
///
/// Returns `false`, leaving the tree unchanged, when that cannot be guaranteed: a node has no box
/// (an inline element, whose background lives in line fragments) although it displays, its box's
/// style differs from the new style in anything but `background-color` (a `color` change, or a
/// style the layout adjusted), the background lists written by the `background`
/// shorthand change whether lines or child blocks use a local origin (which can change
/// rounding in the last bit, see `block_cache::same_in_place_lists`), or a
/// node is the root element or `<body>` (their background may have been propagated to the
/// canvas). `nodes` that have `display: none` have no boxes and
/// are fine.
pub fn patch_background(
    tree: &mut LayoutTree,
    doc: &Document,
    styles: &lode_css::StyledDocument,
    nodes: &HashSet<NodeId>,
) -> bool {
    let root_el = doc.document_element();
    let mut wanted: HashSet<NodeId> = HashSet::new();
    for &n in nodes {
        let Some(new) = styles.get(n) else {
            return false;
        };
        if new.display == lode_css::Display::None {
            continue;
        }
        let is_body = doc
            .element(n)
            .is_some_and(|e| e.name == "body" && e.namespace == lode_dom::Namespace::Html);
        if Some(n) == root_el || is_body {
            return false;
        }
        wanted.insert(n);
    }
    // First pass: check everything, change nothing.
    let mut seen: HashSet<NodeId> = HashSet::new();
    let mut ok = true;
    visit(tree, &mut |b| {
        let Some(n) = b.node.filter(|n| wanted.contains(n)) else {
            return;
        };
        let Some(new) = styles.get(n) else {
            ok = false;
            return;
        };
        let mut t = (*b.style).clone();
        copy_background(&mut t, new);
        if t != *new
            || lode_css::paints_background_image(&b.style)
            || lode_css::paints_background_image(new)
            || ((!b.lines.is_empty() || !b.children.is_empty())
                && !crate::block_cache::same_in_place_lists(&b.style, new))
        {
            ok = false;
        }
        seen.insert(n);
    });
    if !ok || seen.len() != wanted.len() {
        return false;
    }
    visit(tree, &mut |b| {
        if let Some(n) = b.node.filter(|n| wanted.contains(n))
            && let Some(new) = styles.get(n)
        {
            copy_background(&mut b.style, new);
        }
    });
    true
}

/// The background properties a paint-only background change may rewrite: the colour, and the
/// layer bookkeeping the `background` shorthand writes (checked to hold no image by the callers).
fn copy_background(to: &mut lode_css::ComputedStyle, from: &lode_css::ComputedStyle) {
    to.background_color = from.background_color;
    to.background_image = from.background_image.clone();
    to.background_urls = from.background_urls.clone();
    to.cursor_images = from.cursor_images.clone();
    to.background_sets = from.background_sets.clone();
    to.background_layers = from.background_layers.clone();
}

/// Calls `f` for every box of the tree, including the boxes of atomic inlines.
fn visit(tree: &mut LayoutTree, f: &mut dyn FnMut(&mut LayoutBox)) {
    let mut stack: Vec<&mut LayoutBox> = tree.root.iter_mut().collect();
    while let Some(b) = stack.pop() {
        f(b);
        let LayoutBox {
            children, lines, ..
        } = b;
        stack.extend(children.iter_mut());
        stack.extend(lines.atomics_mut().map(|a| &mut a.layout));
    }
}
