//! DOM §4.4. Compare the arena nodes, never wrappers or page-visible descriptors.
//! A template's contents form their own tree despite the arena ownership link.
use super::{parent, visible_children};
use crate::dom::{
    Builder, Shared, events, getter, illegal, markup::xml, method, read, this_wrapper, wrap,
};
use boa_engine::{Context, JsResult, JsValue, js_string};
use lode_dom::{Document, NodeData, NodeId};
use std::rc::Rc;

const DISCONNECTED: i32 = 1 | 32;
const PRECEDING: i32 = 2;
const FOLLOWING: i32 = 4;
const CONTAINS: i32 = 8;
const CONTAINED_BY: i32 = 16;

fn root_and_depth(d: &Document, mut n: NodeId) -> (NodeId, usize) {
    let mut depth = 0;
    while let Some(p) = parent(d, n) {
        n = p;
        depth += 1;
    }
    (n, depth)
}

fn order(first: bool) -> i32 {
    if first { FOLLOWING } else { PRECEDING }
}

fn tree_order(d: &Document, mut a: NodeId, mut b: NodeId) -> i32 {
    if a == b {
        return 0;
    }
    let (ra, da) = root_and_depth(d, a);
    let (rb, db) = root_and_depth(d, b);
    if ra != rb {
        return DISCONNECTED | order(ra < rb);
    }
    for _ in db..da {
        a = parent(d, a).expect("ancestor within depth");
    }
    for _ in da..db {
        b = parent(d, b).expect("ancestor within depth");
    }
    if a == b {
        return if da < db {
            FOLLOWING | CONTAINED_BY
        } else {
            PRECEDING | CONTAINS
        };
    }
    // Move up together to the two children of the lowest common ancestor.
    while let (Some(pa), Some(pb)) = (parent(d, a), parent(d, b)) {
        if pa == pb {
            break;
        }
        a = pa;
        b = pb;
    }
    while let Some(next) = d.node(a).next_sibling() {
        if next == b {
            return FOLLOWING;
        }
        a = next;
    }
    PRECEDING
}

// Relative order in the existing registry survives sweeps. No addresses,
// extra document pins or process-global counters are exposed to script.
fn document_order(ctx: &Context, a: &Rc<Shared>, b: &Rc<Shared>) -> JsResult<i32> {
    let page = events::shared_of(ctx)?;
    if Rc::ptr_eq(a, &page) {
        return Ok(FOLLOWING);
    }
    if Rc::ptr_eq(b, &page) {
        return Ok(PRECEDING);
    }
    let registry = page.parsed.as_ref().ok_or_else(illegal)?.borrow();
    for doc in registry.iter().filter_map(|w| w.upgrade()) {
        if Rc::ptr_eq(a, &doc) {
            return Ok(FOLLOWING);
        }
        if Rc::ptr_eq(b, &doc) {
            return Ok(PRECEDING);
        }
    }
    Err(illegal())
}

fn compare(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, left) = this_wrapper(this)?;
    let (other, right) = this_wrapper(args.first().ok_or_else(illegal)?)?;
    read(&right, other, |_| ())?;
    if Rc::ptr_eq(&left, &right) {
        return read(&left, id, |d| tree_order(d, id, other).into());
    }
    read(&left, id, |_| ())?;
    Ok((DISCONNECTED | document_order(ctx, &left, &right)?).into())
}

fn same_data(left: &Document, a: NodeId, right: &Document, b: NodeId) -> bool {
    match (left.data(a), right.data(b)) {
        (NodeData::Element(x), NodeData::Element(y)) => {
            if x.name != y.name
                || x.attrs.len() != y.attrs.len()
                || xml::element_namespace(left, a, x) != xml::element_namespace(right, b, y)
            {
                return false;
            }
            // Attribute order does not matter. Default namespace declarations
            // do not apply to unprefixed attributes.
            let mut first: Vec<_> = x
                .attrs
                .iter()
                .map(|attr| {
                    (
                        xml::attribute_namespace(left, a, x, attr),
                        &attr.name,
                        &attr.value,
                    )
                })
                .collect();
            let mut second: Vec<_> = y
                .attrs
                .iter()
                .map(|attr| {
                    (
                        xml::attribute_namespace(right, b, y, attr),
                        &attr.name,
                        &attr.value,
                    )
                })
                .collect();
            first.sort_unstable();
            second.sort_unstable();
            first == second
        }
        (x, y) => x == y,
    }
}

fn equal_trees(left: &Document, root: NodeId, right: &Document, other: NodeId) -> bool {
    // Parallel preorder walk, with no recursion or stack of child wrappers.
    let (mut a, mut b) = (root, other);
    loop {
        if !same_data(left, a, right, b) {
            return false;
        }
        match (
            visible_children(left, a).next(),
            visible_children(right, b).next(),
        ) {
            (Some(x), Some(y)) => {
                a = x;
                b = y;
                continue;
            }
            (None, None) => {}
            _ => return false,
        }
        loop {
            if a == root {
                return true;
            }
            match (left.node(a).next_sibling(), right.node(b).next_sibling()) {
                (Some(x), Some(y)) => {
                    a = x;
                    b = y;
                    break;
                }
                (None, None) => {
                    a = parent(left, a).expect("inside left tree");
                    b = parent(right, b).expect("inside right tree");
                }
                _ => return false,
            }
        }
    }
}

fn equal(this: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (a, left) = this_wrapper(this)?;
    let value = args.first().ok_or_else(illegal)?;
    let d = left.doc()?;
    if !d.contains(a) {
        return Err(left.stale());
    }
    if value.is_null_or_undefined() {
        return Ok(false.into());
    }
    let (b, right) = this_wrapper(value)?;
    let e = right.doc()?;
    if !e.contains(b) {
        return Err(right.stale());
    }
    Ok(((a == b && Rc::ptr_eq(&left, &right)) || equal_trees(&d, a, &e, b)).into())
}

pub(super) fn members(b: &mut Builder<'_>) {
    method(b, "compareDocumentPosition", 1, compare);
    method(b, "getRootNode", 0, |this, args, ctx| {
        // A composed getter may even adopt the node into a different document.
        if let Some(v) = args.first().filter(|v| !v.is_null_or_undefined()) {
            this_wrapper(this)?;
            v.as_object()
                .ok_or_else(illegal)?
                .get(js_string!("composed"), ctx)?;
        }
        let (id, s) = this_wrapper(this)?;
        let root = read(&s, id, |d| root_and_depth(d, id).0)?;
        wrap(&s, root)
    });
    getter(b, "isConnected", |this, _, _| {
        let (id, s) = this_wrapper(this)?;
        read(&s, id, |d| (root_and_depth(d, id).0 == d.root()).into())
    });
    method(b, "isEqualNode", 1, equal);
}
