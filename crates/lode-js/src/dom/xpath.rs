//! XPath iterators read a document revision independently of mutation observers.
use super::{
    Protos, illegal,
    lazy::{Binding, HIDDEN, Lazy, METHOD},
    this_wrapper,
};
use boa_engine::{Context, JsResult, JsValue};
fn revision(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let (_, s) = this_wrapper(args.first().ok_or_else(illegal)?)?;
    Ok((s.doc()?.tree_revision() as f64).into())
}
pub(super) static BINDING: Binding = Binding {
    source: include_str!("xpath.js"),
    hooks: &[revision],
};
// Capture the final document and XML accessors, including those installed by
// custom elements. Pass XPath the walker operations and the private Attr cache.
// Ordinary child and sibling steps need not install NamedNodeMap.
const CAPTURE: &str = r#"(function(tree,base,attributes){
    "use strict";
    const bind=f=>Function.call.bind(f),getter=(p,k)=>bind(Object.getOwnPropertyDescriptor(p,k).get);
    const D=Document.prototype, E=Element.prototype;
    return Object.freeze({__proto__:null,tree,base,attributes,
        byId:bind(D.getElementById),mime:getter(D,"contentType"),element:getter(D,"documentElement"),
        local:getter(E,"localName"),uri:getter(E,"namespaceURI"),lookup:bind(E.lookupNamespaceURI),
        contains:bind(Node.prototype.contains),text:getter(Node.prototype,"textContent")});
})"#;

pub(super) fn install(ctx: &mut Context, lazy: &Lazy, p: &Protos, nodes: JsValue) -> JsResult<()> {
    let g = ctx.global_object();
    let captured = super::lazy::capture(ctx, CAPTURE)?
        .as_callable()
        .ok_or_else(illegal)?
        .call(
            &JsValue::undefined(),
            &[
                nodes,
                p.attributes.captured.clone(),
                p.attributes.ensure.clone().into(),
            ],
            ctx,
        )?;
    lazy.defer_with(
        ctx,
        &BINDING,
        &[
            (&g, "XPathResult", HIDDEN),
            (&g, "XPathExpression", HIDDEN),
            (&g, "XPathEvaluator", HIDDEN),
            (&p.document, "evaluate", METHOD),
            (&p.document, "createExpression", METHOD),
            (&p.document, "createNSResolver", METHOD),
        ],
        Some(captured),
    )?;
    Ok(())
}
