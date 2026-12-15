//! Compile on demand so retaining URLPattern objects cannot pin native regex caches.
use super::{illegal, type_error};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
pub(super) fn groups(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let err = || type_error("Invalid or oversized URL pattern");
    let src = a[0].as_string().ok_or_else(illegal)?;
    if src.len() > 8192 {
        return Err(err());
    }
    let re = regex_lite::RegexBuilder::new(&src.to_std_string_escaped())
        .case_insensitive(a[1].to_boolean())
        .nest_limit(24)
        .size_limit(64 * 1024)
        .build()
        .map_err(|_| err())?;
    if re.captures_len() > 33 {
        return Err(err());
    }
    if a[2].is_undefined() {
        return Ok((re.captures_len() - 1).into());
    }
    let text = a[2].as_string().ok_or_else(illegal)?;
    if text.len() > 8192 {
        return Err(err());
    }
    let s = text.to_std_string_escaped();
    let Some(m) = re.captures(&s) else {
        return Ok(JsValue::null());
    };
    Ok(JsArray::from_iter(
        (1..m.len()).map(|i| {
            m.get(i)
                .map_or_else(JsValue::undefined, |s| JsString::from(s.as_str()).into())
        }),
        ctx,
    )
    .into())
}
