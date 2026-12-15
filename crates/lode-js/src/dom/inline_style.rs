//! Inline declarations use the DOM attribute as their only source of truth.
//! A write takes the normal mutation path including CSP and restyling.
use super::{MAX_ATTR_VALUE_BYTES, illegal, node, observer, read, this_element, type_error};
use boa_engine::{Context, JsResult, JsString, JsValue, Script, Source, object::builtins::JsArray};
use lode_css::InlineStyle;

fn operation(this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (id, s) = this_element(this)?;
    let limit = || s.exc("QuotaExceededError", "inline style exceeds its limit");
    let mut argument = |index: usize| -> JsResult<String> {
        let v = args
            .get(index)
            .ok_or_else(|| type_error("missing style argument"))?
            .to_string(ctx)?;
        if v.len() > MAX_ATTR_VALUE_BYTES {
            return Err(limit());
        }
        let text = v.to_std_string_lossy();
        if text.len() > MAX_ATTR_VALUE_BYTES {
            return Err(limit());
        }
        Ok(text)
    };
    let op = argument(0)?;
    let name = argument(1)?;
    let value = if op == "set" || op == "replace" {
        argument(2)?
    } else {
        String::new()
    };
    let priority = if op == "set" {
        argument(3)?
    } else {
        String::new()
    };
    // Argument conversion can run script that rewrites the same attribute.
    let mut style = if op == "replace" {
        InlineStyle::parse(&value)
    } else {
        read(&s, id, |d| {
            InlineStyle::parse(d.element(id).and_then(|e| e.attr("style")).unwrap_or(""))
        })?
    }
    .ok_or_else(limit)?;
    let mut result = JsValue::undefined();
    match op.as_str() {
        "text" => return Ok(JsString::from(style.css_text()).into()),
        "get" => return Ok(JsString::from(style.value(&name)).into()),
        "priority" => {
            return Ok(JsString::from(if style.important(&name) {
                "important"
            } else {
                ""
            })
            .into());
        }
        "item" => return Ok(JsString::from(style.item(name.parse().unwrap_or(usize::MAX))).into()),
        "length" => return Ok(style.len().into()),
        "keys" => {
            return Ok(JsArray::from_iter(
                (0..style.len()).map(|i| JsValue::from(JsString::from(style.item(i)))),
                ctx,
            )
            .into());
        }
        "remove" => {
            let Some(old) = style.remove(&name) else {
                return Ok(JsString::default().into());
            };
            result = JsString::from(old).into();
        }
        "set" => {
            if !style.set(&name, &value, &priority) {
                return Ok(result);
            }
        }
        "replace" => {}
        _ => return Err(illegal()),
    }
    node::set_named_attribute(&s, id, "style", &style.css_text())?;
    Ok(result)
}

fn valid(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let arg = |i: usize| {
        args.get(i)
            .and_then(JsValue::as_string)
            .filter(|s| s.len() <= MAX_ATTR_VALUE_BYTES)
            .map(|s| s.to_std_string_lossy())
            .ok_or_else(illegal)
    };
    let name = arg(0)?;
    let value = arg(1)?;
    Ok(InlineStyle::parse("")
        .is_some_and(|mut s| s.set(&name, &value, ""))
        .into())
}
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    let factory = Script::parse(
        Source::from_bytes(include_str!("inline_style.js")),
        None,
        ctx,
    )?
    .evaluate(ctx)?;
    let api = observer::native(operation).to_js_function(ctx.realm());
    factory
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[api.into()], ctx)?;
    super::platform::factory(ctx, include_str!("typed.js"), &[valid])?;
    Ok(())
}
