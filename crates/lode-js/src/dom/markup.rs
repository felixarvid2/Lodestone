//! Dynamic markup insertion (HTML §8.5). Parse in an isolated document, with
//! no script hook, and validate the entire replacement before mutating the
//! page. Imported nodes use the normal DOM operations and mutation log.

mod parser;
pub(super) mod sanitize;
mod serialize;
pub(super) mod xml;
pub(super) use parser::{inert, install_parser};

use boa_engine::{Context, JsResult, JsString, JsValue};
use lode_dom::{Document, NodeData, NodeId};
use lode_html::ParserOptions;

use super::{
    Builder, MAX_ATTR_NAME_BYTES, MAX_DOC_NODES, MAX_FRAGMENT_BYTES, MAX_MARKUP_BYTES,
    MAX_TREE_DEPTH, Shared, accessor, arg_node, method, read, this_element, tree, type_error,
};

fn html(this: &JsValue, outer: bool) -> JsResult<JsValue> {
    let (id, shared) = this_element(this)?;
    let result = read(&shared, id, |d| {
        serialize::serialize(d, id, outer, shared.scripting())
    })?
    .map_err(|_| shared.exc("QuotaExceededError", "the serialized HTML is too large"))?;
    Ok(JsString::from(result.as_str()).into())
}

/// Convert before borrowing the document. Only the two attribute setters use
/// Web IDL's LegacyNullToEmptyString. A Trusted Types sink (`sink`, the name the default policy
/// and the reports see) checks the value first ([`super::trusted::compliant`]).
fn markup(
    shared: &Shared,
    value: &JsValue,
    setter: bool,
    sink: Option<&str>,
    ctx: &mut Context,
) -> JsResult<String> {
    let empty = JsValue::from(JsString::default());
    let value = if setter && value.is_null() {
        &empty
    } else {
        value
    };
    let checked = match sink {
        Some(sink) => super::trusted::compliant(ctx, value, super::trusted::Kind::Html, sink)?,
        None => None,
    };
    let raw = match checked {
        Some(s) => s,
        None => value.to_string(ctx)?,
    };
    let too_large = || shared.exc("QuotaExceededError", "the HTML input is too large");
    if raw.len() > MAX_MARKUP_BYTES {
        return Err(too_large());
    }
    let s = raw.to_std_string_escaped();
    if s.len() > MAX_MARKUP_BYTES {
        return Err(too_large());
    }
    Ok(s)
}

/// Account for reconstructed formatting elements and selected-content copies,
/// which can make the parsed fragment larger than the input.
fn validate(
    shared: &Shared,
    source: &Document,
    root: NodeId,
    room: usize,
    capacity: usize,
) -> JsResult<()> {
    if tree::subtree_height(source, root, room + 1) > room + 1 {
        return Err(shared.exc("HierarchyRequestError", "the tree would become too deep"));
    }
    let mut remaining = MAX_FRAGMENT_BYTES;
    // The parser's synthetic html root is never imported.
    for (i, node) in source.descendants(root).skip(1).enumerate() {
        if i >= capacity {
            return Err(shared.exc("QuotaExceededError", "the document has too many nodes"));
        }
        let bytes = match source.data(node) {
            NodeData::Element(e) => {
                if e.name.len() > MAX_ATTR_NAME_BYTES
                    || e.attrs.iter().any(|a| a.name.len() > MAX_ATTR_NAME_BYTES)
                {
                    return Err(shared.exc("QuotaExceededError", "a markup name is too long"));
                }
                e.name.len()
                    + e.attrs
                        .iter()
                        .map(|a| a.name.len() + a.value.len())
                        .sum::<usize>()
            }
            NodeData::Text(s) | NodeData::Comment(s) => s.len(),
            NodeData::ProcessingInstruction { target, data } => target.len() + data.len(),
            NodeData::TemplateContents => 0,
            NodeData::Doctype {
                name,
                public_id,
                system_id,
            } if root == source.root() => name.len() + public_id.len() + system_id.len(),
            NodeData::Doctype { .. } | NodeData::Document => {
                return Err(shared.exc("HierarchyRequestError", "invalid fragment child"));
            }
        };
        remaining = remaining.checked_sub(bytes).ok_or_else(|| {
            shared.exc("QuotaExceededError", "the expanded fragment is too large")
        })?;
    }
    Ok(())
}

fn import(
    shared: &Shared,
    doc: &mut Document,
    parent: NodeId,
    reference: Option<NodeId>,
    source: &Document,
    root: NodeId,
) -> JsResult<()> {
    let mut work = vec![(root, parent, reference)];
    while let Some((from, to, reference)) = work.pop() {
        for child in source.children(from) {
            let new = match source.data(child) {
                NodeData::Element(e) => {
                    doc.create_element_in(&e.name, e.namespace, e.attrs.clone())
                }
                NodeData::Text(t) => doc.create_text(t),
                NodeData::Comment(t) => doc.create_comment(t),
                NodeData::ProcessingInstruction { target, data } => {
                    doc.create_processing_instruction(target, data)
                }
                NodeData::TemplateContents => doc.create_template_contents(),
                NodeData::Doctype { .. } | NodeData::Document => {
                    return Err(shared.exc("HierarchyRequestError", "invalid fragment child"));
                }
            };
            doc.insert_before(to, new, reference)
                .map_err(|e| tree::dom_error(shared, e))?;
            if source.node(child).first_child().is_some() {
                work.push((child, new, None));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Change {
    Inner,
    Outer,
    Adjacent(Position),
}

fn replace(
    shared: &Shared,
    id: NodeId,
    change: Change,
    input: &str,
    config: Option<&serde_json::Value>,
) -> JsResult<()> {
    let mut doc = shared.doc_mut()?;
    let node = doc.get(id).ok_or_else(|| shared.stale())?;
    let no_parent = || {
        shared.exc(
            "NoModificationAllowedError",
            "an element parent is required",
        )
    };
    let (context, reference) = match change {
        Change::Inner => (id, None),
        Change::Outer => {
            let Some(parent) = node.parent() else {
                return Ok(());
            };
            (parent, Some(id))
        }
        Change::Adjacent(pos) => pos.target(&doc, id).ok_or_else(no_parent)?,
    };
    if context == doc.root() {
        return Err(no_parent());
    }
    let options = ParserOptions {
        scripting: shared.scripting(),
    };
    let fragment = if matches!(doc.data(context), NodeData::TemplateContents)
        || (matches!(change, Change::Adjacent(_))
            && doc.is_html_element(context)
            && doc.is_element(context, "html"))
    {
        lode_html::parse_fragment_with_options("body", input, options)
    } else {
        lode_html::parse_fragment_in(&doc, context, input, options).ok_or_else(|| shared.stale())?
    };
    let mut source = fragment.document;
    let root = source.document_element().ok_or_else(|| shared.stale())?;

    if let Some(config) = config {
        sanitize::clean(shared, &mut source, root, config)?;
    }
    // A template's contents are a separate fragment, represented by one extra
    // arena node. A template created by script may not have that node yet.
    let template = matches!(change, Change::Inner)
        && doc.is_html_element(id)
        && doc.is_element(id, "template");
    let extra = usize::from(template && doc.template_contents(id).is_none());
    let depth = doc.ancestors(context).count() + usize::from(template);
    let capacity = MAX_DOC_NODES.saturating_sub(doc.live_count());
    if extra > capacity {
        return Err(shared.exc("QuotaExceededError", "the document has too many nodes"));
    }
    if extra != 0 && depth > MAX_TREE_DEPTH {
        return Err(shared.exc("HierarchyRequestError", "the tree would become too deep"));
    }
    validate(
        shared,
        &source,
        root,
        MAX_TREE_DEPTH.saturating_sub(depth),
        capacity - extra,
    )?;
    let parent = if template {
        if let Some(contents) = doc.template_contents(id) {
            contents
        } else {
            let contents = doc.create_template_contents();
            let first = doc.node(id).first_child();
            doc.insert_before(id, contents, first)
                .map_err(|e| tree::dom_error(shared, e))?;
            contents
        }
    } else {
        context
    };
    let start = doc.observation_start();
    let (previous, next) = match change {
        Change::Inner => (None, None),
        Change::Outer => (doc.node(id).prev_sibling(), doc.node(id).next_sibling()),
        Change::Adjacent(_) => (
            match reference {
                Some(r) => doc.node(r).prev_sibling(),
                None => doc.node(parent).last_child(),
            },
            reference,
        ),
    };
    if matches!(change, Change::Inner) {
        while let Some(child) = doc.node(parent).first_child() {
            doc.detach(child);
        }
    }
    import(shared, &mut doc, parent, reference, &source, root)?;
    if matches!(change, Change::Outer) {
        doc.detach(id);
    }
    doc.finish_replacement(start, parent, previous, next);
    Ok(())
}

fn set_html(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
    change: Change,
    sink: &str,
) -> JsResult<JsValue> {
    let (_, shared) = this_element(this)?;
    let input = markup(
        &shared,
        args.first().ok_or_else(|| type_error("missing HTML"))?,
        true,
        Some(sink),
        ctx,
    )?;
    // A string conversion can adopt the receiver into another document.
    let (id, shared) = this_element(this)?;
    replace(&shared, id, change, &input, None)?;
    Ok(JsValue::undefined())
}

#[derive(Clone, Copy)]
enum Position {
    BeforeBegin,
    AfterBegin,
    BeforeEnd,
    AfterEnd,
}

impl Position {
    fn parse(shared: &Shared, value: &str) -> JsResult<Self> {
        match value.to_ascii_lowercase().as_str() {
            "beforebegin" => Ok(Self::BeforeBegin),
            "afterbegin" => Ok(Self::AfterBegin),
            "beforeend" => Ok(Self::BeforeEnd),
            "afterend" => Ok(Self::AfterEnd),
            _ => Err(shared.exc("SyntaxError", "unknown adjacent insertion position")),
        }
    }

    fn target(self, doc: &Document, id: NodeId) -> Option<(NodeId, Option<NodeId>)> {
        let n = doc.node(id);
        match self {
            Self::BeforeBegin => Some((n.parent()?, Some(id))),
            Self::AfterBegin => {
                let first = doc
                    .template_contents(id)
                    .map_or_else(|| n.first_child(), |f| doc.node(f).next_sibling());
                Some((id, first))
            }
            Self::BeforeEnd => Some((id, None)),
            Self::AfterEnd => Some((n.parent()?, n.next_sibling())),
        }
    }
}

fn adjacent_args<'a>(args: &'a [JsValue], ctx: &mut Context) -> JsResult<(String, &'a JsValue)> {
    let [position, value, ..] = args else {
        return Err(type_error("expected a position and a value"));
    };
    Ok((position.to_string(ctx)?.to_std_string_escaped(), value))
}

fn adjacent_html(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (_, shared) = this_element(this)?;
    let (position, value) = adjacent_args(args, ctx)?;
    let input = markup(
        &shared,
        value,
        false,
        Some("Element insertAdjacentHTML"),
        ctx,
    )?;
    let (id, shared) = this_element(this)?;
    let pos = Position::parse(&shared, &position)?;
    replace(&shared, id, Change::Adjacent(pos), &input, None)?;
    Ok(JsValue::undefined())
}

fn adjacent_element(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    let (position, value) = adjacent_args(args, ctx)?;
    let (id, shared) = this_element(this)?;
    let child = arg_node(&shared, value, "parameter 2")?;
    if !read(&shared, child, |d| d.element(child).is_some())? {
        return Err(type_error("parameter 2 must be an Element"));
    }
    let pos = Position::parse(&shared, &position)?;
    let Some((parent, reference)) = read(&shared, id, |d| pos.target(d, id))? else {
        return Ok(JsValue::null());
    };
    tree::pre_insert(&shared, parent, child, reference)?;
    Ok(value.clone())
}

fn adjacent_text(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    let (position, value) = adjacent_args(args, ctx)?;
    let text = value.to_string(ctx)?.to_std_string_escaped();
    let (id, shared) = this_element(this)?;
    let pos = Position::parse(&shared, &position)?;
    if let Some((parent, reference)) = read(&shared, id, |d| pos.target(d, id))? {
        // Check the destination before allocating a detached text node.
        let mut doc = shared.doc_mut()?;
        if parent == doc.root() || doc.ancestors(parent).count() >= MAX_TREE_DEPTH {
            return Err(shared.exc("HierarchyRequestError", "cannot insert text here"));
        }
        if text.len() > super::MAX_TEXT_BYTES || doc.live_count() >= MAX_DOC_NODES {
            return Err(shared.exc("QuotaExceededError", "too much text or too many nodes"));
        }
        let child = doc.create_text(text);
        doc.insert_before(parent, child, reference)
            .map_err(|e| tree::dom_error(&shared, e))?;
    }
    Ok(JsValue::undefined())
}

pub(super) fn element_members(b: &mut Builder<'_>) {
    accessor(
        b,
        "innerHTML",
        |this, _, _| html(this, false),
        |this, args, ctx| set_html(this, args, ctx, Change::Inner, "Element innerHTML"),
    );
    accessor(
        b,
        "outerHTML",
        |this, _, _| html(this, true),
        |this, args, ctx| set_html(this, args, ctx, Change::Outer, "Element outerHTML"),
    );
    method(b, "getHTML", 0, |this, _, _| html(this, false));
    method(b, "setHTMLUnsafe", 1, |this, args, ctx| {
        if args.is_empty() {
            return Err(type_error("Expected markup"));
        }
        set_html(this, args, ctx, Change::Inner, "Element setHTMLUnsafe")
    });
    method(b, "insertAdjacentHTML", 2, adjacent_html);
    method(b, "insertAdjacentElement", 2, adjacent_element);
    method(b, "insertAdjacentText", 2, adjacent_text);
}
