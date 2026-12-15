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
pub(super) fn install(ctx: &mut Context, lazy: &Lazy, p: &Protos) -> JsResult<()> {
    let g = ctx.global_object();
    lazy.defer(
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
    )?;
    Ok(())
}
