//! What is fixed to the viewport of a nested document.
//!
//! A frame's list is painted into the page's as part of a document that the frame's scroll
//! moves ([`crate::build_display_list_with_frames`]). Its fixed boxes and `fixed` background
//! layers stay where they are in the frame instead: [`place`] rewrites them from the frame's
//! viewport to its document at the scroll offset, or, for a frame a compositor scrolls, into
//! sticky groups that follow the scroll.

use lode_layout::{Rect, Size, StickyShift};

use crate::{DisplayItem, translated_item};

/// How a frame's document is painted.
pub(crate) enum Scroll {
    /// Moved by the scroll offset; the top left of the viewport is here in the document.
    At(f32, f32),
    /// Unscrolled in a scroll group, which scrolls this far down (and not sideways).
    Layer(f32),
}

/// Whether what `items` paints follows a frame's viewport: `(fixed groups, fixed backgrounds)`.
/// A compositor scrolls a frame with the first only when it does not scroll sideways, and none
/// with the second.
pub fn follows_viewport(items: &[DisplayItem]) -> (bool, bool) {
    let mut found = (false, false);
    for item in items {
        match item {
            DisplayItem::PushFixed => found.0 = true,
            DisplayItem::Gradient { fixed: true, .. }
            | DisplayItem::BackgroundImage { fixed: true, .. } => found.1 = true,
            _ => {}
        }
    }
    found
}

/// The items of a frame's document with its fixed parts placed in it. `view` is the size of the
/// frame's viewport.
pub(crate) fn place(items: &[DisplayItem], scroll: &Scroll, view: Size) -> Vec<DisplayItem> {
    let mut out = Vec::with_capacity(items.len());
    // The open groups and clips outside fixed groups: the rectangle of a clip, `None` for any
    // other.
    let mut open: Vec<Option<Rect>> = Vec::new();
    let mut rest = items;
    while let Some((item, after)) = rest.split_first() {
        rest = after;
        match item {
            DisplayItem::PushFixed => {
                let end = rest
                    .iter()
                    .position(|i| matches!(i, DisplayItem::PopFixed))
                    .unwrap_or(rest.len());
                let (group, after) = rest.split_at(end);
                rest = after.get(1..).unwrap_or_default();
                // The clips around a fixed group are not its own.
                let clips: Vec<Rect> = open.iter().rev().map_while(|c| *c).collect();
                out.extend(clips.iter().map(|_| DisplayItem::PopClip));
                push_group(&mut out, group, scroll, view);
                out.extend(
                    clips
                        .into_iter()
                        .rev()
                        .map(|rect| DisplayItem::PushClip { rect }),
                );
                continue;
            }
            DisplayItem::PushClip { rect } => open.push(Some(*rect)),
            i if opens(i) => open.push(None),
            i if closes(i) => {
                open.pop();
            }
            _ => {}
        }
        out.push(unfixed(item, scroll));
    }
    out
}

/// A fixed group, placed in the document.
fn push_group(out: &mut Vec<DisplayItem>, group: &[DisplayItem], scroll: &Scroll, view: Size) {
    // In the group a viewport is where the group is.
    let still = Scroll::At(0.0, 0.0);
    match *scroll {
        Scroll::Layer(max_y) => {
            out.push(DisplayItem::PushSticky {
                shift: StickyShift {
                    top: Some(0.0),
                    hi: max_y.max(0.0),
                    ..StickyShift::default()
                },
            });
            out.extend(group.iter().map(|i| unfixed(i, &still)));
            out.push(DisplayItem::PopSticky);
        }
        Scroll::At(x, y) => {
            let moved: Option<Vec<DisplayItem>> = group
                .iter()
                .map(|i| translated_item(&unfixed(i, &still), x, y))
                .collect();
            if let Some(moved) = moved {
                out.extend(moved);
                return;
            }
            out.push(DisplayItem::PushTransform {
                // The frame's clip shows no more of it.
                bounds: Rect {
                    x: -1.0,
                    y: -1.0,
                    width: view.width + 2.0,
                    height: view.height + 2.0,
                },
                matrix: [1.0, 0.0, 0.0, 1.0, x, y],
            });
            out.extend(group.iter().map(|i| unfixed(i, &still)));
            out.push(DisplayItem::PopTransform);
        }
    }
}

/// `item` with a `fixed` background layer placed in the document.
fn unfixed(item: &DisplayItem, scroll: &Scroll) -> DisplayItem {
    let (x, y) = match *scroll {
        Scroll::At(x, y) => (x, y),
        Scroll::Layer(_) => (0.0, 0.0),
    };
    let mut item = item.clone();
    match &mut item {
        DisplayItem::Gradient {
            tile, shape, fixed, ..
        } if *fixed => {
            *fixed = false;
            tile.x += x;
            tile.y += y;
            *shape = (*shape).translated(x, y);
        }
        DisplayItem::BackgroundImage { tile, fixed, .. } if *fixed => {
            *fixed = false;
            tile.x += x;
            tile.y += y;
        }
        _ => {}
    }
    item
}

/// Whether `item` starts a group or a clip other than a rectangle.
fn opens(item: &DisplayItem) -> bool {
    use DisplayItem as D;
    matches!(
        item,
        D::PushLayer { .. }
            | D::PushTransform { .. }
            | D::PushTransform3d { .. }
            | D::PushSticky { .. }
            | D::PushScroll { .. }
            | D::PushFilter { .. }
            | D::PushBackdropFilter { .. }
            | D::PushBlend { .. }
            | D::PushBackgroundBlend { .. }
            | D::PushClipPath { .. }
            | D::PushMask { .. }
    )
}

/// Whether `item` ends a group or a clip.
fn closes(item: &DisplayItem) -> bool {
    use DisplayItem as D;
    matches!(
        item,
        D::PopLayer
            | D::PopTransform
            | D::PopSticky
            | D::PopScroll
            | D::PopFilter
            | D::PopBackdropFilter
            | D::PopBlend
            | D::PopBackgroundBlend
            | D::PopClipPath
            | D::PopMask
            | D::PopClip
    )
}
