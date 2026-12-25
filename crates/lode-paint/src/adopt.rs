//! Out-of-flow boxes and the stacking contexts they belong to.
//!
//! In the layout tree a `position: fixed` or `absolute` box is a child of its containing block.
//! The stacking context it is painted in is the one of its nearest ancestor in the *document*
//! that is one (CSS 2.1 Appendix E), and that can be inside of the containing block: a dialog
//! with `position: fixed; z-index: 10` in an element with `position: relative; z-index: 14` is
//! part of layer 14. [`find`] looks up those boxes; the painter then leaves them out where they
//! sit in the tree and paints them with the context they belong to.
//!
//! Some contexts paint in a group that the box is not part of: one clips and is not its
//! containing block, or scrolls or sticks while the box does not. The box is then painted beside
//! that context instead, right after it (before it for a negative `z-index`).

use std::collections::{HashMap, HashSet};

use lode_css::Position;
use lode_dom::{Document, NodeId, NodeMap};
use lode_layout::{LayoutBox, Point};

use super::{ScrollLayer, content_boxes, is_item_context, is_stacking_context, z_layer};

/// Most steps up the document for the boxes of one page; more leaves the rest where they are.
const MAX_STEPS: usize = 1 << 16;

/// A layer in a stacking context: the `z-index` and the tree order.
pub(super) type Layer = (i32, u32);

/// A box that is painted by another context than the one its place in the tree says.
pub(super) struct Moved<'a> {
    pub b: &'a LayoutBox,
    /// The content origin of its parent in the tree.
    pub frame: Point,
    /// The context it is painted beside (see the module docs).
    pub beside: Option<Layer>,
}

#[derive(Default)]
pub(super) struct Adopted<'a> {
    /// By stacking context: the boxes it also paints.
    pub into: HashMap<*const LayoutBox, Vec<Moved<'a>>>,
    /// The boxes in `into`, which nothing else paints.
    pub moved: HashSet<*const LayoutBox>,
    /// Boxes that stay with their context, but beside another one in it.
    pub beside: HashMap<*const LayoutBox, Layer>,
}

/// A box on the way from an out-of-flow box to its containing block.
#[derive(Copy, Clone)]
struct Step<'a> {
    b: &'a LayoutBox,
    parent: &'a LayoutBox,
    /// Its layer, when it is a stacking context.
    context: Option<Layer>,
}

struct Candidate<'a> {
    b: &'a LayoutBox,
    node: NodeId,
    parent: &'a LayoutBox,
    frame: Point,
}

/// Visits every box with its parent and the content origin of that.
fn walk<'a>(root: &'a LayoutBox, mut f: impl FnMut(&'a LayoutBox, &'a LayoutBox, Point)) {
    let mut stack = vec![(root, lode_layout::content_origin(root, Point::default()))];
    while let Some((parent, frame)) = stack.pop() {
        for (b, _) in content_boxes(parent) {
            f(b, parent, frame);
            if !b.children.is_empty() || !b.lines.is_empty() {
                stack.push((b, lode_layout::content_origin(b, frame)));
            }
        }
    }
}

pub(super) fn find<'a>(
    root: &'a LayoutBox,
    doc: &Document,
    scrollers: &NodeMap<ScrollLayer>,
) -> Adopted<'a> {
    let mut found: Vec<Candidate<'a>> = Vec::new();
    walk(root, |b, parent, frame| {
        if matches!(b.style.position, Position::Fixed | Position::Absolute)
            && let (Some(node), Some(above)) = (b.node, parent.node)
            && node != above
            && doc.flat_parent(node) != Some(above)
            // The top layer is outside of every context of the page.
            && doc.layer(node).is_none()
        {
            found.push(Candidate {
                b,
                node,
                parent,
                frame,
            });
        }
    });
    let mut out = Adopted::default();
    if found.is_empty() {
        return out;
    }
    // The boxes of the elements between those and their containing blocks.
    let mut steps: NodeMap<Option<Step<'a>>> = Default::default();
    let mut left = MAX_STEPS;
    for c in &found {
        let mut at = Some(c.node);
        while let Some(n) = at.filter(|&n| Some(n) != c.parent.node && left > 0) {
            left -= 1;
            steps.insert(n, None);
            at = doc.flat_parent(n);
        }
    }
    if left == 0 {
        return out;
    }
    walk(root, |b, parent, _| {
        let Some(entry) = b.node.and_then(|n| steps.get_mut(&n)) else {
            return;
        };
        // The box of a pseudo-element has the node of its element and comes after it.
        if entry.is_some_and(|s| s.b.order.key <= b.order.key) {
            return;
        }
        let context = if is_item_context(parent, b) {
            Some((b.style.z_index.unwrap_or(0), b.order.key))
        } else {
            is_stacking_context(b).then(|| (z_layer(b), b.order.key))
        };
        *entry = Some(Step { b, parent, context });
    });
    let mut path: Vec<Step<'a>> = Vec::new();
    for c in found {
        path.clear();
        let mut at = Some(c.node);
        while let Some(n) = at.filter(|&n| Some(n) != c.parent.node) {
            if let Some(Some(step)) = steps.get(&n)
                && !std::ptr::eq(step.b, c.b)
            {
                path.push(*step);
            }
            // What is in the top layer is painted there, whatever is around it.
            if doc.layer(n).is_some() {
                break;
            }
            at = doc.flat_parent(n);
        }
        let to_viewport = c.b.style.position == Position::Fixed && std::ptr::eq(c.parent, root);
        // The outermost box whose group the box is not part of, from the inside out.
        let mut clips = false;
        let mut trap = None;
        for (i, s) in path.iter().enumerate() {
            let style = &s.b.style;
            clips |= style.overflow_x.clips() || style.overflow_y.clips();
            if style.position == Position::Sticky
                || s.b.node.is_some_and(|n| scrollers.contains_key(&n))
                || (clips && (!to_viewport || style.position == Position::Fixed))
            {
                trap = Some(i);
            }
            // A context with the same containing block is out of what is around it just as the
            // box is, and takes the box along (a fixed dialog on its own fixed backdrop).
            if trap.is_none() && s.context.is_some() && std::ptr::eq(s.parent, c.parent) {
                break;
            }
        }
        let context_in = |steps: &[Step<'a>]| {
            steps
                .iter()
                .find_map(|s| s.context.map(|_| std::ptr::from_ref(s.b)))
        };
        let (owner, beside) = match trap {
            None => (context_in(&path), None),
            Some(i) => {
                // The outermost context at or inside of the trap is the neighbour.
                let beside = path[..=i].iter().rev().find_map(|s| s.context);
                (context_in(&path[i + 1..]), beside)
            }
        };
        match (owner, beside) {
            (None, None) => {}
            (None, Some(layer)) => {
                out.beside.insert(c.b, layer);
            }
            (Some(owner), beside) => {
                out.moved.insert(c.b);
                out.into.entry(owner).or_default().push(Moved {
                    b: c.b,
                    frame: c.frame,
                    beside,
                });
            }
        }
    }
    out
}
