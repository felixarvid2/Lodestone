//! Compile on demand so retaining URLPattern objects cannot pin native regex caches.
mod sets;

use super::{illegal, type_error};
use boa_engine::{Context, JsResult, JsString, JsValue, object::builtins::JsArray};
pub(super) fn groups(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let err = || type_error("Invalid or oversized URL pattern");
    let src = a[0].as_string().ok_or_else(illegal)?;
    if src.len() > 8192 {
        return Err(err());
    }
    let source = src.to_std_string_escaped();
    let ignore_case = a[1].to_boolean();
    let expanded = sets::expand(&source, ignore_case).ok_or_else(err)?;
    let re = regex_lite::RegexBuilder::new(&expanded)
        .case_insensitive(ignore_case)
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

/// Canonicalize a literal run, never the parameter names, separators or
/// regular expressions surrounding it. No URL is fetched or put into use.
pub(super) fn canonical(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let key = args[0]
        .as_string()
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    let value = args[1]
        .as_string()
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    let bad = || type_error("Invalid URLPattern component");
    if value.is_empty() {
        return Ok(JsString::default().into());
    }
    let mut url = url::Url::parse("https://a.test/").map_err(|_| bad())?;
    let encoded = match key.as_str() {
        "ipv6" => {
            if !value
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || matches!(b, b'[' | b']' | b':'))
            {
                return Err(bad());
            }
            value.to_ascii_lowercase()
        }
        "hostname" => {
            url::quirks::set_hostname(&mut url, &value).map_err(|_| bad())?;
            url::quirks::hostname(&url).to_owned()
        }
        // A group value is URL input, not a pattern literal. Parse with
        // a dummy authority so URL whitespace and scheme rules apply.
        "generated-protocol" => url::Url::parse(&format!("{value}://example.invalid"))
            .map_err(|_| bad())?
            .scheme()
            .to_owned(),
        "protocol" => {
            if !value.as_bytes()[0].is_ascii_alphabetic()
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'+' | b'.'))
            {
                return Err(bad());
            }
            value.to_ascii_lowercase()
        }
        "port" => {
            // URL port state ignores ASCII tabs and line breaks and stops
            // at a non-digit. Default-port removal depends on the protocol.
            let port: String = value
                .chars()
                .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
                .take_while(char::is_ascii_digit)
                .collect();
            port.parse::<u16>().map_err(|_| bad())?.to_string()
        }
        "opaque" if !value.starts_with('/') => {
            let mut opaque = url::Url::parse("data:x").map_err(|_| bad())?;
            opaque.set_path(&value);
            opaque.path().to_owned()
        }
        "pathname" | "opaque" => {
            // The marker prevents a relative literal starting in "." or ".."
            // from being resolved against an imaginary parent directory.
            if value.starts_with('/') {
                url.set_path(&value);
                url.path().to_owned()
            } else {
                url.set_path(&format!("/-{value}"));
                url.path()
                    .strip_prefix("/-")
                    .unwrap_or(url.path())
                    .to_owned()
            }
        }
        "search" => {
            url.set_query(Some(&value));
            url.query().unwrap_or_default().to_owned()
        }
        "hash" => {
            url.set_fragment(Some(&value));
            url.fragment().unwrap_or_default().to_owned()
        }
        "username" => {
            url.set_username(&value).map_err(|_| bad())?;
            url.username().to_owned()
        }
        "password" => {
            url.set_password(Some(&value)).map_err(|_| bad())?;
            url.password().unwrap_or_default().to_owned()
        }
        _ => return Err(illegal()),
    };
    Ok(JsString::from(encoded).into())
}
