//! `aspect-ratio` sizing (CSS Box Sizing 4 §7) for block-level boxes in normal flow,
//! `inline-block` boxes and flex and grid items: the pure maths; [`crate::block`],
//! [`crate::flex`] and [`crate::inline`] call it.
//!
//! The ratio (width / height, see `ComputedStyle::aspect_ratio`) applies to the box that
//! `box-sizing` selects, so with `border-box` the padding and border count on both axes.
//!
//! What is implemented:
//! - `height: auto` with a used width (definite, or stretched / shrink-to-fit): the height is
//!   `width / ratio`, then clamped by `min-height` / `max-height`.
//! - An `inline-block` with `width: auto` and a definite `height`: the width is
//!   `height * ratio` (the height is clamped by its own min / max first), then clamped by
//!   `min-width` / `max-width`. A block-level box in normal flow keeps its stretched width in
//!   that case (§7: the ratio only supplies the *missing* size, and `auto` width of a block
//!   resolves from the containing block).
//! - When the height came from the ratio, `min-height: auto` is the automatic minimum size
//!   (§7.2): the box grows to fit its content unless `overflow-y` is not `visible`, but never
//!   beyond `max-height` (see `block::ratio_grown_height`).
//!
//! Flex and grid items use it too: a box laid out by [`crate::flex`] with an auto cross size
//! derives that size from its used main size, and `flex-basis: content` with a definite cross
//! size takes its flex base size from the ratio (CSS Flexbox 1 §9.2 step 3B). A grid item's row
//! contribution is the ratio-derived height, so its rows grow to it.
//!
//! Simplifications: the transferred min / max constraints of §7.2 are implied, not computed:
//! the width is already clamped by `min-width` / `max-width`, so the ratio-derived height
//! respects them in the width-definite case, and in the height-definite case the width is
//! clamped directly (the height is then not re-derived). There is no content-based automatic
//! minimum width (`min-width: auto` is 0 for a ratio-derived width). `auto && <ratio>` behaves
//! as `<ratio>` (no replaced element has a natural ratio). Out-of-flow boxes use it; tables and
//! table cells ignore `aspect-ratio`.

use lode_css::{BoxSizing, ComputedStyle};

use crate::block::{clamp_size, content_size, horizontal_edges, resolve_lp, size_limits};
use crate::text_system::{finite, non_negative};

/// The box that the ratio of `style` applies to: the one `box-sizing` selects, or the content box
/// for `auto && <ratio>` (CSS Box Sizing 4 §7: the ratio stands in for a natural ratio, which
/// always refers to the content box).
pub(crate) fn ratio_box(style: &ComputedStyle) -> BoxSizing {
    if style.aspect_ratio_auto {
        BoxSizing::ContentBox
    } else {
        style.box_sizing
    }
}

/// Content height for a content width `content_w` and `ratio` (width / height).
pub(crate) fn height_from_width(
    ratio: f32,
    content_w: f32,
    hedges: f32,
    vedges: f32,
    sizing: BoxSizing,
) -> f32 {
    let ratio = f64::from(ratio).max(f64::MIN_POSITIVE);
    match sizing {
        BoxSizing::ContentBox => non_negative(finite((f64::from(content_w) / ratio) as f32)),
        BoxSizing::BorderBox => {
            let border = ((f64::from(content_w) + f64::from(hedges)) / ratio) as f32;
            non_negative(finite(border) - vedges)
        }
    }
}

/// Content width for a content height `content_h` and `ratio` (width / height).
pub(crate) fn width_from_height(
    ratio: f32,
    content_h: f32,
    hedges: f32,
    vedges: f32,
    sizing: BoxSizing,
) -> f32 {
    let ratio = f64::from(ratio);
    match sizing {
        BoxSizing::ContentBox => non_negative(finite((f64::from(content_h) * ratio) as f32)),
        BoxSizing::BorderBox => {
            let border = ((f64::from(content_h) + f64::from(vedges)) * ratio) as f32;
            non_negative(finite(border) - hedges)
        }
    }
}

/// Padding plus border above and below (percentages against `cbw`).
pub(crate) fn vertical_edges(style: &ComputedStyle, cbw: f32) -> f32 {
    resolve_lp(&style.padding.top, cbw)
        + resolve_lp(&style.padding.bottom, cbw)
        + non_negative(style.border_width.top)
        + non_negative(style.border_width.bottom)
}

/// The content width of an out-of-flow box with an auto `width` from its `aspect-ratio` and
/// definite `height` (clamped by `min-` / `max-height`), or else its `stretched` height; `cbh`
/// is the containing block's height.
/// Out of line: it is called from the recursive out-of-flow layout, whose frames stay small.
#[inline(never)]
pub(crate) fn abs_width_from_height(
    style: &ComputedStyle,
    hedges: f32,
    vedges: f32,
    cbh: f32,
    stretched: Option<f32>,
) -> Option<f32> {
    let r = style.aspect_ratio.filter(|_| !style.display.is_table())?;
    let auto = !style.size_keywords.height.is_intrinsic();
    let h = content_size(&style.height, Some(cbh), vedges, style.box_sizing)
        .or(stretched.filter(|_| auto))?;
    let limits = size_limits(
        style,
        style.min_height.clone(),
        style.max_height.clone(),
        Some(cbh),
        vedges,
    );
    Some(width_from_height(
        r,
        clamp_size(h, limits),
        hedges,
        vedges,
        ratio_box(style),
    ))
}

/// The content height of an out-of-flow box with an auto `height` from its `aspect-ratio` and its
/// used content width (not yet clamped by `min-` / `max-height`).
#[inline(never)]
pub(crate) fn abs_height_from_width(
    style: &ComputedStyle,
    width: f32,
    hedges: f32,
    vedges: f32,
) -> Option<f32> {
    let r = style.aspect_ratio.filter(|_| !style.display.is_table())?;
    Some(height_from_width(
        r,
        width,
        hedges,
        vedges,
        ratio_box(style),
    ))
}

/// The content width of an `inline-block` whose `width` is `auto` but whose `height` is
/// definite, from its `aspect-ratio`; `None` when the ratio does not apply (no ratio, a
/// definite width is the caller's business, an indefinite height, tables). `cbh` is the
/// containing block's height for percentages. Not yet clamped by `min-width` / `max-width`.
#[inline(never)]
pub(crate) fn atomic_width_from_height(
    style: &ComputedStyle,
    cbw: f32,
    cbh: Option<f32>,
) -> Option<f32> {
    let ratio = style.aspect_ratio?;
    if style.display.is_table() {
        return None;
    }
    let vedges = vertical_edges(style, cbw);
    let h = content_size(&style.height, cbh, vedges, style.box_sizing)?;
    let limits = size_limits(
        style,
        style.min_height.clone(),
        style.max_height.clone(),
        cbh,
        vedges,
    );
    let h = clamp_size(h, limits);
    Some(width_from_height(
        ratio,
        h,
        horizontal_edges(style, cbw),
        vedges,
        ratio_box(style),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_box_and_border_box_ratios() {
        assert_eq!(
            height_from_width(2.0, 100.0, 20.0, 10.0, BoxSizing::ContentBox),
            50.0
        );
        // border box: (100 + 20) / 2 = 60, minus 10 of vertical edges.
        assert_eq!(
            height_from_width(2.0, 100.0, 20.0, 10.0, BoxSizing::BorderBox),
            50.0
        );
        assert_eq!(
            width_from_height(2.0, 50.0, 20.0, 10.0, BoxSizing::ContentBox),
            100.0
        );
        assert_eq!(
            width_from_height(2.0, 50.0, 20.0, 10.0, BoxSizing::BorderBox),
            100.0
        );
    }

    #[test]
    fn hostile_values_stay_finite() {
        for r in [1e-6f32, 1e6, f32::MIN_POSITIVE, 1.0] {
            for v in [0.0f32, 1e9, f32::MAX, f32::NAN, f32::INFINITY] {
                for s in [BoxSizing::ContentBox, BoxSizing::BorderBox] {
                    let a = height_from_width(r, v, 1e9, 1e9, s);
                    let b = width_from_height(r, v, 1e9, 1e9, s);
                    assert!(a.is_finite() && a >= 0.0 && b.is_finite() && b >= 0.0);
                }
            }
        }
    }
}
