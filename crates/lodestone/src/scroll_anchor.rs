//! Preserve the first visible in-flow box when an earlier sibling changes
//! height. Work in unscrolled layout coordinates relative to the owning port.
//! A nested port moves with its parent and must not compensate that move twice.
use std::collections::HashMap;

use lode_css::{Position, ScrollSnapType};
use lode_dom::NodeId;
use lode_layout::{LayoutTree, Point, Rect, content_origin, placed_border_box};

use crate::Page;

const MAX_BOXES: usize = 16_384;
const MAX_ANCHORS: usize = 128;
type Owner = Option<NodeId>;

pub(super) struct Anchor {
    node: NodeId,
    rect: Rect,
    fully_visible: bool,
}
type Anchors = HashMap<Owner, Anchor>;

/// Visit in layout order. Stop at excluded subtrees, and start a fresh
/// coordinate frame at each scrolling box. Never recurse on page depth.
fn visit(tree: &LayoutTree, mut accept: impl FnMut(Owner, NodeId, Rect, f32)) {
    let Some(root) = tree.root.as_ref() else {
        return;
    };
    let mut stack = vec![(root, Point::default(), None, 0., tree.viewport.height)];
    let mut remaining = MAX_BOXES;
    while let Some((b, frame, owner, origin, height)) = stack.pop() {
        if remaining == 0 {
            break;
        }
        remaining -= 1;
        let s = &b.style;
        if !s.overflow_anchor
            || s.has_transform()
            || s.perspective.is_some()
            || (std::ptr::eq(b, root) && s.scroll_snap_type != ScrollSnapType::None)
        {
            continue;
        }
        let port =
            b.node.is_some() && (s.overflow_x.is_scrollable() || s.overflow_y.is_scrollable());
        // Such a box does not anchor what scrolls it, but its own content can.
        let out_of_flow = matches!(
            s.position,
            Position::Absolute | Position::Fixed | Position::Sticky
        );
        if out_of_flow && !port {
            continue;
        }
        let mut r = placed_border_box(b, frame);
        r.y -= origin;
        if let Some(node) = b.node
            && !out_of_flow
            && r.width > 0.
            && r.height > 0.
            && r.y.is_finite()
        {
            accept(owner, node, r, height);
        }
        let next = if port {
            if s.scroll_snap_type != ScrollSnapType::None {
                continue;
            }
            let p = lode_layout::placed(b, frame).padding_box();
            let [_, _, top, bottom] = lode_layout::container_gutters(s);
            (b.node, p.y + top, p.height - top - bottom)
        } else {
            (owner, origin, height)
        };
        let own = content_origin(b, frame);
        let room = remaining.saturating_sub(stack.len());
        stack.extend(
            b.children
                .iter()
                .take(room)
                .rev()
                .map(|child| (child, own, next.0, next.1, next.2)),
        );
    }
}

pub(super) fn capture(page: &Page, y: f32) -> Anchors {
    let mut anchors = Anchors::new();
    if y <= 0. && page.offsets.is_empty() {
        return anchors;
    }
    visit(&page.layout, |owner, node, rect, height| {
        let offset = owner.map_or(y, |id| page.offset(id).1);
        if offset <= 0. || rect.y >= offset + height || rect.y + rect.height <= offset {
            return;
        }
        let fully_visible = rect.y >= offset && rect.y + rect.height <= offset + height;
        if let Some(prev) = anchors.get(&owner) {
            // Prefer a contained descendant of a partially visible box,
            // then the fully visible box closest to the block-start edge.
            if prev.fully_visible && (!fully_visible || rect.y >= prev.rect.y) {
                return;
            }
            if !fully_visible
                && (rect.y < prev.rect.y || rect.y + rect.height > prev.rect.y + prev.rect.height)
            {
                return;
            }
        } else if anchors.len() >= MAX_ANCHORS {
            return;
        }
        anchors.insert(
            owner,
            Anchor {
                node,
                rect,
                fully_visible,
            },
        );
    });
    anchors
}

pub(super) fn restore(page: &mut Page, y: &mut f32, mut anchors: Anchors) {
    if anchors.is_empty() {
        return;
    }
    visit(&page.layout, |owner, node, rect, _| {
        let Some(old) = anchors.get(&owner) else {
            return;
        };
        if old.node != node {
            return;
        }
        let delta = rect.y - old.rect.y;
        if delta.is_finite() && old.rect.height == rect.height && old.rect.width == rect.width {
            if let Some(id) = owner {
                if let Some(off) = page.offsets.get_mut(&id) {
                    off.1 += delta
                }
            } else {
                *y += delta
            }
        }
        anchors.remove(&owner);
    });
}
