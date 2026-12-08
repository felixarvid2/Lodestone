//! Overlay scrollbars (CSS Scrollbars 1, without `scrollbar-gutter`): painting, hit testing and
//! dragging.
//!
//! **Design.** Scrollbars are overlays, as on macOS, Android and GTK: they take no layout space
//! (the scrollport is the whole padding box, the viewport the whole window) and are drawn over the
//! content at the box's inline-end (right) and block-end (bottom) edges. Classic gutter
//! scrollbars, `scrollbar-gutter`, arrow buttons, auto-hide timers, hover feedback and a light
//! variant for dark backgrounds are not implemented. The bars sit at the right and bottom edges
//! also for `direction: rtl` (RTL placement is not implemented). They are off unless
//! [`crate::EngineConfig::show_scrollbars`] is set.
//!
//! **Which boxes.** The viewport gets a vertical bar when the document is taller than the
//! viewport (the root element's `scrollbar-width` decides; the root's `overflow` is not
//! consulted). A scroll container gets a bar per axis whose `overflow` is `scroll` (always) or
//! `auto` (when that axis overflows); `hidden` and `clip` show none. `scrollbar-width: none`
//! hides the bars and leaves the box scrollable. A container with a `transform` on itself or an
//! ancestor shows no bars. At most [`MAX_SCROLLBAR_BOXES`] containers get bars.
//!
//! **Look.** A track [`THICKNESS`] px thick (`thin`: [`THIN_THICKNESS`]) along the edge of the
//! padding box, shortened by one thickness when the other axis has a bar too, and a rounded thumb
//! inset by a quarter of the thickness on every side of the track (2 px for `auto`) whose length
//! is proportional to the visible part of the scrollable size and at least [`MIN_THUMB`] px
//! (never longer than the track). The thumb is semi-transparent dark grey and the track
//! transparent unless `scrollbar-color` gives colours.
//!
//! **Painting.** The bars are the last items of the page's display list (the viewport bar after
//! all container bars), so they are above everything, each container's bars inside a clip of its
//! ancestors' padding boxes ([`lode_layout::scroll_frames`]). A later sibling that overlaps a
//! scroll container, and opacity, filters and clip paths of ancestors, do not affect its bars.
//! The viewport bar follows `scroll_y` by patching the trailing items and rebuilding the culling
//! index, not by rebuilding the display list.
//!
//! **Frames.** A nested document (see the `frames` module) has the same overlay bars: its own
//! viewport bar and the bars of its own scroll containers, painted inside the frame's content box
//! and above the frame's content (nested frames included), and hit and dragged like the page's.
//! The page's bars are above every frame's (they belong to the page's display list), and a frame's
//! bars are above the bars of the frames it holds. A drag keeps acting on the frame's bar while
//! the pointer leaves it.
//!
//! **Input.** A primary press on a bar (the topmost one under the pointer, which must be where
//! the container's content is visible) never focuses, selects or activates anything under it:
//! on the thumb it starts a drag (pointer moves scroll in proportion until the release), on the
//! track it scrolls one visible size toward the press. Wheel and key input is unchanged.
//! [`View::scrollbars`] reports the geometry of the page's bars.

use std::collections::HashMap;

use lode_css::{Color, Overflow, ScrollbarColor, ScrollbarWidth};
use lode_dom::NodeId;
use lode_layout::{Rect, ScrollContainer, ScrollFrame};
use lode_paint::{CornerRadii, DisplayItem, Radius};

use crate::{NodeHandle, Page, View};

/// Thickness of a track with `scrollbar-width: auto`, in CSS px.
pub const THICKNESS: f32 = 8.0;
/// Thickness of a track with `scrollbar-width: thin`.
pub const THIN_THICKNESS: f32 = 4.0;
/// The shortest thumb, in CSS px (a shorter track gets a thumb as long as the track).
pub const MIN_THUMB: f32 = 24.0;
/// At most this many scroll containers get scrollbars (tree order); the rest show none.
pub const MAX_SCROLLBAR_BOXES: usize = 1024;

const DEFAULT_THUMB: Color = Color {
    r: 60,
    g: 60,
    b: 60,
    a: 150,
};

/// A scrollbar the page shows (a frame's bars are not reported, see [`View::scrollbars`]).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScrollbarInfo {
    /// The scroll container's element, `None` for the viewport.
    pub owner: Option<NodeHandle>,
    /// A vertical bar (at the right edge) or a horizontal one (at the bottom edge).
    pub vertical: bool,
    /// The track, in viewport CSS px.
    pub track: Rect,
    /// The thumb, in viewport CSS px.
    pub thumb: Rect,
}

/// A scrollbar in document coordinates, as painted.
#[derive(Copy, Clone, Debug)]
pub(crate) struct Bar {
    pub owner: Option<NodeId>,
    pub vertical: bool,
    pub track: Rect,
    pub thumb: Rect,
    /// What clips the bar (the ancestors' padding boxes).
    pub clip: Option<Rect>,
    /// The scroll offset on the bar's axis and its largest value.
    pub offset: f32,
    pub max: f32,
    /// The length of the visible part along the axis (what a track click scrolls by).
    pub page: f32,
    pub thumb_color: Color,
    pub track_color: Color,
}

/// A bar under a viewport point, see [`View::bar_at`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BarHit {
    /// The iframes from the page down to the bar's document (empty for the page).
    pub(crate) frame: Vec<NodeId>,
    /// The scroll container whose bar it is (`None`: that document's viewport).
    pub(crate) owner: Option<NodeId>,
    pub(crate) vertical: bool,
    /// The pointer's position along the bar's axis, in the coordinates of the bar's document.
    pub(crate) axis: f32,
    /// The frame's own vertical scroll offset (`0` for the page).
    pub(crate) scroll: f32,
}

/// A thumb drag in progress.
#[derive(Clone, Debug)]
pub(crate) struct BarDrag {
    /// The iframes from the page down to the bar's document (empty for the page).
    frame: Vec<NodeId>,
    owner: Option<NodeId>,
    vertical: bool,
    /// The pointer's distance from the thumb's start along the axis when it was pressed.
    grab: f32,
    /// The pointer's viewport position at the press, its position along the axis in the
    /// coordinates of the bar's document, and the frame's own scroll offset then, for a frame's
    /// bar (a frame's bar moves with the pointer, also when the pointer leaves the frame).
    press: (f32, f32),
    axis: f32,
    scroll: f32,
}

impl BarDrag {
    /// The scroll container whose thumb is dragged (`None`: the viewport), for the page only
    /// (a frame's nodes do not belong to the page's document).
    pub(crate) fn owner(&self) -> Option<NodeId> {
        if self.frame.is_empty() {
            self.owner
        } else {
            None
        }
    }
}

fn inset_of(thickness: f32) -> f32 {
    thickness / 4.0
}

/// The thumb on a track of length `track_len`: `(start, len)` along the track. The thumb keeps
/// `inset` from both ends, is `usable * visible / total` long but at least `min_len` (and at most
/// the usable length), and sits at `offset / max` of the free room, `max = total - visible`.
pub(crate) fn thumb_span(
    track_len: f32,
    visible: f32,
    total: f32,
    offset: f32,
    inset: f32,
    min_len: f32,
) -> (f32, f32) {
    let usable = (track_len - 2.0 * inset).max(0.0);
    let ratio = if total > 0.0 {
        (visible / total).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let len = (usable * ratio).max(min_len.min(usable)).min(usable);
    let max = (total - visible).max(0.0);
    let frac = if max > 0.0 {
        (offset / max).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (inset + frac * (usable - len), len)
}

/// The scroll offset for a thumb starting at `start` along a track (the inverse of
/// [`thumb_span`]): clamped to `0..=max`.
pub(crate) fn offset_for(start: f32, track_len: f32, thumb_len: f32, inset: f32, max: f32) -> f32 {
    let free = (track_len - 2.0 * inset - thumb_len).max(0.0);
    if free <= 0.0 || !start.is_finite() {
        return 0.0;
    }
    ((start - inset) / free).clamp(0.0, 1.0) * max
}

impl Bar {
    fn track_len(&self) -> f32 {
        if self.vertical {
            self.track.height
        } else {
            self.track.width
        }
    }

    fn thickness(&self) -> f32 {
        if self.vertical {
            self.track.width
        } else {
            self.track.height
        }
    }

    pub(crate) fn thumb_len(&self) -> f32 {
        if self.vertical {
            self.thumb.height
        } else {
            self.thumb.width
        }
    }

    fn axis_start(&self) -> f32 {
        if self.vertical {
            self.track.y
        } else {
            self.track.x
        }
    }

    pub(crate) fn thumb_start(&self) -> f32 {
        if self.vertical {
            self.thumb.y
        } else {
            self.thumb.x
        }
    }

    /// The scroll offset for the thumb's start at `pos` (same coordinates as `track`).
    pub(crate) fn offset_at(&self, pos: f32) -> f32 {
        offset_for(
            pos - self.axis_start(),
            self.track_len(),
            self.thumb_len(),
            inset_of(self.thickness()),
            self.max,
        )
    }

    pub(crate) fn items(&self, out: &mut Vec<DisplayItem>) {
        if let Some(c) = self.clip {
            if c.width <= 0.0 || c.height <= 0.0 {
                return;
            }
            out.push(DisplayItem::PushClip { rect: c });
        }
        if self.track_color.a > 0 {
            out.push(DisplayItem::SolidRect {
                rect: self.track,
                color: self.track_color,
            });
        }
        let half = self.thumb.width.min(self.thumb.height) / 2.0;
        let r = Radius { x: half, y: half };
        out.push(DisplayItem::RoundedRect {
            rect: self.thumb,
            color: self.thumb_color,
            radii: CornerRadii {
                top_left: r,
                top_right: r,
                bottom_right: r,
                bottom_left: r,
            },
        });
        if self.clip.is_some() {
            out.push(DisplayItem::PopClip);
        }
    }
}

pub(crate) fn contains(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

fn colors(c: ScrollbarColor) -> (Color, Color) {
    match c {
        ScrollbarColor::Auto => (DEFAULT_THUMB, Color::TRANSPARENT),
        ScrollbarColor::Colors { thumb, track } => (thumb, track),
    }
}

/// Where a bar goes: its box's padding box, the clip around it and the box's scroll state.
pub(crate) struct Place {
    owner: Option<NodeId>,
    port: Rect,
    clip: Option<Rect>,
    thickness: f32,
    colors: (Color, Color),
}

/// One bar of the box `at`; `other` when the other axis has a bar too (the tracks then stop
/// short of the corner).
pub(crate) fn make_bar(
    at: &Place,
    vertical: bool,
    other: bool,
    offset: f32,
    max: f32,
) -> Option<Bar> {
    let (port, thickness) = (at.port, at.thickness);
    let corner = if other { thickness } else { 0.0 };
    let track = if vertical {
        Rect {
            x: port.x + port.width - thickness,
            y: port.y,
            width: thickness,
            height: port.height - corner,
        }
    } else {
        Rect {
            x: port.x,
            y: port.y + port.height - thickness,
            width: port.width - corner,
            height: thickness,
        }
    };
    let (len, visible) = if vertical {
        (track.height, port.height)
    } else {
        (track.width, port.width)
    };
    if !(len > 0.0 && thickness > 0.0 && port.width >= thickness && port.height >= thickness) {
        return None;
    }
    let inset = inset_of(thickness);
    let (start, thumb_len) = thumb_span(len, visible, visible + max, offset, inset, MIN_THUMB);
    let thumb = if vertical {
        Rect {
            x: track.x + inset,
            y: track.y + start,
            width: thickness - 2.0 * inset,
            height: thumb_len,
        }
    } else {
        Rect {
            x: track.x + start,
            y: track.y + inset,
            width: thumb_len,
            height: thickness - 2.0 * inset,
        }
    };
    let finite =
        |r: Rect| r.x.is_finite() && r.y.is_finite() && r.width.is_finite() && r.height.is_finite();
    (finite(track) && finite(thumb)).then_some(Bar {
        owner: at.owner,
        vertical,
        track,
        thumb,
        clip: at.clip,
        offset,
        max,
        page: visible,
        thumb_color: at.colors.0,
        track_color: at.colors.1,
    })
}

fn thickness_of(w: ScrollbarWidth) -> Option<f32> {
    match w {
        ScrollbarWidth::Auto => Some(THICKNESS),
        ScrollbarWidth::Thin => Some(THIN_THICKNESS),
        ScrollbarWidth::None => None,
    }
}

/// What a page needs to place scrollbars: whether they are on and the viewport's size.
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct BarEnv {
    pub on: bool,
    pub viewport: (f32, f32),
}

/// What placing the bars of one document (the page or a frame's) needs.
pub(crate) struct Bars<'a> {
    pub on: bool,
    /// The visible size of the document's viewport.
    pub viewport: (f32, f32),
    /// The viewport's scroll offset.
    pub scroll_y: f32,
    pub document_height: f32,
    /// The scroll containers in tree order (at most [`MAX_SCROLLBAR_BOXES`] are read).
    pub order: &'a [NodeId],
    pub scrollers: &'a HashMap<NodeId, ScrollContainer>,
    /// The containers' geometry in the painted tree (see [`lode_layout::scroll_frames`]).
    pub frames: &'a HashMap<NodeId, ScrollFrame>,
    /// The document's root element, for the viewport bar's style.
    pub root: Option<NodeId>,
    /// The viewport's `overflow-y` (the root's, else the body's, propagated per CSS
    /// Overflow 3 §3.3; the page passes `auto`, a documented simplification).
    pub viewport_overflow: Overflow,
    pub styles: &'a lode_css::StyledDocument,
    pub offset: &'a dyn Fn(NodeId) -> (f32, f32),
}

/// The scrollbars of a document's containers (tree order) and then its viewport's (on top).
pub(crate) fn compute_bars(b: &Bars<'_>) -> Vec<Bar> {
    let mut bars = Vec::new();
    if !b.on {
        return bars;
    }
    for node in b.order.iter().take(MAX_SCROLLBAR_BOXES) {
        let (Some(c), Some(f), Some(style)) = (
            b.scrollers.get(node),
            b.frames.get(node),
            b.styles.get(*node),
        ) else {
            continue;
        };
        let Some(thickness) = thickness_of(style.scrollbar_width) else {
            continue;
        };
        if f.transformed {
            continue;
        }
        let show_y = c.user_y && (c.always_y || c.max_y() > 0.0);
        let show_x = c.user_x && (c.always_x || c.max_x() > 0.0);
        let (ox, oy) = (b.offset)(*node);
        let at = Place {
            owner: Some(*node),
            port: f.port,
            clip: f.clip,
            thickness,
            colors: colors(style.scrollbar_color),
        };
        if show_y {
            bars.extend(make_bar(&at, true, show_x, oy, c.max_y()));
        }
        if show_x {
            bars.extend(make_bar(&at, false, show_y, ox, c.max_x()));
        }
    }
    // The viewport, on top of everything: `scroll` always shows its bar, `auto` (and a
    // propagated `visible`) only when the document overflows, `hidden` and `clip` never.
    let (vw, vh) = b.viewport;
    let show = match b.viewport_overflow {
        Overflow::Hidden | Overflow::Clip => false,
        Overflow::Scroll => true,
        Overflow::Visible | Overflow::Auto => b.document_height > vh,
    };
    if show
        && let Some(style) = b.root.and_then(|r| b.styles.get(r))
        && let Some(thickness) = thickness_of(style.scrollbar_width)
    {
        let at = Place {
            owner: None,
            port: Rect {
                x: 0.0,
                y: b.scroll_y,
                width: vw,
                height: vh,
            },
            clip: None,
            thickness,
            colors: colors(style.scrollbar_color),
        };
        bars.extend(make_bar(
            &at,
            true,
            false,
            b.scroll_y,
            (b.document_height - vh).max(0.0),
        ));
    }
    bars
}

impl Page {
    /// The scrollbars for the current layout, offsets and `scroll_y`.
    fn compute_bars(&self, scroll_y: f32) -> Vec<Bar> {
        compute_bars(&Bars {
            on: self.bar_env.on,
            viewport: self.bar_env.viewport,
            scroll_y,
            document_height: self.layout.document_height,
            order: &self.scroll_order,
            scrollers: &self.scrollers,
            frames: &self.frames,
            root: self.document.document_element(),
            // The page's root `overflow` is not consulted (documented); the viewport bar
            // only follows the document height.
            viewport_overflow: Overflow::Auto,
            styles: &self.styles,
            offset: &|n| self.offset(n),
        })
    }

    /// Replaces the bars (the trailing `bar_items` of the display list) with the ones for
    /// `scroll_y`. The culling index is not rebuilt.
    pub(crate) fn set_bars(&mut self, scroll_y: f32) {
        let keep = self.display_list.items.len().saturating_sub(self.bar_items);
        self.display_list.items.truncate(keep);
        self.bars = self.compute_bars(scroll_y);
        for b in &self.bars {
            b.items(&mut self.display_list.items);
        }
        self.bar_items = self.display_list.items.len() - keep;
    }

    /// The viewport scrolled: moves the viewport bar (a no-op without scrollbars).
    pub(crate) fn scrolled_bars(&mut self, scroll_y: f32) {
        if !self.bar_env.on {
            return;
        }
        let had = self.bar_items;
        self.set_bars(scroll_y);
        if had != 0 || self.bar_items != 0 {
            self.display_index = lode_paint::DisplayIndex::build(&self.display_list);
        }
    }
}

impl View {
    /// The page's scrollbars shown now, container bars in tree order and the viewport's last
    /// (the topmost), in viewport CSS px; a frame's bars are not reported. Empty unless
    /// [`crate::EngineConfig::show_scrollbars`] is on.
    pub fn scrollbars(&self) -> Vec<ScrollbarInfo> {
        let Some(page) = self.page.as_ref() else {
            return Vec::new();
        };
        let dy = self.scroll_y;
        let shift = |r: Rect| Rect { y: r.y - dy, ..r };
        page.bars
            .iter()
            .map(|b| ScrollbarInfo {
                owner: b.owner.map(NodeHandle::of),
                vertical: b.vertical,
                track: shift(b.track),
                thumb: shift(b.thumb),
            })
            .collect()
    }

    /// The topmost bar under the viewport point: the page's bars first (they paint above every
    /// frame's), then the innermost frame's where the point is inside one (see the `frames`
    /// module).
    fn bar_at(&self, x: f32, y: f32) -> Option<BarHit> {
        let page = self.page.as_ref()?;
        if !page.bar_env.on {
            // Neither the page nor a frame paints one.
            return None;
        }
        let size = self.viewport.css_size();
        if !(x.is_finite() && y.is_finite())
            || x < 0.0
            || y < 0.0
            || x >= size.width
            || y >= size.height
        {
            return None;
        }
        let (dx, dy) = (x, y + self.scroll_y);
        let under = self
            .locate(x, y)
            .map(|(n, _, _)| page.container_chain(n, false));
        if let Some((owner, vertical)) = page.bars.iter().rev().find_map(|b| {
            if !contains(b.track, dx, dy) {
                return None;
            }
            if let Some(owner) = b.owner {
                if !b.clip.is_none_or(|c| contains(c, dx, dy)) {
                    return None;
                }
                // Only where the container's content is what is visible under the point.
                if !under.as_ref().is_some_and(|chain| chain.contains(&owner)) {
                    return None;
                }
            }
            Some((b.owner, b.vertical))
        }) {
            let axis = if vertical { dy } else { dx };
            return Some(BarHit {
                frame: Vec::new(),
                owner,
                vertical,
                axis,
                scroll: 0.0,
            });
        }
        // A frame under the point, its own bars above its content.
        let (element, local, _) = self.locate(x, y)?;
        if !page.subframes.inside(element, local) {
            return None;
        }
        let mut path = Vec::new();
        page.subframes.bar_at(element, local, &mut path)
    }

    fn bar_by_key(&self, owner: Option<NodeId>, vertical: bool) -> Option<Bar> {
        self.page
            .as_ref()?
            .bars
            .iter()
            .find(|b| b.owner == owner && b.vertical == vertical)
            .copied()
    }

    /// The bar `owner` of the frame at `frame` (`None` in the page).
    fn bar_for_key(&self, frame: &[NodeId], owner: Option<NodeId>, vertical: bool) -> Option<Bar> {
        if frame.is_empty() {
            self.bar_by_key(owner, vertical)
        } else {
            self.page
                .as_ref()?
                .subframes
                .frame_bar(frame, owner, vertical)
        }
    }

    /// The pointer's position along the bar's axis, in the coordinates of `bar.track`.
    fn pointer_on_axis(&self, bar: &Bar, x: f32, y: f32) -> f32 {
        if bar.vertical { y + self.scroll_y } else { x }
    }

    /// Scrolls `owner` (the viewport for `None`) of the frame at `frame` (the page when empty)
    /// to `offset` on one axis.
    fn scroll_bar_to(
        &mut self,
        frame: &[NodeId],
        owner: Option<NodeId>,
        vertical: bool,
        offset: f32,
    ) {
        if frame.is_empty() {
            match owner {
                None => self.scroll_page_by(offset - self.scroll_y),
                Some(n) => {
                    let Some(page) = self.page.as_mut() else {
                        return;
                    };
                    let before = page.offset(n);
                    let to = if vertical {
                        (before.0, offset)
                    } else {
                        (offset, before.1)
                    };
                    if page.set_offset(n, to).is_some_and(|now| now != before) {
                        self.offsets_changed();
                    }
                }
            }
            return;
        }
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if page.subframes.scroll_bar_to(frame, owner, vertical, offset) {
            self.offsets_changed();
        }
    }

    /// A press on the bar at `(x, y)`; `true` when one is there (the press is then consumed).
    /// A primary press starts a drag on the thumb or pages on the track.
    pub(crate) fn scrollbar_press(&mut self, x: f32, y: f32, primary: bool) -> bool {
        let Some(hit) = self.bar_at(x, y) else {
            return false;
        };
        let Some(bar) = self.bar_for_key(&hit.frame, hit.owner, hit.vertical) else {
            return false;
        };
        if !primary {
            return true;
        }
        let start = bar.thumb_start();
        if hit.axis >= start && hit.axis < start + bar.thumb_len() {
            self.pointer.bar_drag = Some(BarDrag {
                frame: hit.frame,
                owner: hit.owner,
                vertical: hit.vertical,
                grab: hit.axis - start,
                press: (x, y),
                axis: hit.axis,
                scroll: hit.scroll,
            });
        } else {
            let dir = if hit.axis < start { -1.0 } else { 1.0 };
            self.scroll_bar_to(
                &hit.frame,
                hit.owner,
                hit.vertical,
                bar.offset + dir * bar.page,
            );
        }
        true
    }

    /// Whether a thumb drag is in progress.
    pub(crate) fn scrollbar_dragging(&self) -> bool {
        self.pointer.bar_drag.is_some()
    }

    /// The pointer moved to `(x, y)` during a thumb drag.
    pub(crate) fn scrollbar_drag(&mut self, x: f32, y: f32) {
        let Some(drag) = self.pointer.bar_drag.clone() else {
            return;
        };
        if !(x.is_finite() && y.is_finite()) {
            return;
        }
        let Some(bar) = self.bar_for_key(&drag.frame, drag.owner, drag.vertical) else {
            self.pointer.bar_drag = None;
            return;
        };
        let pos = if drag.frame.is_empty() {
            self.pointer_on_axis(&bar, x, y) - drag.grab
        } else {
            // The bar moves with the pointer: the viewport delta is the document delta.
            let delta = if drag.vertical {
                y - drag.press.1
            } else {
                x - drag.press.0
            };
            // The bar's document coordinates move with the frame's own scroll: the pointer's
            // viewport delta plus the scroll difference is its document delta.
            let scroll_now = self
                .page
                .as_ref()
                .and_then(|p| p.subframes.frame_scroll(&drag.frame))
                .unwrap_or(drag.scroll);
            drag.axis + delta + (scroll_now - drag.scroll) - drag.grab
        };
        self.scroll_bar_to(&drag.frame, drag.owner, drag.vertical, bar.offset_at(pos));
    }

    /// Ends a drag; `true` when one was in progress.
    pub(crate) fn scrollbar_release(&mut self) -> bool {
        self.pointer.bar_drag.take().is_some()
    }

    /// Whether the viewport point is over a scrollbar.
    pub(crate) fn over_scrollbar(&self, x: f32, y: f32) -> bool {
        self.bar_at(x, y).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_is_proportional_to_the_visible_part() {
        // A 100 px track with 2 px insets: 96 px usable; half of the content visible.
        assert_eq!(thumb_span(100.0, 50.0, 100.0, 0.0, 2.0, 24.0), (2.0, 48.0));
        assert_eq!(
            thumb_span(100.0, 50.0, 100.0, 50.0, 2.0, 24.0),
            (50.0, 48.0)
        );
        assert_eq!(thumb_span(100.0, 50.0, 100.0, 25.0, 2.0, 24.0).0, 26.0);
    }

    #[test]
    fn thumb_has_a_minimum_length_and_reaches_both_ends() {
        let (start, len) = thumb_span(600.0, 600.0, 60000.0, 0.0, 2.0, 24.0);
        assert_eq!((start, len), (2.0, 24.0));
        let (start, len) = thumb_span(600.0, 600.0, 60000.0, 59400.0, 2.0, 24.0);
        assert_eq!(start + len, 598.0);
        // An offset past the end or before the start is clamped.
        let (start, len) = thumb_span(600.0, 600.0, 60000.0, 1.0e9, 2.0, 24.0);
        assert_eq!(start + len, 598.0);
        assert_eq!(thumb_span(600.0, 600.0, 60000.0, -5.0, 2.0, 24.0).0, 2.0);
    }

    #[test]
    fn thumb_never_exceeds_a_short_track() {
        // 20 px track, 16 px usable: shorter than the minimum.
        assert_eq!(thumb_span(20.0, 10.0, 1000.0, 0.0, 2.0, 24.0), (2.0, 16.0));
        // No overflow: the thumb fills the track.
        assert_eq!(thumb_span(100.0, 100.0, 100.0, 0.0, 2.0, 24.0), (2.0, 96.0));
        // Degenerate tracks.
        assert_eq!(thumb_span(3.0, 10.0, 100.0, 0.0, 2.0, 24.0), (2.0, 0.0));
        assert_eq!(thumb_span(100.0, 0.0, 0.0, 0.0, 2.0, 24.0).1, 96.0);
    }

    #[test]
    fn offset_for_inverts_thumb_span() {
        for off in [0.0, 1.0, 137.0, 500.0, 900.0] {
            let (start, len) = thumb_span(400.0, 100.0, 1000.0, off, 2.0, 24.0);
            let back = offset_for(start, 400.0, len, 2.0, 900.0);
            assert!((back - off).abs() < 0.01, "{off} -> {back}");
        }
        assert_eq!(offset_for(-50.0, 400.0, 40.0, 2.0, 900.0), 0.0);
        assert_eq!(offset_for(1.0e6, 400.0, 40.0, 2.0, 900.0), 900.0);
        assert_eq!(offset_for(f32::NAN, 400.0, 40.0, 2.0, 900.0), 0.0);
        // No free room: nothing to scroll with.
        assert_eq!(offset_for(5.0, 44.0, 40.0, 2.0, 900.0), 0.0);
    }

    #[test]
    fn bars_leave_the_corner_to_each_other() {
        let at = Place {
            owner: None,
            port: Rect {
                x: 10.0,
                y: 20.0,
                width: 200.0,
                height: 100.0,
            },
            clip: None,
            thickness: 8.0,
            colors: (DEFAULT_THUMB, Color::TRANSPARENT),
        };
        let v = make_bar(&at, true, true, 0.0, 100.0).unwrap();
        let h = make_bar(&at, false, true, 0.0, 100.0).unwrap();
        assert_eq!(v.track.x, 202.0);
        assert_eq!(v.track.height, 92.0);
        assert_eq!(h.track.y, 112.0);
        assert_eq!(h.track.width, 192.0);
        // The thumb is inset by 2 px on the cross axis.
        assert_eq!((v.thumb.x, v.thumb.width), (204.0, 4.0));
        // A box thinner than the bar shows none.
        let tiny = Place {
            port: Rect {
                width: 5.0,
                ..at.port
            },
            ..at
        };
        assert!(make_bar(&tiny, true, false, 0.0, 10.0).is_none());
    }
}
