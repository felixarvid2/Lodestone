//! Parent-relative coordinates (step 5 of `docs/design/INVALIDATION_AND_NODE_IDS.md`).
//!
//! **The contract.** Every position a [`LayoutTree`] holds is relative to the *content-box
//! origin of the box that holds it*, called its frame:
//!
//! - the root box (`tree.root`) is in document px: its frame is the document origin (0, 0);
//! - for any other box, [`crate::Dimensions::content`]`.{x, y}` is the offset of its content box
//!   origin from the frame of its parent: the parent [`LayoutBox`] in `children`, or the box that
//!   owns the line for an atomic inline in [`crate::LineBox::atomics`]. An out-of-flow box
//!   (`position: absolute | fixed`) sits in `children` of the box that holds it in the tree and
//!   is relative to that box like every other child. The margin, border and padding edges move
//!   with the content rectangle (they are sizes), so `border_box()` and the other boxes are in the
//!   same frame as `content`;
//! - line boxes, text fragments (`origin`, decoration `y`, emphasis mark `origin`), inline
//!   element fragments, the baseline and the list marker are relative to the content-box origin
//!   of the [`LayoutBox`] whose `lines` / `marker` they are in;
//! - sizes (`width`, `height`, edge sizes, the `TextSelection` interval measured from
//!   `origin.x`) are not positions and are unchanged.
//!
//! So moving a box (sticky, a sibling that grew) rewrites its own offset and nothing below it,
//! and scrolling a container shifts only its direct content.
//!
//! **Consumers accumulate.** A walk keeps the absolute content origin of the box it is in
//! (`parent_frame + dimensions.content.{x, y}` when it enters a child) and adds it to what it
//! reads; the walks in `lode-paint` and `lodestone` do this on their explicit stacks, so the cost
//! is one addition per box. [`LayoutTree::for_each_box`] is the same walk for other code. Code
//! that needs the absolute rectangle of one box uses [`LayoutTree::absolute_border_box`]: it
//! searches the tree, so it costs O(boxes) per call and must not be called per box in a loop (use
//! `for_each_box` or an own walk instead). [`LayoutTree::into_absolute`] converts a whole tree
//! (O(boxes), in place): the tests and diagnostics use it.
//!
//! **How layout produces it.** The layout algorithms still work in document coordinates
//! internally (the `translate` helper moves a finished subtree); [`make_relative`] converts the
//! result in one O(boxes) pass at the end of [`crate::layout`]. Making the algorithms
//! relative themselves, so that a box can be re-placed without that pass, is step 7.
//!
//! All walks are iterative. Sums are clamped like layout's own (`finite`), so hostile
//! coordinates cannot make a position non-finite.

use crate::text_system::finite;
use crate::{Dimensions, LayoutBox, LayoutTree, LineBox, ListMarker, Point, Rect, TextFragment};

/// Direction of a conversion.
#[derive(Copy, Clone, PartialEq)]
enum Way {
    /// Document coordinates to parent-relative.
    ToRelative,
    /// Parent-relative to document coordinates.
    ToAbsolute,
}

fn shift_rect(r: &mut Rect, dx: f32, dy: f32) {
    r.x = finite(r.x + dx);
    r.y = finite(r.y + dy);
}

fn shift_point(p: &mut Point, dx: f32, dy: f32) {
    p.x = finite(p.x + dx);
    p.y = finite(p.y + dy);
}

/// Moves the position fields of a fragment (not its size or selection spans).
pub(crate) fn shift_fragment(f: &mut TextFragment, dx: f32, dy: f32) {
    shift_point(&mut f.origin, dx, dy);
    // A vertical fragment's decoration `y` is the physical x of the line's left edge.
    let vertical = f.vertical.is_some();
    for d in &mut f.decorations {
        d.y = finite(d.y + if vertical { dx } else { dy });
    }
    if let Some(m) = f.emphasis.as_mut() {
        shift_point(&mut m.origin, dx, dy);
    }
    if let Some(v) = f.vertical.as_mut() {
        v.center = finite(v.center + dx);
    }
}

/// Moves what `b` holds in its own frame: its line boxes, fragments, inline element fragments and
/// list marker (not its content rectangle, and not its children or atomic inline boxes).
pub(crate) fn shift_own_content(b: &mut LayoutBox, dx: f32, dy: f32, with_marker: bool) {
    if with_marker {
        shift_marker(b, dx, dy);
    }
    shift_lines(&mut b.lines, dx, dy);
}

fn shift_marker(b: &mut LayoutBox, dx: f32, dy: f32) {
    match &mut b.marker {
        Some(ListMarker::Bullet { rect, image, .. }) => {
            shift_rect(rect, dx, dy);
            if let Some(image) = image {
                shift_rect(&mut image.rect, dx, dy);
            }
        }
        Some(ListMarker::Text(f)) => shift_fragment(f, dx, dy),
        None => {}
    }
}

/// Moves line boxes with their fragments and inline element fragments (not their atomic inline
/// boxes).
pub(crate) fn shift_lines(lines: &mut [LineBox], dx: f32, dy: f32) {
    for line in lines {
        shift_rect(&mut line.rect, dx, dy);
        // A vertical column's baseline is on the x axis.
        let d = if line.vertical { dx } else { dy };
        line.baseline = finite(line.baseline + d);
        for f in &mut line.fragments {
            shift_fragment(f, dx, dy);
        }
        for ib in &mut line.inline_boxes {
            shift_rect(&mut ib.rect, dx, dy);
        }
    }
}

/// Moves the child boxes and atomic inline boxes of `b` by changing their offsets (O(children),
/// the grandchildren follow).
pub(crate) fn shift_children(b: &mut LayoutBox, dx: f32, dy: f32) {
    for a in b.lines.atomics_mut() {
        shift_rect(&mut a.layout.dimensions.content, dx, dy);
    }
    for c in &mut b.children {
        shift_rect(&mut c.dimensions.content, dx, dy);
    }
}

fn convert(root: &mut LayoutBox, way: Way, mut blocks: Option<&mut crate::block_cache::Store>) {
    let sign = if way == Way::ToRelative { -1.0 } else { 1.0 };
    // (box, absolute content origin of its parent)
    let mut stack: Vec<(&mut LayoutBox, Point)> = vec![(root, Point::default())];
    while let Some((b, parent)) = stack.pop() {
        let before = Point {
            x: b.dimensions.content.x,
            y: b.dimensions.content.y,
        };
        shift_rect(&mut b.dimensions.content, sign * parent.x, sign * parent.y);
        // The absolute origin is the value in the absolute representation.
        let frame = if way == Way::ToRelative {
            before
        } else {
            Point {
                x: b.dimensions.content.x,
                y: b.dimensions.content.y,
            }
        };
        // The placed lines of a text block shared with the block cache: their relative copy
        // comes from there too (the same arithmetic, done once while the block stays put).
        match blocks
            .as_deref_mut()
            .and_then(|s| s.relative_lines(b, frame))
        {
            Some(lines) => {
                shift_marker(b, sign * frame.x, sign * frame.y);
                b.lines = lines;
            }
            None => shift_own_content(b, sign * frame.x, sign * frame.y, true),
        }
        let LayoutBox {
            children, lines, ..
        } = b;
        stack.extend(lines.atomics_mut().map(|a| (&mut a.layout, frame)));
        stack.extend(children.iter_mut().map(|c| (c, frame)));
    }
}

/// Converts a tree laid out in document coordinates to the parent-relative contract.
/// `blocks` is the block cache of the pass, if any (see [`crate::block_cache::Store::relative_lines`]).
pub(crate) fn make_relative(root: &mut LayoutBox, blocks: Option<&mut crate::block_cache::Store>) {
    convert(root, Way::ToRelative, blocks);
}

impl LayoutTree {
    /// The same tree in document coordinates: every position of every box, line and fragment is
    /// made absolute (see the module documentation of the coordinate contract). O(boxes), in
    /// place. For tests and diagnostics; walks that read many boxes should accumulate offsets
    /// themselves (see [`LayoutTree::for_each_box`]).
    pub fn into_absolute(mut self) -> LayoutTree {
        if let Some(root) = self.root.as_mut() {
            convert(root, Way::ToAbsolute, None);
        }
        self
    }

    /// Calls `f(box, frame)` for every box (children and atomic inline boxes included, outer
    /// before inner, the root first), where `frame` is the document position of the content-box
    /// origin of the box's parent: the point a position relative to the parent is added to. The
    /// absolute content origin of `box` itself is `content_origin(box, frame)`. One addition per
    /// box; iterative.
    pub fn for_each_box<'a>(&'a self, mut f: impl FnMut(&'a LayoutBox, Point)) {
        let mut stack: Vec<(&LayoutBox, Point)> =
            self.root.iter().map(|b| (b, Point::default())).collect();
        while let Some((b, frame)) = stack.pop() {
            f(b, frame);
            let own = content_origin(b, frame);
            for line in b.lines.iter().rev() {
                stack.extend(line.atomics.iter().rev().map(|a| (&a.layout, own)));
            }
            stack.extend(b.children.iter().rev().map(|c| (c, own)));
        }
    }

    /// The border box of the first box generated by `node`, in document px (an element that
    /// generated no box, such as an inline one, gives `None`). It searches the tree and
    /// accumulates offsets on the way, so it costs O(boxes): use it for one-off questions, not
    /// per box in a loop (use [`LayoutTree::for_each_box`] there).
    pub fn absolute_border_box(&self, node: lode_dom::NodeId) -> Option<Rect> {
        let mut stack: Vec<(&LayoutBox, Point)> =
            self.root.iter().map(|b| (b, Point::default())).collect();
        while let Some((b, frame)) = stack.pop() {
            if b.node == Some(node) {
                return Some(placed_border_box(b, frame));
            }
            let own = content_origin(b, frame);
            for line in b.lines.iter().rev() {
                stack.extend(line.atomics.iter().rev().map(|a| (&a.layout, own)));
            }
            stack.extend(b.children.iter().rev().map(|c| (c, own)));
        }
        None
    }
}

/// The document position of the content-box origin of `b`, whose parent's is `frame`.
pub fn content_origin(b: &LayoutBox, frame: Point) -> Point {
    Point {
        x: frame.x + b.dimensions.content.x,
        y: frame.y + b.dimensions.content.y,
    }
}

/// The box model of `b` in document px, given the content-box origin `frame` of its parent: the
/// content rectangle moved to its document position (the padding, border and margin boxes derived
/// from it with `padding_box()` etc. are then in document px too).
pub fn placed(b: &LayoutBox, frame: Point) -> Dimensions {
    let mut d = b.dimensions;
    d.content.x += frame.x;
    d.content.y += frame.y;
    d
}

/// The border box of `b` in document px, given the content-box origin `frame` of its parent.
pub fn placed_border_box(b: &LayoutBox, frame: Point) -> Rect {
    placed(b, frame).border_box()
}
