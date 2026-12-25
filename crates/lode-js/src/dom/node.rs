//! Read-only members of `Node`, `Element` and `Document`, and the attribute methods.
//! Mutating members live in `tree`, lookups in `lookup`.

pub(super) mod relation;
use std::cell::RefCell;

use super::traversal::AttrNode;

use boa_engine::object::builtins::JsArray;
use boa_engine::property::Attribute;
use boa_engine::{Context, JsResult, JsString, JsValue, NativeFunction};
use lode_dom::{Document, ElementData, Namespace, NodeData, NodeId};

use super::{
    Builder, MAX_ATTR_NAME_BYTES, MAX_ATTR_VALUE_BYTES, MAX_ATTRS_PER_ELEMENT, Pick, Shared,
    arg_string, getter, invalid_character, link_getter, markup::xml, method, quick_getter,
    quick_wrap, read, string_or_null, this_document, this_element, this_wrapper, tree, wrap_opt,
};

/// `Node.ELEMENT_NODE` and the rest, from the DOM Standard.
const NODE_CONSTANTS: &[(&str, i32)] = &[
    ("ELEMENT_NODE", 1),
    ("ATTRIBUTE_NODE", 2),
    ("TEXT_NODE", 3),
    ("CDATA_SECTION_NODE", 4),
    ("ENTITY_REFERENCE_NODE", 5),
    ("ENTITY_NODE", 6),
    ("PROCESSING_INSTRUCTION_NODE", 7),
    ("COMMENT_NODE", 8),
    ("DOCUMENT_NODE", 9),
    ("DOCUMENT_TYPE_NODE", 10),
    ("DOCUMENT_FRAGMENT_NODE", 11),
    ("NOTATION_NODE", 12),
    ("DOCUMENT_POSITION_DISCONNECTED", 1),
    ("DOCUMENT_POSITION_PRECEDING", 2),
    ("DOCUMENT_POSITION_FOLLOWING", 4),
    ("DOCUMENT_POSITION_CONTAINS", 8),
    ("DOCUMENT_POSITION_CONTAINED_BY", 16),
    ("DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC", 32),
];

fn node_type(doc: &Document, id: NodeId) -> u8 {
    match doc.data(id) {
        NodeData::Element(_) => 1,
        NodeData::Text(_) if doc.is_cdata_section(id) => 4,
        NodeData::Text(_) => 3,
        NodeData::ProcessingInstruction { .. } => 7,
        NodeData::Comment(_) => 8,
        NodeData::Document => 9,
        NodeData::Doctype { .. } => 10,
        NodeData::TemplateContents | NodeData::ShadowRoot(_) => 11,
    }
}

fn node_name(doc: &Document, id: NodeId, xml: bool) -> String {
    match doc.data(id) {
        // HTML elements of an HTML document report their upper-case tag name, others keep their
        // case.
        NodeData::Element(e) if e.namespace == Namespace::Html && !xml => {
            e.name.to_ascii_uppercase()
        }
        NodeData::Element(e) => e.name.clone(),
        NodeData::Text(_) if doc.is_cdata_section(id) => "#cdata-section".into(),
        NodeData::Text(_) => "#text".into(),
        NodeData::ProcessingInstruction { target, .. } => target.clone(),
        NodeData::Comment(_) => "#comment".into(),
        NodeData::Document => "#document".into(),
        NodeData::Doctype { name, .. } => name.clone(),
        NodeData::TemplateContents | NodeData::ShadowRoot(_) => "#document-fragment".into(),
    }
}

/// The long texts a script read last: a page that asks for the text of the same large element
/// again and again gets the string it already has, not another copy of half a megabyte.
#[derive(Default)]
pub(super) struct Texts(RefCell<Vec<(NodeId, u64, JsString)>>);

impl Texts {
    /// How many texts are kept, and from which length on.
    const KEPT: usize = 4;
    const LONG: usize = 1024;

    /// `textContent` of `id`.
    pub(super) fn get(&self, shared: &Shared, id: NodeId) -> JsResult<JsValue> {
        read(shared, id, |d| {
            let revision = d.tree_revision();
            let mut kept = self.0.borrow_mut();
            if let Some(at) = kept
                .iter()
                .position(|(node, at, _)| *node == id && *at == revision)
            {
                kept[..=at].rotate_right(1);
                return kept[0].2.clone().into();
            }
            let Some(text) = text_content(d, id) else {
                return JsValue::null();
            };
            let made = JsString::from(text.as_str());
            if text.len() >= Self::LONG {
                kept.retain(|(_, at, _)| *at == revision);
                kept.truncate(Self::KEPT - 1);
                kept.insert(0, (id, revision, made.clone()));
            }
            made.into()
        })
    }
}

pub(super) fn text_content(doc: &Document, id: NodeId) -> Option<String> {
    match doc.data(id) {
        NodeData::Document | NodeData::Doctype { .. } => None,
        NodeData::Element(_) | NodeData::TemplateContents | NodeData::ShadowRoot(_) => {
            let mut s = String::new();
            let mut at = visible_children(doc, id).next();
            while let Some(n) = at {
                if let NodeData::Text(text) = doc.data(n) {
                    s.push_str(text)
                }
                at = visible_children(doc, n).next().or_else(|| {
                    let mut current = n;
                    while current != id {
                        if let Some(next) = doc.node(current).next_sibling() {
                            return Some(next);
                        }
                        current = doc.node(current).parent()?;
                    }
                    None
                });
            }
            Some(s)
        }
        NodeData::Text(t) | NodeData::Comment(t) => Some(t.clone()),
        NodeData::ProcessingInstruction { data, .. } => Some(data.clone()),
    }
}

/// `link` getters: the node `pick` selects from the node's links, wrapped, or `null`.
fn link(this: &JsValue, pick: &Pick) -> JsResult<JsValue> {
    let (id, shared) = this_wrapper(this)?;
    let target = read(&shared, id, |d| pick(d, id))?;
    wrap_opt(&shared, target)
}

// Attributes have an owner but no parent, siblings or children.
fn node_link(this: &JsValue, pick: &Pick) -> JsResult<JsValue> {
    if AttrNode::from_value(this).is_some() {
        return Ok(JsValue::null());
    }
    link(this, pick)
}

/// Template children stay in the same arena for parser and mutation
/// bookkeeping. Their public owner follows the current tree, so adoption
/// into the page never leaves a cached document on an individual wrapper.
pub(super) fn owner_document(
    shared: &std::rc::Rc<Shared>,
    id: Option<NodeId>,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let is_template = shared.parsed.is_some() && {
        let d = shared.doc()?;
        id.filter(|&n| d.get(n).is_some()).is_some_and(|n| {
            let root = d.tree_root(n);
            matches!(d.data(root), NodeData::TemplateContents)
                && d.node(root)
                    .parent()
                    .is_some_and(|p| d.is_html_element(p) && d.is_element(p, "template"))
        })
    };
    if is_template {
        if let Some(owner) = shared.template_owner.get() {
            let root = owner.doc()?.root();
            return super::wrap(owner, root);
        }
        let doc = super::markup::inert(ctx, Document::new())?;
        let (_, owner) = this_wrapper(&doc)?;
        let _ = shared.template_owner.set(owner);
        return Ok(doc);
    }
    let root = shared.doc()?.root();
    super::wrap(shared, root)
}

/// `Node.prototype`: constants, tree-reading accessors, `textContent`, and the mutation methods.
pub(super) fn node_members(b: &mut Builder<'_>) {
    for (name, value) in NODE_CONSTANTS {
        // Read-only, permanent, enumerable: on the constructor and the prototype.
        b.static_property(JsString::from(*name), *value, Attribute::ENUMERABLE);
        b.property(JsString::from(*name), *value, Attribute::ENUMERABLE);
    }
    fn get_node_type(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
        if AttrNode::from_value(this).is_some() {
            return Ok(2.into());
        }
        let (id, shared) = this_wrapper(this)?;
        read(&shared, id, |d| JsValue::from(node_type(d, id)))
    }
    let get = NativeFunction::from_fn_ptr(get_node_type);
    quick_getter(b, "nodeType", get, |node, doc, reply| {
        Some(reply.int(node_type(doc, node.id).into()))
    });
    fn get_node_name(this: &JsValue, _: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
        if let Some(attr) = AttrNode::from_value(this) {
            return Ok(JsString::from(&*attr.name).into());
        }
        let (id, shared) = this_wrapper(this)?;
        read(&shared, id, |d| {
            JsValue::from(JsString::from(
                node_name(d, id, shared.xml.get().is_some()).as_str(),
            ))
        })
    }
    let get = NativeFunction::from_fn_ptr(get_node_name);
    quick_getter(b, "nodeName", get, |node, doc, reply| {
        reply.text(&node_name(doc, node.id, node.shared.xml.get().is_some()))
    });
    link_getter(b, "parentNode", node_link, parent);
    link_getter(b, "parentElement", node_link, |d, id| {
        parent(d, id).filter(|&p| d.element(p).is_some())
    });
    link_getter(b, "previousSibling", node_link, |d, id| {
        parent(d, id)?;
        d.node(id)
            .prev_sibling()
            .filter(|&s| !d.data(s).is_tree_root())
    });
    link_getter(b, "lastChild", node_link, |d, id| {
        d.node(id)
            .last_child()
            .filter(|&c| !d.data(c).is_tree_root())
    });
    let get = NativeFunction::from_fn_ptr(|this, _, ctx| children(this, ctx, false));
    quick_getter(b, "childNodes", get, |node, _, reply| {
        reply.object(node.parts.as_ref()?.child_nodes.as_ref()?)
    });
    method(b, "contains", 1, relation::contains);
    method(b, "hasChildNodes", 0, |this, _, _| {
        if AttrNode::from_value(this).is_some() {
            return Ok(false.into());
        }
        let (id, shared) = this_wrapper(this)?;
        read(&shared, id, |d| {
            visible_children(d, id).next().is_some().into()
        })
    });
    fn get_owner(this: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
        if let Some(attr) = AttrNode::from_value(this) {
            return owner_document(&attr.owner, attr.element(), ctx);
        }
        let (id, shared) = this_wrapper(this)?;
        if id == shared.doc()?.root() {
            return Ok(JsValue::null());
        }
        owner_document(&shared, Some(id), ctx)
    }
    let get = NativeFunction::from_fn_ptr(get_owner);
    quick_getter(b, "ownerDocument", get, |node, doc, reply| {
        if node.shared.parsed.is_some() {
            return None;
        }
        let root = doc.root();
        quick_wrap(&node.shared, (node.id != root).then_some(root), reply)
    });
    link_getter(b, "firstChild", node_link, |d, id| {
        visible_children(d, id).next()
    });
    link_getter(b, "nextSibling", node_link, |d, id| {
        parent(d, id).and_then(|_| d.node(id).next_sibling())
    });
    super::accessor(
        b,
        "textContent",
        |this, _, _| {
            if let Some(attr) = AttrNode::from_value(this) {
                return Ok(JsString::from(attr.value()?).into());
            }
            let (id, shared) = this_wrapper(this)?;
            shared.texts.get(&shared, id)
        },
        tree::set_text_content,
    );
    relation::members(b);
    tree::node_members(b);
}

/// A name that cannot start an attribute in markup: empty, too long, or with a character that
/// ends or splits names (a deliberate subset of the DOM "valid name" check).
pub(super) fn valid_attr_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("the attribute name is empty");
    }
    if name.len() > MAX_ATTR_NAME_BYTES {
        return Err("the attribute name is too long");
    }
    let bad = |c: char| {
        c.is_ascii_whitespace() || c.is_control() || matches!(c, '/' | '>' | '<' | '=' | '"' | '\'')
    };
    if name.chars().any(bad) {
        return Err("the attribute name contains a forbidden character");
    }
    if name.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '.')) {
        return Err("the attribute name starts with a forbidden character");
    }
    Ok(())
}

// Check the receiver first, then resolve it again after converting the
// arguments. ToString can adopt this element or any of its ancestors.
fn get_attribute(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    let name = super::arg_string_required(args, 0, ctx, "getAttribute")?;
    let (id, shared) = this_element(this)?;
    let v = read(&shared, id, |d| {
        d.element(id)
            .and_then(|e| e.qualified_attribute(&name))
            .map(|a| a.value.clone())
    })?;
    Ok(string_or_null(v))
}

fn set_attribute(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    if args.len() < 2 {
        return Err(super::type_error(
            "setAttribute requires a name and a value",
        ));
    }
    let name = arg_string(args, 0, ctx)?;
    let (id, shared) = this_element(this)?;
    let value = attribute_value(&shared, id, &name, &args[1], ctx)?;
    // The default policy and string conversions are page code: resolve the receiver again.
    let (id, shared) = this_element(this)?;
    valid_attr_name(&name).map_err(|m| invalid_character(&shared, m))?;
    set_qualified_attribute(&shared, id, &name, &value)?;
    Ok(JsValue::undefined())
}

/// `setAttributeNS`. A name in no namespace is written as by `setAttribute`, with its Trusted
/// Types sink and side effects. XLink and XML names without a prefix get the usual one, which is
/// how the engine finds them (`xlink:href`).
fn set_attribute_ns(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    let [ns, _, value, ..] = args else {
        return Err(super::type_error(
            "setAttributeNS requires a namespace, a name and a value",
        ));
    };
    let ns = if ns.is_null_or_undefined() {
        String::new()
    } else {
        arg_string(args, 0, ctx)?
    };
    let name = arg_string(args, 1, ctx)?;
    let (id, shared) = this_element(this)?;
    valid_attr_name(&name).map_err(|m| invalid_character(&shared, m))?;
    let (prefix, local) = qualified_name(&shared, &ns, &name)?;
    if ns.is_empty() {
        let value = attribute_value(&shared, id, &name, value, ctx)?;
        // The default policy and string conversions are page code: resolve the receiver again.
        let (id, shared) = this_element(this)?;
        set_named_attribute(&shared, id, &name, &value)?;
        return Ok(JsValue::undefined());
    }
    let value = value.to_string(ctx)?.to_std_string_escaped();
    let (id, shared) = this_element(this)?;
    check_attribute_size(&value)?;
    let mut doc = shared.doc_mut()?;
    let e = doc.element(id).ok_or_else(|| shared.stale())?;
    let attr = if let Some(old) = xml::find_attribute(&doc, id, e, &ns, local) {
        lode_dom::Attribute {
            value,
            ..old.clone()
        }
    } else {
        if e.attrs.len() >= MAX_ATTRS_PER_ELEMENT {
            return Err(boa_engine::JsNativeError::range()
                .with_message("the element has too many attributes")
                .into());
        }
        let prefix = prefix.or(match ns.as_str() {
            xml::XLINK => Some("xlink"),
            xml::XML => Some("xml"),
            _ => None,
        });
        let mut attr = lode_dom::Attribute::adjusted(prefix, local, value);
        // Another prefix may be declared elsewhere later, so its namespace is kept.
        let implied = matches!(prefix, None | Some("xml" | "xmlns" | "xlink"))
            && xml::attribute_namespace(&doc, id, e, &attr) == Some(ns.as_str());
        if !implied {
            attr.namespace = Some(ns.into());
        }
        attr
    };
    doc.set_namespaced_attribute(id, attr);
    Ok(JsValue::undefined())
}

/// The prefix and the local name of the valid attribute name `name` in the namespace `ns` (`""`
/// for none): DOM's "validate and extract".
pub(super) fn qualified_name<'a>(
    shared: &super::Shared,
    ns: &str,
    name: &'a str,
) -> JsResult<(Option<&'a str>, &'a str)> {
    if ns.len() > 4096 {
        return Err(shared.exc("QuotaExceededError", "the namespace is too long"));
    }
    let (prefix, local) = match name.split_once(':') {
        Some((p, l)) => (Some(p), l),
        None => (None, name),
    };
    if local.is_empty() || local.contains(':') || prefix == Some("") {
        return Err(invalid_character(
            shared,
            "the attribute name is not a qualified name",
        ));
    }
    if !xml::matching_namespace(ns, prefix, name) {
        return Err(shared.exc("NamespaceError", "the namespace does not fit the name"));
    }
    Ok((prefix, local))
}

/// Shared by setAttribute and writes through an attached Attr. Conversion
/// and a default policy can run script. Re-read the owner before writing.
pub(super) fn attribute_value(
    shared: &super::Shared,
    id: NodeId,
    name: &str,
    value: &JsValue,
    ctx: &mut Context,
) -> JsResult<String> {
    if let Some((kind, sink)) = attribute_sink(shared, id, name)?
        && let Some(s) = super::trusted::compliant(ctx, value, kind, &sink)?
    {
        return Ok(s.to_std_string_escaped());
    }
    let value = value.to_string(ctx)?;
    // URL attributes are read as scalar values. A lone surrogate is a
    // replacement character, never a backslash followed by a path segment.
    if name.eq_ignore_ascii_case("href")
        && read(shared, id, |d| {
            d.element(id).is_some_and(|e| {
                e.namespace == Namespace::Html && matches!(e.name.as_str(), "a" | "area" | "base")
            })
        })?
    {
        return Ok(value.to_std_string_lossy());
    }
    Ok(value.to_std_string_escaped())
}

/// The Trusted Types sink of setting the attribute `name` of the element (Trusted
/// Types, "get Trusted Types-compliant attribute value"): an event handler content attribute
/// takes a `TrustedScript` (sink `Element on...`), an HTML iframe's `srcdoc` a `TrustedHTML`
/// (sink `HTMLIFrameElement srcdoc`). Script `src` is checked when the script is prepared.
/// Every other name is decided without touching the document.
fn attribute_sink(
    shared: &super::Shared,
    id: NodeId,
    name: &str,
) -> JsResult<Option<(super::trusted::Kind, String)>> {
    if let Some(event) = super::event_handlers::handler_type(name) {
        return Ok(Some((
            super::trusted::Kind::Script,
            format!("Element on{event}"),
        )));
    }
    if !name.eq_ignore_ascii_case("srcdoc") {
        return Ok(None);
    }
    let iframe = read(shared, id, |d| {
        d.element(id)
            .is_some_and(|e| e.namespace == Namespace::Html && e.name == "iframe")
    })?;
    Ok(iframe.then(|| {
        (
            super::trusted::Kind::Html,
            "HTMLIFrameElement srcdoc".to_owned(),
        )
    }))
}

pub(super) fn check_attribute_size(value: &str) -> JsResult<()> {
    if value.len() > MAX_ATTR_VALUE_BYTES {
        return Err(boa_engine::JsNativeError::range()
            .with_message("the attribute value is too long")
            .into());
    }
    Ok(())
}

pub(super) fn set_named_attribute(
    shared: &std::rc::Rc<super::Shared>,
    id: NodeId,
    name: &str,
    value: &str,
) -> JsResult<()> {
    write_named_attribute(shared, id, name, value, Write::Plain)
}

/// The `style` attribute, written by the element's `style` object.
pub(super) fn set_cssom_style(
    shared: &std::rc::Rc<super::Shared>,
    id: NodeId,
    css: &str,
) -> JsResult<()> {
    write_named_attribute(shared, id, "style", css, Write::Cssom)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Write {
    /// An existing attribute in a namespace is left alone.
    Plain,
    /// As `setAttribute`.
    Qualified,
    /// As [`set_cssom_style`].
    Cssom,
}

/// As `setAttribute`: replaces the first attribute with the qualified name.
pub(super) fn set_qualified_attribute(
    shared: &std::rc::Rc<super::Shared>,
    id: NodeId,
    name: &str,
    value: &str,
) -> JsResult<()> {
    write_named_attribute(shared, id, name, value, Write::Qualified)
}

fn write_named_attribute(
    shared: &std::rc::Rc<super::Shared>,
    id: NodeId,
    name: &str,
    value: &str,
    write: Write,
) -> JsResult<()> {
    check_attribute_size(value)?;
    let mut doc = shared.doc_mut()?;
    let Some(e) = doc.element(id) else {
        return Err(shared.stale());
    };
    if e.attrs.len() >= MAX_ATTRS_PER_ELEMENT && e.qualified_attribute(name).is_none() {
        return Err(boa_engine::JsNativeError::range()
            .with_message("the element has too many attributes")
            .into());
    }
    if write == Write::Cssom {
        doc.set_cssom_style(id, value);
    } else if write == Write::Plain {
        doc.set_plain_attribute(id, name, value);
    } else {
        doc.set_qualified_attribute(id, name, value);
    }
    if name.eq_ignore_ascii_case("async") {
        shared.scripts.borrow_mut().forced.remove(&id);
    }
    if name.eq_ignore_ascii_case("src")
        || name.eq_ignore_ascii_case("href")
        || name.eq_ignore_ascii_case("rel")
    {
        shared.scripts.borrow_mut().consider(&doc, id);
    }
    drop(doc);
    // An `on*` content attribute replaces the event handler.
    super::event_handlers::attribute_changed(shared, id, name, Some(value));
    Ok(())
}

fn remove_attribute(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    this_element(this)?;
    let name = super::arg_string_required(args, 0, ctx, "removeAttribute")?;
    let (id, shared) = this_element(this)?;
    remove_named_attribute(&shared, id, &name)?;
    Ok(JsValue::undefined())
}

pub(super) fn remove_named_attribute(
    shared: &std::rc::Rc<super::Shared>,
    id: NodeId,
    name: &str,
) -> JsResult<()> {
    let mut doc = shared.doc_mut()?;
    if doc.get(id).is_none() {
        return Err(shared.stale());
    }
    let removed = doc.remove_qualified_attribute(id, name);
    drop(doc);
    if removed {
        super::event_handlers::attribute_changed(shared, id, name, None);
    }
    Ok(())
}

/// `Element.prototype`: the attribute methods.
/// `localName`: the name as it is kept, but for XML, which keeps the prefix with it.
pub(super) fn local_name(element: &ElementData) -> &str {
    match element.namespace {
        Namespace::Xml => element.name.rsplit(':').next().unwrap_or_default(),
        _ => &element.name,
    }
}

pub(super) fn element_members(b: &mut Builder<'_>) {
    let get = NativeFunction::from_fn_ptr(|this, _, _| {
        let (id, shared) = this_element(this)?;
        let doc = shared.doc()?;
        let name = local_name(doc.element(id).ok_or_else(super::illegal)?);
        Ok(JsString::from(name).into())
    });
    quick_getter(b, "localName", get, |node, doc, reply| {
        reply.text(local_name(doc.element(node.id)?))
    });
    let get = NativeFunction::from_fn_ptr(|this, _, _| {
        let (id, shared) = this_element(this)?;
        let xml = shared.xml.get().is_some();
        read(&shared, id, |d| {
            JsValue::from(JsString::from(node_name(d, id, xml).as_str()))
        })
    });
    quick_getter(b, "tagName", get, |node, doc, reply| {
        doc.element(node.id)?;
        reply.text(&node_name(doc, node.id, node.shared.xml.get().is_some()))
    });
    method(b, "hasAttributes", 0, |this, _, _| {
        let (id, shared) = this_element(this)?;
        read(&shared, id, |d| {
            d.element(id).is_some_and(|e| !e.attrs.is_empty()).into()
        })
    });
    method(b, "getAttribute", 1, get_attribute);
    method(b, "hasAttribute", 1, |this, args, ctx| {
        this_element(this)?;
        let name = super::arg_string_required(args, 0, ctx, "hasAttribute")?;
        let (id, shared) = this_element(this)?;
        read(&shared, id, |d| {
            d.element(id)
                .and_then(|e| e.qualified_attribute(&name))
                .is_some()
                .into()
        })
    });
    method(b, "getAttributeNames", 0, |this, _, ctx| {
        let (id, shared) = this_element(this)?;
        read(&shared, id, |d| {
            let names = d
                .element(id)
                .into_iter()
                .flat_map(|e| &e.attrs)
                .map(|a| JsValue::from(JsString::from(a.qualified_name())));
            JsArray::from_iter(names, ctx).into()
        })
    });
    method(b, "toggleAttribute", 1, |this, args, ctx| {
        this_element(this)?;
        let name = super::arg_string_required(args, 0, ctx, "toggleAttribute")?;
        let (id, shared) = this_element(this)?;
        valid_attr_name(&name).map_err(|m| invalid_character(&shared, m))?;
        let old = read(&shared, id, |d| {
            d.element(id)
                .and_then(|e| e.qualified_attribute(&name))
                .is_some()
        })?;
        let new = args
            .get(1)
            .filter(|v| !v.is_undefined())
            .map_or(!old, JsValue::to_boolean);
        if new != old {
            if new {
                set_qualified_attribute(&shared, id, &name, "")?
            } else {
                remove_attribute(this, &[JsString::from(name).into()], ctx)?;
            }
        }
        Ok(new.into())
    });
    method(b, "setAttribute", 2, set_attribute);
    method(b, "setAttributeNS", 3, set_attribute_ns);
    method(b, "removeAttribute", 1, remove_attribute);
}

/// The first HTML body or frameset directly under the HTML root.
pub(super) fn document_body(doc: &Document) -> Option<NodeId> {
    let root = doc.document_element()?;
    if !doc.is_element(root, "html") {
        return None;
    }
    doc.children(root).find(|&n| {
        doc.is_html_element(n) && (doc.is_element(n, "body") || doc.is_element(n, "frameset"))
    })
}

/// `Document.prototype`: `documentElement`, `head` and `body`.
pub(super) fn document_members(b: &mut Builder<'_>) {
    getter(b, "currentScript", |this, _, _| {
        let (_, shared) = this_document(this)?;
        let current = shared.scripts.borrow().current;
        wrap_opt(&shared, current)
    });
    // Only the page document has a browsing context; inert documents (DOMParser and the like)
    // answer null, as in browsers.
    getter(b, "defaultView", |this, _, ctx| {
        let (id, shared) = this_document(this)?;
        let page = shared.parsed.is_some() && read(&shared, id, |doc| doc.root() == id)?;
        Ok(if page {
            shared.events.window().clone().into()
        } else if let Some(iframe) = shared.frame.get() {
            super::windows::content_window(&*super::events::shared_of(ctx)?, iframe, ctx)?
        } else {
            JsValue::null()
        })
    });
    getter(b, "documentElement", |this, _, _| {
        let (id, shared) = this_document(this)?;
        let el = read(&shared, id, |doc| {
            doc.children(id).find(|&n| doc.element(n).is_some())
        })?;
        wrap_opt(&shared, el)
    });
    getter(b, "head", |this, _, _| {
        let (id, shared) = this_document(this)?;
        let head = read(&shared, id, |doc| {
            let root = doc.document_element()?;
            doc.children(root).find(|&n| {
                doc.is_element(root, "html") && doc.is_html_element(n) && doc.is_element(n, "head")
            })
        })?;
        wrap_opt(&shared, head)
    });
    super::accessor(
        b,
        "body",
        |this, _, _| {
            let (id, shared) = this_document(this)?;
            let body = read(&shared, id, document_body)?;
            wrap_opt(&shared, body)
        },
        tree::set_body,
    );
}

/// Template contents and shadow roots use an arena link for ownership but are separate DOM trees.
pub(super) fn parent(d: &Document, id: NodeId) -> Option<NodeId> {
    if d.data(id).is_tree_root() {
        None
    } else {
        d.node(id).parent()
    }
}

pub(super) fn visible_children(d: &Document, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    d.children(id).filter(|&n| !d.data(n).is_tree_root())
}

fn children(this: &JsValue, ctx: &mut Context, elements: bool) -> JsResult<JsValue> {
    if !elements && let Some(attr) = AttrNode::from_value(this) {
        return super::collections::new_static_list(ctx, &attr.owner, Vec::new());
    }
    let (root, shared) = if elements {
        super::this_parent_node(this)?
    } else {
        this_wrapper(this)?
    };
    super::part(
        this,
        ctx,
        |parts| match elements {
            true => &mut parts.children,
            false => &mut parts.child_nodes,
        },
        |ctx| {
            let source = super::collections::Source::Children { elements };
            let list = super::collections::live_list(ctx, &shared, root, source, elements)?;
            list.as_object().ok_or_else(super::illegal)
        },
    )
}

pub(super) fn parent_members(b: &mut Builder<'_>) {
    tree::parent_members(b);
    let get = NativeFunction::from_fn_ptr(|this, _, ctx| children(this, ctx, true));
    quick_getter(b, "children", get, |node, _, reply| {
        reply.object(node.parts.as_ref()?.children.as_ref()?)
    });
    link_getter(b, "firstElementChild", link, |d, id| {
        d.children(id).find(|&n| d.element(n).is_some())
    });
    link_getter(b, "lastElementChild", link, |d, id| {
        d.children(id).filter(|&n| d.element(n).is_some()).last()
    });
    getter(b, "childElementCount", |this, _, _| {
        let (id, shared) = super::this_parent_node(this)?;
        read(&shared, id, |d| {
            d.children(id)
                .filter(|&n| d.element(n).is_some())
                .count()
                .into()
        })
    });
}
pub(super) fn sibling_members(b: &mut Builder<'_>) {
    link_getter(
        b,
        "previousElementSibling",
        link,
        Document::prev_element_sibling,
    );
    link_getter(b, "nextElementSibling", link, |d, id| {
        let mut next = d.node(id).next_sibling();
        while let Some(n) = next {
            if d.element(n).is_some() {
                return Some(n);
            }
            next = d.node(n).next_sibling();
        }
        None
    });
}
