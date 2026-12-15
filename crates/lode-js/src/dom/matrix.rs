use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};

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
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    super::platform::factory(ctx, include_str!("matrix.js"), &[transforms, supports])?;
    Ok(())
}
