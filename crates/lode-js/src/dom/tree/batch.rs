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
    if pending
        .iter()
        .any(|part| matches!(part, Part::Node(v) if AttrNode::from_value(v).is_some()))
    {
        return Err(shared.exc("HierarchyRequestError", "an attribute cannot be inserted"));
    }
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
    let mut doc = shared.doc_mut()?;
    live(&shared, &doc, &[Some(id)])?;
    let (to, anchor) = match op {
        Op::Append | Op::Prepend | Op::All => (id, None),
        _ => match parent(&doc, id) {
            Some(p) => (p, Some(id)),
            None => return Ok(JsValue::undefined()),
        },
    };
    insert(&shared, &mut doc, to, anchor, op, parts)?;
    Ok(JsValue::undefined())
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
    let removing = |n| op == Op::All || op == Op::Replace && Some(n) == anchor;
    if is_doc {
        let mut element = false;
        let mut doctype = false;
        let mut accept = |n| -> JsResult<()> {
            match kind(d.data(n)) {
                Kind::Element if element => {
                    return Err(bad("a document cannot contain multiple roots"));
                }
                Kind::Element => element = true,
                Kind::Doctype if element || doctype => {
                    return Err(bad("the doctype must be unique and before the root"));
                }
                Kind::Doctype => doctype = true,
                _ => {}
            }
            Ok(())
        };
        let mut pending = expanded.iter();
        for n in visible_children(d, to).map(Some).chain([None]) {
            if n == reference {
                for part in pending.by_ref() {
                    if let Part::Node(id) = part {
                        accept(*id)?
                    }
                }
            }
            if let Some(id) = n
                && !moving.contains(&id)
                && !removing(id)
            {
                accept(id)?
            }
        }
    }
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
