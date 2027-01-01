//! Creation and mutation of the tree: `createElement`, `createTextNode`, `createComment`,
//! `appendChild`, `insertBefore`, `removeChild`, `replaceChild`, `remove` and the `textContent`
//! setter. Everything goes through [`Document`]'s mutation API, so the mutation log records it.
//!
//! The validity checks are the DOM Standard's "ensure pre-insertion validity" (§4.2.3) and the
//! checks of "replace" (§4.2.3), run before anything is changed: a call that throws leaves the
//! tree as it was. The node, depth and text size limits also apply to fragments and clones.
mod batch;
pub(super) mod character;
mod copy;
mod instruction;
pub(super) mod options;
pub(super) use batch::parent_members;

use boa_engine::{Context, JsResult, JsValue, js_string};
use lode_dom::{Document, DomError, NodeData, NodeId};

use super::{
    Builder, MAX_DOC_NODES, MAX_TEXT_BYTES, MAX_TREE_DEPTH, Shared, arg_node, arg_string_required,
    invalid_character, method, this_document, this_wrapper, type_error, wrap,
};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Document,
    Doctype,
    Element,
    Text,
    Comment,
    ProcessingInstruction,
    Fragment,
}

fn kind(d: &NodeData) -> Kind {
    match d {
        NodeData::Document => Kind::Document,
        NodeData::Doctype { .. } => Kind::Doctype,
        NodeData::Element(_) => Kind::Element,
        NodeData::Text(_) => Kind::Text,
        NodeData::Comment(_) => Kind::Comment,
        NodeData::ProcessingInstruction { .. } => Kind::ProcessingInstruction,
        NodeData::TemplateContents | NodeData::ShadowRoot(_) => Kind::Fragment,
    }
}

/// A failed check: the `DOMException` name and message.
struct Fail(&'static str, &'static str);

fn hierarchy(message: &'static str) -> Fail {
    Fail("HierarchyRequestError", message)
}

fn is_kind(doc: &Document, id: NodeId, k: Kind) -> bool {
    kind(doc.data(id)) == k
}

/// Whether `parent` has a child of kind `k` other than `except`.
fn has_child_of(doc: &Document, parent: NodeId, k: Kind, except: Option<NodeId>) -> bool {
    doc.children(parent)
        .any(|c| Some(c) != except && is_kind(doc, c, k))
}

/// Whether a sibling after `child` is a doctype.
fn doctype_follows(doc: &Document, child: NodeId) -> bool {
    let mut at = doc.node(child).next_sibling();
    while let Some(s) = at {
        if is_kind(doc, s, Kind::Doctype) {
            return true;
        }
        at = doc.node(s).next_sibling();
    }
    false
}

/// Whether a sibling before `child` is an element.
fn element_precedes(doc: &Document, child: NodeId) -> bool {
    let mut at = doc.node(child).prev_sibling();
    while let Some(s) = at {
        if is_kind(doc, s, Kind::Element) {
            return true;
        }
        at = doc.node(s).prev_sibling();
    }
    false
}

fn validate_position(
    doc: &Document,
    parent: NodeId,
    node: Option<NodeId>,
    child: Option<NodeId>,
) -> Result<Kind, Fail> {
    let pk = kind(doc.data(parent));
    if !matches!(pk, Kind::Document | Kind::Element | Kind::Fragment) {
        return Err(hierarchy("this node type cannot have children"));
    }
    if node.is_some_and(|id| doc.is_inclusive_ancestor(id, parent)) {
        return Err(hierarchy(
            "the new child contains the parent (it would become its own ancestor)",
        ));
    }
    if let Some(c) = child
        && super::node::parent(doc, c) != Some(parent)
    {
        return Err(Fail(
            "NotFoundError",
            "the child is not a child of this node",
        ));
    }
    Ok(pk)
}

/// The DOM checks for inserting `node` into `parent` before `child` (`replace` false), or for
/// replacing `child` with `node` (`replace` true, `child` is then the node being replaced).
fn validate(
    doc: &Document,
    parent: NodeId,
    node: NodeId,
    child: Option<NodeId>,
    replace: bool,
) -> Result<(), Fail> {
    let pk = validate_position(doc, parent, Some(node), child)?;
    validate_kind(doc, parent, pk, kind(doc.data(node)), child, replace)?;
    check_depth(doc, parent, node)
}

/// Uses only the destination tree. A node ID from another arena must never be
/// looked up here, even when it happens to match a live destination ID.
fn validate_kind(
    doc: &Document,
    parent: NodeId,
    pk: Kind,
    nk: Kind,
    child: Option<NodeId>,
    replace: bool,
) -> Result<(), Fail> {
    match nk {
        Kind::Document => return Err(hierarchy("a document cannot be inserted")),
        Kind::Fragment => return Err(hierarchy("a fragment itself cannot be inserted")),
        _ => {}
    }
    if nk == Kind::Text && pk == Kind::Document {
        return Err(hierarchy("a text node cannot be a child of a document"));
    }
    if nk == Kind::Doctype && pk != Kind::Document {
        return Err(hierarchy("a doctype can only be a child of a document"));
    }
    if pk == Kind::Document {
        let except = if replace { child } else { None };
        match nk {
            Kind::Element => {
                let bad = if replace {
                    has_child_of(doc, parent, Kind::Element, except)
                        || child.is_some_and(|c| doctype_follows(doc, c))
                } else {
                    has_child_of(doc, parent, Kind::Element, None)
                        || child.is_some_and(|c| {
                            is_kind(doc, c, Kind::Doctype) || doctype_follows(doc, c)
                        })
                };
                if bad {
                    return Err(hierarchy("a document can have only one element child"));
                }
            }
            Kind::Doctype => {
                let bad = has_child_of(doc, parent, Kind::Doctype, except)
                    || child.is_some_and(|c| element_precedes(doc, c))
                    || (!replace
                        && child.is_none()
                        && has_child_of(doc, parent, Kind::Element, None));
                if bad {
                    return Err(hierarchy(
                        "a document can have only one doctype, before its element child",
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Nodes on the longest path below `root`, `root` included; stops counting above `limit`.
pub(super) fn subtree_height(doc: &Document, root: NodeId, limit: usize) -> usize {
    let mut max = 1;
    let mut depth = 1;
    let mut cur = root;
    loop {
        if let Some(c) = doc.node(cur).first_child() {
            cur = c;
            depth += 1;
            max = max.max(depth);
            if max > limit {
                return max;
            }
            continue;
        }
        loop {
            if cur == root {
                return max;
            }
            if let Some(s) = doc.node(cur).next_sibling() {
                cur = s;
                break;
            }
            match doc.node(cur).parent() {
                Some(p) => {
                    cur = p;
                    depth -= 1;
                }
                None => return max,
            }
        }
    }
}

/// Number of nodes above `id`, the document node included: the level of a child of the document
/// is 1.
fn level(doc: &Document, id: NodeId) -> usize {
    doc.ancestors(id).count()
}

fn check_depth(doc: &Document, parent: NodeId, node: NodeId) -> Result<(), Fail> {
    let room = MAX_TREE_DEPTH.saturating_sub(level(doc, parent));
    if subtree_height(doc, node, room) > room {
        return Err(hierarchy("the tree would become too deep"));
    }
    Ok(())
}

fn check_node_cap(shared: &Shared, doc: &Document) -> JsResult<()> {
    if doc.live_count() >= MAX_DOC_NODES {
        return Err(shared.exc("QuotaExceededError", "the document has too many nodes"));
    }
    Ok(())
}

fn check_text_size(shared: &Shared, text: &str) -> JsResult<()> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(shared.exc("QuotaExceededError", "the text is too long"));
    }
    Ok(())
}

fn live(shared: &Shared, doc: &Document, ids: &[Option<NodeId>]) -> JsResult<()> {
    if ids.iter().flatten().any(|&id| doc.get(id).is_none()) {
        return Err(shared.stale());
    }
    Ok(())
}

fn fail(shared: &Shared, f: Fail) -> boa_engine::JsError {
    shared.exc(f.0, f.1)
}

pub(super) fn dom_error(shared: &Shared, e: DomError) -> boa_engine::JsError {
    match e {
        DomError::NotFound => shared.exc("NotFoundError", "the child is not a child of this node"),
        DomError::HierarchyRequest | DomError::InvalidNode => {
            shared.exc("HierarchyRequestError", "the node cannot be inserted here")
        }
    }
}

/// "Pre-insert" `node` into `parent` before `child`.
pub(super) fn pre_insert(
    shared: &Shared,
    parent: NodeId,
    node: NodeId,
    child: Option<NodeId>,
) -> JsResult<()> {
    let mut doc = shared.doc_mut()?;
    live(shared, &doc, &[Some(parent), Some(node), child])?;
    if is_kind(&doc, node, Kind::Fragment) {
        return batch::fragment(shared, &mut doc, parent, node, child, false);
    }
    validate(&doc, parent, node, child, false).map_err(|f| fail(shared, f))?;
    doc.insert_before(parent, node, child)
        .map_err(|e| dom_error(shared, e))?;
    shared.scripts.borrow_mut().inserted(&doc, parent, node);
    Ok(())
}

// Attr implements Node without having an arena ID. Keep it distinct
// from a non-node (TypeError) and from a nullable reference (append).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Append,
    Insert,
    Replace,
    Remove,
    Move,
}

struct ChildEdit {
    parent: NodeId,
    shared: Rc<Shared>,
    node: NodeId,
    reference: Option<NodeId>,
}

fn child_edit(this: &JsValue, args: &[JsValue], op: Operation) -> JsResult<ChildEdit> {
    use super::traversal::AttrNode;
    let (parent, shared) = match this_wrapper(this) {
        Ok((id, s)) => (Some(id), s),
        Err(e) if op != Operation::Move => (None, AttrNode::from_value(this).ok_or(e)?.owner),
        Err(e) => return Err(e),
    };
    let pair = matches!(op, Operation::Insert | Operation::Replace | Operation::Move);
    if args.is_empty() || (pair && args.len() < 2) {
        return Err(type_error("missing child node argument"));
    }
    let input = |v: &JsValue, label| match arg_node(&shared, v, label) {
        Ok(id) => Ok(Some(id)),
        Err(_) if AttrNode::from_value(v).is_some() => Ok(None),
        Err(error) => Err(error),
    };
    let node = input(&args[0], "parameter 1")?;
    let has_reference = pair && (op == Operation::Replace || !args[1].is_null_or_undefined());
    let reference = if has_reference {
        input(&args[1], "parameter 2")?
    } else {
        None
    };
    let reference_is_attribute = has_reference && reference.is_none();
    let missing = || shared.exc("NotFoundError", "the reference is not a child of this node");
    let invalid = || {
        shared.exc(
            "HierarchyRequestError",
            "an attribute cannot participate in a child tree",
        )
    };
    let Some(parent) = parent else {
        return Err(if op == Operation::Remove {
            missing()
        } else {
            invalid()
        });
    };
    if let Some(node) = node
        && !reference_is_attribute
    {
        return Ok(ChildEdit {
            parent,
            shared,
            node,
            reference,
        });
    }
    if op == Operation::Remove {
        return Err(missing());
    }
    // An attribute cannot have an arena ID. Respect the same ordering
    // of parent, cycle and membership checks as for arena nodes.
    let doc = shared.doc()?;
    live(&shared, &doc, &[Some(parent), node, reference])?;
    validate_position(&doc, parent, node, reference).map_err(|f| fail(&shared, f))?;
    Err(if reference_is_attribute {
        missing()
    } else {
        invalid()
    })
}

/// Makes the element `value` one of `shared`'s document.
pub(super) fn adopt_element(
    shared: &Rc<Shared>,
    value: &JsValue,
    ctx: &mut Context,
) -> JsResult<()> {
    copy::adopt_argument(shared, value, ctx).map(drop)
}

/// The adoption that comes with an insertion (see [`copy::adopt_argument`]). What the standard
/// checks before it is checked here: a parent that cannot have the child refuses it where it is.
/// A fragment of another document is inserted here, and the caller is done.
fn adopt_child(
    this: &JsValue,
    args: &[JsValue],
    op: Operation,
    ctx: &mut Context,
) -> JsResult<bool> {
    let (Ok((parent, shared)), Some(value)) = (this_wrapper(this), args.first()) else {
        return Ok(false);
    };
    let Ok((node, source)) = this_wrapper(value) else {
        return Ok(false);
    };
    if Rc::ptr_eq(&shared, &source) || op != Operation::Append && args.len() < 2 {
        return Ok(false);
    }
    let reference = match args.get(1) {
        Some(v)
            if op == Operation::Replace || op == Operation::Insert && !v.is_null_or_undefined() =>
        {
            let (id, source) =
                this_wrapper(v).map_err(|_| type_error("parameter 2 is not of type 'Node'"))?;
            Some((id, Rc::ptr_eq(&shared, &source)))
        }
        _ => None,
    };
    {
        let doc = shared.doc()?;
        live(&shared, &doc, &[Some(parent)])?;
        let pk = kind(doc.data(parent));
        if !matches!(pk, Kind::Element | Kind::Document | Kind::Fragment) {
            return Err(shared.exc("HierarchyRequestError", "this node cannot have children"));
        }
        if reference.is_some_and(|(id, own)| {
            !own || doc.get(id).is_none() || super::node::parent(&doc, id) != Some(parent)
        }) {
            return Err(shared.exc("NotFoundError", "the reference is not a child of this node"));
        }

        // Validate the source *before* adoption can detach it, change ownerDocument,
        // queue a mutation record or move a live wrapper. A fragment contributes
        // its children to the destination, never the fragment itself.
        let from = source.doc()?;
        live(&source, &from, &[Some(node)])?;
        let room = MAX_TREE_DEPTH.saturating_sub(level(&doc, parent));
        let mut root = false;
        let mut check = |n| {
            let nk = kind(from.data(n));
            validate_kind(
                &doc,
                parent,
                pk,
                nk,
                reference.map(|(id, _)| id),
                op == Operation::Replace,
            )
            .map_err(|e| fail(&shared, e))?;
            if pk == Kind::Document && nk == Kind::Element && std::mem::replace(&mut root, true) {
                return Err(shared.exc(
                    "HierarchyRequestError",
                    "a document cannot contain multiple roots",
                ));
            }
            if subtree_height(&from, n, room) > room {
                return Err(shared.exc("HierarchyRequestError", "the tree would become too deep"));
            }
            Ok(())
        };
        if is_kind(&from, node, Kind::Fragment) {
            for n in super::node::visible_children(&from, node) {
                check(n)?;
            }
        } else {
            check(node)?;
        }
    }
    let Some(children) = copy::adopt_argument(&shared, value, ctx)? else {
        return Ok(false);
    };
    let reference = reference.map(|(id, _)| id);
    batch::adopted(
        &shared,
        parent,
        &children,
        reference,
        op == Operation::Replace,
    )?;
    Ok(true)
}

fn append_child(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if adopt_child(this, args, Operation::Append, ctx)? {
        return Ok(args[0].clone());
    }
    let edit = child_edit(this, args, Operation::Append)?;
    pre_insert(&edit.shared, edit.parent, edit.node, None)?;
    Ok(args[0].clone())
}

fn insert_before(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if adopt_child(this, args, Operation::Insert, ctx)? {
        return Ok(args[0].clone());
    }
    let edit = child_edit(this, args, Operation::Insert)?;
    pre_insert(&edit.shared, edit.parent, edit.node, edit.reference)?;
    Ok(args[0].clone())
}

fn move_before(this: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let ChildEdit {
        parent,
        shared,
        node,
        reference: child,
    } = child_edit(this, args, Operation::Move)?;
    let mut doc = shared.doc_mut()?;
    live(&shared, &doc, &[Some(parent), Some(node), child])?;
    if is_kind(&doc, node, Kind::Doctype) {
        return Err(shared.exc("HierarchyRequestError", "Cannot move a doctype"));
    }
    validate(&doc, parent, node, child, false).map_err(|f| fail(&shared, f))?;
    doc.move_before(parent, node, child)
        .map_err(|e| dom_error(&shared, e))?;
    Ok(JsValue::undefined())
}

fn remove_child(this: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let ChildEdit {
        parent,
        shared,
        node: child,
        ..
    } = child_edit(this, args, Operation::Remove)?;
    let mut doc = shared.doc_mut()?;
    live(&shared, &doc, &[Some(parent), Some(child)])?;
    if super::node::parent(&doc, child) != Some(parent) {
        return Err(shared.exc(
            "NotFoundError",
            "the node to remove is not a child of this node",
        ));
    }
    doc.detach(child);
    Ok(args[0].clone())
}

fn replace_child(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if adopt_child(this, args, Operation::Replace, ctx)? {
        return Ok(args[1].clone());
    }
    let edit = child_edit(this, args, Operation::Replace)?;
    replace(
        &edit.shared,
        edit.parent,
        edit.node,
        edit.reference.ok_or_else(super::illegal)?,
    )?;
    Ok(args[1].clone())
}

fn replace(shared: &Shared, parent: NodeId, node: NodeId, child: NodeId) -> JsResult<()> {
    let mut doc = shared.doc_mut()?;
    live(shared, &doc, &[Some(parent), Some(node), Some(child)])?;
    if is_kind(&doc, node, Kind::Fragment) {
        return batch::fragment(shared, &mut doc, parent, node, Some(child), true);
    }
    validate(&doc, parent, node, Some(child), true).map_err(|f| fail(shared, f))?;
    // The reference is the child's next sibling, or the node's when the node is that sibling.
    let mut reference = doc.node(child).next_sibling();
    if reference == Some(node) {
        reference = doc.node(node).next_sibling();
    }
    if node != child && doc.node(node).parent().is_some() {
        doc.detach(node);
    }
    let previous = doc
        .node(child)
        .prev_sibling()
        .filter(|&n| !doc.data(n).is_tree_root());
    let start = doc.observation_start();
    doc.detach(child);
    doc.insert_before(parent, node, reference)
        .map_err(|e| dom_error(shared, e))?;
    // Replacing a child with itself adopts it first. Its removal and
    // reinsertion are separately observable, even though its position stays.
    if node != child {
        doc.finish_replacement(start, parent, previous, reference);
    }
    shared.scripts.borrow_mut().inserted(&doc, parent, node);
    Ok(())
}

pub(super) fn set_body(this: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, shared) = super::this_document(this)?;
    let invalid = || {
        shared.exc(
            "HierarchyRequestError",
            "expected a body or frameset and a root element",
        )
    };
    let value = args
        .first()
        .filter(|v| !v.is_null_or_undefined())
        .ok_or_else(invalid)?;
    let new = arg_node(&shared, value, "body")?;
    let (parent, old) = {
        let doc = shared.doc()?;
        if !doc.is_html_element(new) {
            return Err(type_error("body must be an HTMLElement"));
        }
        if !doc.is_element(new, "body") && !doc.is_element(new, "frameset") {
            return Err(invalid());
        }
        (
            doc.document_element().ok_or_else(invalid)?,
            super::node::document_body(&doc),
        )
    };
    match old {
        Some(old) if new == old => {}
        Some(old) => replace(&shared, parent, new, old)?,
        None => pre_insert(&shared, parent, new, None)?,
    }
    Ok(JsValue::undefined())
}

/// `ChildNode.remove()`.
fn remove(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    let mut doc = shared.doc_mut()?;
    live(&shared, &doc, &[Some(id)])?;
    doc.detach(id);
    Ok(JsValue::undefined())
}

/// The `textContent` setter (DOM §4.4): on elements replaces all children with one text node (none
/// for the empty string), on text and comment nodes sets the data, elsewhere does nothing.
/// `null` and `undefined` are the empty string.
pub(super) fn set_text_content(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    if let Some(attr) = crate::dom::traversal::AttrNode::from_value(this) {
        return attr.set_nullable(this, args, ctx);
    }
    let (id, shared) = this_wrapper(this)?;
    let script = super::read(&shared, id, |d| {
        d.is_html_element(id) && d.is_element(id, "script")
    })?;
    // `textContent` (and `text`) of an HTML script is a Trusted Types script sink.
    let checked = if script {
        let value = match args.first() {
            Some(v) if !v.is_null_or_undefined() => v.clone(),
            _ => boa_engine::JsString::default().into(),
        };
        super::trusted::compliant(
            ctx,
            &value,
            super::trusted::Kind::Script,
            super::trusted::SCRIPT_TEXT,
        )?
    } else {
        None
    };
    let text = match checked {
        Some(s) => character::text_argument(&shared, &[s.into()], ctx)?,
        None => character::text_argument(&shared, args, ctx)?,
    };
    // A string conversion can transfer this node to a different document.
    let (id, shared) = this_wrapper(this)?;
    check_text_size(&shared, &text.view)?;
    let mut doc = shared.doc_mut()?;
    live(&shared, &doc, &[Some(id)])?;
    match kind(doc.data(id)) {
        Kind::Element | Kind::Fragment => {
            if !text.is_empty() {
                check_node_cap(&shared, &doc)?;
                if level(&doc, id) + 1 > MAX_TREE_DEPTH {
                    return Err(
                        shared.exc("HierarchyRequestError", "the tree would become too deep")
                    );
                }
            }
            // A template contents fragment or shadow root is not a child in the DOM sense: it stays.
            let kids: Vec<NodeId> = doc
                .children(id)
                .filter(|&c| !is_kind(&doc, c, Kind::Fragment))
                .collect();
            let start = doc.observation_start();
            for k in kids {
                doc.detach(k);
            }
            if !text.is_empty() {
                let t = character::create_text(&mut doc, text);
                doc.append_child(id, t).map_err(|e| dom_error(&shared, e))?;
                shared.scripts.borrow_mut().consider(&doc, id);
            }
            doc.finish_replacement(start, id, None, None);
        }
        Kind::Text | Kind::Comment | Kind::ProcessingInstruction => {
            character::set_text(&mut doc, id, text, 0, usize::MAX, 0);
        }
        Kind::Document | Kind::Doctype => {}
    }
    Ok(JsValue::undefined())
}

/// `Node.prototype`: the mutation methods.
pub(super) fn node_members(b: &mut Builder<'_>) {
    super::getter(b, "baseURI", |t, _, _| {
        let s = match super::traversal::AttrNode::from_value(t) {
            Some(attr) => attr.owner,
            None => this_wrapper(t)?.1,
        };
        let url = super::navigation::base_uri(&s);
        Ok(boa_engine::JsString::from(url.as_ref().map_or("about:blank", |u| u.as_str())).into())
    });
    character::node_members(b);
    method(b, "cloneNode", 0, copy::clone_node);
    method(b, "normalize", 0, copy::normalize);
    method(b, "appendChild", 1, append_child);
    method(b, "insertBefore", 2, insert_before);
    method(b, "removeChild", 1, remove_child);
    method(b, "replaceChild", 2, replace_child);
}

/// The members of the `ChildNode` mixin: `remove`.
pub(super) fn child_node_members(b: &mut Builder<'_>) {
    batch::child_members(b);
    method(b, "remove", 0, remove);
}

/// DOM "valid element local name": after a letter whatever markup can have as the name of an
/// element, after `:`, `_` or a character outside ASCII what the older rule for names had.
fn valid_element_name(name: &str) -> Result<(), &'static str> {
    if name.len() > super::MAX_ATTR_NAME_BYTES {
        return Err("the tag name is too long");
    }
    let mut chars = name.chars();
    let letter = match chars.next() {
        None => return Err("the tag name is empty"),
        Some(c) if c.is_ascii_alphabetic() => true,
        Some(':' | '_' | '\u{80}'..) => false,
        Some(_) => return Err("the tag name starts with a forbidden character"),
    };
    let bad = |c: char| match letter {
        true => c.is_ascii_whitespace() || matches!(c, '\0' | '/' | '>'),
        false => c.is_ascii() && !c.is_ascii_alphanumeric() && !matches!(c, '-' | '.' | ':' | '_'),
    };
    if chars.any(bad) {
        return Err("the tag name contains a forbidden character");
    }
    Ok(())
}

/// Creates a node with `make` after the cap check and wraps it.
pub(super) fn create(
    shared: &Rc<Shared>,
    make: impl FnOnce(&mut Document) -> NodeId,
) -> JsResult<JsValue> {
    let id = {
        let mut doc = shared.doc_mut()?;
        check_node_cap(shared, &doc)?;
        make(&mut doc)
    };
    wrap(shared, id)
}

/// The `is` value of `createElement`/`createElementNS` options: a dictionary's `is` member,
/// or none when the argument is missing, null, a primitive, or has no `is` (DOM section 4.6).
/// Reading and converting it may run page code and throw.
fn is_option(args: &[JsValue], index: usize, ctx: &mut Context) -> JsResult<Option<String>> {
    let Some(obj) = args.get(index).and_then(JsValue::as_object) else {
        return Ok(None);
    };
    let value = obj.get(js_string!("is"), ctx)?;
    if value.is_undefined() {
        return Ok(None);
    }
    Ok(Some(value.to_string(ctx)?.to_std_string_escaped()))
}

fn create_element(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (_, shared) = this_document(this)?;
    let name = arg_string_required(args, 0, ctx, "createElement")?;
    let is = is_option(args, 1, ctx)?;
    valid_element_name(&name).map_err(|m| invalid_character(&shared, m))?;
    if let Some(mime) = shared.xml.get() {
        if mime == "application/xhtml+xml"
            && !name.contains(|c: char| c == ':' || c.is_ascii_uppercase())
        {
            return create(&shared, |d| {
                d.create_element_in_with_is(&name, lode_dom::Namespace::Html, vec![], is)
            });
        }
        return create(&shared, |d| {
            d.create_xml_element_with_is(&name, "", vec![], is)
        });
    }
    // An HTML document lower-cases the name of an HTML element.
    let lower = name.to_ascii_lowercase();
    create(&shared, |d| {
        let id = d.create_element_in_with_is(&lower, lode_dom::Namespace::Html, vec![], is);
        if lower == "img" && shared.scripting() {
            d.track_script_image(id);
        }
        if matches!(lower.as_str(), "script" | "link") && shared.scripting() {
            shared.scripts.borrow_mut().created(id, lower == "link");
        }
        id
    })
}

fn create_text_node(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (_, shared) = this_document(this)?;
    let data = character::initial_data(&shared, args, ctx)?;
    check_text_size(&shared, &data.view)?;
    create(&shared, |d| character::create_text(d, data))
}

fn create_comment(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (_, shared) = this_document(this)?;
    let data = character::initial_data(&shared, args, ctx)?;
    check_text_size(&shared, &data.view)?;
    create(&shared, |d| character::create_comment(d, data))
}

fn create_cdata_section(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (_, shared) = this_document(this)?;
    let data = character::initial_data(&shared, args, ctx)?;
    check_text_size(&shared, &data.view)?;
    if shared.xml.get().is_none() {
        return Err(shared.exc(
            "NotSupportedError",
            "An HTML document has no CDATA sections",
        ));
    }
    if data.view.contains("]]>") {
        return Err(invalid_character(&shared, "the data contains ']]>'"));
    }
    create(&shared, |d| character::create_cdata(d, data))
}

fn create_processing_instruction(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let (_, shared) = this_document(this)?;
    let target = arg_string_required(args, 0, ctx, "createProcessingInstruction")?;
    let data = character::required_text(&shared, args, 1, ctx)?;
    check_text_size(&shared, &data.view)?;
    // A target is an XML name, as an element's name is.
    if valid_element_name(&target).is_err() {
        return Err(invalid_character(&shared, "the target is not a valid name"));
    }
    if data.view.contains("?>") {
        return Err(invalid_character(&shared, "the data contains '?>'"));
    }
    create(&shared, |d| character::create_instruction(d, target, data))
}

/// `Document.prototype`: the factory methods.
pub(super) fn document_members(b: &mut Builder<'_>) {
    method(b, "adoptNode", 1, |t, a, c| copy::transfer(t, a, c, true));
    method(b, "importNode", 1, |t, a, c| copy::transfer(t, a, c, false));
    method(b, "createElement", 1, create_element);
    method(b, "createEvent", 1, super::event_types::create_event);
    method(b, "createTextNode", 1, create_text_node);
    method(b, "createComment", 1, create_comment);
    method(b, "createCDATASection", 1, create_cdata_section);
    method(
        b,
        "createProcessingInstruction",
        2,
        create_processing_instruction,
    );
    method(b, "createDocumentFragment", 0, |this, _, _| {
        let (_, shared) = this_document(this)?;
        create(&shared, Document::create_template_contents)
    });
}

pub(super) fn construct_fragment(
    new_target: &JsValue,
    _: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    if new_target.is_undefined() {
        return Err(super::illegal());
    }
    create(
        &super::events::shared_of(ctx)?,
        Document::create_template_contents,
    )
}
/// `new Text(data)` and `new Comment(data)`: a node of the global's document.
fn construct_data(
    new_target: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
    make: fn(&mut Document, character::DomText) -> NodeId,
) -> JsResult<JsValue> {
    if new_target.is_undefined() {
        return Err(super::illegal());
    }
    let shared = super::events::shared_of(ctx)?;
    let data = match args.first() {
        Some(v) if !v.is_undefined() => character::initial_data(&shared, args, ctx)?,
        _ => character::DomText::from_units(Vec::new()),
    };
    check_text_size(&shared, &data.view)?;
    create(&shared, |d| make(d, data))
}
pub(super) fn construct_text(t: &JsValue, a: &[JsValue], c: &mut Context) -> JsResult<JsValue> {
    construct_data(t, a, c, character::create_text)
}
pub(super) fn construct_comment(t: &JsValue, a: &[JsValue], c: &mut Context) -> JsResult<JsValue> {
    construct_data(t, a, c, character::create_comment)
}
pub(super) fn template_content(
    this: &JsValue,
    _: &[JsValue],
    _: &mut Context,
) -> JsResult<JsValue> {
    let (id, shared) = super::this_element(this)?;
    let contents = {
        let mut d = shared.doc_mut()?;
        if !d.is_element(id, "template") || !d.is_html_element(id) {
            return Err(super::illegal());
        }
        if let Some(c) = d.template_contents(id) {
            c
        } else {
            check_node_cap(&shared, &d)?;
            let c = d.create_template_contents();
            let first = d.node(id).first_child();
            d.insert_before(id, c, first)
                .map_err(|e| dom_error(&shared, e))?;
            c
        }
    };
    wrap(&shared, contents)
}
