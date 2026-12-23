//! A page as the compositor sees it: a display list, its layers and the tiles they are cut into.
//!
//! Tiles are rasterized on the CPU with `lode-paint` (tiny-skia stays the one rasterizer, D13),
//! premultiplied, and uploaded once; the GPU only places them. A [`Scene`] is immutable and
//! `Send + Sync`, so the main thread can rasterize tiles for it while the compositor thread
//! composites the tiles it already has.

use crate::plan::{self, Layer, LayerKind, Mode, Plan};
use lode_paint::{DisplayIndex, DisplayList, Image, RasterScope};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The side of a document tile in device pixels.
pub const TILE_SIZE: u32 = 256;

/// The largest viewport side the compositor paints (the rasterizer's own limit, less the
/// margin painted around it).
pub const MAX_VIEWPORT: u32 = 16384 - 2 * RASTER_MARGIN;

/// Device pixels painted around every tile and viewport layer and then dropped (see
/// [`Scene::reference_frame`]).
pub const RASTER_MARGIN: u32 = 16;

/// A half-open rectangle `(x0, y0, x1, y1)` of a layer's surface in device px.
pub type DeviceRect = (i64, i64, i64, i64);

/// Vertical offsets (device px) that a compositor scrolled scroll layers to, by container
/// element, in place of the offsets the list was painted with.
pub type BoxScroll = std::collections::HashMap<lode_dom::NodeId, (i32, i32)>;

/// A tile of one layer. For a [`LayerKind::Document`] layer `col` and `row` count
/// [`TILE_SIZE`] steps from the document origin in device pixels; for a
/// [`LayerKind::Viewport`] layer and a live layer ([`Layer::live`]) they count them from the
/// viewport's top-left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    /// The layer, an index into [`Plan::layers`].
    pub layer: u16,
    /// The tile column.
    pub col: i32,
    /// The tile row.
    pub row: i32,
    /// For a live layer, the vertical scroll offset (device px) it was painted for; 0 for the
    /// others, whose tiles hold at every offset.
    pub at: i32,
}

/// The part of the page shown: its size and scroll offset, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    /// Width in device pixels (clamped to `1..=MAX_VIEWPORT` where used).
    pub width: u32,
    /// Height in device pixels (clamped to `1..=MAX_VIEWPORT` where used).
    pub height: u32,
    /// Horizontal scroll offset in device pixels.
    pub scroll_x: i32,
    /// Vertical scroll offset in device pixels.
    pub scroll_y: i32,
}

impl Viewport {
    pub(crate) fn clamped(self) -> Viewport {
        Viewport {
            width: self.width.clamp(1, MAX_VIEWPORT),
            height: self.height.clamp(1, MAX_VIEWPORT),
            ..self
        }
    }
}

/// A rasterized tile, ready to upload.
#[derive(Debug)]
pub struct RasteredTile {
    /// The scene it was painted for ([`Scene::generation`]).
    pub generation: u64,
    /// Which tile it is.
    pub key: TileKey,
    /// For a viewport layer, the viewport size it was painted for.
    pub viewport: Option<(u32, u32)>,
    /// Premultiplied RGBA, [`TILE_SIZE`] square (a viewport tile at the right or bottom edge
    /// is smaller).
    pub image: Image,
}

static GENERATION: AtomicU64 = AtomicU64::new(1);

/// One display list, planned into layers, at one device scale.
#[derive(Debug)]
pub struct Scene {
    motion: Vec<(usize, lode_paint::MotionLayer)>,
    list: Arc<DisplayList>,
    index: DisplayIndex,
    scale: f32,
    plan: Plan,
    /// The scroll offset (device px) the list was built for: what a main-thread plan, and a
    /// thumb layer, are painted at.
    painted_scroll: (i32, i32),
    scroll_dependent: bool,
    /// The scrollbar thumb: the list's last items, and how far it moves per px of scroll.
    thumb: Option<(usize, f32)>,
    /// The device-pixel columns the thumb's items cover (its layer's tiles are only these).
    thumb_columns: Option<(i64, i64)>,
    /// For each layer, the device-pixel rectangle `(x0, y0, x1, y1)` (half-open, in the layer's
    /// painting space) its items paint in when that is known for a sticky or scroll layer: its
    /// tiles are only those. `None` for the other layers.
    bounds: Vec<Option<DeviceRect>>,
    /// For each scroll layer, the device-pixel rectangles it is cut to (its scrollport and
    /// the clips around it), each with how many of the boxes around the layer
    /// ([`Layer::scrolls`]) it moves with: 0 for one in the document. `None` for the other
    /// layers.
    clips: Vec<Option<Vec<(usize, DeviceRect)>>>,
    /// For each scroll layer, the device rectangles (document px) in its clip where a document
    /// layer above it may paint: a wheel there is not the layer's. `None` when that is not
    /// known (anywhere). Measured on the first wheel over a scroll layer (on the compositor
    /// thread).
    covers: std::sync::OnceLock<Vec<Option<Vec<DeviceRect>>>>,
    /// For each scroll layer, the device rectangles (in its unscrolled content) where its items
    /// may paint; `None` when that is not known (anywhere). Measured on the first wheel over a
    /// scroll layer inside another, for the outer box's layers above the inner one.
    paints: std::sync::OnceLock<Vec<Option<Vec<DeviceRect>>>>,
    generation: u64,
}

/// Split isolated top-level document groups into reusable untransformed tiles.
/// Bigger or interdependent groups keep the original CPU paint stream.
impl Scene {
    pub fn with_motion(mut self, candidates: Vec<lode_paint::MotionLayer>) -> Self {
        // A layer that moves would change what is behind a backdrop painted into a tile.
        if !self.threaded()
            || !self.motion.is_empty()
            || self.plan.layers.iter().any(|l| !l.backdrop.is_empty())
        {
            return self;
        }
        let mut budget = 64;
        // Process in reverse paint order so inserted layers do not invalidate
        // the indices of earlier groups. The final layer numbering is derived below.
        let mut accepted: Vec<(lode_paint::MotionLayer, _)> = Vec::new();
        for c in candidates.into_iter().rev().take(32) {
            if self.plan.layers.len() + 2 > plan::MAX_LAYERS {
                break;
            }
            if c.outer.start > c.inner.start || c.inner.end > c.outer.end || c.inner.is_empty() {
                continue;
            }
            // Nested motion groups cannot be flattened independently. Keep
            // the inner transform in the raster of its promoted ancestor.
            if accepted.iter().any(|(other, _)| {
                other.outer.start < c.outer.end && c.outer.start < other.outer.end
            }) {
                continue;
            }
            let Some(i) = self.plan.layers.iter().position(|l| {
                l.kind == LayerKind::Document
                    && l.opens.is_empty()
                    && l.items.start <= c.outer.start
                    && l.items.end >= c.outer.end
            }) else {
                continue;
            };
            let Some(items) = self.list.items.get(c.inner.clone()) else {
                continue;
            };
            if items.iter().any(|d| {
                matches!(
                    d,
                    lode_paint::DisplayItem::PushFixed | lode_paint::DisplayItem::PushSticky { .. }
                )
            }) {
                continue;
            }
            let Some(bounds) = lode_paint::paint_bounds(items) else {
                continue;
            };
            let rect = self.device_rect(bounds);
            let (x, y, r, b) = rect;
            if x >= r || y >= b || [x, y, r, b].iter().any(|v| v.unsigned_abs() > 16_777_216) {
                continue;
            }
            let tile = i64::from(TILE_SIZE);
            let cost = ((r - 1).div_euclid(tile) - x.div_euclid(tile) + 1)
                * ((b - 1).div_euclid(tile) - y.div_euclid(tile) + 1);
            if cost > budget {
                continue;
            }
            budget -= cost;
            let range = self.plan.layers[i].items.clone();
            self.plan.layers[i].items.end = c.outer.start;
            let layer = |items| Layer {
                kind: LayerKind::Document,
                items,
                background: false,
                opens: vec![],
                backdrop: vec![],
                scrolls: Vec::new(),
                stickies: Vec::new(),
                live: false,
            };
            self.plan.layers.insert(i + 1, layer(c.inner.clone()));
            if c.outer.end < range.end {
                self.plan
                    .layers
                    .insert(i + 2, layer(c.outer.end..range.end));
            }
            accepted.push((c, rect));
        }
        if !accepted.is_empty() {
            self.bounds = self.layer_bounds();
            // Scroll layers after the new ones moved up the plan.
            self.clips = self.layer_clips();
            self.covers = std::sync::OnceLock::new();
            self.paints = std::sync::OnceLock::new();
            for (c, bounds) in accepted {
                if let Some(i) = self.plan.layers.iter().position(|l| l.items == c.inner) {
                    self.bounds[i] = Some(bounds);
                    self.motion.push((i, c));
                }
            }
        }
        self
    }
    /// Whether this scene can change while its owner is busy.
    pub fn animating(&self, at: std::time::Instant) -> bool {
        self.motion.iter().any(|(_, c)| c.motion.advancing(at))
    }
    pub fn motion_layers(&self) -> usize {
        self.motion.len()
    }
    // Return matrix and opacity in viewport device pixels, including a
    // scale-adjusted translation around the border box's transform origin.
    pub(crate) fn placement(
        &self,
        i: usize,
        at: std::time::Instant,
        vp: Viewport,
    ) -> ([f32; 7], [[f32; 4]; 6]) {
        let mut rows = [[0.; 4]; 6];
        for (i, r) in rows.iter_mut().enumerate() {
            r[i % 3] = 1.;
        }
        let mut value = [1., 0., 0., 1., 0., 0., 1.];
        if let Some((_, layer)) = self.motion.iter().find(|(n, _)| *n == i) {
            let (mut alpha, functions, filters) = layer.motion.sample_with_filters(at);
            for (dst, f) in rows.chunks_exact_mut(3).zip(filters) {
                if let Some((matrix, a)) = lode_paint::filter_matrix(f) {
                    dst.copy_from_slice(&matrix);
                    alpha *= a;
                }
            }
            if let Some(m) =
                lode_paint::transform::layer_matrix(&functions, &layer.motion.origin, layer.rect)
            {
                let [a, b, c, d, tx, ty] = m.to_f32();
                let x = vp.scroll_x as f32;
                let y = vp.scroll_y as f32;
                value = [
                    a,
                    b,
                    c,
                    d,
                    tx * self.scale + (a - 1.) * x + c * y,
                    ty * self.scale + b * x + (d - 1.) * y,
                    alpha,
                ];
                if value.iter().any(|n| !n.is_finite()) {
                    return ([0.; 7], rows);
                }
            } else {
                value[6] = 0.;
            }
        }
        (value, rows)
    }
}
impl Scene {
    /// Plans `list` for `scale` device pixels per CSS px. `scroll_dependent` says the list
    /// was built for one scroll offset (sticky boxes), `scroll` is that offset in device
    /// pixels: a scene that must be painted on the main thread shows the page at it.
    pub fn new(
        list: Arc<DisplayList>,
        scale: f32,
        scroll_dependent: bool,
        scroll: (i32, i32),
    ) -> Scene {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let index = DisplayIndex::build(&list);
        let plan = plan::plan_at(&list, scroll_dependent, scale);
        let mut scene = Scene {
            motion: Vec::new(),
            list,
            index,
            scale,
            plan,
            painted_scroll: scroll,
            scroll_dependent,
            thumb: None,
            thumb_columns: None,
            bounds: Vec::new(),
            clips: Vec::new(),
            covers: std::sync::OnceLock::new(),
            paints: std::sync::OnceLock::new(),
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
        };
        scene.bounds = scene.layer_bounds();
        scene.clips = scene.layer_clips();
        scene
    }

    /// See [`Scene::covers`]. Each document layer's items are measured once, against the
    /// clips of the scroll layers below it: O(items) for the scene, plus the rectangles found.
    fn layer_covers(&self) -> Vec<Option<Vec<DeviceRect>>> {
        let n = self.plan.layers.len();
        let mut covers: Vec<Option<Vec<DeviceRect>>> = vec![Some(Vec::new()); n];
        // Where each scroll layer can be: within the clips in the document.
        let clips: Vec<(usize, DeviceRect)> = (0..n)
            .filter_map(|i| Some((i, self.document_clip(i)?)))
            .collect();
        if clips.is_empty() {
            return covers;
        }
        let meet = |a: DeviceRect, b: DeviceRect| a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3;
        for (j, l) in self.plan.layers.iter().enumerate() {
            let below: Vec<(usize, DeviceRect)> =
                clips.iter().copied().filter(|&(i, _)| i < j).collect();
            if l.kind != LayerKind::Document || below.is_empty() {
                continue;
            }
            let s = self.scale;
            let area = below.iter().fold(
                lode_paint::DamageRect {
                    left: f32::INFINITY,
                    top: f32::INFINITY,
                    right: f32::NEG_INFINITY,
                    bottom: f32::NEG_INFINITY,
                },
                |a, &(_, (x0, y0, x1, y1))| lode_paint::DamageRect {
                    left: a.left.min(x0 as f32 / s),
                    top: a.top.min(y0 as f32 / s),
                    right: a.right.max(x1 as f32 / s),
                    bottom: a.bottom.max(y1 as f32 / s),
                },
            );
            let rects = self
                .whole_items(l)
                .and_then(|items| lode_paint::paint_rects_in(&items, area));
            for &(i, clip) in &below {
                covers[i] = match (covers[i].take(), &rects) {
                    (Some(mut out), Some(rects)) => {
                        out.extend(
                            rects
                                .iter()
                                .map(|&r| self.device_rect(r))
                                .filter(|&r| meet(r, clip)),
                        );
                        Some(out)
                    }
                    _ => None,
                };
            }
        }
        covers
    }

    /// See [`Scene::paints`].
    fn layer_paints(&self) -> Vec<Option<Vec<DeviceRect>>> {
        let all = lode_paint::DamageRect {
            left: f32::NEG_INFINITY,
            top: f32::NEG_INFINITY,
            right: f32::INFINITY,
            bottom: f32::INFINITY,
        };
        self.plan
            .layers
            .iter()
            .map(|l| {
                if l.kind != LayerKind::Scroll {
                    return None;
                }
                let items = self.whole_items(l)?;
                let rects = lode_paint::paint_rects_in(&items, all)?;
                Some(rects.into_iter().map(|r| self.device_rect(r)).collect())
            })
            .collect()
    }

    /// See [`Scene::bounds`]: sticky and scroll layers are usually a small part of the page.
    fn layer_bounds(&self) -> Vec<Option<DeviceRect>> {
        self.plan
            .layers
            .iter()
            .map(|l| {
                let items = match l.kind {
                    LayerKind::Sticky => l.items.clone(),
                    // Whole with the clips it starts and ends in (a part of a box's content
                    // around an inner box's).
                    LayerKind::Scroll => {
                        let r = lode_paint::paint_bounds(&self.whole_items(l)?)?;
                        return Some(self.device_rect(r));
                    }
                    // A fixed group's content, in the viewport (for hit testing wheels).
                    LayerKind::Viewport if self.plan.mode == Mode::Threaded => {
                        l.items.start + 1..l.items.end.saturating_sub(1)
                    }
                    _ => return None,
                };
                let r = lode_paint::paint_bounds(self.list.items.get(items)?)?;
                Some(self.device_rect(r))
            })
            .collect()
    }

    /// See [`Scene::clips`]: the scrollports of the boxes and the rectangle clips the plan
    /// found around the layer, with their edges on whole device pixels.
    fn layer_clips(&self) -> Vec<Option<Vec<(usize, DeviceRect)>>> {
        let round = |v: f32| (v as f64 * self.scale as f64).round() as i64;
        let of = |r: &lode_layout::Rect| {
            if !(r.x.is_finite() && r.y.is_finite() && r.width >= 0.0 && r.height >= 0.0) {
                return (0, 0, 0, 0);
            }
            (
                round(r.x),
                round(r.y),
                round(r.x + r.width),
                round(r.y + r.height),
            )
        };
        self.plan
            .layers
            .iter()
            .enumerate()
            .map(|(i, l)| {
                self.scroll_layer(i)?;
                let depth = |j: usize| l.scrolls.iter().filter(|&&c| c < j).count();
                let mut parts = Vec::new();
                for (k, &j) in l.scrolls.iter().enumerate() {
                    if let Some(lode_paint::DisplayItem::PushScroll { scroll }) =
                        self.list.items.get(j)
                    {
                        parts.push((k, of(&scroll.port)));
                    }
                }
                for &j in self.around(l) {
                    match self.list.items.get(j) {
                        Some(lode_paint::DisplayItem::PushClip { rect }) => {
                            parts.push((depth(j), of(rect)))
                        }
                        // A rounded box: its mask cuts the corners.
                        Some(lode_paint::DisplayItem::PushClipPath { shape, .. }) => {
                            if let lode_paint::ClipShape::Rect { rect, .. } = &**shape {
                                parts.push((depth(j), of(rect)));
                            }
                        }
                        _ => {}
                    }
                }
                Some(parts)
            })
            .collect()
    }

    /// The groups open around scroll layer `l`'s own scroll group (outermost first): the
    /// clips it is cut to and the scroll groups of the boxes around it. The rest of
    /// [`Layer::opens`] are inside its box, and painted with it.
    fn around<'a>(&self, l: &'a Layer) -> &'a [usize] {
        match l.scrolls.last() {
            Some(&own) => &l.opens[..l.opens.partition_point(|&j| j < own)],
            None => &l.opens,
        }
    }

    /// The scroll layer whose clip holds the viewport point `(x, y)` (device px, the page
    /// scrolled to `scroll`, the scroll layers at `boxes`): the topmost, unless a fixed or
    /// sticky layer, or document content ([`Scene::covers`]), above it may paint there (then
    /// `None`, as where there is no scroll layer). A layer of an outer box's content above an
    /// inner box's takes the point only where it paints.
    pub fn scroll_layer_at(
        &self,
        x: i32,
        y: i32,
        scroll: (i32, i32),
        boxes: &BoxScroll,
    ) -> Option<usize> {
        if !self.threaded() {
            return None;
        }
        let (x, y) = (x as i64, y as i64);
        let (px, py) = (x + scroll.0 as i64, y + scroll.1 as i64);
        let inside = |(x0, y0, x1, y1): DeviceRect, x: i64, y: i64| {
            (x0..x1).contains(&x) && (y0..y1).contains(&y)
        };
        let layers = &self.plan.layers;
        for (i, l) in layers.iter().enumerate().rev() {
            let bounds = self.bounds.get(i).copied().flatten();
            match l.kind {
                LayerKind::Scroll => {
                    if !self
                        .scroll_clip_at(i, boxes)
                        .is_some_and(|c| inside(c, px, py))
                    {
                        continue;
                    }
                    // A box inside this one, below, under the point: this layer takes the
                    // point only where it paints.
                    // (By the boxes: one box's content can be in several scroll groups, its
                    // runs and the bars of the boxes inside it.)
                    let nodes = |l: &Layer| {
                        l.scrolls
                            .iter()
                            .map(|&j| self.scroll_item(j).map(|s| s.node))
                            .collect::<Vec<_>>()
                    };
                    let own = nodes(l);
                    let inner_below = layers[..i].iter().enumerate().any(|(k, b)| {
                        b.scrolls.len() > l.scrolls.len()
                            && nodes(b).starts_with(&own)
                            && self
                                .scroll_clip_at(k, boxes)
                                .is_some_and(|c| inside(c, px, py))
                    });
                    if inner_below {
                        let (dx, dy) = self.layer_offset(i, scroll.1, boxes);
                        let (cx, cy) = (px - dx as i64, py - dy as i64);
                        let paints = self.paints.get_or_init(|| self.layer_paints());
                        let paints_here = match paints.get(i) {
                            Some(Some(rects)) => rects.iter().any(|&r| inside(r, cx, cy)),
                            _ => true,
                        };
                        if !paints_here {
                            continue;
                        }
                    }
                    // Document content painted over the box (a menu, its bar) takes the
                    // wheel as if there were no layer.
                    let covers = self.covers.get_or_init(|| self.layer_covers());
                    let covered = match covers.get(i) {
                        Some(Some(rects)) => rects.iter().any(|&r| inside(r, px, py)),
                        _ => true,
                    };
                    return (!covered).then_some(i);
                }
                // Unknown bounds may be anywhere.
                LayerKind::Viewport => {
                    if bounds.is_none_or(|b| inside(b, x, y)) {
                        return None;
                    }
                }
                LayerKind::Sticky => {
                    let dy = self.layer_shift(i, scroll.1) as i64;
                    if bounds.is_none_or(|b| inside(b, px, py - dy)) {
                        return None;
                    }
                }
                LayerKind::Document | LayerKind::Thumb => {}
            }
        }
        None
    }

    /// The container of scroll layer `layer` (its group's push item), `None` for another
    /// layer.
    pub fn scroll_layer(&self, layer: usize) -> Option<&lode_paint::ScrollLayer> {
        let l = self.plan.layers.get(layer)?;
        if l.kind != LayerKind::Scroll {
            return None;
        }
        self.scroll_item(*l.scrolls.last()?)
    }

    /// The containers that move scroll layer `layer`, outermost first: the boxes it is inside,
    /// then its own. Empty for another layer.
    pub fn scroll_chain(&self, layer: usize) -> Vec<lode_paint::ScrollLayer> {
        match self.plan.layers.get(layer) {
            Some(l) if l.kind == LayerKind::Scroll => l
                .scrolls
                .iter()
                .filter_map(|&j| self.scroll_item(j).copied())
                .collect(),
            _ => Vec::new(),
        }
    }

    fn scroll_item(&self, i: usize) -> Option<&lode_paint::ScrollLayer> {
        match self.list.items.get(i) {
            Some(lode_paint::DisplayItem::PushScroll { scroll }) => Some(scroll),
            _ => None,
        }
    }

    /// The document device-pixel rectangle `(x0, y0, x1, y1)` scroll layer `layer` is cut to
    /// with the boxes at the offsets the list was painted with
    /// ([`scroll_clip_at`](Self::scroll_clip_at)). `None` for another layer.
    pub fn scroll_clip(&self, layer: usize) -> Option<DeviceRect> {
        self.scroll_clip_at(layer, &BoxScroll::new())
    }

    /// The document device-pixel rectangle `(x0, y0, x1, y1)` scroll layer `layer` is cut to
    /// with the boxes at `boxes`: its scrollport within the clips around it, each moved by the
    /// boxes it is inside. `None` for another layer.
    pub fn scroll_clip_at(&self, layer: usize, boxes: &BoxScroll) -> Option<DeviceRect> {
        let parts = self.clips.get(layer)?.as_ref()?;
        let moved = self.chain_moves(layer, boxes);
        Some(meet_all(parts.iter().map(|&(depth, r)| {
            let (dx, dy) = moved.get(depth).copied().unwrap_or((0, 0));
            (
                r.0 - dx as i64,
                r.1 - dy as i64,
                r.2 - dx as i64,
                r.3 - dy as i64,
            )
        })))
    }

    /// The part of [`scroll_clip`](Self::scroll_clip) that does not move with any box: where
    /// scroll layer `layer` can be. `None` for another layer.
    fn document_clip(&self, layer: usize) -> Option<DeviceRect> {
        let parts = self.clips.get(layer)?.as_ref()?;
        Some(meet_all(
            parts.iter().filter(|&&(d, _)| d == 0).map(|&(_, r)| r),
        ))
    }

    /// How far the content inside the first `k` boxes of scroll layer `layer`'s
    /// [`scroll_chain`](Self::scroll_chain) is moved up and left, for each `k` from 0 to the
    /// chain's length (device px, the boxes at `boxes`).
    fn chain_moves(&self, layer: usize, boxes: &BoxScroll) -> Vec<(i32, i32)> {
        let mut at = (0i32, 0i32);
        let mut out = vec![at];
        for s in self.scroll_chain(layer) {
            let (x, y) = self.scroll_box_offset(&s, boxes);
            at = (at.0.saturating_add(x), at.1.saturating_add(y));
            out.push(at);
        }
        out
    }

    /// The offset `(x, y)` (device px) scroll layer `layer` is drawn at within its own box:
    /// what `boxes` has for its container, else what the list was painted with. `(0, 0)` for
    /// another layer.
    pub fn box_offset(&self, layer: usize, boxes: &BoxScroll) -> (i32, i32) {
        self.scroll_layer(layer)
            .map_or((0, 0), |s| self.scroll_box_offset(s, boxes))
    }

    /// The offset `(x, y)` (device px) of the scroll layers of container `scroll`: what `boxes`
    /// has for it, else what the list was painted with.
    pub fn scroll_box_offset(
        &self,
        scroll: &lode_paint::ScrollLayer,
        boxes: &BoxScroll,
    ) -> (i32, i32) {
        match boxes.get(&scroll.node) {
            Some(&at) => at,
            None => {
                let (x, y) = lode_paint::scroll_offset(scroll);
                (self.device_px(x), self.device_px(y))
            }
        }
    }

    /// The greatest offset `(x, y)` (device px) of scroll layer `layer`'s container; `(0, 0)`
    /// for another layer.
    pub fn box_max(&self, layer: usize) -> (i32, i32) {
        self.scroll_layer(layer)
            .map_or((0, 0), |s| self.scroll_box_max(s))
    }

    /// The greatest offset `(x, y)` (device px) of container `scroll`.
    pub fn scroll_box_max(&self, s: &lode_paint::ScrollLayer) -> (i32, i32) {
        (
            self.device_px(s.max_x).max(0),
            self.device_px(s.max_y).max(0),
        )
    }

    /// CSS px in whole device pixels, as the rasterizer rounds a scroll group's offset.
    fn device_px(&self, v: f32) -> i32 {
        let v = if v.is_finite() { v } else { 0.0 };
        (v as f64 * self.scale as f64)
            .round()
            .clamp(i32::MIN as f64, i32::MAX as f64) as i32
    }

    /// How far layer `layer` is drawn right and down from where its tiles are, beyond the
    /// page's own scroll, for a viewport scrolled to `scroll_y` device px with scroll layers
    /// at `boxes`: [`layer_shift`](Self::layer_shift) down, and a scroll layer up and left by
    /// the offsets of its container and of the boxes it is inside.
    pub fn layer_offset(&self, layer: usize, scroll_y: i32, boxes: &BoxScroll) -> (i32, i32) {
        match self.scroll_layer(layer) {
            Some(own) => {
                let (x, y) = self
                    .chain_moves(layer, boxes)
                    .last()
                    .copied()
                    .unwrap_or((0, 0));
                let down = self.box_sticky_shift(layer, self.scroll_box_offset(own, boxes).1);
                (x.saturating_neg(), y.saturating_neg().saturating_add(down))
            }
            None => (0, self.layer_shift(layer, scroll_y)),
        }
    }

    /// How far down the sticky groups a scroll layer's content is in move it (device px), for
    /// its box scrolled to `box_y` device px: each group's shift for the box's offset less what
    /// the groups around it moved, by whole device pixels, as the rasterizer moves them (their
    /// scrollport is the box). 0 for a layer in no sticky group.
    fn box_sticky_shift(&self, layer: usize, box_y: i32) -> i32 {
        let Some(l) = self.plan.layers.get(layer) else {
            return 0;
        };
        let mut at = box_y as f32 / self.scale;
        let mut css = 0.0f32;
        for &j in &l.stickies {
            let Some(lode_paint::DisplayItem::PushSticky { shift }) = self.list.items.get(j) else {
                return 0;
            };
            let dy = lode_paint::sticky_shift_px(shift, at, self.scale);
            css += dy;
            at -= dy;
        }
        (css as f64 * self.scale as f64)
            .round()
            .clamp(i32::MIN as f64, i32::MAX as f64) as i32
    }

    /// A CSS px rectangle in device pixels, grown by two pixels on each side for anti-aliased
    /// edges; infinite sides saturate.
    fn device_rect(&self, r: lode_paint::DamageRect) -> DeviceRect {
        let lo = |v: f32| ((v as f64 * self.scale as f64).floor() as i64).saturating_sub(2);
        let hi = |v: f32| ((v as f64 * self.scale as f64).ceil() as i64).saturating_add(2);
        (lo(r.left), lo(r.top), hi(r.right), hi(r.bottom))
    }

    /// Makes the list's last `items` items, the page's scrollbar thumb (`PaintSnapshot::thumb`),
    /// a layer the compositor moves by `ratio` px per px of scroll, so the page still scrolls
    /// on the compositor. Nothing changes for a scroll-dependent scene, which is painted whole
    /// for its offset.
    pub fn with_thumb(mut self, items: usize, ratio: f32) -> Scene {
        if self.scroll_dependent || items == 0 || !ratio.is_finite() || ratio < 0.0 {
            return self;
        }
        self.motion.clear();
        self.plan = plan::plan_with_thumb_at(&self.list, items, self.scale);
        self.bounds = self.layer_bounds();
        self.clips = self.layer_clips();
        self.covers = std::sync::OnceLock::new();
        self.paints = std::sync::OnceLock::new();
        self.thumb = Some((items, ratio));
        let start = self.list.items.len().saturating_sub(items);
        let mut span: Option<(f32, f32)> = None;
        for item in &self.list.items[start..] {
            let r = match item {
                lode_paint::DisplayItem::RoundedRect { rect, .. }
                | lode_paint::DisplayItem::SolidRect { rect, .. } => rect,
                _ => continue,
            };
            let (a, b) = (r.x, r.x + r.width);
            span = Some(span.map_or((a, b), |(x0, x1)| (x0.min(a), x1.max(b))));
        }
        // Two pixels more on each side for the anti-aliased edge.
        self.thumb_columns = span
            .filter(|(a, b)| a.is_finite() && b.is_finite())
            .map(|(a, b)| {
                (
                    (a * self.scale).floor() as i64 - 2,
                    (b * self.scale).ceil() as i64 + 2,
                )
            });
        self
    }

    /// How far the thumb layer is drawn from where it was painted, for a viewport scrolled to
    /// `scroll_y` device px.
    pub fn thumb_shift(&self, scroll_y: i32) -> i32 {
        self.thumb_shift_from(scroll_y, self.painted_scroll.1)
    }

    /// [`thumb_shift`](Self::thumb_shift) for a thumb painted at `painted_y` device px (the
    /// tiles of an earlier scene's thumb with the same ratio).
    pub fn thumb_shift_from(&self, scroll_y: i32, painted_y: i32) -> i32 {
        let Some((_, ratio)) = self.thumb else {
            return 0;
        };
        let at = |y: i32| (y as f64 * ratio as f64).round() as i64;
        (at(scroll_y) - at(painted_y)).clamp(i32::MIN as i64, i32::MAX as i64) as i32
    }

    /// How far the thumb moves for a device pixel of scroll, when the scene has its scrollbar
    /// thumb as a layer of its own ([`with_thumb`](Self::with_thumb)).
    pub fn thumb_ratio(&self) -> Option<f32> {
        self.thumb.map(|(_, ratio)| ratio)
    }

    /// How far layer `layer` is drawn below where it was painted, for a viewport scrolled to
    /// `scroll_y` device px: the shift of a sticky layer's group (as the rasterizer rounds it),
    /// the thumb's move for the thumb layer, 0 for the others.
    pub fn layer_shift(&self, layer: usize, scroll_y: i32) -> i32 {
        let Some(l) = self.plan.layers.get(layer) else {
            return 0;
        };
        match l.kind {
            LayerKind::Thumb => self.thumb_shift(scroll_y),
            LayerKind::Sticky => {
                // Each group moves relative to the ones around it, by whole device pixels, as
                // the rasterizer moves them.
                let s = scroll_y as f32 / self.scale;
                let mut css = 0.0f32;
                for &j in &l.stickies {
                    let Some(lode_paint::DisplayItem::PushSticky { shift }) =
                        self.list.items.get(j)
                    else {
                        return 0;
                    };
                    css += lode_paint::sticky_shift_px(shift, s - css, self.scale);
                }
                (css as f64 * self.scale as f64)
                    .round()
                    .clamp(i32::MIN as f64, i32::MAX as f64) as i32
            }
            LayerKind::Document | LayerKind::Viewport | LayerKind::Scroll => 0,
        }
    }

    /// An empty white page: what a view with nothing to show (no page yet, or one waiting for
    /// its stylesheets) is drawn as.
    pub fn blank(scale: f32) -> Scene {
        let list = DisplayList {
            background: lode_css::Color::WHITE,
            items: Vec::new(),
        };
        Scene::new(Arc::new(list), scale, false, (0, 0))
    }

    /// The layers.
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Whether the compositor can scroll this scene by itself.
    pub fn threaded(&self) -> bool {
        self.plan.mode == Mode::Threaded
    }

    /// The scroll offset a main-thread scene was painted for (device px).
    pub fn painted_scroll(&self) -> (i32, i32) {
        self.painted_scroll
    }

    /// A number no other scene in this process has: tiles of an older scene are never shown.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Device pixels per CSS px.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The display list.
    pub fn list(&self) -> &DisplayList {
        &self.list
    }

    /// Whether this scene still shows `list` at `scale` scrolled to `scroll` (device px): the
    /// same list (not an equal one), and for a main-thread scene the same offset. An embedder
    /// keeps the scene, and its tiles, while this holds.
    pub fn shows(&self, list: &Arc<DisplayList>, scale: f32, scroll: (i32, i32)) -> bool {
        Arc::ptr_eq(&self.list, list)
            && self.scale == scale
            && (self.threaded() || self.painted_scroll == scroll)
    }

    /// [`shows`](Self::shows), and also true for another list that differs only in the thumb
    /// (`thumb` as given to [`with_thumb`](Self::with_thumb)): the view moved its scrollbar for
    /// a new offset, which this scene's thumb layer already follows. Compares the items, so it
    /// costs O(items) when the list is not the same one.
    pub fn shows_page(
        &self,
        list: &Arc<DisplayList>,
        scale: f32,
        scroll: (i32, i32),
        thumb: Option<(usize, f32)>,
    ) -> bool {
        if self.shows(list, scale, scroll) {
            return true;
        }
        let Some((items, _)) = self.thumb else {
            return false;
        };
        let (len, mine) = (list.items.len(), self.list.items.len());
        self.threaded()
            && self.thumb == thumb
            && self.scale == scale
            && len == mine
            && len >= items
            && list.background == self.list.background
            && list.items[..len - items] == self.list.items[..len - items]
    }

    /// What tiles of `old` this scene can show: for each of its layers, `None` when none of the
    /// old layer's tiles fit, else the device-pixel rectangles `(x0, y0, x1, y1)` (half-open) of
    /// the layer's surface whose tiles may differ (from [`lode_paint::damage`] of the two
    /// layers' items). Only layers of two compositor-scrolled scenes at the same scale and
    /// background, with layers of the same kinds, keep tiles; a fixed layer or the thumb (painted
    /// whole for the viewport) keeps them only when it did not change at all.
    pub fn damage_from(&self, old: &Scene) -> Vec<Option<Vec<DeviceRect>>> {
        let fits = self.threaded()
            && old.threaded()
            && self.scale == old.scale
            && self.list.background == old.list.background
            && self.plan.layers.len() == old.plan.layers.len();
        let mut damage = self
            .plan
            .layers
            .iter()
            .zip(&old.plan.layers)
            .map(|(new, was)| {
                let tiled = |k: LayerKind| {
                    matches!(
                        k,
                        LayerKind::Document | LayerKind::Sticky | LayerKind::Scroll
                    )
                };
                if !fits || new.kind != was.kind || new.background != was.background {
                    return None;
                }
                // A live layer shows what is below it too: its tiles stand in for the new
                // ones while they are painted.
                if new.live || was.live {
                    return (new.live && was.live)
                        .then(|| vec![(i64::MIN, i64::MIN, i64::MAX, i64::MAX)]);
                }
                let opens = |scene: &Scene, l: &Layer| {
                    l.opens
                        .iter()
                        .map(|&i| scene.list.items.get(i).cloned())
                        .collect::<Vec<_>>()
                };
                // A fixed layer or the thumb is painted whole for the viewport: its tiles fit
                // only when nothing about it changed (the thumb is painted at the scene's
                // offset).
                if !tiled(new.kind) {
                    let same = opens(self, new) == opens(old, was)
                        && self.list.items.get(new.items.clone())
                            == old.list.items.get(was.items.clone())
                        && (new.kind != LayerKind::Thumb
                            || (self.painted_scroll == old.painted_scroll
                                && self.thumb == old.thumb));
                    return same.then(Vec::new);
                }
                // A sticky layer keeps its tiles only while its group moves the same way.
                if new.kind == LayerKind::Sticky
                    && sticky_marker(&self.list, new) != sticky_marker(&old.list, was)
                {
                    return None;
                }
                // A scroll layer keeps its tiles at any offsets (they are of the unscrolled
                // content) while it is in the same containers with the same ports.
                if new.kind == LayerKind::Scroll {
                    let boxes = |scene: &Scene, l: &Layer| {
                        l.scrolls
                            .iter()
                            .map(|&j| scene.scroll_item(j).map(|s| (s.node, s.port)))
                            .collect::<Option<Vec<_>>>()
                    };
                    let a = boxes(self, new);
                    if a.is_none() || a != boxes(old, was) {
                        return None;
                    }
                }
                // Nor while the clips it is drawn in differ.
                if opens(self, new) != opens(old, was) {
                    return None;
                }
                let (Some(a), Some(b)) = (old.whole_items(was), self.whole_items(new)) else {
                    return None;
                };
                match lode_paint::damage(&a, &b) {
                    lode_paint::Damage::All => None,
                    lode_paint::Damage::Rects(rects) => {
                        Some(rects.into_iter().map(|r| self.device_rect(r)).collect())
                    }
                }
            })
            .chain(std::iter::repeat(None))
            .take(self.plan.layers.len())
            .collect::<Vec<_>>();
        // A layer's tiles under its backdrop groups also show the document layers below.
        let own = damage.clone();
        for (k, l) in self.plan.layers.iter().enumerate() {
            if l.backdrop.is_empty() || damage[k].is_none() {
                continue;
            }
            let regions = self.backdrop_regions(k);
            for (j, below) in self.plan.layers[..k].iter().enumerate() {
                if below.kind != LayerKind::Document {
                    continue;
                }
                let Some(rects) = &own[j] else {
                    damage[k] = None;
                    break;
                };
                let out = damage[k].as_mut().expect("checked above");
                for a in rects {
                    for r in &regions {
                        let m = (a.0.max(r.0), a.1.max(r.1), a.2.min(r.2), a.3.min(r.3));
                        if m.0 < m.2 && m.1 < m.3 {
                            out.push(m);
                        }
                    }
                }
            }
        }
        damage
    }

    /// Layer `l`'s items as a list of whole groups, for [`lode_paint::damage`]: the clips and
    /// translations it starts inside, its items, and a pop for each of those it leaves open (a
    /// layer next to a sticky or scroll layer starts or ends inside the groups around that
    /// layer). `None` when its items are not in the list or close more groups than are open.
    fn whole_items(&self, l: &Layer) -> Option<std::borrow::Cow<'_, [lode_paint::DisplayItem]>> {
        use lode_paint::DisplayItem as D;
        let items = self.list.items.get(l.items.clone())?;
        // A scroll layer's items are in its unscrolled content, inside the clips there.
        let opens = match l.scrolls.last() {
            Some(&own) => &l.opens[l.opens.partition_point(|&j| j < own)..],
            None => &l.opens[..],
        };
        let opens = opens
            .iter()
            .map(|&i| self.list.items.get(i))
            .collect::<Option<Vec<_>>>()?;
        // The pop that closes each open group.
        let pop = |item: &D| match item {
            D::PushClip { .. } => Some(D::PopClip),
            D::PushClipPath { .. } => Some(D::PopClipPath),
            D::PushTransform { .. } | D::PushTransform3d { .. } => Some(D::PopTransform),
            _ => None,
        };
        let mut open: Vec<D> = opens.iter().filter_map(|i| pop(i)).collect();
        for item in items {
            if let Some(p) = pop(item) {
                open.push(p);
            } else if matches!(item, D::PopClip | D::PopClipPath | D::PopTransform)
                && std::mem::discriminant(&open.pop()?) != std::mem::discriminant(item)
            {
                return None;
            }
        }
        // Whole already (most layers): no copy.
        if opens.is_empty() && open.is_empty() {
            return Some(std::borrow::Cow::Borrowed(items));
        }
        let mut out: Vec<D> = opens.into_iter().cloned().collect();
        out.extend_from_slice(items);
        out.extend(open.into_iter().rev());
        Some(std::borrow::Cow::Owned(out))
    }

    /// Whether scroll layer `layer` is inside clip paths (a box with rounded corners), so that
    /// it is drawn through [`scroll_mask`](Self::scroll_mask).
    pub fn needs_mask(&self, layer: usize) -> bool {
        self.mask_depth(layer).is_some()
    }

    /// How many of the boxes around scroll layer `layer` its clip paths move with (the plan
    /// keeps them all in one box's content); `None` without clip paths.
    fn mask_depth(&self, layer: usize) -> Option<usize> {
        self.scroll_layer(layer)?;
        let l = &self.plan.layers[layer];
        self.around(l)
            .iter()
            .find(|&&j| {
                matches!(
                    self.list.items.get(j),
                    Some(lode_paint::DisplayItem::PushClipPath { .. })
                )
            })
            .map(|&j| l.scrolls.iter().filter(|&&c| c < j).count())
    }

    /// The device rectangle [`scroll_mask`](Self::scroll_mask) covers: the clips of scroll layer
    /// `layer` that move with its clip paths, where they are when those boxes are not scrolled.
    /// `None` when the layer needs no mask.
    pub fn mask_rect(&self, layer: usize) -> Option<DeviceRect> {
        let d = self.mask_depth(layer)?;
        let parts = self.clips.get(layer)?.as_ref()?;
        Some(meet_all(
            parts.iter().filter(|&&(e, _)| e == d).map(|&(_, r)| r),
        ))
    }

    /// How far up and left the mask of scroll layer `layer` is drawn from
    /// [`mask_rect`](Self::mask_rect), with the boxes at `boxes` (device px).
    pub fn mask_shift(&self, layer: usize, boxes: &BoxScroll) -> (i32, i32) {
        self.mask_depth(layer).map_or((0, 0), |d| {
            self.chain_moves(layer, boxes)
                .get(d)
                .copied()
                .unwrap_or((0, 0))
        })
    }

    /// The coverage of the clips around scroll layer `layer` over its mask rectangle
    /// ([`mask_rect`](Self::mask_rect)), as premultiplied white (the alpha is the coverage),
    /// painted as the rasterizer paints the clip paths; `None` when the layer needs no mask or
    /// the rectangle is empty. The same clips at the same place make the same mask
    /// ([`mask_key`](Self::mask_key)).
    pub fn scroll_mask(&self, layer: usize, fonts: &lode_text::FontContext) -> Option<Image> {
        use lode_paint::DisplayItem as D;
        let (x0, y0, x1, y1) = self.mask_rect(layer)?;
        let (w, h) = (u32::try_from(x1 - x0).ok()?, u32::try_from(y1 - y0).ok()?);
        if w == 0 || h == 0 || w as f32 > plan::MAX_MASK + 2.0 || h as f32 > plan::MAX_MASK + 2.0 {
            return None;
        }
        let (mut items, pops) = self.mask_key(layer);
        let cover = lode_layout::Rect {
            x: x0 as f32 / self.scale - 1.0,
            y: y0 as f32 / self.scale - 1.0,
            width: w as f32 / self.scale + 2.0,
            height: h as f32 / self.scale + 2.0,
        };
        items.push(D::SolidRect {
            rect: cover,
            color: lode_css::Color::WHITE,
        });
        items.extend(pops);
        let list = DisplayList {
            background: lode_css::Color::TRANSPARENT,
            items,
        };
        let scope = RasterScope {
            items: 0..list.items.len(),
            background: false,
            premultiplied: true,
            canvas_offset: lode_layout::Point { x: 0.0, y: 0.0 },
            opens: Vec::new(),
        };
        let scroll = lode_layout::Point {
            x: x0 as f32 / self.scale,
            y: y0 as f32 / self.scale,
        };
        Some(lode_paint::rasterize_layer(
            &list, None, fonts, w, h, self.scale, scroll, &scope,
        ))
    }

    /// What [`scroll_mask`](Self::scroll_mask) paints for scroll layer `layer`: the clips
    /// around it that move with its clip paths (outermost first) and their pops (innermost
    /// first).
    pub fn mask_key(
        &self,
        layer: usize,
    ) -> (Vec<lode_paint::DisplayItem>, Vec<lode_paint::DisplayItem>) {
        use lode_paint::DisplayItem as D;
        let (Some(l), Some(d)) = (self.plan.layers.get(layer), self.mask_depth(layer)) else {
            return (Vec::new(), Vec::new());
        };
        let opens: Vec<D> = self
            .around(l)
            .iter()
            .filter(|&&j| l.scrolls.iter().filter(|&&c| c < j).count() == d)
            .filter_map(|&j| self.list.items.get(j).cloned())
            .filter(|i| matches!(i, D::PushClip { .. } | D::PushClipPath { .. }))
            .collect();
        let pops = opens
            .iter()
            .rev()
            .map(|i| match i {
                D::PushClipPath { .. } => D::PopClipPath,
                _ => D::PopClip,
            })
            .collect();
        (opens, pops)
    }

    /// The colour shown where a tile is still missing: the page background over white, as the
    /// bottom layer paints it. Straight RGBA.
    pub fn checkerboard(&self) -> [u8; 4] {
        let bg = self.list.background;
        let a = bg.a as u32;
        let over = |c: u8| ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
        [over(bg.r), over(bg.g), over(bg.b), 255]
    }

    /// The tiles of every layer that the viewport shows, grown by `margin` device pixels on
    /// each side for document layers (what scrolling a little will show), bottom layer first.
    pub fn tiles_for(&self, viewport: Viewport, margin: u32) -> Vec<TileKey> {
        self.tiles_for_boxes(viewport, margin, &BoxScroll::new())
    }

    /// [`tiles_for`](Self::tiles_for) with scroll layers at `boxes`. A scroll layer's tiles
    /// are those of its unscrolled content under the part of its clip in the viewport grown by
    /// `margin` (what scrolling the page a little will show), grown by `margin` again
    /// vertically, and sideways for a box that scrolls sideways (what scrolling the box a
    /// little will show).
    pub fn tiles_for_boxes(
        &self,
        viewport: Viewport,
        margin: u32,
        boxes: &BoxScroll,
    ) -> Vec<TileKey> {
        let vp = viewport.clamped();
        let mut keys = Vec::new();
        for (i, layer) in self.plan.layers.iter().enumerate() {
            let Ok(li) = u16::try_from(i) else { break };
            let at = if layer.live { vp.scroll_y } else { 0 };
            let (x0, y0, x1, y1) = match layer.kind {
                // What the layer covers in the viewport, painted for this offset.
                _ if layer.live => match self.live_rect(i, vp) {
                    Some(r) => r,
                    None => continue,
                },
                LayerKind::Scroll => {
                    let Some((cx0, cy0, cx1, cy1)) = self.scroll_clip_at(i, boxes) else {
                        continue;
                    };
                    let m = margin.min(MAX_VIEWPORT) as i64;
                    // The part of the box in the viewport grown by the margin, as for the
                    // document: a box just below the fold is ready when the page scrolls to it.
                    let (sx, sy) = (vp.scroll_x as i64 - m, vp.scroll_y as i64 - m);
                    let v = (
                        cx0.max(sx),
                        cy0.max(sy),
                        cx1.min(sx + vp.width as i64 + 2 * m),
                        cy1.min(sy + vp.height as i64 + 2 * m),
                    );
                    if v.0 >= v.2 || v.1 >= v.3 {
                        continue;
                    }
                    let (dx, dy) = self.layer_offset(i, vp.scroll_y, boxes);
                    // The margin goes sideways too for a box that scrolls sideways.
                    let sideways = self
                        .scroll_chain(i)
                        .iter()
                        .any(|s| self.scroll_box_max(s).0 > 0);
                    let (mx, my) = (if sideways { m } else { 0 }, m);
                    let r = (
                        v.0 - dx as i64 - mx,
                        v.1 - dy as i64 - my,
                        v.2 - dx as i64 + mx,
                        v.3 - dy as i64 + my,
                    );
                    match self.bounds.get(i).copied().flatten() {
                        Some((bx0, by0, bx1, by1)) => {
                            let r = (r.0.max(bx0), r.1.max(by0), r.2.min(bx1), r.3.min(by1));
                            if r.0 >= r.2 || r.1 >= r.3 {
                                continue;
                            }
                            r
                        }
                        None => continue,
                    }
                }
                LayerKind::Document | LayerKind::Sticky => {
                    let m = margin.min(MAX_VIEWPORT) as i64;
                    // A sticky layer shows its content from higher up by its shift.
                    let top = vp.scroll_y as i64 - self.layer_shift(i, vp.scroll_y) as i64;
                    let (x0, y0, x1, y1) = (
                        vp.scroll_x as i64 - m,
                        top - m,
                        vp.scroll_x as i64 + vp.width as i64 + m,
                        top + vp.height as i64 + m,
                    );
                    match self.bounds.get(i).copied().flatten() {
                        Some(r) if self.motion.iter().any(|(n, _)| *n == i) => r,
                        Some((bx0, by0, bx1, by1)) => {
                            let r = (x0.max(bx0), y0.max(by0), x1.min(bx1), y1.min(by1));
                            if r.0 >= r.2 || r.1 >= r.3 {
                                continue;
                            }
                            r
                        }
                        None => (x0, y0, x1, y1),
                    }
                }
                LayerKind::Viewport => (0, 0, vp.width as i64, vp.height as i64),
                LayerKind::Thumb => {
                    let (a, b) = self.thumb_columns.unwrap_or((0, vp.width as i64));
                    let (a, b) = (a.max(0), b.min(vp.width as i64));
                    if a >= b {
                        continue;
                    }
                    (a, 0, b, vp.height as i64)
                }
            };
            let t = TILE_SIZE as i64;
            let (c0, r0) = (x0.div_euclid(t), y0.div_euclid(t));
            let (c1, r1) = ((x1 - 1).div_euclid(t), (y1 - 1).div_euclid(t));
            for row in r0..=r1 {
                for col in c0..=c1 {
                    keys.push(TileKey {
                        layer: li,
                        col: col.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                        row: row.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                        at,
                    });
                }
            }
        }
        keys
    }

    /// The device rectangle (half-open) live layer `layer` ([`Layer::live`]) covers in the
    /// viewport `vp`, within it; `None` when it is out of view. A sticky layer is moved by its
    /// shift for the offset.
    pub fn live_rect(&self, layer: usize, vp: Viewport) -> Option<DeviceRect> {
        let l = self.plan.layers.get(layer).filter(|l| l.live)?;
        let (w, h) = (vp.width as i64, vp.height as i64);
        let r = match (l.kind, self.bounds.get(layer).copied().flatten()) {
            (LayerKind::Viewport, Some(r)) => r,
            (LayerKind::Sticky, Some((x0, y0, x1, y1))) => {
                let dy = self.layer_shift(layer, vp.scroll_y) as i64 - vp.scroll_y as i64;
                let dx = -(vp.scroll_x as i64);
                (x0 + dx, y0 + dy, x1 + dx, y1 + dy)
            }
            _ => (0, 0, w, h),
        };
        let r = (r.0.max(0), r.1.max(0), r.2.min(w), r.3.min(h));
        (r.0 < r.2 && r.1 < r.3).then_some(r)
    }

    /// The tiles `keys` (all of live layer `li` for the offset `at`) of the viewport `vp`:
    /// everything up to the end of the layer painted for that offset, as a frame would show it
    /// there, inside the layer's rectangle ([`live_rect`](Self::live_rect)) and transparent
    /// outside it, so it hides the layers below where it is drawn.
    fn raster_live(
        &self,
        fonts: &lode_text::FontContext,
        li: usize,
        keys: &[TileKey],
        vp: Viewport,
        at: i32,
    ) -> Vec<RasteredTile> {
        let Some(layer) = self.plan.layers.get(li) else {
            return Vec::new();
        };
        let vp = Viewport { scroll_y: at, ..vp };
        let Some(rect) = self.live_rect(li, vp) else {
            return Vec::new();
        };
        let t = TILE_SIZE as i64;
        let (w, h) = (vp.width as i64, vp.height as i64);
        // The tiles' rectangle in the viewport.
        let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        for k in keys {
            x0 = x0.min(k.col as i64 * t);
            y0 = y0.min(k.row as i64 * t);
            x1 = x1.max(((k.col as i64 + 1) * t).min(w));
            y1 = y1.max(((k.row as i64 + 1) * t).min(h));
        }
        if x0 >= x1 || y0 >= y1 {
            return Vec::new();
        }
        // The layer's items end with its group's pop.
        let end = match layer.kind {
            LayerKind::Sticky => layer.items.end + 1,
            _ => layer.items.end,
        };
        let m = RASTER_MARGIN as i64;
        let scale = self.scale;
        let scope = RasterScope {
            items: 0..end,
            background: true,
            premultiplied: true,
            // The surface starts the margin up and left of the tiles' corner in the viewport.
            canvas_offset: lode_layout::Point {
                x: (x0 - m) as f32 / scale,
                y: (y0 - m) as f32 / scale,
            },
            opens: Vec::new(),
        };
        let scroll = lode_layout::Point {
            x: (vp.scroll_x as i64 + x0 - m) as f32 / scale,
            y: (at as i64 + y0 - m) as f32 / scale,
        };
        let (sw, sh) = (
            (x1 - x0) as u32 + 2 * RASTER_MARGIN,
            (y1 - y0) as u32 + 2 * RASTER_MARGIN,
        );
        let full = lode_paint::rasterize_layer(
            &self.list,
            Some(&self.index),
            fonts,
            sw,
            sh,
            scale,
            scroll,
            &scope,
        );
        let Some(mut full) = crop(&full, m, m, (x1 - x0) as u32, (y1 - y0) as u32) else {
            return Vec::new();
        };
        // Only the layer's rectangle hides what is below.
        let fw = full.width as i64;
        for (i, px) in full.rgba.chunks_exact_mut(4).enumerate() {
            let (x, y) = (x0 + i as i64 % fw, y0 + i as i64 / fw);
            if !(rect.0 <= x && x < rect.2 && rect.1 <= y && y < rect.3) {
                px.fill(0);
            }
        }
        keys.iter()
            .filter_map(|&key| {
                let image = crop(
                    &full,
                    key.col as i64 * t - x0,
                    key.row as i64 * t - y0,
                    TILE_SIZE,
                    TILE_SIZE,
                )?;
                Some(RasteredTile {
                    generation: self.generation,
                    key,
                    viewport: Some((vp.width, vp.height)),
                    image,
                })
            })
            .collect()
    }

    /// Rasterizes the `w` x `h` device-pixel region at (`x0`, `y0`) (device px of the space
    /// the layer is painted in) with [`RASTER_MARGIN`] pixels more on every side, and keeps the
    /// middle. tiny-skia's anti-aliasing covers a path a little differently in the pixel rows
    /// next to the surface edge it is cut at; with the margin no shown pixel is next to a cut,
    /// so tiles meet without seams and a frame does not depend on where the tiles fall.
    fn raster_region(
        &self,
        fonts: &lode_text::FontContext,
        scope: &RasterScope,
        x0: i64,
        y0: i64,
        w: u32,
        h: u32,
    ) -> Image {
        let full = self.raster_surface(fonts, scope, x0, y0, w, h, None);
        let m = RASTER_MARGIN;
        crop(&full, m as i64, m as i64, w, h).unwrap_or(full)
    }

    /// The surface [`Scene::raster_region`] paints, margin included, painted over `under`
    /// (premultiplied, the surface's size) when given.
    #[allow(clippy::too_many_arguments)]
    fn raster_surface(
        &self,
        fonts: &lode_text::FontContext,
        scope: &RasterScope,
        x0: i64,
        y0: i64,
        w: u32,
        h: u32,
        under: Option<&Image>,
    ) -> Image {
        let m = RASTER_MARGIN;
        let scroll = lode_layout::Point {
            x: (x0 - m as i64) as f32 / self.scale,
            y: (y0 - m as i64) as f32 / self.scale,
        };
        // The viewport starts `m` pixels into the surface: fixed content is placed there.
        let scope = RasterScope {
            canvas_offset: lode_layout::Point {
                x: -(m as f32) / self.scale,
                y: -(m as f32) / self.scale,
            },
            ..scope.clone()
        };
        let index =
            (!self.motion.iter().any(|(_, c)| c.inner == scope.items)).then_some(&self.index);
        let (sw, sh) = (w + 2 * m, h + 2 * m);
        match under {
            None => lode_paint::rasterize_layer(
                &self.list, index, fonts, sw, sh, self.scale, scroll, &scope,
            ),
            Some(under) => lode_paint::rasterize_layer_over(
                &self.list, index, fonts, sw, sh, self.scale, scroll, &scope, under,
            ),
        }
    }

    /// The device rectangles (document px, half-open) of layer `layer`'s
    /// [`Layer::backdrop`] groups, rounded out.
    pub(crate) fn backdrop_regions(&self, layer: usize) -> Vec<DeviceRect> {
        let s = self.scale as f64;
        self.plan.layers.get(layer).map_or_else(Vec::new, |l| {
            l.backdrop
                .iter()
                .map(|r| {
                    let clamp = |v: f64| v.clamp(-(1i64 << 40) as f64, (1i64 << 40) as f64) as i64;
                    (
                        clamp((r.x as f64 * s).floor()),
                        clamp((r.y as f64 * s).floor()),
                        clamp(((r.x + r.width) as f64 * s).ceil()),
                        clamp(((r.y + r.height) as f64 * s).ceil()),
                    )
                })
                .collect()
        })
    }

    /// Tile `key` of a document layer with [`Layer::backdrop`] groups whose surface meets them
    /// (else `None`): inside those groups the tile is the whole page up to the layer, the
    /// document layers below it painted first (what the groups read, as in one frame; the
    /// plan keeps every other layer out of there), so it is opaque there and hides them;
    /// elsewhere it is the layer alone.
    fn raster_over_backdrop(
        &self,
        fonts: &lode_text::FontContext,
        li: usize,
        key: TileKey,
    ) -> Option<Image> {
        let layer = self.plan.layers.get(li)?;
        let (t, m) = (TILE_SIZE as i64, RASTER_MARGIN as i64);
        let (x0, y0) = (key.col as i64 * t, key.row as i64 * t);
        let surface = (x0 - m, y0 - m, x0 + t + m, y0 + t + m);
        let regions: Vec<DeviceRect> = self
            .backdrop_regions(li)
            .into_iter()
            .filter(|r| r.0 < surface.2 && surface.0 < r.2 && r.1 < surface.3 && surface.1 < r.3)
            .collect();
        if regions.is_empty() {
            return None;
        }
        let mut acc: Option<Image> = None;
        for below in &self.plan.layers[..li] {
            if below.kind != LayerKind::Document {
                continue;
            }
            let scope = Self::scope(below);
            acc = Some(self.raster_surface(
                fonts,
                &scope,
                x0,
                y0,
                TILE_SIZE,
                TILE_SIZE,
                acc.as_ref(),
            ));
        }
        let mut acc = acc?;
        // Only the groups' rectangles keep what is below; the rest of the tile is the layer's.
        let w = acc.width as i64;
        for (i, px) in acc.rgba.chunks_exact_mut(4).enumerate() {
            let (x, y) = (surface.0 + i as i64 % w, surface.1 + i as i64 / w);
            if !regions
                .iter()
                .any(|r| r.0 <= x && x < r.2 && r.1 <= y && y < r.3)
            {
                px.fill(0);
            }
        }
        let full = self.raster_surface(
            fonts,
            &Self::scope(layer),
            x0,
            y0,
            TILE_SIZE,
            TILE_SIZE,
            Some(&acc),
        );
        Some(crop(&full, m, m, TILE_SIZE, TILE_SIZE).unwrap_or(full))
    }

    /// The whole frame for `viewport` painted in one piece, the way its tiles are (with the
    /// margin), straight RGBA: what a composite of this scene should show. For tests and for
    /// checking a GPU against the CPU.
    pub fn reference_frame(&self, fonts: &lode_text::FontContext, viewport: Viewport) -> Image {
        let vp = viewport.clamped();
        let (sx, sy) = match self.plan.mode {
            Mode::Threaded => (vp.scroll_x, vp.scroll_y),
            Mode::MainThread(_) => self.painted_scroll,
        };
        self.raster_region(
            fonts,
            &RasterScope::FRAME,
            sx as i64,
            sy as i64,
            vp.width,
            vp.height,
        )
    }

    fn scope(layer: &Layer) -> RasterScope {
        RasterScope {
            items: layer.items.clone(),
            background: layer.background,
            premultiplied: true,
            canvas_offset: lode_layout::Point { x: 0.0, y: 0.0 },
            opens: layer.opens.clone(),
        }
    }

    /// Rasterizes the given tiles. A viewport layer is painted once for all its tiles in
    /// `keys` and cut up; keys of layers the scene does not have are skipped.
    pub fn raster(
        &self,
        fonts: &lode_text::FontContext,
        keys: &[TileKey],
        viewport: Viewport,
    ) -> Vec<RasteredTile> {
        let vp = viewport.clamped();
        let mut out = Vec::with_capacity(keys.len());
        let mut viewport_layers: Vec<(u16, Vec<TileKey>)> = Vec::new();
        let mut live_layers: Vec<((u16, i32), Vec<TileKey>)> = Vec::new();
        for &key in keys {
            let Some(layer) = self.plan.layers.get(key.layer as usize) else {
                continue;
            };
            if layer.live {
                match live_layers
                    .iter_mut()
                    .find(|(l, _)| *l == (key.layer, key.at))
                {
                    Some((_, ks)) => ks.push(key),
                    None => live_layers.push(((key.layer, key.at), vec![key])),
                }
                continue;
            }
            match layer.kind {
                LayerKind::Document | LayerKind::Sticky | LayerKind::Scroll => {
                    let t = TILE_SIZE as i64;
                    let mut scope = Self::scope(layer);
                    // The clips around a scroll layer's box are outside its content: the
                    // compositor cuts the moved layer to them. Those inside (of an outer box's
                    // content after an inner box) are painted with it.
                    if let Some(&own) = layer.scrolls.last() {
                        scope.opens.retain(|&j| j > own);
                    }
                    let over = match layer.kind {
                        LayerKind::Document if !layer.backdrop.is_empty() => {
                            self.raster_over_backdrop(fonts, key.layer as usize, key)
                        }
                        _ => None,
                    };
                    let image = over.unwrap_or_else(|| {
                        self.raster_region(
                            fonts,
                            &scope,
                            key.col as i64 * t,
                            key.row as i64 * t,
                            TILE_SIZE,
                            TILE_SIZE,
                        )
                    });
                    out.push(RasteredTile {
                        generation: self.generation,
                        key,
                        viewport: None,
                        image,
                    });
                }
                LayerKind::Viewport | LayerKind::Thumb => {
                    match viewport_layers.iter_mut().find(|(l, _)| *l == key.layer) {
                        Some((_, ks)) => ks.push(key),
                        None => viewport_layers.push((key.layer, vec![key])),
                    }
                }
            }
        }
        for ((li, at), ks) in live_layers {
            out.extend(self.raster_live(fonts, li as usize, &ks, vp, at));
        }
        for (li, ks) in viewport_layers {
            let layer = &self.plan.layers[li as usize];
            // A fixed layer is painted at scroll (0, 0): its items are in viewport coordinates.
            // The single layer of a main-thread scene is painted at the scene's scroll offset.
            // A thumb is painted where the list placed it, at the scene's offset.
            let (sx, sy) = match (self.plan.mode, layer.kind) {
                (_, LayerKind::Thumb) | (Mode::MainThread(_), _) => self.painted_scroll,
                (Mode::Threaded, _) => (0, 0),
            };
            let full = self.raster_region(
                fonts,
                &Self::scope(layer),
                sx as i64,
                sy as i64,
                vp.width,
                vp.height,
            );
            for key in ks {
                if let Some(image) = cut(&full, key) {
                    out.push(RasteredTile {
                        generation: self.generation,
                        key,
                        viewport: Some((vp.width, vp.height)),
                        image,
                    });
                }
            }
        }
        out
    }
}

/// The intersection of rectangles, empty (but placed) when they miss each other; everything
/// for none.
fn meet_all(rects: impl Iterator<Item = DeviceRect>) -> DeviceRect {
    let c = rects.fold(
        (i64::MIN, i64::MIN, i64::MAX, i64::MAX),
        |a: DeviceRect, b| (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3)),
    );
    (c.0, c.1, c.2.max(c.0), c.3.max(c.1))
}

/// The push items of the sticky groups a sticky layer is in ([`Layer::stickies`]).
fn sticky_marker<'a>(
    list: &'a DisplayList,
    layer: &Layer,
) -> Vec<Option<&'a lode_paint::DisplayItem>> {
    layer.stickies.iter().map(|&j| list.items.get(j)).collect()
}

/// The part of `full` under the viewport tile `key`, or `None` when it lies outside.
fn cut(full: &Image, key: TileKey) -> Option<Image> {
    let t = TILE_SIZE as i64;
    crop(
        full,
        key.col as i64 * t,
        key.row as i64 * t,
        TILE_SIZE,
        TILE_SIZE,
    )
}

/// The `w` x `h` part of `full` at (`x0`, `y0`), cut short at its right and bottom edges, or
/// `None` when it starts outside.
fn crop(full: &Image, x0: i64, y0: i64, w: u32, h: u32) -> Option<Image> {
    if x0 < 0 || y0 < 0 || x0 >= full.width as i64 || y0 >= full.height as i64 {
        return None;
    }
    let (x0, y0) = (x0 as usize, y0 as usize);
    let w = (w as usize).min(full.width as usize - x0);
    let h = (h as usize).min(full.height as usize - y0);
    let stride = full.width as usize * 4;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in y0..y0 + h {
        let start = y * stride + x0 * 4;
        rgba.extend_from_slice(full.rgba.get(start..start + w * 4)?);
    }
    Some(Image {
        width: w as u32,
        height: h as u32,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(items: Vec<lode_paint::DisplayItem>) -> Scene {
        Scene::new(
            Arc::new(DisplayList {
                background: lode_css::Color::WHITE,
                items,
            }),
            1.0,
            false,
            (0, 0),
        )
    }

    #[test]
    fn scenes_are_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<Scene>();
        check::<RasteredTile>();
    }

    #[test]
    fn visible_tiles_cover_the_viewport_and_the_margin() {
        let s = scene(Vec::new());
        let vp = Viewport {
            width: 300,
            height: 200,
            scroll_x: 0,
            scroll_y: 300,
        };
        let keys = s.tiles_for(vp, 0);
        let rows: Vec<_> = keys.iter().map(|k| (k.col, k.row)).collect();
        // Rows 300..500 lie in tile row 1; columns 0..300 in tile columns 0 and 1.
        assert_eq!(rows, vec![(0, 1), (1, 1)]);
        let more = s.tiles_for(vp, 100);
        assert!(more.contains(&TileKey {
            layer: 0,
            col: -1,
            row: 0,
            at: 0,
        }));
        assert_eq!(more.len(), 3 * 3);
    }

    #[test]
    fn generations_differ() {
        assert_ne!(
            scene(Vec::new()).generation(),
            scene(Vec::new()).generation()
        );
    }

    #[test]
    fn a_huge_scroll_offset_does_not_overflow() {
        let s = scene(Vec::new());
        let vp = Viewport {
            width: 16384,
            height: 16384,
            scroll_x: i32::MAX,
            scroll_y: i32::MIN,
        };
        let keys = s.tiles_for(vp, 16384);
        assert!(!keys.is_empty());
    }

    #[test]
    fn a_layer_inside_the_clips_around_a_scroll_layer_keeps_the_tiles_a_change_misses() {
        use lode_paint::DisplayItem as D;
        let r = |x: f32, y: f32, c: u8| D::SolidRect {
            rect: lode_layout::Rect {
                x,
                y,
                width: 20.0,
                height: 20.0,
            },
            color: lode_css::Color {
                r: c,
                g: 0,
                b: 0,
                a: 255,
            },
        };
        let items = |bar: f32| {
            vec![
                // Recoloured with the bar: the layer below changes too.
                r(0.0, 0.0, bar as u8),
                D::PushClip {
                    rect: lode_layout::Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 600.0,
                        height: 600.0,
                    },
                },
                D::PushScroll {
                    scroll: lode_paint::ScrollLayer {
                        node: lode_dom::Document::new().root(),
                        offset: lode_layout::Point { x: 0.0, y: 0.0 },
                        port: lode_layout::Rect {
                            x: 0.0,
                            y: 0.0,
                            width: 600.0,
                            height: 600.0,
                        },
                        max_x: 0.0,
                        max_y: 100.0,
                        chain: true,
                    },
                },
                r(0.0, 0.0, 2),
                D::PopScroll,
                D::PopClip,
                // The box's bar, after its clip: it moves.
                r(580.0, bar, 3),
                r(0.0, 900.0, 4),
            ]
        };
        let old = scene(items(0.0));
        let new = scene(items(200.0));
        let kinds: Vec<_> = new.plan().layers.iter().map(|l| l.kind).collect();
        assert_eq!(
            kinds,
            [LayerKind::Document, LayerKind::Scroll, LayerKind::Document]
        );
        let damage = new.damage_from(&old);
        // Each layer is whole with the clips it starts in and leaves open.
        assert!(
            damage[0].as_ref().is_some_and(|r| !r.is_empty()),
            "{damage:?}"
        );
        assert_eq!(damage[1], Some(Vec::new()));
        // Only where the bar was and is, not the whole layer.
        let rects = damage[2].as_ref().expect("the layer keeps tiles");
        assert!(!rects.is_empty());
        assert!(
            rects.iter().all(|&(x0, _, x1, _)| x0 >= 570 && x1 <= 610),
            "{rects:?}"
        );
    }

    #[test]
    fn a_fixed_layer_keeps_its_tiles_only_while_it_does_not_change() {
        use lode_paint::DisplayItem as D;
        let r = |y: f32, c: u8| D::SolidRect {
            rect: lode_layout::Rect {
                x: 0.0,
                y,
                width: 20.0,
                height: 20.0,
            },
            color: lode_css::Color {
                r: c,
                g: 0,
                b: 0,
                a: 255,
            },
        };
        let items = |page: u8, fixed: u8| {
            vec![
                r(0.0, page),
                D::PushFixed,
                r(10.0, fixed),
                D::PopFixed,
                r(900.0, 1),
            ]
        };
        let old = scene(items(1, 1));
        let kinds: Vec<_> = old.plan().layers.iter().map(|l| l.kind).collect();
        assert_eq!(
            kinds,
            [
                LayerKind::Document,
                LayerKind::Viewport,
                LayerKind::Document
            ]
        );
        // The page changed under the fixed box: the fixed layer's tiles fit.
        let damage = scene(items(2, 1)).damage_from(&old);
        assert!(damage[0].as_ref().is_some_and(|r| !r.is_empty()));
        assert_eq!(damage[1], Some(Vec::new()));
        // The fixed box changed: it is painted again.
        let damage = scene(items(1, 2)).damage_from(&old);
        assert_eq!(damage[1], None);
    }

    #[test]
    fn the_checkerboard_is_the_background_over_white() {
        let mut s = scene(Vec::new());
        assert_eq!(s.checkerboard(), [255, 255, 255, 255]);
        s.list = Arc::new(DisplayList {
            background: lode_css::Color {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            items: Vec::new(),
        });
        assert_eq!(s.checkerboard(), [0, 0, 0, 255]);
    }
}
