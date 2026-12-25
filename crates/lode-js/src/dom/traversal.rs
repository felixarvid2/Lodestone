//! Collection memoization is eager. Attribute wrappers are built on first use.
mod watch;
pub(super) use watch::{AttrNode, Watched};

use super::{illegal, lazy, markup::xml, string_or_null, this_document, this_element};
use boa_engine::{Context, JsObject, JsResult, JsValue};

/// Private lookup for the lazy Attr binding. The script has already converted
/// its arguments. Only the qualified name identifies the cached wrapper.
fn lookup(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let doc = shared.doc()?;
    let e = doc.element(id).ok_or_else(illegal)?;
    let Some(op) = args.get(1) else {
        return Ok(e.attrs.len().into());
    };
    let text = |value: &JsValue| {
        value
            .as_string()
            .map(|s| s.to_std_string_escaped())
            .ok_or_else(illegal)
    };
    let attr = if let Some(i) = op.as_number() {
        e.attrs.get(i as usize)
    } else {
        let op = text(op)?;
        let key = text(args.get(2).ok_or_else(illegal)?)?;
        if op == "ns" {
            let local = text(args.get(3).ok_or_else(illegal)?)?;
            xml::find_attribute(&doc, id, e, &key, &local)
        } else if op == "name" {
            e.qualified_attribute(&key)
        } else {
            return Err(illegal());
        }
    };
    Ok(string_or_null(attr.map(|a| a.qualified_name())))
}

/// Removing by node identity must never remove a replacement with the same name.
fn remove(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (id, shared) = this_element(args.first().ok_or_else(illegal)?)?;
    let attr = args
        .get(1)
        .and_then(AttrNode::from_value)
        .ok_or_else(illegal)?;
    if !std::rc::Rc::ptr_eq(&shared, &attr.owner) || attr.element() != Some(id) {
        return Err(shared.exc(
            "NotFoundError",
            "The attribute does not belong to this element",
        ));
    }
    super::node::remove_named_attribute(&shared, id, &attr.name)?;
    Ok(JsValue::undefined())
}

/// Use the same private wrapper factory as createAttribute. A copy takes
/// the source's qualified name verbatim, even in an HTML document.
pub(super) fn copy_attribute(
    doc: &JsValue,
    source: &JsValue,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let (_, owner) = this_document(doc)?;
    let api = owner
        .protos
        .attributes
        .ensure
        .call(&JsValue::undefined(), &[], ctx)?;
    let make = api
        .as_object()
        .ok_or_else(illegal)?
        .get(boa_engine::js_string!("makeDetached"), ctx)?
        .as_callable()
        .ok_or_else(illegal)?;
    make.call(&JsValue::undefined(), &[doc.clone(), source.clone()], ctx)
}

fn detached(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (root, owner) = this_document(args.first().ok_or_else(illegal)?)?;
    let proto = args
        .get(2)
        .and_then(JsValue::as_object)
        .ok_or_else(illegal)?;
    if let Some(source) = args.get(1).and_then(AttrNode::from_value) {
        let given = (source.value()?, source.namespace.clone(), source.start);
        return watch::detached(owner, root, &source.name, &proto, given);
    }
    let name = args
        .get(1)
        .and_then(JsValue::as_string)
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    super::node::valid_attr_name(&name).map_err(|m| super::invalid_character(&owner, m))?;
    // `createAttributeNS` gives the namespace (`""` for none) and keeps the case of the name.
    if let Some(ns) = args.get(3).and_then(JsValue::as_string) {
        let ns = ns.to_std_string_escaped();
        super::node::qualified_name(&owner, &ns, &name)?;
        let start = name.find(':').map_or(0, |at| at + 1);
        let given = (
            String::new(),
            (!ns.is_empty()).then(|| ns.as_str().into()),
            start,
        );
        return watch::detached(owner, root, &name, &proto, given);
    }
    let name = if owner.xml.get().is_some() {
        name
    } else {
        name.to_ascii_lowercase()
    };
    watch::detached(owner, root, &name, &proto, Default::default())
}

/// `setAttributeNode`: sets the attribute of the element (the first argument) from a detached
/// Attr (the second) and makes that Attr the element's; the third argument is the Attr it
/// replaces, or `null`. The value goes through the same Trusted Types check as `setAttribute`.
fn attach(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let [element, attr, old, ..] = args else {
        return Err(illegal());
    };
    let (id, shared) = this_element(element)?;
    let node = AttrNode::from_value(attr).ok_or_else(illegal)?;
    if node.element().is_some() {
        return Err(shared.exc(
            "InUseAttributeError",
            "The attribute is in use by another element",
        ));
    }
    if node.namespace.is_some() || node.local() != &*node.name {
        return Err(shared.exc(
            "NotSupportedError",
            "Namespaced attributes cannot be set from a node",
        ));
    }
    let text = boa_engine::JsString::from(node.value()?.as_str());
    let value = super::node::attribute_value(&shared, id, &node.name, &text.into(), ctx)?;
    // A default policy can run script: resolve both again.
    let (id, shared) = this_element(element)?;
    let node = AttrNode::from_value(attr).ok_or_else(illegal)?;
    if node.element().is_some() {
        return Err(shared.exc(
            "InUseAttributeError",
            "The attribute is in use by another element",
        ));
    }
    let old_value = super::read(&shared, id, |d| {
        d.element(id)
            .and_then(|e| e.qualified_attribute(&node.name))
            .map(|a| a.value.clone())
    })?;
    super::node::set_qualified_attribute(&shared, id, &node.name, &value)?;
    watch::attach(&shared, element, id, attr, old, old_value)?;
    Ok(JsValue::undefined())
}

pub(super) static ATTRIBUTES: lazy::Binding = lazy::Binding {
    source: include_str!("attributes.js"),
    hooks: &[
        lookup,
        watch::watch,
        watch::status,
        remove,
        watch::write,
        detached,
        attach,
    ],
};

pub(super) struct Attributes {
    pub ensure: JsObject,
    pub captured: JsValue,
    namespaces: watch::Namespaces,
    next_serial: std::cell::Cell<u64>,
    cells: watch::Cells,
}

impl Attributes {
    pub fn close(&self) {
        self.cells.close();
    }
}

pub(super) fn install(
    ctx: &mut Context,
    element: &JsObject,
    document: &JsObject,
) -> JsResult<Attributes> {
    let captured = lazy::capture(ctx, include_str!("traversal.js"))?;
    let global = ctx.global_object();
    let ensure = lazy::Lazy::of(ctx)?.defer_with(
        ctx,
        &ATTRIBUTES,
        &[
            (element, "attributes", lazy::ENUMERABLE | lazy::READ_ONLY),
            (element, "getAttributeNode", lazy::ENUMERABLE | lazy::METHOD),
            (
                element,
                "removeAttributeNode",
                lazy::ENUMERABLE | lazy::METHOD,
            ),
            (
                element,
                "getAttributeNodeNS",
                lazy::ENUMERABLE | lazy::METHOD,
            ),
            (element, "setAttributeNode", lazy::ENUMERABLE | lazy::METHOD),
            (
                element,
                "setAttributeNodeNS",
                lazy::ENUMERABLE | lazy::METHOD,
            ),
            (document, "createAttribute", lazy::ENUMERABLE | lazy::METHOD),
            (
                document,
                "createAttributeNS",
                lazy::ENUMERABLE | lazy::METHOD,
            ),
            (&global, "NamedNodeMap", lazy::HIDDEN),
            (&global, "Attr", lazy::HIDDEN),
        ],
        Some(captured.clone()),
    )?;
    Ok(Attributes {
        ensure,
        captured,
        namespaces: Default::default(),
        next_serial: Default::default(),
        cells: Default::default(),
    })
}
