//! What a list of boxes knows of what is in it (see `crate::marks`): walks that go by it find
//! the same as walks through everything, also after a box deep in the tree was written to.

use lode_css::{ComputedStyle, Overflow, Position};

use super::*;

fn find_mut(b: &mut LayoutBox, node: NodeId) -> Option<&mut LayoutBox> {
    if b.node == Some(node) {
        return Some(b);
    }
    // Writes to the lists on the way.
    b.children.iter_mut().find_map(|c| find_mut(c, node))
}

#[test]
fn a_write_deep_in_the_tree_is_known_at_the_root() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let left = d.el(body, "div", block());
    let sticky = ComputedStyle {
        position: Position::Sticky,
        ..sized(10.0)
    };
    let sticks = d.el(left, "div", sticky);
    let right = d.el(body, "div", block());
    let inner = d.el(right, "div", block());
    let plain = d.el(inner, "div", sized(10.0));
    let tree = crate::layout_with(&d.doc, &d.styles, &FakeText, VIEWPORT, None);

    let nodes = |t: &LayoutTree| {
        let mut nodes = crate::sticky_nodes(t);
        nodes.sort();
        nodes
    };
    assert_eq!(nodes(&tree), [sticks]);
    assert!(crate::has_sticky(&tree) && crate::has_viewport_effects(&tree));
    assert!(crate::scroll_containers(&tree).is_empty());

    // The copy shares the lists that already know, until it is written to.
    let mut copy = tree.clone();
    let root = copy.root.as_mut().unwrap();
    find_mut(root, plain).unwrap().style.position = Position::Sticky;
    assert_eq!(nodes(&copy), [sticks, plain]);
    assert_eq!(nodes(&tree), [sticks]);

    let root = copy.root.as_mut().unwrap();
    for n in [plain, sticks] {
        find_mut(root, n).unwrap().style.position = Position::Static;
    }
    let scroller = &mut find_mut(root, inner).unwrap().style;
    (scroller.overflow_x, scroller.overflow_y) = (Overflow::Hidden, Overflow::Hidden);
    assert!(!crate::has_sticky(&copy) && !crate::has_viewport_effects(&copy));
    let scrollers = crate::scroll_containers(&copy);
    assert_eq!(
        scrollers.iter().map(|c| c.node).collect::<Vec<_>>(),
        [inner]
    );
}
