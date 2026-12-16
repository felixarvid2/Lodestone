//! Collection memoization is eager. Attribute wrappers are built on first use.
use super::{illegal, lazy, markup::xml, string_or_null, this_element};
use boa_engine::{Context, JsObject, JsResult, JsValue};
use lode_dom::Namespace;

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
        } else {
            // Only HTML elements fold ASCII case. A literal colon does not
            // qualify an attribute created with setAttribute.
            let attr = e.attrs.iter().find(|a| {
                if e.namespace == Namespace::Html {
                    a.matches(&key)
                } else {
                    a.matches(&key) && a.qualified_name() == key
                }
            });
            match op.as_str() {
                "prefix" => return Ok(string_or_null(attr.and_then(|a| a.prefix.clone()))),
                "uri" => {
                    return Ok(string_or_null(
                        attr.and_then(|a| xml::attribute_namespace(&doc, id, e, a))
                            .map(str::to_owned),
                    ));
                }
                "name" => attr,
                _ => return Err(illegal()),
            }
        }
    };
    Ok(string_or_null(attr.map(|a| a.qualified_name())))
}

pub(super) static ATTRIBUTES: lazy::Binding = lazy::Binding {
    source: include_str!("attributes.js"),
    hooks: &[lookup],
};

pub(super) struct Attributes {
    pub ensure: JsObject,
    pub captured: JsValue,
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
                "getAttributeNodeNS",
                lazy::ENUMERABLE | lazy::METHOD,
            ),
            (&global, "NamedNodeMap", lazy::HIDDEN),
            (&global, "Attr", lazy::HIDDEN),
        ],
        Some(captured.clone()),
    )?;
    Ok(Attributes { ensure, captured })
}
