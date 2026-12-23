//! Preflight the complete insertion before detaching anything. In particular
//! a fragment with two roots must leave both the document and fragment intact.
use super::*;
use crate::dom::{
    NodeWrapper,
    node::{parent, visible_children},
    traversal::AttrNode,
};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Append,
    Prepend,
    Before,
    After,
    Replace,
    All,
}

impl Op {
    fn removes(self, n: NodeId, anchor: Option<NodeId>) -> bool {
        self == Op::All || self == Op::Replace && Some(n) == anchor
    }

    fn at(child: Option<NodeId>, replace: bool) -> Self {
        match child {
            _ if replace => Self::Replace,
            Some(_) => Self::Before,
            None => Self::Append,
        }
    }
}

enum Part<N = NodeId> {
    Node(N),
    String(String),
}

// Converting a later argument to text can move any earlier node (or the
// receiver) into a different document. Keep the wrappers until conversion
// finishes and resolve all of the IDs against the same final document.
fn convert<'a>(
    shared: &Shared,
    args: &'a [JsValue],
    ctx: &mut Context,
) -> JsResult<Vec<Part<&'a JsValue>>> {
    if args.len() > MAX_DOC_NODES {
        return Err(shared.exc("QuotaExceededError", "too many arguments"));
    }
    let mut bytes = 0;
    let mut parts = Vec::with_capacity(args.len());
    for v in args {
        if v.as_object().is_some_and(|o| o.is::<NodeWrapper>()) || AttrNode::from_value(v).is_some()
        {
            parts.push(Part::Node(v));
        } else {
            let s = v.to_string(ctx)?;
            if s.len() > MAX_TEXT_BYTES - bytes {
                return Err(shared.exc("QuotaExceededError", "too much text"));
            }
            let s = s.to_std_string_escaped();
            bytes += s.len();
            if bytes > MAX_TEXT_BYTES {
                return Err(shared.exc("QuotaExceededError", "too much text"));
            }
            parts.push(Part::String(s));
        }
    }
    Ok(parts)
}

fn apply(this: &JsValue, args: &[JsValue], ctx: &mut Context, op: Op) -> JsResult<JsValue> {
    let (_, shared) = this_wrapper(this)?;
    let pending = convert(&shared, args, ctx)?;
    let (id, shared) = this_wrapper(this)?;
    let doc = shared.doc()?;
    live(&shared, &doc, &[Some(id)])?;
    let (to, anchor) = match op {
        Op::Append | Op::Prepend | Op::All => (id, None),
        _ => match parent(&doc, id) {
            Some(p) => (p, Some(id)),
            None => return Ok(JsValue::undefined()),
        },
    };
    // Conversion can move the receiver or any argument. Inspect the final
    // documents now, while all original parents and owners are still intact.
    let mut foreign = false;
    for part in &pending {
        let Part::Node(v) = part else { continue };
        if AttrNode::from_value(v).is_some() {
            return Err(shared.exc("HierarchyRequestError", "an attribute cannot be inserted"));
        }
        let (n, source) = this_wrapper(v)?;
        foreign |= !Rc::ptr_eq(&source, &shared);
        // DOM's "convert nodes into a node" uses a temporary fragment for
        // multiple arguments. Even a DocumentType in first position is invalid.
        if pending.len() > 1
            && source
                .doc()?
                .get(n)
                .is_some_and(|node| matches!(node.data(), NodeData::Doctype { .. }))
        {
            return Err(shared.exc("HierarchyRequestError", "a doctype cannot enter a fragment"));
        }
    }
    if foreign {
        preflight_foreign(&shared, &doc, to, anchor, op, &pending)?;
    }
    drop(doc);
    let mut parts = Vec::with_capacity(pending.len());
    let mut held = Vec::new();
    for part in pending {
        match part {
            Part::String(text) => parts.push(Part::String(text)),
            Part::Node(v) => match copy::adopt_argument(&shared, v, ctx)? {
                None => parts.push(Part::Node(arg_node(&shared, v, "argument")?)),
                Some(children) => {
                    for child in children {
                        parts.push(Part::Node(arg_node(&shared, &child, "argument")?));
                        held.push(child);
                    }
                }
            },
        }
    }
    insert(&shared, &mut *shared.doc_mut()?, to, anchor, op, parts)?;
    Ok(JsValue::undefined())
}

fn position(
    d: &Document,
    to: NodeId,
    anchor: Option<NodeId>,
    op: Op,
    moving: &HashSet<NodeId>,
) -> Option<NodeId> {
    let mut reference = match op {
        Op::Append | Op::All => None,
        Op::Prepend => visible_children(d, to).next(),
        Op::Before => anchor,
        Op::After | Op::Replace => anchor.and_then(|a| d.node(a).next_sibling()),
    };
    while let Some(r) = reference {
        if !moving.contains(&r) {
            break;
        }
        reference = d.node(r).next_sibling();
    }
    reference
}

/// Check the sequence that would remain after moving existing nodes to
/// their final occurrences. The inserted kinds may belong to other arenas.
fn document_order(
    d: &Document,
    to: NodeId,
    anchor: Option<NodeId>,
    op: Op,
    moving: &HashSet<NodeId>,
    reference: Option<NodeId>,
    mut added: impl Iterator<Item = Kind>,
) -> Result<(), Fail> {
    let mut element = false;
    let mut doctype = false;
    let mut accept = |k| {
        match k {
            Kind::Element if element => {
                return Err(hierarchy("a document cannot contain multiple roots"));
            }
            Kind::Element => element = true,
            Kind::Doctype if element || doctype => {
                return Err(hierarchy("the doctype must be unique and before the root"));
            }
            Kind::Doctype => doctype = true,
            _ => {}
        }
        Ok(())
    };
    for n in visible_children(d, to).map(Some).chain([None]) {
        if n == reference {
            for k in added.by_ref() {
                accept(k)?
            }
        }
        if let Some(id) = n
            && !moving.contains(&id)
            && !op.removes(id, anchor)
        {
            accept(kind(d.data(id)))?
        }
    }
    Ok(())
}

/// Adoption is observable, even when the subsequent insertion would throw.
/// Preview a mixed batch without allocating destination nodes. IDs are local
/// to their arena. The wrappers keep each arena alive throughout this pass.
fn preflight_foreign(
    shared: &Rc<Shared>,
    d: &Document,
    to: NodeId,
    anchor: Option<NodeId>,
    op: Op,
    parts: &[Part<&JsValue>],
) -> JsResult<()> {
    let bad = |message| shared.exc("HierarchyRequestError", message);
    let pk = validate_position(d, to, None, anchor).map_err(|e| fail(shared, e))?;
    let is_doc = pk == Kind::Document;
    let room = MAX_TREE_DEPTH.saturating_sub(level(d, to));
    let mut moving = HashSet::new();
    let mut fragments = HashSet::new();
    let mut pending = Vec::new();
    let mut seen = HashSet::new();
    let mut transferring = HashSet::new();
    let mut remaining = MAX_DOC_NODES.saturating_sub(d.live_count());
    let quota = || shared.exc("QuotaExceededError", "too many nodes");
    for part in parts {
        let Part::Node(v) = part else {
            if is_doc {
                return Err(bad("a document cannot contain text"));
            }
            if room == 0 {
                return Err(bad("the tree would become too deep"));
            }
            remaining = remaining.checked_sub(1).ok_or_else(quota)?;
            continue;
        };
        let (id, source) = this_wrapper(v)?;
        let from = source.doc()?;
        live(&source, &from, &[Some(id)])?;
        let local = Rc::ptr_eq(&source, shared);
        let arena = Rc::as_ptr(&source);
        if local && d.is_inclusive_ancestor(id, to) {
            return Err(bad("the new child contains the parent"));
        }
        if from.shadow_init(id).is_some() || is_kind(&from, id, Kind::Document) {
            return Err(bad("a document or shadow root cannot be inserted"));
        }
        let mut check = |n, in_fragment| {
            let key = (arena, n);
            // A preceding argument already removed this foreign child when
            // it moved. Its old fragment will contribute only what remains.
            if in_fragment && !local && seen.contains(&key) {
                return Ok(());
            }
            let k = kind(from.data(n));
            match k {
                Kind::Text if is_doc => return Err(bad("a document cannot contain text")),
                Kind::Doctype if !is_doc => return Err(bad("a doctype requires a document")),
                _ => {}
            }
            if is_doc {
                pending.push((key, k));
                if local {
                    moving.insert(n);
                }
            }
            if !seen.insert(key) {
                return Ok(());
            }
            if subtree_height(&from, n, room) > room {
                return Err(bad("the tree would become too deep"));
            }
            if !local && !transferring.contains(&key) {
                // Transfer includes template contents and shadow trees.
                // An ancestor and a descendant may both be arguments.
                let mut bytes = 0usize;
                for child in from.descendants(n) {
                    if transferring.insert((arena, child)) {
                        remaining = remaining.checked_sub(1).ok_or_else(quota)?;
                        bytes += copy::bytes(from.data(child));
                        if bytes > MAX_TEXT_BYTES {
                            return Err(shared.exc(
                                "QuotaExceededError",
                                "The transferred subtree is too large",
                            ));
                        }
                    }
                }
            }
            Ok(())
        };
        if is_kind(&from, id, Kind::Fragment) {
            if fragments.insert((arena, id)) {
                for n in visible_children(&from, id) {
                    check(n, true)?
                }
            }
        } else {
            check(id, false)?;
        }
    }
    if is_doc {
        seen.clear();
        pending.reverse();
        pending.retain(|(key, _)| seen.insert(*key));
        let added = pending.into_iter().rev().map(|(_, k)| k);
        let reference = position(d, to, anchor, op, &moving);
        document_order(d, to, anchor, op, &moving, reference, added)
            .map_err(|e| fail(shared, e))?;
    }
    Ok(())
}

/// Inserts the children of another document's fragment, already adopted.
pub(super) fn adopted(
    shared: &Rc<Shared>,
    to: NodeId,
    children: &[JsValue],
    child: Option<NodeId>,
    replace: bool,
) -> JsResult<()> {
    let parts = children
        .iter()
        .map(|v| arg_node(shared, v, "child").map(Part::Node))
        .collect::<JsResult<Vec<_>>>()?;
    let op = Op::at(child, replace);
    insert(shared, &mut *shared.doc_mut()?, to, child, op, parts)
}

pub(super) fn fragment(
    shared: &Shared,
    doc: &mut Document,
    to: NodeId,
    fragment: NodeId,
    child: Option<NodeId>,
    replace: bool,
) -> JsResult<()> {
    let op = Op::at(child, replace);
    insert(shared, doc, to, child, op, vec![Part::Node(fragment)])
}

fn insert(
    shared: &Shared,
    d: &mut Document,
    to: NodeId,
    anchor: Option<NodeId>,
    op: Op,
    parts: Vec<Part>,
) -> JsResult<()> {
    let bad = |message| shared.exc("HierarchyRequestError", message);
    if !matches!(
        kind(d.data(to)),
        Kind::Element | Kind::Document | Kind::Fragment
    ) {
        return Err(bad("this node cannot have children"));
    }
    if anchor.is_some_and(|a| parent(d, a) != Some(to)) {
        return Err(shared.exc("NotFoundError", "the reference is not a child"));
    }
    let mut expanded = Vec::new();
    let mut fragments = HashSet::new();
    let mut sources = Vec::new();
    let mut added = 0;
    for part in parts {
        match part {
            Part::Node(n) => {
                if d.get(n).is_none() {
                    return Err(shared.stale());
                }
                if d.is_inclusive_ancestor(n, to) {
                    return Err(bad("the new child contains the parent"));
                }
                if is_kind(d, n, Kind::Fragment) {
                    if fragments.insert(n) {
                        sources.push(n);
                        expanded.extend(visible_children(d, n).map(Part::Node));
                    }
                } else {
                    expanded.push(part)
                }
            }
            Part::String(_) => {
                added += 1;
                expanded.push(part)
            }
        }
    }
    if d.live_count().saturating_add(added) > MAX_DOC_NODES {
        return Err(shared.exc("QuotaExceededError", "too many nodes"));
    }
    // A repeated node moves to its last position in the argument sequence.
    let mut moving = HashSet::new();
    expanded.reverse();
    expanded.retain(|p| match p {
        Part::Node(n) => moving.insert(*n),
        _ => true,
    });
    expanded.reverse();
    let is_doc = is_kind(d, to, Kind::Document);
    for part in &expanded {
        match part {
            Part::Node(n) => {
                match kind(d.data(*n)) {
                    Kind::Document => return Err(bad("a document cannot be inserted")),
                    Kind::Text if is_doc => return Err(bad("a document cannot contain text")),
                    Kind::Doctype if !is_doc => return Err(bad("a doctype requires a document")),
                    _ => {}
                }
                check_depth(d, to, *n).map_err(|e| fail(shared, e))?;
            }
            Part::String(_) => {
                if is_doc {
                    return Err(bad("a document cannot contain text"));
                }
                if level(d, to) + 1 > MAX_TREE_DEPTH {
                    return Err(bad("the tree would become too deep"));
                }
            }
        }
    }
    let reference = position(d, to, anchor, op, &moving);
    if is_doc {
        let added = expanded.iter().filter_map(|part| match part {
            Part::Node(n) => Some(kind(d.data(*n))),
            Part::String(_) => None,
        });
        document_order(d, to, anchor, op, &moving, reference, added)
            .map_err(|e| fail(shared, e))?;
    }
    let removing = |n| op.removes(n, anchor);
    // Detach each source fragment as one observable operation.
    for source in sources {
        let start = d.observation_start();
        while let Some(n) = d.first_dom_child(source) {
            d.detach(n)
        }
        d.finish_replacement(start, source, None, None);
    }
    let mut nodes = Vec::with_capacity(expanded.len());
    for part in expanded {
        nodes.push(match part {
            Part::String(s) => d.create_text(s),
            Part::Node(n) => {
                if !(d.node(n).parent() == Some(to) && removing(n)) {
                    d.detach(n)
                }
                n
            }
        });
    }
    let start = d.observation_start();
    if op == Op::All {
        let old: Vec<_> = visible_children(d, to).collect();
        for n in old {
            d.detach(n)
        }
    } else if op == Op::Replace
        && let Some(n) = anchor
    {
        d.detach(n)
    }
    let previous = match reference {
        Some(n) => d.node(n).prev_sibling(),
        None => d.node(to).last_child(),
    }
    .filter(|&n| !is_kind(d, n, Kind::Fragment));
    for n in nodes {
        d.insert_before(to, n, reference)
            .map_err(|e| dom_error(shared, e))?;
        shared.scripts.borrow_mut().inserted(d, to, n);
    }
    d.finish_replacement(start, to, previous, reference);
    Ok(())
}

pub(in crate::dom) fn parent_members(b: &mut Builder<'_>) {
    method(b, "moveBefore", 2, super::move_before);
    method(b, "append", 0, |t, a, c| apply(t, a, c, Op::Append));
    method(b, "prepend", 0, |t, a, c| apply(t, a, c, Op::Prepend));
    method(b, "replaceChildren", 0, |t, a, c| apply(t, a, c, Op::All));
}
pub(super) fn child_members(b: &mut Builder<'_>) {
    method(b, "before", 0, |t, a, c| apply(t, a, c, Op::Before));
    method(b, "after", 0, |t, a, c| apply(t, a, c, Op::After));
    method(b, "replaceWith", 0, |t, a, c| apply(t, a, c, Op::Replace));
}
