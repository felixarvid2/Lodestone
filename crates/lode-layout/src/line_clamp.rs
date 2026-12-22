//! `line-clamp` and `-webkit-line-clamp` (CSS Overflow 4 §3): a block container shows at most N
//! lines, counted over the lines of its own inline content and of its in-flow block-level
//! descendants in document order. The lines after line N and every box after it are dropped (they
//! take no space and paint nothing), the content ends at the bottom of line N, and line N ends in
//! an ellipsis (U+2026, put on it by the `text-overflow` machinery, see [`crate::ellipsis`]).
//!
//! The clamp runs on the laid-out content of the clamping block (see
//! `BlockLayout::close_block`), so it needs no second layout. Boxes cut through lose their bottom
//! padding, border and margin (as `box-decoration-break: slice`) and end at line N.
//!
//! `line-clamp: auto` (CSS Overflow 4 §5.2) clamps at the last line that fits the block's
//! definite `height` or `max-height` (the content box; `min-height` can raise the limit): the
//! auto clamp point is the last clamp opportunity whose automatic block size is not greater than
//! that block size. A line whose bottom edge is inside the content box fits; the first line that
//! does not fit and everything after it are dropped, as for an integer clamp. When no line fits
//! the clamp point is the start of the block: all in-flow content is hidden and there is no
//! ellipsis. Without a definite `height` or `max-height` (an indefinite percentage included)
//! nothing clamps.
//!
//! Independent formatting contexts (tables, flex and grid containers,
//! inline-blocks and floats) are atomic to the ancestor's line count.
//! Floats starting below the cut disappear with their line. Legacy
//! `-webkit-box` is supported for clamping, without legacy flex layout.

use lode_css::{ComputedStyle, Direction, Display, Float, Position};
use lode_dom::NodeId;

use crate::ellipsis::{Ellipsis, apply_ellipsis};
use crate::text_system::{TextSystem, finite, non_negative};
use crate::{BoxKind, LayoutBox, LineBox};

/// Where the content of a clamped block ends.
pub(crate) struct Cut {
    /// Absolute y of the bottom of line N (the content box top when no line fits).
    pub(crate) bottom: f32,
    /// Absolute y of the baseline of line N; `None` when no line fits and all lines are hidden.
    pub(crate) baseline: Option<f32>,
}

/// Tolerance in px when comparing a line's bottom edge with the content box's bottom edge (the
/// positions are f32 sums).
const FIT_EPSILON: f32 = 0.01;

/// Whether the lines of `b` count towards the clamp of an ancestor: an in-flow block container.
fn counts(b: &LayoutBox) -> bool {
    let block = match b.kind {
        // The style of an anonymous block is its parent's, whatever `display` that has.
        BoxKind::AnonymousBlock => true,
        BoxKind::Block => matches!(
            b.style.display,
            Display::Block
                | Display::FlowRoot
                | Display::ListItem
                | Display::FlowRootListItem
                | Display::RunIn
        ),
        BoxKind::InlineBlock => false,
    };
    block && b.style.float == Float::None && !out_of_flow(b)
}

fn out_of_flow(b: &LayoutBox) -> bool {
    matches!(b.style.position, Position::Absolute | Position::Fixed)
}

/// The lines in `children` / `lines`, counting stops once `limit` is passed.
fn count(children: &[LayoutBox], lines: &[LineBox], limit: usize) -> usize {
    let mut n = lines.len();
    for c in children {
        if n > limit {
            break;
        }
        if counts(c) {
            n += count(&c.children, &c.lines, limit - n.min(limit));
        }
    }
    n
}

/// Clamps the content (`children`, `lines`) of the block with `style` (and element `node`) to
/// `n` lines. `None` (nothing changed) when it has at most `n` lines.
pub(crate) fn clamp<T: TextSystem>(
    text: &T,
    (style, node): (&ComputedStyle, Option<NodeId>),
    children: &mut Vec<LayoutBox>,
    lines: &mut Vec<LineBox>,
    n: u32,
) -> Option<Cut> {
    let n = n as usize;
    if count(children, lines, n) <= n {
        return None;
    }
    let mut remaining = n;
    trim(
        text,
        (style, node),
        children,
        lines,
        &mut remaining,
        &style.block_ellipsis,
    )
}

/// Clamps the content (`children`, `lines`) of the block whose content box top is `content_y`
/// (document px) to the lines that fit above `content_y + limit`: the last line whose bottom
/// edge is not past the content box's bottom edge stays, with the ellipsis; when no line fits,
/// all in-flow content is hidden and there is no ellipsis. `None` (nothing changed) when every
/// line already fits within `limit`.
pub(crate) fn clamp_auto<T: TextSystem>(
    text: &T,
    (style, node): (&ComputedStyle, Option<NodeId>),
    children: &mut Vec<LayoutBox>,
    lines: &mut Vec<LineBox>,
    content_y: f32,
    limit: f32,
) -> Option<Cut> {
    let bottom_limit = finite(content_y + non_negative(limit));
    let mut n = 0usize;
    let mut overflow = false;
    fitting(
        children,
        lines,
        bottom_limit,
        lode_css::MAX_LINE_CLAMP as usize,
        &mut n,
        &mut overflow,
    );
    if !overflow {
        return None;
    }
    if n == 0 {
        // The clamp point is the start of the block: no line is shown and there is no line box
        // to carry an ellipsis. Out-of-flow boxes stay, as for an integer clamp.
        lines.clear();
        let kept: Vec<LayoutBox> = std::mem::take(children)
            .into_iter()
            .filter(out_of_flow)
            .collect();
        *children = kept;
        return Some(Cut {
            bottom: content_y,
            baseline: None,
        });
    }
    let mut remaining = n;
    trim(
        text,
        (style, node),
        children,
        lines,
        &mut remaining,
        &style.block_ellipsis,
    )
}

/// Adds to `n` the leading counted lines of `children` / `lines` whose bottom edge is not past
/// `bottom_limit`, up to `cap`; sets `overflow` and stops at the first line that does not fit
/// (later lines are below it in the flow). Linear in the counted lines, and it never descends
/// into more boxes than [`count`] does.
fn fitting(
    children: &[LayoutBox],
    lines: &[LineBox],
    bottom_limit: f32,
    cap: usize,
    n: &mut usize,
    overflow: &mut bool,
) {
    for l in lines {
        if *overflow || *n >= cap {
            return;
        }
        if finite(l.rect.y + l.rect.height) <= bottom_limit + FIT_EPSILON {
            *n += 1;
        } else {
            *overflow = true;
            return;
        }
    }
    for c in children {
        if *overflow || *n >= cap {
            break;
        }
        if counts(c) {
            fitting(&c.children, &c.lines, bottom_limit, cap, n, overflow);
        }
    }
}

fn trim<T: TextSystem>(
    text: &T,
    (style, node): (&ComputedStyle, Option<NodeId>),
    children: &mut Vec<LayoutBox>,
    lines: &mut Vec<LineBox>,
    remaining: &mut usize,
    marker: &lode_css::TextOverflowSide,
) -> Option<Cut> {
    if !lines.is_empty() {
        if lines.len() < *remaining {
            *remaining -= lines.len();
            return None;
        }
        lines.truncate(*remaining);
        let last = lines.last_mut()?;
        let cx = Ellipsis {
            text,
            style,
            rtl: style.direction == Direction::Rtl,
            forced_marker: Some(marker),
            fallback: node,
        };
        let line = (last.rect.x, last.rect.width, last.baseline);
        apply_ellipsis(
            &cx,
            line,
            &mut last.fragments,
            &mut last.atomics,
            &mut last.inline_boxes,
        );
        let bottom = finite(last.rect.y + last.rect.height);
        // Inline floats live in the block's children, outside the line
        // vector. Truncating lines alone would leave later floats hittable.
        children.retain(|c| {
            c.style.float == Float::None
                || out_of_flow(c)
                || c.dimensions.margin_box().y < bottom - FIT_EPSILON
        });
        return Some(Cut {
            bottom,
            baseline: Some(last.baseline),
        });
    }
    for i in 0..children.len() {
        if !counts(&children[i]) {
            continue;
        }
        let LayoutBox {
            style,
            node,
            children: cc,
            lines: cl,
            dimensions,
            ..
        } = &mut children[i];
        let Some(cut) = trim(text, (style, *node), cc, cl, remaining, marker) else {
            continue;
        };
        // The box ends at line N; what follows it is dropped (out-of-flow boxes stay).
        dimensions.content.height = non_negative(finite(cut.bottom - dimensions.content.y));
        dimensions.padding.bottom = 0.0;
        dimensions.border.bottom = 0.0;
        dimensions.margin.bottom = 0.0;
        let later = children.split_off(i + 1);
        children.extend(later.into_iter().filter(out_of_flow));
        return Some(cut);
    }
    None
}

/// The last float still in this formatting context. Stop at independent
/// formatting contexts and out-of-flow descendants.
pub(crate) fn float_bottom(children: &[LayoutBox]) -> Option<f32> {
    let mut bottom: Option<f32> = None;
    let mut stack: Vec<_> = children.iter().collect();
    while let Some(c) = stack.pop() {
        if out_of_flow(c) {
            continue;
        }
        if c.style.float != Float::None {
            let r = c.dimensions.margin_box();
            let y = finite(r.y + r.height);
            bottom = Some(bottom.map_or(y, |b| b.max(y)));
        } else if counts(c) && !crate::block::establishes_bfc(&c.style) {
            stack.extend(&c.children);
        }
    }
    bottom
}
