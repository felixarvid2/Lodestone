//! Overlay scrollbars (CSS Scrollbars 1): painting, hit testing and dragging.
//!
//! **Design.** Scrollbars are overlays, as on macOS, Android and GTK: they take no layout space
//! and are drawn over the content at the box's inline-end (right) and block-end (bottom) edges.
//! `scrollbar-gutter: stable` still reserves the gutter in layout (the scrollport excludes it and
//! the bar paints in it, see `lode_layout::scroll`), whether or not a bar is shown. Classic
//! gutter scrollbars, arrow buttons, auto-hide timers, hover feedback and a light variant for
//! dark backgrounds are not implemented. The bars sit at the right and bottom edges also for
//! `direction: rtl` (RTL placement is not implemented). They are off unless
//! [`crate::EngineConfig::show_scrollbars`] is set.
//!
//! **Which boxes.** The viewport gets a bar for each axis overflowing the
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
//! **Input.** A primary press on a bar (the topmost one under the pointer, which must be where
//! the container's content is visible) never focuses, selects or activates anything under it:
//! on the thumb it starts a drag (pointer moves scroll in proportion until the release), on the
//! track it scrolls one visible size toward the press. Wheel and key input is unchanged.
//! [`View::scrollbars`] reports the geometry.
//!
//! **Frames.** An `<iframe>` document paints its own viewport bars at the right and bottom
//! edges of the frame's content box (when its document is taller and wider) and a bar for each
//! of its scroll containers (see `frames`); the page's bars are hit first, then each frame's
//! bars from the outermost inward. A bar is identified by the [`BarHit`] (the iframe path and
//! the scroll container).

use lode_css::{Color, ScrollbarColor, ScrollbarWidth};
use lode_dom::{NodeId, NodeMap};
use lode_layout::{Rect, ScrollFrame};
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

/// A scrollbar the page shows.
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
#[derive(Copy, Clone, Debug, PartialEq)]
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
    /// The shift of the sticky box the bar's box is in, when the rasterizer places that box
    /// (`Page::sticky_of`): the bar is painted in a sticky group of its own and hit lower by it.
    pub sticky: Option<lode_layout::StickyShift>,
    /// The bar's box is in a `position: fixed` box (`Page::in_fixed`): its coordinates are the
    /// viewport's, and the bar is painted in a fixed group of its own.
    pub fixed: bool,
    /// For a bar of the page's viewport, where the viewport is in the document. All of the bar but
    /// a vertical one's thumb is painted in a fixed group: a compositor then scrolls the page
    /// under it, and moves that thumb, its last item, itself.
    pub viewport: Option<(f32, f32)>,
    /// The scroll layers the bar's box is in, outermost first, each with the clip painted
    /// around its scroll group (`Page::bar_scrolls`): the bar is painted in their groups, so
    /// that a compositor moves it with their content, and `clip` is then the clip inside the
    /// innermost one. Its coordinates are where those boxes are not scrolled.
    pub scrolls: BarScrolls,
}

/// The scroll layers a bar is painted in (see [`Bar::scrolls`]); the rest are `None`.
pub(crate) type BarScrolls = [Option<(Option<Rect>, lode_paint::ScrollLayer)>; MAX_BAR_SCROLLS];

/// Most scroll layers around a box whose bars are painted in their scroll groups; a box inside
/// more keeps the containers around it off the compositor (`Page::scroll_layers`).
pub(crate) const MAX_BAR_SCROLLS: usize = 4;

impl Bar {
    /// How far down the bar is painted, in the document, from where its coordinates say, for
    /// the viewport scrolled to `scroll_y` (CSS px).
    pub(crate) fn shift(&self, scroll_y: f32) -> f32 {
        if self.fixed {
            return scroll_y;
        }
        self.sticky.map_or(0.0, |s| s.at(scroll_y))
    }

    /// How far up and left the scroll layers the bar is in move it (CSS px).
    pub(crate) fn moved(&self) -> (f32, f32) {
        self.scrolls
            .iter()
            .flatten()
            .fold((0.0, 0.0), |(x, y), (_, l)| {
                (x + l.offset.x, y + l.offset.y)
            })
    }
}

/// A scrollbar under the pointer: the document it is in and the box it belongs to.
///
/// An empty `path` is the page's document; otherwise each entry is the `<iframe>` element of
/// the next document down (the outermost frame first), and the bar is in that innermost frame's
/// document's scroll state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BarHit {
    pub path: Vec<NodeId>,
    /// The scroll container (`None`: the document's own viewport).
    pub owner: Option<NodeId>,
    pub vertical: bool,
}

/// A thumb drag in progress (see [`BarHit`] for the document).
///
/// The bar's track moves with its document's scroll offset (a viewport bar is painted at the
/// scrolled position), so the drag is tracked in two spaces: the pointer's position along the
/// axis from the track's start (`rel`) and its viewport position (`press`). The pointer's
/// movement in viewport px is the thumb's movement along the track, whatever the scroll does.
#[derive(Clone, Debug)]
pub(crate) struct BarDrag {
    hit: BarHit,
    /// The pointer's distance from the thumb's start along the axis when it was pressed.
    grab: f32,
    /// The pointer's position from the track's start along the axis at the press.
    rel: f32,
    /// The pointer's viewport position along the axis at the press.
    press: f32,
}

impl BarDrag {
    /// The scroll container whose thumb is dragged (`None`: the viewport).
    pub(crate) fn owner(&self) -> Option<NodeId> {
        self.hit.owner
    }

    /// The iframe elements from the page down to the document the bar is in (empty: the page).
    pub(crate) fn path(&self) -> &[NodeId] {
        &self.hit.path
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
    /// How far the thumb moves per px of scrolling (0 when the box cannot scroll).
    pub(crate) fn travel_ratio(&self) -> f32 {
        let free =
            (self.track_len() - 2.0 * inset_of(self.thickness()) - self.thumb_len()).max(0.0);
        if self.max > 0.0 && self.max.is_finite() {
            free / self.max
        } else {
            0.0
        }
    }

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

    fn thumb_len(&self) -> f32 {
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

    fn thumb_start(&self) -> f32 {
        if self.vertical {
            self.thumb.y
        } else {
            self.thumb.x
        }
    }

    /// The thumb's start from the track's start.
    fn thumb_rel(&self) -> f32 {
        self.thumb_start() - self.axis_start()
    }

    /// The scroll offset for the thumb's start `rel` from the track's start.
    fn offset_at_rel(&self, rel: f32) -> f32 {
        offset_for(
            rel,
            self.track_len(),
            self.thumb_len(),
            inset_of(self.thickness()),
            self.max,
        )
    }

    fn track_item(&self) -> Option<DisplayItem> {
        (self.track_color.a > 0).then_some(DisplayItem::SolidRect {
            rect: self.track,
            color: self.track_color,
        })
    }

    fn thumb_item(&self) -> DisplayItem {
        let half = self.thumb.width.min(self.thumb.height) / 2.0;
        let r = Radius {
            x: half,
            y: half,
            ..Radius::default()
        };
        DisplayItem::RoundedRect {
            rect: self.thumb,
            color: self.thumb_color,
            radii: CornerRadii {
                top_left: r,
                top_right: r,
                bottom_right: r,
                bottom_left: r,
            },
        }
    }

    pub(crate) fn items(&self, out: &mut Vec<DisplayItem>) {
        if let Some((x, y)) = self.viewport {
            let still = Bar {
                track: moved(self.track, -x, -y),
                thumb: moved(self.thumb, -x, -y),
                ..*self
            };
            if self.track_color.a > 0 || !self.vertical {
                out.push(DisplayItem::PushFixed);
                out.extend(still.track_item());
                if !self.vertical {
                    out.push(still.thumb_item());
                }
                out.push(DisplayItem::PopFixed);
            }
            if self.vertical {
                out.push(self.thumb_item());
            }
            return;
        }
        let empty = |c: &Rect| c.width <= 0.0 || c.height <= 0.0;
        if self.clip.as_ref().is_some_and(empty)
            || self
                .scrolls
                .iter()
                .flatten()
                .any(|(c, _)| c.as_ref().is_some_and(empty))
        {
            return;
        }
        for (clip, scroll) in self.scrolls.iter().flatten() {
            if let Some(rect) = *clip {
                out.push(DisplayItem::PushClip { rect });
            }
            out.push(DisplayItem::PushScroll { scroll: *scroll });
        }
        if self.fixed {
            out.push(DisplayItem::PushFixed);
        } else if let Some(shift) = self.sticky {
            out.push(DisplayItem::PushSticky { shift });
        }
        if let Some(c) = self.clip {
            out.push(DisplayItem::PushClip { rect: c });
        }
        out.extend(self.track_item());
        out.push(self.thumb_item());
        if self.clip.is_some() {
            out.push(DisplayItem::PopClip);
        }
        if self.fixed {
            out.push(DisplayItem::PopFixed);
        } else if self.sticky.is_some() {
            out.push(DisplayItem::PopSticky);
        }
        for (clip, _) in self.scrolls.iter().flatten().rev() {
            out.push(DisplayItem::PopScroll);
            if clip.is_some() {
                out.push(DisplayItem::PopClip);
            }
        }
    }
}

pub(crate) fn contains(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

pub(crate) fn colors(c: ScrollbarColor) -> (Color, Color) {
    match c {
        ScrollbarColor::Auto => (DEFAULT_THUMB, Color::TRANSPARENT),
        ScrollbarColor::Colors { thumb, track } => (thumb, track),
    }
}

pub(crate) fn left_gutter(style: &lode_css::ComputedStyle) -> bool {
    style.direction == lode_css::Direction::Rtl && lode_layout::scrollbar_gutter(style).0 > 0.0
}

pub(crate) fn top_gutter(style: &lode_css::ComputedStyle) -> bool {
    style.direction == lode_css::Direction::Rtl && lode_layout::scrollbar_gutters(style)[2] > 0.0
}

/// Where a bar goes: its box's padding box, the clip around it and the box's scroll state.
pub(crate) struct Place {
    pub left: bool,
    pub top: bool,
    pub owner: Option<NodeId>,
    pub port: Rect,
    pub clip: Option<Rect>,
    pub thickness: f32,
    pub colors: (Color, Color),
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
            x: if at.left {
                port.x
            } else {
                port.x + port.width - thickness
            },
            y: port.y + if at.top { corner } else { 0. },
            width: thickness,
            height: port.height - corner,
        }
    } else {
        Rect {
            x: port.x + if at.left { corner } else { 0.0 },
            y: if at.top {
                port.y
            } else {
                port.y + port.height - thickness
            },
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
        sticky: None,
        fixed: false,
        viewport: None,
        scrolls: Default::default(),
    })
}

/// Whether nothing of `node`'s own box shows: it is not `visible`, or it or an ancestor has
/// `opacity: 0`. Bars are painted after the page, outside the groups that would hide them.
pub(crate) fn unseen(
    doc: &lode_dom::Document,
    styles: &lode_css::StyledDocument,
    node: NodeId,
) -> bool {
    styles
        .get(node)
        .is_some_and(|s| s.visibility != lode_css::Visibility::Visible)
        || std::iter::once(node)
            .chain(doc.flat_ancestors(node))
            .any(|n| styles.get(n).is_some_and(|s| s.opacity <= 0.0))
}

fn moved(r: Rect, x: f32, y: f32) -> Rect {
    Rect {
        x: r.x + x,
        y: r.y + y,
        ..r
    }
}

pub(crate) fn thickness_of(w: ScrollbarWidth) -> Option<f32> {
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

impl Page {
    /// The scrollbars for the current layout, offsets and `scroll_y`.
    fn compute_bars(&self, scroll_y: f32) -> Vec<Bar> {
        let mut bars = Vec::new();
        if !self.bar_env.on {
            return bars;
        }
        let frames: &NodeMap<ScrollFrame> = &self.frames;
        for node in self.scroll_order.iter().take(MAX_SCROLLBAR_BOXES) {
            let (Some(c), Some(f), Some(style)) = (
                self.scrollers.get(node),
                frames.get(node),
                self.styles.get(*node),
            ) else {
                continue;
            };
            let Some(thickness) = thickness_of(style.scrollbar_width) else {
                continue;
            };
            if f.transformed || unseen(&self.document, &self.styles, *node) {
                continue;
            }
            let show_y = c.user_y && (c.always_y || c.max_y() > 0.0);
            let show_x = c.user_x && (c.always_x || c.max_x() > 0.0);
            let (ox, oy) = self.offset(*node);
            let at = Place {
                owner: Some(*node),
                port: f.port,
                clip: f.clip,
                thickness,
                left: crate::scrollbar::left_gutter(style),
                top: crate::scrollbar::top_gutter(style),
                colors: colors(style.scrollbar_color),
            };
            let (sticky, fixed) = (self.sticky_of(*node), self.in_fixed(*node));
            // In scroll layers, the bars are painted in their groups.
            let (scrolls, clip) = match (sticky, fixed) {
                (None, false) => self
                    .bar_scrolls(*node)
                    .unwrap_or((Default::default(), f.clip)),
                _ => (Default::default(), f.clip),
            };
            let at = Place { clip, ..at };
            let with = |b: Bar| Bar {
                sticky,
                fixed,
                scrolls,
                ..b
            };
            if show_y {
                bars.extend(make_bar(&at, true, show_x, oy, c.max_y()).map(with));
            }
            if show_x {
                bars.extend(make_bar(&at, false, show_y, ox, c.max_x()).map(with));
            }
        }
        // The viewport, on top of everything.
        let (vw, vh) = self.bar_env.viewport;
        let doc_h = self.layout.document_height;
        let root_style = self
            .document
            .document_element()
            .and_then(|r| self.styles.get(r));
        let user = self.user_scrolls();
        let max_x = if user.0 { self.max_scroll_x() } else { 0. };
        let show_y = user.1 && doc_h > vh;
        if (show_y || max_x > 0.)
            && let Some(style) = root_style
            && let Some(thickness) = thickness_of(style.scrollbar_width)
        {
            let at = Place {
                owner: None,
                port: Rect {
                    x: self.scroll_x,
                    y: scroll_y,
                    width: vw,
                    height: vh,
                },
                clip: None,
                thickness,
                left: crate::scrollbar::left_gutter(style),
                top: crate::scrollbar::top_gutter(style),
                colors: colors(style.scrollbar_color),
            };
            let on_viewport = |b: Bar| Bar {
                viewport: Some((self.scroll_x, scroll_y)),
                ..b
            };
            if max_x > 0. {
                bars.extend(make_bar(&at, false, show_y, self.scroll_x, max_x).map(on_viewport));
            }
            if show_y {
                bars.extend(make_bar(&at, true, max_x > 0., scroll_y, doc_h - vh).map(on_viewport));
            }
        }
        bars
    }

    /// Replaces the bars (the trailing `bar_items` of the display list) with the ones for
    /// `scroll_y`. The culling index is not rebuilt.
    pub(crate) fn set_bars(&mut self, scroll_y: f32) {
        let keep = self.display_list.items.len().saturating_sub(self.bar_items);
        self.bars = self.compute_bars(scroll_y);
        if self.bar_items == 0 && self.bars.is_empty() {
            return;
        }
        let list = std::sync::Arc::make_mut(&mut self.display_list);
        list.items.truncate(keep);
        for b in &self.bars {
            b.items(&mut list.items);
        }
        self.bar_items = list.items.len() - keep;
    }

    /// The viewport scrolled: moves the viewport bar (a no-op without scrollbars, and when the
    /// bars are the same, as the boxes' bars are: the list then stays as it is).
    pub(crate) fn scrolled_bars(&mut self, scroll_y: f32) {
        if !self.bar_env.on || self.compute_bars(scroll_y) == self.bars {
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
    /// The scrollbars shown now, container bars in tree order and the viewport's last (the
    /// topmost), in viewport CSS px. Empty unless [`crate::EngineConfig::show_scrollbars`] is on.
    pub fn scrollbars(&self) -> Vec<ScrollbarInfo> {
        let Some(page) = self.page.as_ref() else {
            return Vec::new();
        };
        let sy = self.scroll_y;
        page.bars
            .iter()
            .map(|b| {
                let (mx, my) = b.moved();
                let dy = sy - b.shift(sy) + my;
                let shift = |r: Rect| Rect {
                    x: r.x - mx - if b.fixed { 0. } else { page.scroll_x },
                    y: r.y - dy,
                    ..r
                };
                ScrollbarInfo {
                    owner: b.owner.map(NodeHandle::of),
                    vertical: b.vertical,
                    track: shift(b.track),
                    thumb: shift(b.thumb),
                }
            })
            .collect()
    }

    /// The topmost bar under the viewport point, with the pointer's position along its axis in
    /// the bar's document coordinates. The page's bars come first (they paint above every
    /// frame's); a frame's bars are then tried from the outermost frame inward, since a frame's
    /// own bars paint above its content (nested frames included).
    fn bar_at(&self, x: f32, y: f32) -> Option<(BarHit, f32)> {
        let page = self.page.as_ref()?;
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
        if !page.bars.is_empty() {
            let under = self
                .locate(x, y)
                .map(|(n, _, _)| page.container_chain(n, false));
            // The point in the bar's coordinates: below a sticky box's shift, and where the
            // scroll layers it is in are not scrolled.
            let at = |b: &Bar| dy - b.shift(self.scroll_y) + b.moved().1;
            let across = |b: &Bar| dx + b.moved().0 + if b.fixed { 0. } else { page.scroll_x };
            let found = page.bars.iter().rev().find(|b| {
                if !contains(b.track, across(b), at(b)) {
                    return false;
                }
                if let Some(owner) = b.owner {
                    if !b.clip.is_none_or(|c| contains(c, across(b), at(b))) {
                        return false;
                    }
                    // Only where the container's content is what is visible under the point.
                    if !under.as_ref().is_some_and(|chain| chain.contains(&owner)) {
                        return false;
                    }
                }
                true
            });
            if let Some(b) = found {
                let hit = BarHit {
                    path: Vec::new(),
                    owner: b.owner,
                    vertical: b.vertical,
                };
                let pos = if b.vertical { at(b) } else { across(b) };
                return Some((hit, pos));
            }
        }
        let (element, local, _) = self.locate(x, y)?;
        page.subframes.bar_at(element, local)
    }

    fn bar_by_key(&self, hit: &BarHit) -> Option<Bar> {
        let page = self.page.as_ref()?;
        if hit.path.is_empty() {
            page.bars
                .iter()
                .find(|b| b.owner == hit.owner && b.vertical == hit.vertical)
                .copied()
        } else {
            page.subframes.frame_bar(hit)
        }
    }

    /// Scrolls the bar's box to `offset` on its axis.
    fn scroll_bar_to(&mut self, hit: &BarHit, offset: f32) {
        if hit.path.is_empty() {
            match hit.owner {
                None if !hit.vertical => {
                    self.scroll_viewport_by_kind(offset - self.scroll_x(), 0., true)
                }
                None => self.scroll_page_by_relative(offset - self.scroll_y),
                Some(n) => {
                    let Some(page) = self.page.as_mut() else {
                        return;
                    };
                    let before = page.offset(n);
                    let to = if hit.vertical {
                        (before.0, offset)
                    } else {
                        (offset, before.1)
                    };
                    if page
                        .set_offset_relative(n, to)
                        .is_some_and(|now| now != before)
                    {
                        self.offsets_changed();
                    }
                }
            }
            return;
        }
        // A frame's own scroll (its display list, and the page's copy of it, change).
        let changed = self
            .page
            .as_mut()
            .is_some_and(|page| page.subframes.scroll_bar_to(hit, offset));
        if changed {
            self.offsets_changed();
        }
    }

    /// A press on the bar at `(x, y)`; `true` when one is there (the press is then consumed).
    /// A primary press starts a drag on the thumb or pages on the track.
    pub(crate) fn scrollbar_press(&mut self, x: f32, y: f32, primary: bool) -> bool {
        let Some((hit, p)) = self.bar_at(x, y) else {
            return false;
        };
        let Some(bar) = self.bar_by_key(&hit) else {
            return false;
        };
        if !primary {
            return true;
        }
        let rel = p - bar.axis_start();
        let start = bar.thumb_rel();
        if rel >= start && rel < start + bar.thumb_len() {
            self.pointer.bar_drag = Some(BarDrag {
                hit,
                grab: rel - start,
                rel,
                press: if bar.vertical { y } else { x },
            });
        } else {
            let dir = if rel < start { -1.0 } else { 1.0 };
            self.scroll_bar_to(&hit, bar.offset + dir * bar.page);
        }
        true
    }

    /// Whether a thumb drag is in progress.
    pub(crate) fn scrollbar_dragging(&self) -> bool {
        self.pointer.bar_drag.is_some()
    }

    /// The pointer moved to `(x, y)` during a thumb drag. The bar stays put in the viewport, so
    /// its movement tracks the pointer's even when the pointer leaves the frame.
    pub(crate) fn scrollbar_drag(&mut self, x: f32, y: f32) {
        let Some(drag) = self.pointer.bar_drag.as_ref() else {
            return;
        };
        if !(x.is_finite() && y.is_finite()) {
            return;
        }
        let hit = drag.hit.clone();
        let Some(bar) = self.bar_by_key(&hit) else {
            self.pointer.bar_drag = None;
            return;
        };
        let now = if bar.vertical { y } else { x };
        let rel = drag.rel + (now - drag.press) - drag.grab;
        self.scroll_bar_to(&hit, bar.offset_at_rel(rel));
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
            left: false,
            top: false,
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
