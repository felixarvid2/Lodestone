//! Collection memoization is eager. Attribute wrappers are built on first use.
use super::lazy;
use boa_engine::{Context, JsObject, JsResult, JsValue};

pub(super) static ATTRIBUTES: lazy::Binding = lazy::Binding {
    source: include_str!("attributes.js"),
    hooks: &[],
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
            (&global, "NamedNodeMap", lazy::HIDDEN),
            (&global, "Attr", lazy::HIDDEN),
        ],
        Some(captured.clone()),
    )?;
    Ok(Attributes { ensure, captured })
}
