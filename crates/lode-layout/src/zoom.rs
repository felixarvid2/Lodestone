//! CSS `zoom` in layout (CSS Viewport 1 §4).
//!
//! The computed style stays unscaled (CSSOM reports unscaled lengths). Box generation gives
//! every box and inline item a layout copy of its style with the used values of lengths
//! pre-multiplied by the element's effective zoom (see `ComputedStyle::scaled_for_zoom`).
//! Descendants that derive their style from a layout style (anonymous blocks, text items,
//! markers) inherit the already scaled lengths and are not scaled again.

use lode_css::{ComputedStyle, PseudoElement, SharedStyle, StyledDocument};
use lode_dom::NodeId;

/// The layout copy of the style `style` of an element, pseudo-element or first line.
pub(crate) fn layout_style(style: &ComputedStyle) -> ComputedStyle {
    let z = style.effective_zoom;
    if z == 1.0 || !z.is_finite() {
        style.clone()
    } else {
        style.scaled_for_zoom(z)
    }
}

/// The layout style of `style`, shared when no scaling is needed.
pub(crate) fn layout_shared(style: &SharedStyle) -> SharedStyle {
    let z = style.effective_zoom;
    if z == 1.0 || !z.is_finite() {
        style.clone()
    } else {
        // The factor is part of the style.
        SharedStyle::derived(style, crate::box_gen::derive::ZOOM, |s| {
            s.scaled_for_zoom(z)
        })
    }
}

/// The layout style of element `node`.
pub(crate) fn shared(styles: &StyledDocument, node: NodeId) -> Option<SharedStyle> {
    styles.shared(node).map(layout_shared)
}

/// The layout style of pseudo-element `which` of element `node`.
pub(crate) fn pseudo(
    styles: &StyledDocument,
    node: NodeId,
    which: PseudoElement,
) -> Option<SharedStyle> {
    styles.pseudo_shared(node, which).map(layout_shared)
}

/// The layout first-line style of element `node`.
pub(crate) fn first_line(styles: &StyledDocument, node: NodeId) -> Option<ComputedStyle> {
    styles.first_line(node).map(layout_style)
}

/// The layout style of the `::first-line` pseudo-element `which` of element `node`.
pub(crate) fn first_line_pseudo(
    styles: &StyledDocument,
    node: NodeId,
    which: PseudoElement,
) -> Option<ComputedStyle> {
    styles.first_line_pseudo(node, which).map(layout_style)
}
