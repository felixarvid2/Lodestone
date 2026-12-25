//! Dynamic markup insertion (HTML §8.5). Parse in an isolated document, with
//! no script hook, and validate the entire replacement before mutating the
//! page. Imported nodes use the normal DOM operations and mutation log.

mod parser;
pub(super) mod sanitize;
mod serialize;
pub(super) mod xml;
pub(super) use parser::{create_document, inert, install_parser, response_document};

use boa_engine::{Context, JsResult, JsString, JsValue, js_string};
use lode_dom::{Document, NodeData, NodeId};
use lode_html::ParserOptions;
use std::rc::Rc;

use super::{
    Builder, MAX_ATTR_NAME_BYTES, MAX_DOC_NODES, MAX_FRAGMENT_BYTES, MAX_MARKUP_BYTES,
    MAX_TREE_DEPTH, Shared, accessor, arg_node, illegal, method, read, this_element, this_wrapper,
    tree, type_error,
};

/// An element or a shadow root: the receivers of `innerHTML`.
fn this_target(this: &JsValue) -> JsResult<(NodeId, Rc<Shared>)> {
    let (id, shared) = this_wrapper(this)?;
    if read(&shared, id, |d| {
        d.element(id).is_some() || d.shadow_init(id).is_some()
    })? {
        Ok((id, shared))
    } else {
        Err(illegal())
    }
}

fn html(this: &JsValue, outer: bool) -> JsResult<JsValue> {
    let (id, shared) = this_target(this)?;
    let result = read(&shared, id, |d| {
        let xml = shared.xml.get().is_some();
        serialize::write_tree(d, id, outer, shared.scripting(), xml, &|_| false)
    })?
    .map_err(|_| shared.exc("QuotaExceededError", "the serialized HTML is too large"))?;
    Ok(JsString::from(result.as_str()).into())
}

/// `getHTML(options)`: the inner markup, with the shadow roots that the options ask for.
fn get_html(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_target(this)?;
    let mut all = false;
    let mut roots = Vec::new();
    if let Some(o) = args.first().and_then(JsValue::as_object) {
        all = o
            .get(js_string!("serializableShadowRoots"), ctx)?
            .to_boolean();
        let list = o.get(js_string!("shadowRoots"), ctx)?;
        if let Some(list) = list.as_object() {
            let n = list.get(js_string!("length"), ctx)?.to_length(ctx)?;
            for i in 0..n.min(4096) {
                roots.push(super::shadow::this_shadow(&list.get(i, ctx)?)?.0);
            }
        }
    }
    let (id, shared) = this_target(this)?;
    let result = read(&shared, id, |d| {
        serialize::write_tree(d, id, false, shared.scripting(), false, &|r| {
            roots.contains(&r) || all && d.shadow_init(r).is_some_and(|i| i.serializable)
        })
    })?
    .map_err(|_| shared.exc("QuotaExceededError", "the serialized HTML is too large"))?;
    Ok(JsString::from(result.as_str()).into())
}

/// Convert before borrowing the document. Only the two attribute setters use
/// Web IDL's LegacyNullToEmptyString. A Trusted Types sink (`sink`, the name the default policy
/// and the reports see) checks the value first ([`super::trusted::compliant`]).
pub(super) fn markup(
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
            NodeData::TemplateContents | NodeData::ShadowRoot(_) => 0,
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

/// Moves the children of `root`, the parsed fragment, into `doc`.
fn import(
    shared: &Shared,
    doc: &mut Document,
    parent: NodeId,
    reference: Option<NodeId>,
    source: &mut Document,
    root: NodeId,
) -> JsResult<()> {
    let invalid = || shared.exc("HierarchyRequestError", "invalid fragment child");
    let mut work = Vec::new();
    let mut top = source.node(root).first_child();
    while let Some(from) = top {
        top = source.node(from).next_sibling();
        let to = doc.take_node(source, from).ok_or_else(invalid)?;
        work.push((from, to));
        while let Some((from, to)) = work.pop() {
            let mut next = source.node(from).first_child();
            while let Some(child) = next {
                next = source.node(child).next_sibling();
                let new = doc.take_node(source, child).ok_or_else(invalid)?;
                doc.graft(to, new);
                if source.node(child).first_child().is_some() {
                    work.push((child, new));
                }
            }
        }
        doc.insert_before(parent, to, reference)
            .map_err(|e| tree::dom_error(shared, e))?;
    }
    Ok(())
}

/// The markup of the whole document, its doctype too; `None` when it is too large.
pub(super) fn document_text(doc: &Document) -> Option<String> {
    serialize::write_tree(doc, doc.root(), false, false, false, &|_| false).ok()
}

/// Makes `text` the content of the inert document `shared`.
pub(super) fn replace_document(shared: &Shared, text: &str) -> JsResult<()> {
    let options = ParserOptions {
        scripting: false,
        ..Default::default()
    };
    let mut source = lode_html::parse_with_options(text, options);
    let from = source.root();
    validate(shared, &source, from, MAX_TREE_DEPTH, MAX_DOC_NODES - 1)?;
    let mut doc = shared.doc_mut()?;
    let root = doc.root();
    while let Some(child) = doc.node(root).first_child() {
        doc.detach(child);
    }
    // A doctype is made anew: nodes that are taken over are the content of elements.
    let doctype = source.children(from).find_map(|n| match source.data(n) {
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => Some((n, doc.create_doctype(name, public_id, system_id))),
        _ => None,
    });
    if let Some((old, new)) = doctype {
        source.detach(old);
        doc.insert_before(root, new, None)
            .map_err(|e| tree::dom_error(shared, e))?;
    }
    import(shared, &mut doc, root, None, &mut source, from)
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
    shadow_roots: bool,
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
        keep_shadow_templates: !shadow_roots,
        ..Default::default()
    };
    // Inside a shadow root, markup is parsed as in its host.
    let shadow_host = matches!(change, Change::Inner)
        .then(|| doc.shadow_init(context).and(doc.node(context).parent()))
        .flatten();
    let fragment = if let Some(host) = shadow_host {
        lode_html::parse_fragment_in(&doc, host, input, options).ok_or_else(|| shared.stale())?
    } else if doc.data(context).is_tree_root()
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
    let shown = |n: Option<NodeId>| n.filter(|&n| !doc.data(n).is_tree_root());
    let start = doc.observation_start();
    let (previous, next) = match change {
        Change::Inner => (None, None),
        Change::Outer => (
            shown(doc.node(id).prev_sibling()),
            doc.node(id).next_sibling(),
        ),
        Change::Adjacent(_) => (
            shown(match reference {
                Some(r) => doc.node(r).prev_sibling(),
                None => doc.node(parent).last_child(),
            }),
            reference,
        ),
    };
    if matches!(change, Change::Inner) {
        while let Some(child) = doc.first_dom_child(parent) {
            doc.detach(child);
        }
    }
    import(shared, &mut doc, parent, reference, &mut source, root)?;
    if matches!(change, Change::Outer) {
        doc.detach(id);
    }
    doc.finish_replacement(start, parent, previous, next);
    Ok(())
}

/// `Range.createContextualFragment` for the start container `args[0]` and the markup `args[1]`.
/// Unlike `innerHTML`, the scripts of the fragment run once they are inserted.
pub(super) fn contextual_fragment(
    _: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let [node, value] = args else {
        return Err(type_error("missing HTML"));
    };
    let (_, shared) = this_wrapper(node)?;
    let input = markup(
        &shared,
        value,
        false,
        Some("Range createContextualFragment"),
        ctx,
    )?;
    let (id, shared) = this_wrapper(node)?;
    let fragment = {
        let mut doc = shared.doc_mut()?;
        let start = doc.get(id).ok_or_else(|| shared.stale())?;
        let context = match start.data() {
            NodeData::Element(_) => Some(id),
            NodeData::Text(_) | NodeData::Comment(_) | NodeData::ProcessingInstruction { .. } => {
                start.parent().filter(|&p| doc.element(p).is_some())
            }
            _ => None,
        }
        .filter(|&n| !(doc.is_html_element(n) && doc.is_element(n, "html")));
        let options = ParserOptions {
            scripting: shared.scripting(),
            keep_shadow_templates: true,
            ..Default::default()
        };
        let mut source = match context {
            Some(n) => lode_html::parse_fragment_in(&doc, n, &input, options)
                .ok_or_else(|| shared.stale())?,
            None => lode_html::parse_fragment_with_options("body", &input, options),
        }
        .document;
        let root = source.document_element().ok_or_else(|| shared.stale())?;
        let capacity = MAX_DOC_NODES.saturating_sub(doc.live_count() + 1);
        validate(&shared, &source, root, MAX_TREE_DEPTH, capacity)?;
        let fragment = doc.create_template_contents();
        import(&shared, &mut doc, fragment, None, &mut source, root)?;
        if shared.scripting() {
            let mut scripts = shared.scripts.borrow_mut();
            for n in doc.descendants(fragment) {
                if doc.is_html_element(n)
                    && let Some(e) = doc.element(n)
                    && matches!(e.name.as_str(), "script" | "link")
                {
                    scripts.parsed(n, e.name == "link");
                }
            }
        }
        fragment
    };
    super::wrap(&shared, fragment)
}

/// Puts the nodes of `html`, markup of our own making, in the place of the element `this`.
pub(super) fn replace_element(this: &JsValue, html: &str) -> JsResult<JsValue> {
    let (id, shared) = this_target(this)?;
    replace(&shared, id, Change::Outer, html, None, false)?;
    Ok(JsValue::undefined())
}

/// Replaces the children of the element with trusted markup of the bindings' own.
pub(super) fn replace_children(this: &JsValue, html: &str) -> JsResult<JsValue> {
    let (id, shared) = this_target(this)?;
    replace(&shared, id, Change::Inner, html, None, false)?;
    Ok(JsValue::undefined())
}

fn set_html(
    this: &JsValue,
    args: &[JsValue],
    ctx: &mut Context,
    change: Change,
    sink: &str,
) -> JsResult<JsValue> {
    let (_, shared) = this_target(this)?;
    let input = markup(
        &shared,
        args.first().ok_or_else(|| type_error("missing HTML"))?,
        true,
        Some(sink),
        ctx,
    )?;
    // A string conversion can adopt the receiver into another document.
    let (id, shared) = this_target(this)?;
    let shadow_roots = sink.ends_with(" setHTMLUnsafe");
    replace(&shared, id, change, &input, None, shadow_roots)?;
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
            Self::AfterBegin => Some((id, doc.first_dom_child(id))),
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
    replace(&shared, id, Change::Adjacent(pos), &input, None, false)?;
    Ok(JsValue::undefined())
}

fn adjacent_element(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    let (position, value) = adjacent_args(args, ctx)?;
    let (id, shared) = this_element(this)?;
    this_element(value).map_err(|_| type_error("parameter 2 must be an Element"))?;
    let pos = Position::parse(&shared, &position)?;
    let Some((parent, reference)) = read(&shared, id, |d| pos.target(d, id))? else {
        return Ok(JsValue::null());
    };
    tree::adopt_element(&shared, value, ctx)?;
    let child = arg_node(&shared, value, "parameter 2")?;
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

pub(super) fn shadow_members(b: &mut Builder<'_>) {
    accessor(
        b,
        "innerHTML",
        |this, _, _| html(super::shadow::this_shadow(this).map(|_| this)?, false),
        |this, args, ctx| {
            super::shadow::this_shadow(this)?;
            set_html(this, args, ctx, Change::Inner, "ShadowRoot innerHTML")
        },
    );
    method(b, "getHTML", 0, |this, args, ctx| {
        super::shadow::this_shadow(this)?;
        get_html(this, args, ctx)
    });
    method(b, "setHTMLUnsafe", 1, |this, args, ctx| {
        super::shadow::this_shadow(this)?;
        if args.is_empty() {
            return Err(type_error("Expected markup"));
        }
        set_html(this, args, ctx, Change::Inner, "ShadowRoot setHTMLUnsafe")
    });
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
    method(b, "getHTML", 0, get_html);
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
