//! DOM §4.4. Compare the arena nodes, never wrappers or page-visible descriptors.
//! A template's contents form their own tree despite the arena ownership link.
use super::{AttrNode, parent, visible_children};
use crate::dom::{
    Builder, Shared, events, getter, illegal, markup::xml, method, read, this_wrapper, wrap,
};
use boa_engine::{Context, JsResult, JsValue, js_string};
use lode_dom::{Document, NodeData, NodeId};
use std::rc::Rc;

const IMPLEMENTATION_SPECIFIC: i32 = 32;
const DISCONNECTED: i32 = 1 | IMPLEMENTATION_SPECIFIC;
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

/// The shadow-including root: up through hosts, but not out of template contents.
pub(in crate::dom) fn composed_root(d: &Document, mut n: NodeId) -> NodeId {
    while !matches!(d.data(n), NodeData::TemplateContents) {
        match d.node(n).parent() {
            Some(p) => n = p,
            None => break,
        }
    }
    n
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

// The element supplies a position for an attached attribute, never
// a DOM parent. A detached attribute has a stable realm-local order.
struct Position {
    doc: Rc<Shared>,
    id: Option<NodeId>,
    attr: Option<AttrNode>,
}

impl Position {
    fn of(value: &JsValue) -> JsResult<Self> {
        if let Some(attr) = AttrNode::from_value(value) {
            if let Some(id) = attr.element() {
                read(&attr.owner, id, |_| ())?;
            }
            return Ok(Self {
                doc: attr.owner.clone(),
                id: attr.element(),
                attr: Some(attr),
            });
        }
        let (id, doc) = this_wrapper(value)?;
        read(&doc, id, |_| ())?;
        Ok(Self {
            doc,
            id: Some(id),
            attr: None,
        })
    }

    fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.doc, &other.doc)
            && match (&self.attr, &other.attr) {
                (Some(a), Some(b)) => a.serial == b.serial,
                (None, None) => self.id == other.id,
                _ => false,
            }
    }

    fn compare(&self, other: &Self, ctx: &Context) -> JsResult<i32> {
        if self.same(other) {
            return Ok(0);
        }
        if !Rc::ptr_eq(&self.doc, &other.doc) {
            return Ok(DISCONNECTED | document_order(ctx, &self.doc, &other.doc)?);
        }
        let (Some(a), Some(b)) = (self.id, other.id) else {
            let first = match (self.id, other.id) {
                (None, None) => {
                    self.attr.as_ref().map(|n| n.serial) < other.attr.as_ref().map(|n| n.serial)
                }
                _ => self.id.is_none(),
            };
            return Ok(DISCONNECTED | order(first));
        };
        let d = self.doc.doc()?;
        if a == b {
            return match (&self.attr, &other.attr) {
                (Some(left), Some(right)) => {
                    let attrs = &d.element(a).ok_or_else(illegal)?.attrs;
                    // Both wrappers already have the actual spelling. A
                    // case-insensitive lookup would conflate XML siblings.
                    let first = attrs
                        .iter()
                        .find_map(|attr| {
                            if left.matches(attr) {
                                Some(true)
                            } else if right.matches(attr) {
                                Some(false)
                            } else {
                                None
                            }
                        })
                        .ok_or_else(illegal)?;
                    Ok(IMPLEMENTATION_SPECIFIC | order(first))
                }
                (Some(_), None) => Ok(PRECEDING | CONTAINS),
                (None, Some(_)) => Ok(FOLLOWING | CONTAINED_BY),
                (None, None) => Ok(0),
            };
        }
        // An attribute precedes its owner's descendants but does not contain them.
        let mut flags = tree_order(&d, a, b);
        if self.attr.is_some() {
            flags &= !CONTAINED_BY
        }
        if other.attr.is_some() {
            flags &= !CONTAINS
        }
        Ok(flags)
    }
}

fn compare(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let left = Position::of(this)?;
    let right = Position::of(args.first().ok_or_else(illegal)?)?;
    Ok(left.compare(&right, ctx)?.into())
}

pub(super) fn contains(this: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let left = Position::of(this)?;
    let other = args.first().ok_or_else(illegal)?;
    if other.is_null_or_undefined() {
        return Ok(false.into());
    }
    let right = Position::of(other)?;
    if left.attr.is_some() || right.attr.is_some() {
        return Ok(left.same(&right).into());
    }
    if !Rc::ptr_eq(&left.doc, &right.doc) {
        return Ok(false.into());
    }
    let d = left.doc.doc()?;
    let mut at = right.id;
    while let Some(n) = at {
        if Some(n) == left.id {
            return Ok(true.into());
        }
        at = parent(&d, n);
    }
    Ok(false.into())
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
        (NodeData::Text(_), NodeData::Text(_)) | (NodeData::Comment(_), NodeData::Comment(_)) => {
            exact_data(left, a) == exact_data(right, b)
                && left.is_cdata_section(a) == right.is_cdata_section(b)
        }
        (
            NodeData::ProcessingInstruction { target: x, .. },
            NodeData::ProcessingInstruction { target: y, .. },
        ) => x == y && exact_data(left, a) == exact_data(right, b),
        (x, y) => x == y,
    }
}

/// The exact UTF-16 units of character data, so two different lone surrogates are not equal.
fn exact_data(doc: &Document, id: NodeId) -> Option<Vec<u16>> {
    if let Some(units) = doc.data_utf16(id) {
        return Some(units.to_vec());
    }
    match doc.data(id) {
        NodeData::Text(s) | NodeData::Comment(s) => Some(s.encode_utf16().collect()),
        NodeData::ProcessingInstruction { data, .. } => Some(data.encode_utf16().collect()),
        _ => None,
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
    let left = Position::of(this)?;
    let value = args.first().ok_or_else(illegal)?;
    if value.is_null_or_undefined() {
        return Ok(false.into());
    }
    let right = Position::of(value)?;
    if left.same(&right) {
        return Ok(true.into());
    }
    let same = match (left.attr, right.attr) {
        (Some(a), Some(b)) => {
            a.namespace == b.namespace && a.local() == b.local() && a.value()? == b.value()?
        }
        (None, None) => {
            let d = left.doc.doc()?;
            let e = right.doc.doc()?;
            equal_trees(
                &d,
                left.id.ok_or_else(illegal)?,
                &e,
                right.id.ok_or_else(illegal)?,
            )
        }
        _ => false,
    };
    Ok(same.into())
}

pub(super) fn members(b: &mut Builder<'_>) {
    method(b, "compareDocumentPosition", 1, compare);
    method(b, "getRootNode", 0, |this, args, ctx| {
        // A composed getter may even adopt the node into a different document.
        let mut composed = false;
        if let Some(v) = args.first().filter(|v| !v.is_null_or_undefined()) {
            Position::of(this)?;
            composed = v
                .as_object()
                .ok_or_else(illegal)?
                .get(js_string!("composed"), ctx)?
                .to_boolean();
        }
        if AttrNode::from_value(this).is_some() {
            return Ok(this.clone());
        }
        let (id, s) = this_wrapper(this)?;
        let root = read(&s, id, |d| {
            if composed {
                composed_root(d, id)
            } else {
                root_and_depth(d, id).0
            }
        })?;
        wrap(&s, root)
    });
    getter(b, "isConnected", |this, _, _| {
        if AttrNode::from_value(this).is_some() {
            return Ok(false.into());
        }
        let (id, s) = this_wrapper(this)?;
        read(&s, id, |d| (composed_root(d, id) == d.root()).into())
    });
    method(b, "isEqualNode", 1, equal);
}
