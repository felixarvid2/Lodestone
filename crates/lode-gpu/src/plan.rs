//! Splitting a display list into compositor layers.
//!
//! The compositor scrolls by moving rasterized tiles instead of painting again. That is only
//! right for content that moves with the document. The plan finds what does not:
//!
//! - A top-level `position: fixed` group ([`DisplayItem::PushFixed`] outside any other group
//!   but clips, which the layers around it are drawn in again: [`Layer::opens`]) stays put
//!   while the page scrolls. It becomes a viewport layer of its own, and the items
//!   before and after it become separate document layers, so the paint order is kept.
//! - Anything else that depends on the scroll offset (a fixed group nested in another group, a
//!   `background-attachment: fixed` layer, an unbalanced group) cannot be split. The whole page
//!   is then one viewport layer painted for one scroll offset on the main thread, as today.
//! - A `mix-blend-mode` or `backdrop-filter` group blends with what is painted below it. Below a
//!   fixed layer that is in another layer, so a page with one after a fixed group is also
//!   painted on the main thread.
//!
//! - A top-level `position: sticky` group ([`DisplayItem::PushSticky`]) is document content
//!   that the rasterizer moves down by the box's shift for the scroll offset. It becomes a
//!   sticky layer of its own, tiled like a document layer at the box's place in flow and drawn
//!   lower by the shift. A sticky group inside a sticky layer (with at most clips that span
//!   every row between them) splits it: the outer group's items before and after it are
//!   sticky layers of their own, and the inner one is a layer that both shifts move
//!   ([`Layer::stickies`]). A sticky group inside any other group is painted on the main
//!   thread, except inside clips that span every row (`overflow-x: clip`).
//!
//! - A scroll group ([`DisplayItem::PushScroll`]) with only clips around it is a scroll layer
//!   the compositor moves by the container's offset. So is one inside a scroll layer, which
//!   the outer box's offset moves too; the outer box's content around it is split into scroll
//!   layers before and after it. When an inner one cannot be a layer (in a transform, say),
//!   the outer box is painted as content too: a wheel over the inner box must not move it.
//!
//! The embedder can also say the list itself depends on the scroll offset (sticky boxes are
//! placed for it), which forces the main-thread mode.

use lode_paint::{DisplayItem, DisplayList};
use std::ops::Range;

/// Where a layer's content lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerKind {
    /// Document content: tiled in document device pixels, and moved by the scroll offset.
    Document,
    /// Viewport content: painted once for the whole viewport and never moved by scrolling
    /// (`position: fixed` groups, and the single layer of a main-thread plan).
    Viewport,
    /// The content of a top-level sticky group, without its push and pop: tiled like document
    /// content at the box's place in flow, and drawn lower by the group's shift for the scroll
    /// offset (see [`crate::Scene::layer_shift`]).
    Sticky,
    /// The content of a scroll group ([`DisplayItem::PushScroll`]), without its push and pop,
    /// or the part of it before or after a scroll group inside: tiled like document content
    /// where the containers are not scrolled, and drawn higher by the offsets of its container
    /// and of the scroll layers around it ([`Layer::scrolls`]), cut to the scrollports and the
    /// clips around it, each moved by the boxes it is in (see
    /// [`crate::Scene::scroll_clip_at`]). The compositor can scroll it by itself.
    Scroll,
    /// The page's scrollbar thumb (the list's last items): painted once for the whole
    /// viewport at the scene's scroll offset and moved vertically by a fraction of the scroll
    /// (see [`crate::Scene::with_thumb`]).
    Thumb,
}

/// One compositor layer: a range of display items painted onto a surface of their own.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    /// How the layer moves.
    pub kind: LayerKind,
    /// The display items it paints (indices into [`DisplayList::items`]).
    pub items: Range<usize>,
    /// Whether it paints the opaque white canvas and the page background first. Only the
    /// bottom layer does; the layers above it are transparent where they paint nothing.
    pub background: bool,
    /// The clip groups the layer starts inside (indices of their `PushClip` items, and of the
    /// `PushClipPath` items around a scroll layer, outermost first), which it is painted in
    /// (`lode_paint::RasterScope::opens`).
    pub opens: Vec<usize>,
    /// The bounds (document CSS px) of the blend and backdrop-filter groups of a document layer
    /// above other layers: what is behind them is partly in the document layers below, which
    /// the layer's tiles there are painted over (`Scene::raster`). Empty for the others.
    pub backdrop: Vec<lode_layout::Rect>,
    /// For a scroll layer, the `PushScroll` items of the scroll groups its items are in,
    /// outermost first: the last is its own container's, the others those of the scroll
    /// layers around it, which move it too. Empty for the others.
    pub scrolls: Vec<usize>,
    /// For a sticky layer, the `PushSticky` items of the sticky groups its items are in,
    /// outermost first: the last is its own box's, the others those of the sticky boxes around
    /// it, which move it too (each relative to the ones around it, see
    /// `lode_layout::StickyShift`). For a scroll layer, those of the sticky groups inside its
    /// own container that its items are in, which move it down for the container's offset
    /// (their scrollport is that box). Empty for the others.
    pub stickies: Vec<usize>,
    /// A fixed or sticky layer with a `backdrop-filter` or `mix-blend-mode` group inside that
    /// reads what is behind it: what moves under it changes it at every offset, so its tiles
    /// are rasterized for each offset, in the viewport, with everything below it
    /// (`Scene::raster`), and stand in for one another while the next is painted.
    pub live: bool,
}

/// Why a page must be painted on the main thread for each scroll offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MainThreadReason {
    /// The embedder said the display list depends on the scroll offset (sticky boxes).
    ScrollDependentList,
    /// A `position: fixed` group inside another group.
    NestedFixed,
    /// A sticky group inside another group.
    NestedSticky,
    /// A `background-attachment: fixed` layer.
    FixedBackground,
    /// A `mix-blend-mode` or `backdrop-filter` group above a fixed, sticky or scroll layer that
    /// can paint under it, or inside a projective transform or one of those layers (a scroll
    /// layer with one is content instead).
    BlendAcrossLayers,
    /// Groups that do not open and close in order.
    Unbalanced,
    /// More fixed groups than [`MAX_LAYERS`] allows layers for.
    TooManyLayers,
}

/// How the compositor may treat a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The compositor can scroll the page by itself, without painting.
    Threaded,
    /// Each scroll offset must be painted on the main thread.
    MainThread(MainThreadReason),
}

/// The layers of a page, bottom first.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// Whether the compositor may scroll by itself.
    pub mode: Mode,
    /// The layers, bottom first. Never empty.
    pub layers: Vec<Layer>,
}

/// The most layers a plan makes (each fixed group adds up to two). A page with more is painted
/// on the main thread: each layer costs a surface the size of the viewport or a set of tiles.
pub const MAX_LAYERS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Layer,
    Transform,
    Fixed,
    Sticky,
    Scroll,
    Filter,
    Backdrop,
    Blend,
    BackgroundBlend,
    ClipPath,
    Mask,
    Clip,
}

/// What an item does to the group nesting.
enum Nest {
    Push(Group),
    Pop(Group),
    Leaf,
}

fn nest(item: &DisplayItem) -> Nest {
    use DisplayItem as D;
    match item {
        D::PushLayer { .. } => Nest::Push(Group::Layer),
        D::PopLayer => Nest::Pop(Group::Layer),
        // A projective 3D transform is a group like a 2D one: it never splits the page into
        // layers, and its items stay in the layer where `lode_paint` rasterizes them through
        // the homography (the compositor's layers are drawn with an affine matrix). A fixed
        // or scroll layer cannot be split out inside it: `plan_prefix` paints such a page on
        // the main thread instead of treating the projective group as affine.
        D::PushTransform { .. } | D::PushTransform3d { .. } => Nest::Push(Group::Transform),
        D::PopTransform => Nest::Pop(Group::Transform),
        D::PushFixed => Nest::Push(Group::Fixed),
        D::PopFixed => Nest::Pop(Group::Fixed),
        D::PushSticky { .. } => Nest::Push(Group::Sticky),
        D::PopSticky => Nest::Pop(Group::Sticky),
        D::PushScroll { .. } => Nest::Push(Group::Scroll),
        D::PopScroll => Nest::Pop(Group::Scroll),
        D::PushFilter { .. } => Nest::Push(Group::Filter),
        D::PopFilter => Nest::Pop(Group::Filter),
        D::PushBackdropFilter { .. } => Nest::Push(Group::Backdrop),
        D::PopBackdropFilter => Nest::Pop(Group::Backdrop),
        D::PushBlend { .. } => Nest::Push(Group::Blend),
        D::PopBlend => Nest::Pop(Group::Blend),
        D::PushBackgroundBlend { .. } => Nest::Push(Group::BackgroundBlend),
        D::PopBackgroundBlend => Nest::Pop(Group::BackgroundBlend),
        D::PushClipPath { .. } => Nest::Push(Group::ClipPath),
        D::PopClipPath => Nest::Pop(Group::ClipPath),
        D::PushMask { .. } => Nest::Push(Group::Mask),
        D::PopMask => Nest::Pop(Group::Mask),
        D::PushClip { .. } => Nest::Push(Group::Clip),
        D::PopClip => Nest::Pop(Group::Clip),
        _ => Nest::Leaf,
    }
}

fn fixed_background(item: &DisplayItem) -> bool {
    matches!(
        item,
        DisplayItem::Gradient { fixed: true, .. }
            | DisplayItem::BackgroundImage { fixed: true, .. }
    )
}

fn main_thread(list: &DisplayList, reason: MainThreadReason) -> Plan {
    Plan {
        mode: Mode::MainThread(reason),
        layers: vec![Layer {
            kind: LayerKind::Viewport,
            items: 0..list.items.len(),
            background: true,
            opens: Vec::new(),
            backdrop: Vec::new(),
            scrolls: Vec::new(),
            stickies: Vec::new(),
            live: false,
        }],
    }
}

/// Plans the layers of `list`. `scroll_dependent` is the embedder's word that the list itself
/// was built for one scroll offset. O(items), no allocation beyond the plan and the group stack.
pub fn plan(list: &DisplayList, scroll_dependent: bool) -> Plan {
    plan_at(list, scroll_dependent, 1.0)
}

/// [`plan`] for `scale` device pixels per CSS px: a scroll layer inside a clip path needs a
/// mask of its scrollport, at most [`MAX_MASK`] device px on a side.
pub fn plan_at(list: &DisplayList, scroll_dependent: bool, scale: f32) -> Plan {
    if scroll_dependent {
        return main_thread(list, MainThreadReason::ScrollDependentList);
    }
    plan_fitting(list, list.items.len(), scale, MAX_LAYERS)
}

/// [`plan_prefix`] within `limit` layers. A page with more scroll layers than fit keeps the
/// biggest scroll containers (by scrollport area) that do, every group of each, and paints the
/// others' groups as content at their offsets: the view scrolls those (a wheel over one is in
/// `PaintSnapshot::wheel_regions` when it can take a vertical wheel, and a sideways wheel goes
/// to the view anyway) instead of the whole page going to the main thread.
fn plan_fitting(list: &DisplayList, end: usize, scale: f32, limit: usize) -> Plan {
    let all = plan_demoting(list, end, scale, limit, None);
    if all.mode != Mode::MainThread(MainThreadReason::TooManyLayers) {
        return all;
    }
    let mut nodes: Vec<(lode_dom::NodeId, f32)> = Vec::new();
    for item in &list.items[..end] {
        if let DisplayItem::PushScroll { scroll } = item
            && !nodes.iter().any(|&(n, _)| n == scroll.node)
        {
            let area = scroll.port.width.max(0.0) * scroll.port.height.max(0.0);
            nodes.push((scroll.node, if area.is_finite() { area } else { 0.0 }));
        }
    }
    nodes.sort_by(|a, b| b.1.total_cmp(&a.1));
    let nodes: Vec<lode_dom::NodeId> = nodes.into_iter().map(|(n, _)| n).collect();
    let fits = |p: &Plan| p.mode != Mode::MainThread(MainThreadReason::TooManyLayers);
    let none = plan_demoting(list, end, scale, limit, Some(&[]));
    if !fits(&none) {
        return all;
    }
    // The most containers that fit: more containers never mean fewer layers.
    let (mut lo, mut hi, mut best) = (0, nodes.len(), none);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let p = plan_demoting(list, end, scale, limit, Some(&nodes[..mid]));
        if fits(&p) {
            (lo, best) = (mid, p);
        } else {
            hi = mid - 1;
        }
    }
    best
}

/// The largest side (device px) of the mask a scroll layer inside a clip path is drawn
/// through; a bigger one's scroll group is content.
pub const MAX_MASK: f32 = 2048.0;

/// [`plan`] for a list whose last `thumb_items` items are the page's scrollbar thumb: the rest
/// is planned as usual and the thumb becomes a [`LayerKind::Thumb`] layer on top. A page that
/// must be painted on the main thread is planned whole (its thumb is then painted for the
/// scene's offset like everything else).
pub fn plan_with_thumb(list: &DisplayList, thumb_items: usize) -> Plan {
    plan_with_thumb_at(list, thumb_items, 1.0)
}

/// [`plan_with_thumb`] for `scale` device pixels per CSS px (see [`plan_at`]).
pub fn plan_with_thumb_at(list: &DisplayList, thumb_items: usize, scale: f32) -> Plan {
    let len = list.items.len();
    let start = len.saturating_sub(thumb_items);
    // A main-thread plan already covers the whole list.
    // One layer is kept for the thumb.
    let mut p = plan_fitting(list, start, scale, MAX_LAYERS - 1);
    if p.mode == Mode::Threaded && start < len {
        if p.layers.len() >= MAX_LAYERS {
            return main_thread(list, MainThreadReason::TooManyLayers);
        }
        p.layers.push(Layer {
            kind: LayerKind::Thumb,
            items: start..len,
            background: false,
            opens: Vec::new(),
            backdrop: Vec::new(),
            scrolls: Vec::new(),
            stickies: Vec::new(),
            live: false,
        });
    }
    p
}

/// [`plan_prefix`], demoting the scroll layers that a scroll group inside them cannot join
/// (see [`plan_prefix`]) until it plans.
fn plan_demoting(
    list: &DisplayList,
    end: usize,
    scale: f32,
    limit: usize,
    scrolls: Option<&[lode_dom::NodeId]>,
) -> Plan {
    let mut demoted: Vec<lode_dom::NodeId> = Vec::new();
    loop {
        match plan_prefix(list, end, scale, limit, scrolls, &demoted) {
            Ok(plan) => return plan,
            // Each round demotes containers that were layers, so this ends.
            Err(nodes) => demoted.extend(nodes),
        }
    }
}

/// Plans the first `end` items of `list` (a main-thread fallback still covers the whole list)
/// in at most `limit` layers. With `scrolls`, only the scroll groups of those containers (and
/// the groups inside them) may be layers; those of `demoted` never are.
///
/// A scroll group inside a scroll layer is a layer of its own too, moved by the containers
/// around it: the content of the outer container around it is split into one scroll layer
/// before and one after it. When it cannot be one (inside a transform, say), a wheel over it
/// would move the outer box instead: `Err` names the containers of the scroll layers around
/// it, to plan again with those painted as content.
fn plan_prefix(
    list: &DisplayList,
    end: usize,
    scale: f32,
    limit: usize,
    scrolls: Option<&[lode_dom::NodeId]>,
    demoted: &[lode_dom::NodeId],
) -> Result<Plan, Vec<lode_dom::NodeId>> {
    // The open groups: kind and index of the push.
    let mut stack: Vec<(Group, usize)> = Vec::new();
    let mut layers: Vec<Layer> = Vec::new();
    // Start of the open document segment and the clips open there, and start of the open
    // fixed or sticky layer group.
    let mut segment = 0usize;
    let mut segment_opens: Vec<usize> = Vec::new();
    let mut group_start: Option<usize> = None;
    // Whether the fixed or sticky group open now reads what is behind it.
    let mut live = false;
    // The open sticky groups of a sticky layer (their pushes, outermost first), the start of the
    // open part of the innermost one's content, the clips open there, and how many sticky
    // groups the outermost has inside (a sticky group inside another splits the outer one's
    // content around it, like a scroll group inside a scroll layer).
    let mut stuck: Vec<usize> = Vec::new();
    let mut stuck_segment = 0usize;
    let mut stuck_opens: Vec<usize> = Vec::new();
    let mut stuck_parts = 0usize;
    let clip_opens = |stack: &[(Group, usize)]| {
        stack
            .iter()
            .filter(|&&(g, _)| g == Group::Clip)
            .map(|&(_, i)| i)
            .collect::<Vec<_>>()
    };
    // The backdrop-reading groups of the open document segment (see `Layer::backdrop`).
    let mut segment_backdrops: Vec<lode_layout::Rect> = Vec::new();
    // The open scroll groups that are layers (their pushes, outermost first), and for the
    // innermost the start of its open segment, the groups open there but its own, and whether
    // it has a layer yet.
    let mut chain: Vec<usize> = Vec::new();
    let mut scroll_segment = 0usize;
    let mut scroll_opens: Vec<usize> = Vec::new();
    let mut emitted: Vec<bool> = Vec::new();
    // The sticky groups open in the innermost scroll layer, outermost first (see below).
    let mut scroll_stuck: Vec<usize> = Vec::new();
    // The sticky groups open in scroll groups that are content: content too.
    let mut content_stuck: Vec<usize> = Vec::new();
    let clips_only = |stack: &[(Group, usize)]| stack.iter().all(|&(g, _)| g == Group::Clip);
    let port = |i: usize| match list.items.get(i) {
        Some(DisplayItem::PushScroll { scroll }) => Some(scroll.port),
        _ => None,
    };
    let node = |i: usize| match list.items.get(i) {
        Some(DisplayItem::PushScroll { scroll }) => Some(scroll.node),
        _ => None,
    };
    // Whether the scroll group pushed at `i` can be a layer: only rectangle clips, clip paths
    // and the scroll layers around it are open (the compositor cuts the layer to the clips and
    // moves it with the boxes); the clip paths all move with the same box, and their mask (the
    // scrollport of that box) is small enough.
    let can_layer = |stack: &[(Group, usize)], chain: &[usize], i: usize| {
        let depth = |j: usize| chain.iter().filter(|&&c| c < j).count();
        let mut paths = stack
            .iter()
            .filter(|&&(g, _)| g == Group::ClipPath)
            .map(|&(_, j)| depth(j));
        let in_reach = stack.iter().all(|&(g, j)| match g {
            Group::Clip | Group::ClipPath => true,
            Group::Scroll => chain.contains(&j),
            _ => false,
        });
        let mask = match paths.next() {
            None => true,
            Some(d) => {
                paths.all(|e| e == d)
                    && chain
                        .iter()
                        .copied()
                        .chain([i])
                        .nth(d)
                        .and_then(port)
                        .is_some_and(|p| {
                            p.width * scale <= MAX_MASK && p.height * scale <= MAX_MASK
                        })
            }
        };
        in_reach && mask
    };
    let chosen = |item: &DisplayItem, nested: bool| match item {
        DisplayItem::PushScroll { scroll } => {
            !demoted.contains(&scroll.node)
                && (nested || scrolls.is_none_or(|nodes| nodes.contains(&scroll.node)))
        }
        _ => false,
    };
    let opens = |stack: &[(Group, usize)]| stack.iter().map(|&(_, i)| i).collect::<Vec<_>>();
    let all_but = |stack: &[(Group, usize)], own: Option<usize>| {
        stack
            .iter()
            .map(|&(_, i)| i)
            .filter(|&i| Some(i) != own)
            .collect::<Vec<_>>()
    };
    for (i, item) in list.items[..end].iter().enumerate() {
        if fixed_background(item) {
            return Ok(main_thread(list, MainThreadReason::FixedBackground));
        }
        match nest(item) {
            Nest::Push(group) => {
                // A blend or backdrop-filter group above other layers reads what they paint
                // under it. Inside an offscreen group it reads only that group's surface; in a
                // document layer the scene paints the document layers below into its tiles
                // there (`Scene::raster`), which needs the group where the document puts it.
                if !layers.is_empty()
                    && let Some(bounds) = reads_backdrop(item)
                    && !stack.iter().any(|&(g, _)| isolates(g))
                {
                    // In a fixed or sticky layer (outside scroll groups) it reads what moves
                    // under the layer: the layer is painted for each offset (`Layer::live`).
                    if group_start.is_some()
                        && stack
                            .iter()
                            .any(|&(g, _)| matches!(g, Group::Fixed | Group::Sticky))
                        && !stack.iter().any(|&(g, _)| g == Group::Scroll)
                    {
                        live = true;
                    } else if !chain.is_empty() {
                        // In a scroll layer it moves over what it reads: the boxes are painted
                        // as content, in the document layer.
                        return Err(chain.iter().filter_map(|&j| node(j)).collect());
                    } else if let Some(bounds) = on_page(list, &stack, bounds) {
                        segment_backdrops.extend(bounds);
                    } else {
                        return Ok(main_thread(list, MainThreadReason::BlendAcrossLayers));
                    }
                }
                // A scroll group becomes a layer only with nothing but clips and scroll layers
                // around it (see `can_layer`); elsewhere it is content like any other, painted
                // at its offset. Inside a scroll layer, content would take that box's wheels.
                let scroll_layer = group == Group::Scroll
                    && can_layer(&stack, &chain, i)
                    && chosen(item, !chain.is_empty());
                if group == Group::Scroll && !scroll_layer && !chain.is_empty() {
                    return Err(chain.iter().filter_map(|&j| node(j)).collect());
                }
                // The open groups a layer of a scroll layer's content is drawn in again: all but
                // the box's own scroll group and the sticky groups (the compositor moves the
                // layer by them).
                let inner_opens = |stack: &[(Group, usize)], own: Option<usize>| {
                    stack
                        .iter()
                        .filter(|&&(g, j)| Some(j) != own && g != Group::Sticky)
                        .map(|&(_, j)| j)
                        .collect::<Vec<_>>()
                };
                if group == Group::Sticky
                    && stack
                        .iter()
                        .any(|&(g, j)| g == Group::Scroll && !chain.contains(&j))
                {
                    // In a scroll group that is content, painted at its offset: content too.
                    content_stuck.push(i);
                    stack.push((group, i));
                    continue;
                }
                if group == Group::Sticky
                    && let Some(&own) = chain.last()
                {
                    // A sticky group inside a scroll layer moves with that box's scroll: its
                    // content is a scroll layer of its own, moved by the box less the group's
                    // shift for the box's offset (`Layer::stickies`). Only clips that span every
                    // row (it moves relative to them), translations (a frame's document is placed
                    // by one) and sticky groups may be open between; otherwise the boxes are
                    // content.
                    let fits = stack.iter().filter(|&&(_, j)| j > own).all(|&(g, j)| {
                        g == Group::Sticky
                            || (g == Group::Clip && vertically_unbounded(&list.items[j]))
                            || translation(&list.items[j])
                    });
                    if !fits {
                        return Err(chain.iter().filter_map(|&j| node(j)).collect());
                    }
                    if scroll_segment < i {
                        layers.push(Layer {
                            kind: LayerKind::Scroll,
                            items: scroll_segment..i,
                            background: false,
                            opens: std::mem::take(&mut scroll_opens),
                            backdrop: Vec::new(),
                            scrolls: chain.clone(),
                            stickies: scroll_stuck.clone(),
                            live: false,
                        });
                        if let Some(e) = emitted.last_mut() {
                            *e = true;
                        }
                    }
                    scroll_stuck.push(i);
                    scroll_segment = i + 1;
                    stack.push((group, i));
                    scroll_opens = inner_opens(&stack, Some(own));
                    if layers.len() > limit {
                        return Ok(main_thread(list, MainThreadReason::TooManyLayers));
                    }
                    continue;
                }
                if group == Group::Sticky && !stuck.is_empty() {
                    // A sticky group inside a sticky layer is a layer of its own too, moved by
                    // the boxes around it: only clips that span every row may be open in between
                    // (it moves relative to them), and the outer layer must not be live.
                    let fits = !live
                        && stack.iter().all(|&(g, j)| {
                            g == Group::Sticky
                                || (g == Group::Clip && vertically_unbounded(&list.items[j]))
                        });
                    if !fits {
                        return Ok(main_thread(list, MainThreadReason::NestedSticky));
                    }
                    if stuck_segment < i {
                        layers.push(Layer {
                            kind: LayerKind::Sticky,
                            items: stuck_segment..i,
                            background: false,
                            opens: std::mem::take(&mut stuck_opens),
                            backdrop: Vec::new(),
                            scrolls: Vec::new(),
                            stickies: stuck.clone(),
                            live: false,
                        });
                    }
                    stuck_parts += 1;
                    stuck.push(i);
                    stuck_segment = i + 1;
                    stuck_opens = clip_opens(&stack);
                    stack.push((group, i));
                    if layers.len() > limit {
                        return Ok(main_thread(list, MainThreadReason::TooManyLayers));
                    }
                    continue;
                }
                if scroll_layer && !chain.is_empty() {
                    // The outer box's content so far is a layer of its own.
                    if scroll_segment < i {
                        layers.push(Layer {
                            kind: LayerKind::Scroll,
                            items: scroll_segment..i,
                            background: false,
                            opens: std::mem::take(&mut scroll_opens),
                            backdrop: Vec::new(),
                            scrolls: chain.clone(),
                            stickies: Vec::new(),
                            live: false,
                        });
                        if let Some(e) = emitted.last_mut() {
                            *e = true;
                        }
                    }
                } else if matches!(group, Group::Fixed | Group::Sticky) || scroll_layer {
                    // Only clips may be open around a layer group: the layers are drawn in
                    // them again (`Layer::opens`). A fixed group ignores them; a sticky layer
                    // moves, so its clips must not bound it vertically.
                    let fits = (clips_only(&stack) || scroll_layer)
                        && (matches!(group, Group::Fixed | Group::Scroll)
                            || stack
                                .iter()
                                .all(|&(_, j)| vertically_unbounded(&list.items[j])));
                    if !fits {
                        let reason = if group == Group::Fixed {
                            MainThreadReason::NestedFixed
                        } else {
                            MainThreadReason::NestedSticky
                        };
                        return Ok(main_thread(list, reason));
                    }
                    if segment < i {
                        layers.push(Layer {
                            kind: LayerKind::Document,
                            items: segment..i,
                            background: layers.is_empty(),
                            opens: segment_opens.clone(),
                            backdrop: std::mem::take(&mut segment_backdrops),
                            scrolls: Vec::new(),
                            stickies: Vec::new(),
                            live: false,
                        });
                    } else if layers.is_empty() {
                        // A group at the very start still needs the background below it.
                        layers.push(Layer {
                            kind: LayerKind::Document,
                            items: 0..0,
                            background: true,
                            opens: Vec::new(),
                            backdrop: Vec::new(),
                            scrolls: Vec::new(),
                            stickies: Vec::new(),
                            live: false,
                        });
                    }
                    group_start = Some(i);
                    if group == Group::Sticky {
                        stuck = vec![i];
                        stuck_segment = i + 1;
                        stuck_opens = opens(&stack);
                        stuck_parts = 0;
                    }
                }
                if scroll_layer {
                    scroll_opens = opens(&stack);
                    scroll_segment = i + 1;
                    chain.push(i);
                    emitted.push(false);
                }
                stack.push((group, i));
            }
            Nest::Pop(group) => {
                if stack.last().map(|&(g, _)| g) != Some(group) {
                    return Ok(main_thread(list, MainThreadReason::Unbalanced));
                }
                let (_, pushed) = stack.pop().expect("checked above");
                if group == Group::Scroll && chain.last() == Some(&pushed) {
                    // The rest of the box's content (all of it for a box without scroll layers
                    // inside); a box keeps one layer even when it has nothing to paint, for its
                    // wheels.
                    if scroll_segment < i || emitted.last() == Some(&false) {
                        layers.push(Layer {
                            kind: LayerKind::Scroll,
                            items: scroll_segment..i,
                            background: false,
                            opens: std::mem::take(&mut scroll_opens),
                            backdrop: Vec::new(),
                            scrolls: chain.clone(),
                            stickies: Vec::new(),
                            live: false,
                        });
                    }
                    chain.pop();
                    emitted.pop();
                    if !chain.is_empty() {
                        // The outer box's content goes on in a layer of its own.
                        scroll_segment = i + 1;
                        scroll_opens = all_but(&stack, chain.last().copied());
                    } else {
                        group_start = None;
                        segment = i + 1;
                        segment_opens = opens(&stack);
                    }
                } else if group == Group::Sticky && content_stuck.last() == Some(&pushed) {
                    content_stuck.pop();
                } else if group == Group::Sticky && scroll_stuck.last() == Some(&pushed) {
                    // The group's content; the box's content goes on in a layer of its own.
                    if scroll_segment < i {
                        layers.push(Layer {
                            kind: LayerKind::Scroll,
                            items: scroll_segment..i,
                            background: false,
                            opens: std::mem::take(&mut scroll_opens),
                            backdrop: Vec::new(),
                            scrolls: chain.clone(),
                            stickies: scroll_stuck.clone(),
                            live: false,
                        });
                        if let Some(e) = emitted.last_mut() {
                            *e = true;
                        }
                    }
                    scroll_stuck.pop();
                    scroll_segment = i + 1;
                    scroll_opens = stack
                        .iter()
                        .filter(|&&(g, j)| Some(&j) != chain.last() && g != Group::Sticky)
                        .map(|&(_, j)| j)
                        .collect();
                } else if group == Group::Sticky && stuck.len() > 1 {
                    // The inner box's content (all of it but its own inner boxes'); the outer
                    // box's content goes on in a layer of its own.
                    if stuck_segment < i {
                        layers.push(Layer {
                            kind: LayerKind::Sticky,
                            items: stuck_segment..i,
                            background: false,
                            opens: std::mem::take(&mut stuck_opens),
                            backdrop: Vec::new(),
                            scrolls: Vec::new(),
                            stickies: stuck.clone(),
                            live: false,
                        });
                    }
                    stuck.pop();
                    stuck_segment = i + 1;
                    stuck_opens = clip_opens(&stack);
                } else if matches!(group, Group::Fixed | Group::Sticky) {
                    // A fixed or sticky group only opens with clips around it, so this one is a
                    // layer of its own.
                    let start = group_start.take().unwrap_or(i);
                    let around = opens(&stack);
                    let live = std::mem::take(&mut live);
                    layers.push(match group {
                        Group::Fixed => Layer {
                            kind: LayerKind::Viewport,
                            items: start..i + 1,
                            background: false,
                            opens: Vec::new(),
                            backdrop: Vec::new(),
                            scrolls: Vec::new(),
                            stickies: Vec::new(),
                            live,
                        },
                        // Without the push and pop: the layer is painted at the box's place
                        // in flow (where the container is not scrolled), and the compositor
                        // moves it. After sticky boxes inside, the rest of the content.
                        _ => {
                            if live && stuck_parts > 0 {
                                return Ok(main_thread(list, MainThreadReason::BlendAcrossLayers));
                            }
                            Layer {
                                kind: LayerKind::Sticky,
                                items: if stuck_parts > 0 {
                                    stuck_segment
                                } else {
                                    start + 1
                                }..i,
                                background: false,
                                opens: if stuck_parts > 0 {
                                    std::mem::take(&mut stuck_opens)
                                } else {
                                    around.clone()
                                },
                                backdrop: Vec::new(),
                                scrolls: Vec::new(),
                                stickies: vec![start],
                                live,
                            }
                        }
                    });
                    if group == Group::Sticky {
                        stuck.clear();
                    }
                    segment = i + 1;
                    segment_opens = around;
                }
            }
            Nest::Leaf => {}
        }
        if layers.len() > limit {
            return Ok(main_thread(list, MainThreadReason::TooManyLayers));
        }
    }
    if !stack.is_empty() {
        return Ok(main_thread(list, MainThreadReason::Unbalanced));
    }
    if segment < end || layers.is_empty() {
        layers.push(Layer {
            kind: LayerKind::Document,
            items: segment..end,
            background: layers.is_empty(),
            opens: segment_opens,
            backdrop: segment_backdrops,
            scrolls: Vec::new(),
            stickies: Vec::new(),
            live: false,
        });
    }
    if layers.len() > limit {
        return Ok(main_thread(list, MainThreadReason::TooManyLayers));
    }
    if !backdrops_clear(list, &layers, scale) {
        return Ok(main_thread(list, MainThreadReason::BlendAcrossLayers));
    }
    Ok(Plan {
        mode: Mode::Threaded,
        layers,
    })
}

/// Whether no layer that moves on its own ever paints under a [`Layer::backdrop`] of a layer
/// above it: then what is behind such a group is only the document layers below, which
/// `Scene::raster` paints in. A fixed layer can be anywhere down the page and right of where
/// it is in the viewport (the page scrolls to `x >= 0`), a sticky one anywhere its box
/// can stick, a scroll layer's content anywhere in the scrollport of the outermost box it is in. A CSS and a device pixel of
/// slack on every side cover the rounding to device pixels (`Scene::backdrop_regions`).
fn backdrops_clear(list: &DisplayList, layers: &[Layer], scale: f32) -> bool {
    let slack = 1.0 + 1.0 / scale.max(1.0 / 64.0);
    let bounds = |items: Range<usize>| list.items.get(items).and_then(lode_paint::paint_bounds);
    let empty = |b: &lode_paint::DamageRect| b.right <= b.left || b.bottom <= b.top;
    for (k, layer) in layers.iter().enumerate() {
        for r in &layer.backdrop {
            let (left, top) = (r.x - slack, r.y - slack);
            let (right, bottom) = (r.x + r.width + slack, r.y + r.height + slack);
            if !(left.is_finite() && top.is_finite() && right.is_finite() && bottom.is_finite()) {
                return false;
            }
            for below in &layers[..k] {
                let meets = match below.kind {
                    LayerKind::Document | LayerKind::Thumb => false,
                    LayerKind::Viewport => {
                        let items = below.items.start + 1..below.items.end.saturating_sub(1);
                        match bounds(items) {
                            Some(b) => !empty(&b) && b.left < right,
                            None => true,
                        }
                    }
                    LayerKind::Sticky => match bounds(below.items.clone()) {
                        Some(b) => {
                            let (up, down) = sticky_reach(list, &below.stickies);
                            !empty(&b)
                                && b.left < right
                                && left < b.right
                                && b.top + up < bottom
                                && top < b.bottom + down
                        }
                        None => true,
                    },
                    // The outermost box it is in bounds where it can be.
                    LayerKind::Scroll => {
                        match below.scrolls.first().and_then(|&i| list.items.get(i)) {
                            Some(DisplayItem::PushScroll { scroll }) => {
                                let p = scroll.port;
                                p.x < right
                                    && left < p.x + p.width
                                    && p.y < bottom
                                    && top < p.y + p.height
                            }
                            _ => true,
                        }
                    }
                };
                if meets {
                    return false;
                }
            }
        }
    }
    true
}

/// Where `r`, inside the open groups `stack` of a document layer, is on the page: cut to the
/// clips, moved by the scroll groups (painted at their offsets there) and transforms.
/// `Some(None)` when nothing of it shows; `None` when a group moves with the page's scroll or
/// has no affine matrix.
fn on_page(
    list: &DisplayList,
    stack: &[(Group, usize)],
    r: lode_layout::Rect,
) -> Option<Option<lode_layout::Rect>> {
    let (mut x0, mut y0, mut x1, mut y1) = (r.x, r.y, r.x + r.width, r.y + r.height);
    for &(group, i) in stack.iter().rev() {
        match (group, list.items.get(i)?) {
            (Group::Clip, DisplayItem::PushClip { rect }) => {
                (x0, x1) = (x0.max(rect.x), x1.min(rect.x + rect.width));
                (y0, y1) = (y0.max(rect.y), y1.min(rect.y + rect.height));
                if x0 >= x1 || y0 >= y1 {
                    return Some(None);
                }
            }
            (Group::Scroll, DisplayItem::PushScroll { scroll }) => {
                (x0, x1) = (x0 - scroll.offset.x, x1 - scroll.offset.x);
                (y0, y1) = (y0 - scroll.offset.y, y1 - scroll.offset.y);
            }
            (Group::Transform, DisplayItem::PushTransform { matrix, .. }) => {
                let [a, b, c, d, e, f] = *matrix;
                let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
                    .map(|(x, y)| (a * x + c * y + e, b * x + d * y + f));
                (x0, x1) = extent(corners.map(|p| p.0));
                (y0, y1) = extent(corners.map(|p| p.1));
            }
            (Group::Transform | Group::Fixed | Group::Sticky, _) => return None,
            _ => {}
        }
    }
    let finite = [x0, y0, x1, y1].iter().all(|v| v.is_finite());
    finite.then_some(Some(lode_layout::Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }))
}

/// The least and the greatest of `v`.
fn extent(v: [f32; 4]) -> (f32, f32) {
    v.iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &x| {
            (lo.min(x), hi.max(x))
        })
}

/// How far up and down a sticky layer can be from its place in flow: the ranges of the boxes
/// it is in, each of which moves relative to the ones around it.
fn sticky_reach(list: &DisplayList, stickies: &[usize]) -> (f32, f32) {
    stickies
        .iter()
        .fold((0.0, 0.0), |(up, down), &i| match list.items.get(i) {
            Some(DisplayItem::PushSticky { shift }) => (
                up + shift.lo.min(shift.hi).min(0.0),
                down + shift.lo.max(shift.hi).max(0.0),
            ),
            _ => (f32::NEG_INFINITY, f32::INFINITY),
        })
}

/// The bounds of a group that reads what is painted behind it: a backdrop filter, or a blend
/// in any mode but `normal` (which only isolates).
fn reads_backdrop(item: &DisplayItem) -> Option<lode_layout::Rect> {
    match item {
        DisplayItem::PushBackdropFilter { bounds, .. } => Some(*bounds),
        DisplayItem::PushBlend { bounds, mode } if *mode != lode_css::BlendMode::Normal => {
            Some(*bounds)
        }
        _ => None,
    }
}

/// Whether a group paints into an offscreen surface of its own, which a blend or backdrop
/// filter inside it reads instead of the page.
fn isolates(group: Group) -> bool {
    matches!(
        group,
        Group::Layer | Group::Filter | Group::Backdrop | Group::Blend | Group::BackgroundBlend
    )
}

/// Whether `item` is a 2D transform group that only translates: a box shifted up or down in
/// it moves by as much on the page.
fn translation(item: &DisplayItem) -> bool {
    matches!(item, DisplayItem::PushTransform { matrix: [a, b, c, d, ..], .. }
        if *a == 1.0 && *b == 0.0 && *c == 0.0 && *d == 1.0)
}

/// Whether `item` is a clip that spans every row a page can have (`overflow-x: clip` and the
/// like): moving what it clips up or down does not change what it cuts off.
fn vertically_unbounded(item: &DisplayItem) -> bool {
    const FAR: f32 = 1.0e6;
    matches!(item, DisplayItem::PushClip { rect } if rect.y <= -FAR && rect.y + rect.height >= FAR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lode_css::Color;
    use lode_layout::Rect;

    fn rect() -> DisplayItem {
        DisplayItem::SolidRect {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            color: Color::BLACK,
        }
    }

    fn list(items: Vec<DisplayItem>) -> DisplayList {
        DisplayList {
            background: Color::WHITE,
            items,
        }
    }

    fn clip() -> DisplayItem {
        DisplayItem::PushClip {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
        }
    }

    fn layer() -> DisplayItem {
        DisplayItem::PushLayer {
            bounds: Rect {
                x: 0.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
            opacity: 0.5,
        }
    }

    #[test]
    fn the_thumb_is_a_layer_of_its_own_on_top() {
        let l = list(vec![
            rect(),
            DisplayItem::PushFixed,
            rect(),
            DisplayItem::PopFixed,
            rect(),
        ]);
        let p = plan_with_thumb(&l, 1);
        assert_eq!(p.mode, Mode::Threaded);
        let kinds: Vec<_> = p.layers.iter().map(|l| (l.kind, l.items.clone())).collect();
        assert_eq!(
            kinds,
            vec![
                (LayerKind::Document, 0..1),
                (LayerKind::Viewport, 1..4),
                (LayerKind::Thumb, 4..5),
            ]
        );
        // A main-thread page keeps its thumb in its single layer.
        let l = list(vec![
            layer(),
            DisplayItem::PushFixed,
            DisplayItem::PopFixed,
            DisplayItem::PopLayer,
            rect(),
        ]);
        let p = plan_with_thumb(&l, 1);
        assert_eq!(p.mode, Mode::MainThread(MainThreadReason::NestedFixed));
        assert_eq!(p.layers.len(), 1);
        assert_eq!(p.layers[0].items, 0..5);
    }

    #[test]
    fn a_plain_page_is_one_document_layer() {
        let l = list(vec![rect(), rect()]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        assert_eq!(
            p.layers,
            vec![Layer {
                kind: LayerKind::Document,
                items: 0..2,
                background: true,
                opens: Vec::new(),
                backdrop: Vec::new(),
                scrolls: Vec::new(),
                stickies: Vec::new(),
                live: false,
            }]
        );
    }

    #[test]
    fn an_empty_page_still_has_its_background_layer() {
        let p = plan(&list(Vec::new()), false);
        assert_eq!(p.mode, Mode::Threaded);
        assert_eq!(p.layers.len(), 1);
        assert!(p.layers[0].background);
    }

    #[test]
    fn a_fixed_group_splits_the_page_in_paint_order() {
        let l = list(vec![
            rect(),
            DisplayItem::PushFixed,
            rect(),
            DisplayItem::PopFixed,
            rect(),
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        let kinds: Vec<_> = p
            .layers
            .iter()
            .map(|l| (l.kind, l.items.clone(), l.background))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (LayerKind::Document, 0..1, true),
                (LayerKind::Viewport, 1..4, false),
                (LayerKind::Document, 4..5, false),
            ]
        );
    }

    fn scroll() -> DisplayItem {
        DisplayItem::PushScroll {
            scroll: lode_paint::ScrollLayer {
                node: lode_dom::Document::new().root(),
                offset: lode_layout::Point { x: 0.0, y: 20.0 },
                port: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 5.0,
                    height: 5.0,
                },
                max_x: 0.0,
                max_y: 100.0,
                chain: true,
            },
        }
    }

    fn transform3d() -> DisplayItem {
        DisplayItem::PushTransform3d {
            bounds: Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.001, 0.0, 1.0],
        }
    }

    #[test]
    fn a_projective_transform_is_never_a_layer_boundary() {
        // The projective group stays inside the document layer, where `lode_paint`
        // rasterizes it through its homography; a scroll group inside it is content, not a
        // compositor layer.
        let l = list(vec![
            rect(),
            transform3d(),
            scroll(),
            rect(),
            DisplayItem::PopScroll,
            DisplayItem::PopTransform,
            rect(),
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        assert_eq!(p.layers.len(), 1);
        assert_eq!(p.layers[0].items, 0..7);
        // A fixed group inside it cannot become a viewport layer: compositor layers are
        // drawn with an affine matrix and cannot apply the homography.
        let l = list(vec![
            transform3d(),
            DisplayItem::PushFixed,
            rect(),
            DisplayItem::PopFixed,
            DisplayItem::PopTransform,
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::MainThread(MainThreadReason::NestedFixed));
    }

    #[test]
    fn a_scroll_group_in_clips_is_a_layer_and_elsewhere_content() {
        let l = list(vec![
            rect(),
            clip(),
            scroll(),
            rect(),
            DisplayItem::PopScroll,
            DisplayItem::PopClip,
            rect(),
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        let kinds: Vec<_> = p
            .layers
            .iter()
            .map(|l| (l.kind, l.items.clone(), l.opens.clone()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (LayerKind::Document, 0..2, vec![]),
                (LayerKind::Scroll, 3..4, vec![1]),
                (LayerKind::Document, 5..7, vec![1]),
            ]
        );
        // Inside a clip path too (a rounded box): the compositor draws it through a mask, if
        // the mask is not too big.
        let path = || DisplayItem::PushClipPath {
            bounds: Rect::default(),
            shape: Box::new(lode_paint::ClipShape::Ellipse {
                cx: 2.0,
                cy: 2.0,
                rx: 2.0,
                ry: 2.0,
            }),
        };
        let l = list(vec![
            clip(),
            path(),
            scroll(),
            rect(),
            DisplayItem::PopScroll,
            DisplayItem::PopClipPath,
            DisplayItem::PopClip,
            rect(),
        ]);
        let kinds: Vec<_> = plan(&l, false)
            .layers
            .iter()
            .map(|l| (l.kind, l.items.clone(), l.opens.clone()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (LayerKind::Document, 0..2, vec![]),
                (LayerKind::Scroll, 3..4, vec![0, 1]),
                (LayerKind::Document, 5..8, vec![0, 1]),
            ]
        );
        // The port is 5 px square: at 500 device px per px its mask is too big.
        let p = plan_at(&l, false, 500.0);
        assert_eq!(p.mode, Mode::Threaded);
        assert_eq!(p.layers.len(), 1);
        // Square clips alone need no mask.
        let l = list(vec![
            clip(),
            scroll(),
            rect(),
            DisplayItem::PopScroll,
            DisplayItem::PopClip,
        ]);
        assert_eq!(plan_at(&l, false, 500.0).layers.len(), 3);
        // In an opacity group the compositor cannot cut it out: it is painted with the group,
        // at its offset.
        let l = list(vec![
            layer(),
            clip(),
            scroll(),
            rect(),
            DisplayItem::PopScroll,
            DisplayItem::PopClip,
            DisplayItem::PopLayer,
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        assert_eq!(p.layers.len(), 1);
        assert_eq!(p.layers[0].kind, LayerKind::Document);
    }

    /// The scroll group of a container of its own.
    fn scroll_of(doc: &mut lode_dom::Document) -> DisplayItem {
        let DisplayItem::PushScroll { mut scroll } = scroll() else {
            unreachable!()
        };
        scroll.node = doc.create_element("div", Vec::new());
        DisplayItem::PushScroll { scroll }
    }

    #[test]
    fn a_scroll_group_in_a_scroll_layer_is_a_layer_moved_by_both_boxes() {
        let mut doc = lode_dom::Document::new();
        let (outer, inner) = (scroll_of(&mut doc), scroll_of(&mut doc));
        let l = list(vec![
            rect(),
            clip(),
            outer.clone(),
            rect(),
            clip(),
            inner.clone(),
            rect(),
            DisplayItem::PopScroll,
            DisplayItem::PopClip,
            rect(),
            DisplayItem::PopScroll,
            DisplayItem::PopClip,
            rect(),
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        let layers: Vec<_> = p
            .layers
            .iter()
            .map(|l| (l.kind, l.items.clone(), l.opens.clone(), l.scrolls.clone()))
            .collect();
        // The outer box's content before and after the inner box is a layer of its own; the
        // one after starts inside the inner box's clip, which it pops.
        assert_eq!(
            layers,
            vec![
                (LayerKind::Document, 0..2, vec![], vec![]),
                (LayerKind::Scroll, 3..5, vec![1], vec![2]),
                (LayerKind::Scroll, 6..7, vec![1, 2, 4], vec![2, 5]),
                (LayerKind::Scroll, 8..10, vec![1, 4], vec![2]),
                (LayerKind::Document, 11..13, vec![1], vec![]),
            ]
        );
        // An inner box the compositor cannot cut out (in an opacity group) would take the
        // outer box's wheels: both are painted as content then.
        let l = list(vec![
            clip(),
            outer,
            layer(),
            clip(),
            inner,
            rect(),
            DisplayItem::PopScroll,
            DisplayItem::PopClip,
            DisplayItem::PopLayer,
            DisplayItem::PopScroll,
            DisplayItem::PopClip,
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        assert_eq!(p.layers.len(), 1);
        assert_eq!(p.layers[0].kind, LayerKind::Document);
    }

    fn sticky() -> DisplayItem {
        DisplayItem::PushSticky {
            shift: lode_layout::StickyShift {
                top: Some(0.0),
                bottom: None,
                lo: 0.0,
                hi: 100.0,
                outer: Default::default(),
            },
        }
    }

    #[test]
    fn a_sticky_group_is_a_layer_without_its_push_and_pop() {
        let l = list(vec![
            rect(),
            sticky(),
            rect(),
            DisplayItem::PopSticky,
            rect(),
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        let kinds: Vec<_> = p
            .layers
            .iter()
            .map(|l| (l.kind, l.items.clone(), l.background))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (LayerKind::Document, 0..1, true),
                (LayerKind::Sticky, 2..3, false),
                (LayerKind::Document, 4..5, false),
            ]
        );
        // Inside another group (or with a fixed group inside) it is painted on the main thread.
        let nested = list(vec![
            clip(),
            sticky(),
            DisplayItem::PopSticky,
            DisplayItem::PopClip,
        ]);
        assert_eq!(
            plan(&nested, false).mode,
            Mode::MainThread(MainThreadReason::NestedSticky)
        );
        let fixed_inside = list(vec![
            sticky(),
            DisplayItem::PushFixed,
            DisplayItem::PopFixed,
            DisplayItem::PopSticky,
        ]);
        assert_eq!(
            plan(&fixed_inside, false).mode,
            Mode::MainThread(MainThreadReason::NestedFixed)
        );
    }

    #[test]
    fn a_sticky_group_in_a_sticky_group_splits_it_into_layers_that_name_both() {
        let l = list(vec![
            rect(),
            sticky(),
            rect(),
            sticky(),
            rect(),
            DisplayItem::PopSticky,
            rect(),
            DisplayItem::PopSticky,
            rect(),
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        let kinds: Vec<_> = p
            .layers
            .iter()
            .map(|l| (l.kind, l.items.clone(), l.stickies.clone()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (LayerKind::Document, 0..1, vec![]),
                (LayerKind::Sticky, 2..3, vec![1]),
                (LayerKind::Sticky, 4..5, vec![1, 3]),
                (LayerKind::Sticky, 6..7, vec![1]),
                (LayerKind::Document, 8..9, vec![]),
            ]
        );
        // In a clip that bounds it vertically, the inner group is painted on the main thread.
        let clipped = list(vec![
            sticky(),
            clip(),
            sticky(),
            rect(),
            DisplayItem::PopSticky,
            DisplayItem::PopClip,
            DisplayItem::PopSticky,
        ]);
        assert_eq!(
            plan(&clipped, false).mode,
            Mode::MainThread(MainThreadReason::NestedSticky)
        );
    }

    #[test]
    fn a_fixed_group_first_keeps_a_background_layer_below_it() {
        let l = list(vec![DisplayItem::PushFixed, rect(), DisplayItem::PopFixed]);
        let p = plan(&l, false);
        assert_eq!(p.layers.len(), 2);
        assert_eq!(p.layers[0].items, 0..0);
        assert!(p.layers[0].background);
        assert_eq!(p.layers[1].kind, LayerKind::Viewport);
    }

    #[test]
    fn a_nested_fixed_group_is_painted_on_the_main_thread() {
        let l = list(vec![
            layer(),
            DisplayItem::PushFixed,
            rect(),
            DisplayItem::PopFixed,
            DisplayItem::PopLayer,
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::MainThread(MainThreadReason::NestedFixed));
        assert_eq!(p.layers.len(), 1);
        assert_eq!(p.layers[0].kind, LayerKind::Viewport);
        assert_eq!(p.layers[0].items, 0..5);
    }

    #[test]
    fn layers_cut_out_of_clips_are_drawn_in_them_again() {
        // A clip as wide as the page and as tall as any page (`overflow-x: clip`).
        let wide = DisplayItem::PushClip {
            rect: Rect {
                x: 0.0,
                y: -1.0e7,
                width: 300.0,
                height: 2.0e7,
            },
        };
        let l = list(vec![
            wide.clone(),
            rect(),
            sticky(),
            rect(),
            DisplayItem::PopSticky,
            clip(),
            DisplayItem::PushFixed,
            rect(),
            DisplayItem::PopFixed,
            DisplayItem::PopClip,
            rect(),
            DisplayItem::PopClip,
            rect(),
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        let layers: Vec<_> = p
            .layers
            .iter()
            .map(|l| (l.kind, l.items.clone(), l.opens.clone()))
            .collect();
        assert_eq!(
            layers,
            vec![
                (LayerKind::Document, 0..2, vec![]),
                (LayerKind::Sticky, 3..4, vec![0]),
                (LayerKind::Document, 5..6, vec![0]),
                (LayerKind::Viewport, 6..9, vec![]),
                (LayerKind::Document, 9..13, vec![0, 5]),
            ]
        );
        // A clip with a top or bottom would move with a sticky layer: the main thread paints it.
        let l = list(vec![
            clip(),
            sticky(),
            DisplayItem::PopSticky,
            DisplayItem::PopClip,
        ]);
        assert_eq!(
            plan(&l, false).mode,
            Mode::MainThread(MainThreadReason::NestedSticky)
        );
    }

    #[test]
    fn groups_that_do_not_close_in_order_are_painted_on_the_main_thread() {
        let l = list(vec![clip(), DisplayItem::PopLayer]);
        assert_eq!(
            plan(&l, false).mode,
            Mode::MainThread(MainThreadReason::Unbalanced)
        );
        let open = list(vec![clip(), rect()]);
        assert_eq!(
            plan(&open, false).mode,
            Mode::MainThread(MainThreadReason::Unbalanced)
        );
    }

    #[test]
    fn a_scroll_dependent_list_is_painted_on_the_main_thread() {
        let p = plan(&list(vec![rect()]), true);
        assert_eq!(
            p.mode,
            Mode::MainThread(MainThreadReason::ScrollDependentList)
        );
    }

    fn at(x: f32) -> Rect {
        Rect {
            x,
            y: 0.0,
            width: 5.0,
            height: 5.0,
        }
    }

    fn blend(x: f32) -> DisplayItem {
        DisplayItem::PushBlend {
            bounds: at(x),
            mode: lode_css::BlendMode::Multiply,
        }
    }

    fn fixed_at(x: f32) -> [DisplayItem; 3] {
        [
            DisplayItem::PushFixed,
            DisplayItem::SolidRect {
                rect: at(x),
                color: Color::BLACK,
            },
            DisplayItem::PopFixed,
        ]
    }

    #[test]
    fn a_blend_above_a_fixed_layer_that_can_reach_it_is_painted_on_the_main_thread() {
        let mut before = vec![blend(0.0), rect(), DisplayItem::PopBlend];
        before.extend(fixed_at(0.0));
        let p = plan(&list(before), false);
        assert_eq!(p.mode, Mode::Threaded);
        assert!(p.layers.iter().all(|l| l.backdrop.is_empty()));
        // The fixed box is right of the blend: scrolling only moves it further right.
        let mut beside = fixed_at(20.0).to_vec();
        beside.extend([blend(0.0), rect(), DisplayItem::PopBlend]);
        let p = plan(&list(beside), false);
        assert_eq!(p.mode, Mode::Threaded);
        assert_eq!(p.layers[2].backdrop, vec![at(0.0)]);
        let mut after = fixed_at(0.0).to_vec();
        after.extend([blend(30.0), rect(), DisplayItem::PopBlend]);
        assert_eq!(
            plan(&list(after), false).mode,
            Mode::MainThread(MainThreadReason::BlendAcrossLayers)
        );
    }

    #[test]
    fn a_blend_in_a_fixed_layer_makes_it_live() {
        // A frosted header reads the page that scrolls under it: its layer is painted for each
        // offset.
        let items = vec![
            rect(),
            DisplayItem::PushFixed,
            blend(0.0),
            rect(),
            DisplayItem::PopBlend,
            DisplayItem::PopFixed,
            rect(),
        ];
        let p = plan(&list(items), false);
        assert_eq!(p.mode, Mode::Threaded);
        let kinds: Vec<_> = p.layers.iter().map(|l| (l.kind, l.live)).collect();
        assert_eq!(
            kinds,
            [
                (LayerKind::Document, false),
                (LayerKind::Viewport, true),
                (LayerKind::Document, false)
            ]
        );
        // Isolated (in an opacity group) it reads only that group.
        let items = vec![
            rect(),
            DisplayItem::PushFixed,
            DisplayItem::PushLayer {
                bounds: at(0.0),
                opacity: 0.5,
            },
            blend(0.0),
            DisplayItem::PopBlend,
            DisplayItem::PopLayer,
            DisplayItem::PopFixed,
        ];
        let p = plan(&list(items), false);
        assert!(p.layers.iter().all(|l| !l.live));
    }

    #[test]
    fn only_a_blend_that_reads_the_page_is_recorded() {
        let mut items = fixed_at(20.0).to_vec();
        // Normal blending only isolates; a blend in a filter group reads the group's surface.
        items.extend([
            DisplayItem::PushBlend {
                bounds: at(0.0),
                mode: lode_css::BlendMode::Normal,
            },
            DisplayItem::PopBlend,
            DisplayItem::PushFilter {
                bounds: at(0.0),
                filters: Vec::new(),
            },
            blend(0.0),
            DisplayItem::PopBlend,
            DisplayItem::PopFilter,
        ]);
        let p = plan(&list(items.clone()), false);
        assert_eq!(p.mode, Mode::Threaded);
        assert!(p.layers.iter().all(|l| l.backdrop.is_empty()));
        // In a transform the group is where the matrix puts its bounds: turned a quarter here,
        // and then moved.
        let turned = |x: f32| {
            let mut items = fixed_at(20.0).to_vec();
            items.extend([
                DisplayItem::PushTransform {
                    bounds: at(0.0),
                    matrix: [0.0, 1.0, -1.0, 0.0, x, 40.0],
                },
                blend(3.0),
                DisplayItem::PopBlend,
                DisplayItem::PopTransform,
            ]);
            plan(&list(items), false)
        };
        let (at, turned_at) = (at(3.0), turned(12.0));
        assert_eq!(turned_at.mode, Mode::Threaded);
        let moved = Rect {
            x: 12.0 - at.y - at.height,
            y: 40.0 + at.x,
            width: at.height,
            height: at.width,
        };
        assert_eq!(turned_at.layers[2].backdrop, vec![moved]);
        assert_eq!(
            turned(60.0).mode,
            Mode::MainThread(MainThreadReason::BlendAcrossLayers)
        );
    }

    #[test]
    fn a_blend_in_a_scroll_box_makes_it_content() {
        // The box is scrolled 20 px down: the blend is that much higher on the page, and cut to
        // the box's clip.
        let items = vec![
            rect(),
            clip(),
            scroll(),
            DisplayItem::PushBlend {
                bounds: Rect {
                    x: 1.0,
                    y: 18.0,
                    width: 30.0,
                    height: 6.0,
                },
                mode: lode_css::BlendMode::Multiply,
            },
            rect(),
            DisplayItem::PopBlend,
            DisplayItem::PopScroll,
            DisplayItem::PopClip,
        ];
        let p = plan(&list(items.clone()), false);
        assert_eq!(p.mode, Mode::Threaded);
        assert_eq!(p.layers.len(), 1);
        // Above a fixed layer the document layers below are painted into its tiles.
        let mut above = fixed_at(20.0).to_vec();
        above.extend(items);
        let p = plan(&list(above), false);
        assert_eq!(p.mode, Mode::Threaded);
        assert!(p.layers.iter().all(|l| l.kind != LayerKind::Scroll));
        assert_eq!(
            p.layers[2].backdrop,
            vec![Rect {
                x: 1.0,
                y: 0.0,
                width: 4.0,
                height: 4.0,
            }]
        );
    }

    #[test]
    fn a_blend_away_from_where_a_sticky_box_can_be_is_clear_of_it() {
        // The sticky box is at 0 to 10 px and can be up to 100 px lower.
        let page = |y: f32| {
            let r = Rect { y, ..at(0.0) };
            let mode = lode_css::BlendMode::Multiply;
            list(vec![
                sticky(),
                rect(),
                DisplayItem::PopSticky,
                DisplayItem::PushBlend { bounds: r, mode },
                rect(),
                DisplayItem::PopBlend,
            ])
        };
        assert_eq!(
            plan(&page(105.0), false).mode,
            Mode::MainThread(MainThreadReason::BlendAcrossLayers)
        );
        assert_eq!(plan(&page(115.0), false).mode, Mode::Threaded);
    }

    #[test]
    fn the_biggest_scroll_containers_that_fit_are_layers_and_the_rest_content() {
        let mut doc = lode_dom::Document::new();
        let nodes: Vec<_> = (0..MAX_LAYERS)
            .map(|_| doc.create_element("div", Vec::new()))
            .collect();
        // Each container paints twice (two groups), so it costs up to four layers; the
        // biggest is the last.
        let group = |i: usize| {
            let DisplayItem::PushScroll { mut scroll } = scroll() else {
                unreachable!()
            };
            scroll.node = nodes[i];
            scroll.port.width = 5.0 + i as f32;
            [
                DisplayItem::PushScroll { scroll },
                rect(),
                DisplayItem::PopScroll,
                rect(),
            ]
        };
        let mut items = Vec::new();
        for _ in 0..2 {
            for i in 0..MAX_LAYERS {
                items.extend(group(i));
            }
        }
        let l = list(items);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::Threaded);
        assert!(p.layers.len() <= MAX_LAYERS);
        let layered: Vec<_> = p
            .layers
            .iter()
            .filter(|ly| ly.kind == LayerKind::Scroll)
            .map(|ly| match &l.items[ly.items.start - 1] {
                DisplayItem::PushScroll { scroll } => scroll.node,
                _ => unreachable!(),
            })
            .collect();
        assert!(!layered.is_empty());
        // Both groups of a kept container, and only the biggest containers.
        let kept: std::collections::BTreeSet<_> = layered.iter().copied().collect();
        assert_eq!(layered.len(), 2 * kept.len());
        let smallest = MAX_LAYERS - kept.len();
        assert!(
            kept.iter().all(|n| nodes[smallest..].contains(n)),
            "{kept:?}"
        );
        // The thumb's layer is kept free too.
        let t = plan_with_thumb(&l, 1);
        assert_eq!(t.mode, Mode::Threaded);
        assert_eq!(t.layers.last().map(|ly| ly.kind), Some(LayerKind::Thumb));
    }

    #[test]
    fn too_many_fixed_groups_are_painted_on_the_main_thread() {
        let mut items = Vec::new();
        for _ in 0..MAX_LAYERS {
            items.extend([rect(), DisplayItem::PushFixed, DisplayItem::PopFixed]);
        }
        assert_eq!(
            plan(&list(items), false).mode,
            Mode::MainThread(MainThreadReason::TooManyLayers)
        );
    }
}
