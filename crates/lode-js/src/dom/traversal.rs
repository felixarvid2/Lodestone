//! Collection memoization is eager. Attribute wrappers are built on first use.
mod watch;
pub(super) use watch::{AttrNode, Watched};

use super::{illegal, lazy, markup::xml, string_or_null, this_element};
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

pub(super) static ATTRIBUTES: lazy::Binding = lazy::Binding {
    source: include_str!("attributes.js"),
    hooks: &[lookup, watch::watch, watch::status, remove, watch::write],
};

pub(super) struct Attributes {
    pub ensure: JsObject,
    pub captured: JsValue,
    namespaces: watch::Namespaces,
    next_serial: std::cell::Cell<u64>,
}

pub(super) fn install(ctx: &mut Context, element: &JsObject) -> JsResult<Attributes> {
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
    })
}
