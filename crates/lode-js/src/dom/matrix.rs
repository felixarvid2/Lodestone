use super::lazy;
use boa_engine::{Context, JsObject, JsResult, JsString, JsValue, object::builtins::JsArray};

fn transforms(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let s = args[0].as_string().ok_or_else(super::illegal)?;
    if s.len() <= 16384
        && let Some(parts) = lode_css::geometry_transforms(&s.to_std_string_lossy())
    {
        let mut list = Vec::<JsValue>::new();
        for (name, v) in parts {
            list.push(JsString::from(name).into());
            list.push(JsArray::from_iter(v.into_iter().map(JsValue::from), ctx).into());
        }
        return Ok(JsArray::from_iter(list, ctx).into());
    }
    Err(super::events::shared_of(ctx)?.exc("SyntaxError", "Invalid or relative transform"))
}
fn supports(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let s = args[0].as_string().ok_or_else(super::illegal)?;
    let v = args.get(1).and_then(JsValue::as_string);
    if s.len() + v.as_ref().map_or(0, JsString::len) > 16384 {
        return Ok(false.into());
    }
    Ok(lode_css::css_supports(
        &s.to_std_string_lossy(),
        v.map(|s| s.to_std_string_lossy()).as_deref(),
    )
    .into())
}
pub(super) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("matrix.js"),
    hooks: &[transforms],
};

pub(super) fn install(ctx: &mut Context) -> JsResult<JsObject> {
    let g = ctx.global_object();
    let captured = lazy::capture(
        ctx,
        r#"(function(){
        const typed=Object.getPrototypeOf(Uint8Array.prototype);
        const getter=k=>Function.call.bind(Object.getOwnPropertyDescriptor(typed,k).get);
        return Object.freeze({__proto__:null, F32:Float32Array,F64:Float64Array,Rect:DOMRect,
            create:Object.create,typedName:getter(Symbol.toStringTag),typedLength:getter("length"),
            sin:Math.sin,cos:Math.cos,tan:Math.tan,hypot:Math.hypot,atan2:Math.atan2,
            min:Math.min,max:Math.max});
    })()"#,
    )?;
    let ensure = lazy::Lazy::of(ctx)?.defer_with(
        ctx,
        &BINDING,
        &[
            (&g, "DOMMatrixReadOnly", lazy::HIDDEN),
            (&g, "DOMMatrix", lazy::HIDDEN),
            (&g, "DOMPointReadOnly", lazy::HIDDEN),
            (&g, "DOMPoint", lazy::HIDDEN),
            (&g, "DOMQuad", lazy::HIDDEN),
        ],
        Some(captured),
    )?;
    super::platform::factory(ctx, include_str!("css_namespace.js"), &[supports])?;
    Ok(ensure)
}
