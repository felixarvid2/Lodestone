//! Splitting a display list into compositor layers.
//!
//! The compositor scrolls by moving rasterized tiles instead of painting again. That is only
//! right for content that moves with the document. The plan finds what does not:
//!
//! - A top-level `position: fixed` group ([`DisplayItem::PushFixed`] outside any other group)
//!   stays put while the page scrolls. It becomes a viewport layer of its own, and the items
//!   before and after it become separate document layers, so the paint order is kept.
//! - Anything else that depends on the scroll offset (a fixed group nested in another group, a
//!   `background-attachment: fixed` layer, an unbalanced group) cannot be split. The whole page
//!   is then one viewport layer painted for one scroll offset on the main thread, as today.
//! - A `mix-blend-mode` or `backdrop-filter` group blends with what is painted below it. Below a
//!   fixed layer that is in another layer, so a page with one after a fixed group is also
//!   painted on the main thread.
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
    /// The page's scrollbar thumb (the list's last items): painted once for the whole
    /// viewport at the scene's scroll offset and moved vertically by a fraction of the scroll
    /// (see [`crate::Scene::with_thumb`]).
    Thumb,
}

/// One compositor layer: a range of display items painted onto a surface of their own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    /// How the layer moves.
    pub kind: LayerKind,
    /// The display items it paints (indices into [`DisplayList::items`]).
    pub items: Range<usize>,
    /// Whether it paints the opaque white canvas and the page background first. Only the
    /// bottom layer does; the layers above it are transparent where they paint nothing.
    pub background: bool,
}

/// Why a page must be painted on the main thread for each scroll offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MainThreadReason {
    /// The embedder said the display list depends on the scroll offset (sticky boxes).
    ScrollDependentList,
    /// A `position: fixed` group inside another group.
    NestedFixed,
    /// A `background-attachment: fixed` layer.
    FixedBackground,
    /// A `mix-blend-mode` or `backdrop-filter` group above a fixed layer.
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
#[derive(Clone, Debug, PartialEq, Eq)]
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
        D::PushTransform { .. } => Nest::Push(Group::Transform),
        D::PopTransform => Nest::Pop(Group::Transform),
        D::PushFixed => Nest::Push(Group::Fixed),
        D::PopFixed => Nest::Pop(Group::Fixed),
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
        }],
    }
}

/// Plans the layers of `list`. `scroll_dependent` is the embedder's word that the list itself
/// was built for one scroll offset. O(items), no allocation beyond the plan and the group stack.
pub fn plan(list: &DisplayList, scroll_dependent: bool) -> Plan {
    if scroll_dependent {
        return main_thread(list, MainThreadReason::ScrollDependentList);
    }
    plan_prefix(list, list.items.len())
}

/// [`plan`] for a list whose last `thumb_items` items are the page's scrollbar thumb: the rest
/// is planned as usual and the thumb becomes a [`LayerKind::Thumb`] layer on top. A page that
/// must be painted on the main thread is planned whole (its thumb is then painted for the
/// scene's offset like everything else).
pub fn plan_with_thumb(list: &DisplayList, thumb_items: usize) -> Plan {
    let len = list.items.len();
    let start = len.saturating_sub(thumb_items);
    // A main-thread plan already covers the whole list.
    let mut p = plan_prefix(list, start);
    if p.mode == Mode::Threaded && start < len {
        if p.layers.len() >= MAX_LAYERS {
            return main_thread(list, MainThreadReason::TooManyLayers);
        }
        p.layers.push(Layer {
            kind: LayerKind::Thumb,
            items: start..len,
            background: false,
        });
    }
    p
}

/// Plans the first `end` items of `list` (a main-thread fallback still covers the whole list).
fn plan_prefix(list: &DisplayList, end: usize) -> Plan {
    let mut stack: Vec<Group> = Vec::new();
    let mut layers: Vec<Layer> = Vec::new();
    // Start of the open document segment, and of the open top-level fixed group.
    let mut segment = 0usize;
    let mut fixed_start: Option<usize> = None;
    let mut blend_needs_backdrop = false;
    for (i, item) in list.items[..end].iter().enumerate() {
        if fixed_background(item) {
            return main_thread(list, MainThreadReason::FixedBackground);
        }
        match nest(item) {
            Nest::Push(group) => {
                if matches!(group, Group::Blend | Group::Backdrop) && !layers.is_empty() {
                    blend_needs_backdrop = true;
                }
                if group == Group::Fixed {
                    if !stack.is_empty() {
                        return main_thread(list, MainThreadReason::NestedFixed);
                    }
                    if segment < i {
                        layers.push(Layer {
                            kind: LayerKind::Document,
                            items: segment..i,
                            background: layers.is_empty(),
                        });
                    } else if layers.is_empty() {
                        // A fixed group at the very start still needs the background below it.
                        layers.push(Layer {
                            kind: LayerKind::Document,
                            items: 0..0,
                            background: true,
                        });
                    }
                    fixed_start = Some(i);
                }
                stack.push(group);
            }
            Nest::Pop(group) => {
                if stack.last() != Some(&group) {
                    return main_thread(list, MainThreadReason::Unbalanced);
                }
                stack.pop();
                if group == Group::Fixed && stack.is_empty() {
                    let start = fixed_start.take().unwrap_or(i);
                    layers.push(Layer {
                        kind: LayerKind::Viewport,
                        items: start..i + 1,
                        background: false,
                    });
                    segment = i + 1;
                }
            }
            Nest::Leaf => {}
        }
        if blend_needs_backdrop {
            return main_thread(list, MainThreadReason::BlendAcrossLayers);
        }
        if layers.len() > MAX_LAYERS {
            return main_thread(list, MainThreadReason::TooManyLayers);
        }
    }
    if !stack.is_empty() {
        return main_thread(list, MainThreadReason::Unbalanced);
    }
    if segment < end || layers.is_empty() {
        layers.push(Layer {
            kind: LayerKind::Document,
            items: segment..end,
            background: layers.is_empty(),
        });
    }
    if layers.len() > MAX_LAYERS {
        return main_thread(list, MainThreadReason::TooManyLayers);
    }
    Plan {
        mode: Mode::Threaded,
        layers,
    }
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
            clip(),
            DisplayItem::PushFixed,
            DisplayItem::PopFixed,
            DisplayItem::PopClip,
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
                background: true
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
            clip(),
            DisplayItem::PushFixed,
            rect(),
            DisplayItem::PopFixed,
            DisplayItem::PopClip,
        ]);
        let p = plan(&l, false);
        assert_eq!(p.mode, Mode::MainThread(MainThreadReason::NestedFixed));
        assert_eq!(p.layers.len(), 1);
        assert_eq!(p.layers[0].kind, LayerKind::Viewport);
        assert_eq!(p.layers[0].items, 0..5);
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

    #[test]
    fn a_blend_above_a_fixed_layer_is_painted_on_the_main_thread() {
        let blend = DisplayItem::PushBlend {
            bounds: Rect {
                x: 0.0,
                y: 0.0,
                width: 5.0,
                height: 5.0,
            },
            mode: lode_css::BlendMode::Multiply,
        };
        let before = list(vec![
            blend.clone(),
            rect(),
            DisplayItem::PopBlend,
            DisplayItem::PushFixed,
            DisplayItem::PopFixed,
        ]);
        assert_eq!(plan(&before, false).mode, Mode::Threaded);
        let after = list(vec![
            DisplayItem::PushFixed,
            DisplayItem::PopFixed,
            blend,
            rect(),
            DisplayItem::PopBlend,
        ]);
        assert_eq!(
            plan(&after, false).mode,
            Mode::MainThread(MainThreadReason::BlendAcrossLayers)
        );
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
