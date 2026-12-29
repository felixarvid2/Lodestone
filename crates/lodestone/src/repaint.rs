//! Painting only the boxes whose looks changed.
//!
//! [`Page::rebuild_paint`] makes the whole display list. When nothing happened since but that some
//! boxes got another opacity, transform, colour or picture, as in every frame of an animation,
//! [`Page::refresh_paint`] paints the stacking contexts around those boxes again and leaves the
//! rest of the list as it is ([`lode_paint::repaint_boxes`]).
//!
//! What is to be painted is noted in one of three places: `Page::repainted` has the boxes,
//! `Page::frames_changed` says that the documents of the frames may look different, and
//! `Page::paint_stale` that it can be anything. The last wins, so all that does not know what it
//! changes only has to set that.

use std::sync::Arc;

use lode_layout::{BoxPath, LayoutTree};

use crate::Page;

/// What is kept of the last whole paint.
pub(crate) struct Painted {
    /// How often only a part was painted again since.
    pub parts: u32,
    /// The copy of the layout that was painted, when boxes in it are moved by scroll offsets.
    tree: Option<LayoutTree>,
    /// The documents of the frames.
    frames: lode_paint::FrameMap,
    scroll: (f32, f32),
    /// The paint is the same at every scroll offset.
    anywhere: bool,
}

impl Page {
    /// Whether the display list or the hit map is not that of the styles and the layout.
    pub(crate) fn needs_paint(&self) -> bool {
        self.paint_stale || self.repainted.is_some() || self.frames_changed
    }

    /// Brings the display list, its index and the hit map up to date for the viewport scrolled to
    /// `scroll_y`.
    pub(crate) fn refresh_paint(&mut self, scroll_y: f32) {
        if self.paint_stale || !self.repaint(scroll_y) {
            self.rebuild_paint(scroll_y);
        }
    }

    /// Keeps `tree` (`None` for the layout itself) and `frames`, of which the display list was
    /// made, for the next [`Page::refresh_paint`]; `caret` is whether a caret is in the list.
    pub(crate) fn keep_painted(
        &mut self,
        (tree, frames): (Option<LayoutTree>, lode_paint::FrameMap),
        scroll_y: f32,
        caret: bool,
    ) {
        self.repainted = None;
        self.frames_changed = false;
        // These are placed or painted by what the styles are.
        let marks = self.selection_marked || self.find_marked || self.custom_marked;
        let plain = !caret && !marks && !self.document.design_mode();
        self.painted = plain.then(|| Painted {
            parts: 0,
            tree,
            frames,
            scroll: (self.scroll_x, scroll_y),
            anywhere: !self.has_viewport_effects || self.sticky_on_raster,
        });
    }

    /// Paints the boxes in `repainted` again. Returns whether that was possible: the whole list
    /// must be made otherwise.
    fn repaint(&mut self, scroll_y: f32) -> bool {
        let mut boxes = self.repainted.take().unwrap_or_default();
        let Some(mut painted) = self.painted.take() else {
            return false;
        };
        if painted.scroll.0 != self.scroll_x || (painted.scroll.1 != scroll_y && !painted.anywhere)
        {
            return false;
        }
        if self.frames_changed
            && self
                .refresh_frames(&mut painted.frames, &mut boxes)
                .is_none()
        {
            return false;
        }
        let svgs = self
            .images
            .draw_inline(&self.document, &self.styles, &self.layout);
        if !svgs.is_empty() {
            let of_svg = |b: &lode_layout::LayoutBox| b.node.is_some_and(|n| svgs.contains(&n));
            boxes.extend(lode_layout::box_paths(&self.layout, of_svg));
        }
        if let Some(tree) = &mut painted.tree {
            lode_layout::copy_boxes(&self.layout, tree, &boxes);
        }
        let tree = painted.tree.as_ref().unwrap_or(&self.layout);
        // What is placed apart from the paint goes with the transforms.
        let moves = |path: &BoxPath| {
            path.boxes(tree)
                .last()
                .is_some_and(|b| b.style.has_transform())
        };
        // A transform in a scroll container changes how far it scrolls, and the sticky boxes
        // directly in it move all of that way: where they are painted, or their limits.
        let unsticks =
            |path: &BoxPath| moves(path) && path.boxes(tree).any(lode_layout::sticks_in_overflow);
        if boxes.iter().any(unsticks) {
            return false;
        }
        let moved = boxes.iter().filter(|p| moves(p));
        if !self.region_spaces.is_empty()
            && crate::scroll::holds_any(tree, moved, &self.region_spaces)
        {
            let placed = self.region_spaces.keys().copied().collect();
            self.region_spaces = crate::scroll::paint_spaces(tree, &placed);
        }
        let inputs = lode_paint::PaintInputs {
            doc: Some(&self.document),
            images: &self.images.backgrounds,
            frames: &painted.frames,
            sticky: &self.sticky_shifts,
            scrollers: &self.scroll_layers,
        };
        let list = Arc::make_mut(&mut self.display_list);
        if lode_paint::repaint_boxes(tree, &inputs, &boxes, (list, &mut self.hit_map)).is_none() {
            return false;
        }
        if cfg!(debug_assertions) {
            let frames = self.subframes.paint_map();
            let inputs = lode_paint::PaintInputs {
                frames: &frames,
                ..inputs
            };
            let (all, hits) = lode_paint::build_display_list_again(tree, &inputs, &self.hit_map);
            let own = list.items.len() - self.bar_items;
            assert_eq!(
                list.items[..own],
                all.items,
                "a part was painted differently"
            );
            assert!(
                self.hit_map.agrees_with(&hits),
                "a part has other hit targets"
            );
            let placed = self.region_spaces.keys().copied().collect();
            let spaces = crate::scroll::paint_spaces(tree, &placed);
            assert_eq!(self.region_spaces, spaces, "a box moved");
        }
        self.display_index = lode_paint::DisplayIndex::build(&self.display_list);
        painted.parts += 1;
        self.painted = Some(painted);
        true
    }

    /// Brings the documents of the frames up to date, `painted` with them, and adds the boxes of
    /// those that look different to `boxes`. `None` when more than these has to be painted.
    fn refresh_frames(
        &mut self,
        painted: &mut lode_paint::FrameMap,
        boxes: &mut Vec<BoxPath>,
    ) -> Option<()> {
        // A search goes through the frames again after a layout of theirs.
        if self.find.is_some() || self.frames_lent {
            return None;
        }
        let layers = |page: &Page| -> lode_dom::NodeMap<_> {
            let frames = page.subframes.nodes();
            frames
                .map(|n| (n, page.subframes.scroll_layer(n)))
                .collect()
        };
        let before = layers(self);
        self.sync_frames();
        self.frames_changed = false;
        let changed = self.subframes.repaint_map(painted)?;
        if layers(self) != before {
            return None;
        }
        let of_frame = |b: &lode_layout::LayoutBox| b.node.is_some_and(|n| changed.contains(&n));
        if !changed.is_empty() {
            boxes.extend(lode_layout::box_paths(&self.layout, of_frame));
        }
        Some(())
    }

    /// Notes that the boxes at `boxes` in the layout look different now, and perhaps the drawings
    /// of inline `<svg>` elements.
    pub(crate) fn boxes_changed(&mut self, boxes: Vec<BoxPath>) {
        // Past that, one paint of the whole page is less work.
        const MAX_BOXES: usize = 256;
        let noted = self.repainted.get_or_insert_default();
        if noted.len() + boxes.len() > MAX_BOXES {
            self.paint_stale = true;
        } else {
            noted.extend(boxes);
        }
    }
}

#[cfg(test)]
#[path = "repaint_tests.rs"]
mod tests;
