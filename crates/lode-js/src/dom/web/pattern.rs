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

/// Only fixed text goes through URL setters. A parameter name and its regex
/// are pattern syntax, including any slashes or punctuation inside the regex.
pub(super) fn canonical(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let key = args[0]
        .as_string()
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    let value = args[1]
        .as_string()
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    let pattern = args[2].to_boolean();
    let bad = || type_error("Invalid URLPattern component");
    if value.is_empty() {
        return Ok(JsString::default().into());
    }
    let mut url = url::Url::parse("https://a.test/").map_err(|_| bad())?;
    let mut out = String::new();
    let mut append = |out: &mut String, part: &str| -> JsResult<()> {
        if part.is_empty() {
            return Ok(());
        }
        let encoded = match key.as_str() {
            "hostname" => url::Host::parse(part).map_err(|_| bad())?.to_string(),
            "protocol" => part.to_ascii_lowercase(),
            "port" if !pattern || part == value => {
                if !part.bytes().all(|c| c.is_ascii_digit()) {
                    return Err(bad());
                }
                part.parse::<u16>().map_err(|_| bad())?.to_string()
            }
            "pathname" => {
                url.set_path(part);
                let path = url.path();
                if part.starts_with('/') {
                    path.to_owned()
                } else {
                    path[1..].to_owned()
                }
            }
            "search" => {
                url.set_query(Some(part));
                url.query().unwrap_or_default().to_owned()
            }
            "hash" => {
                url.set_fragment(Some(part));
                url.fragment().unwrap_or_default().to_owned()
            }
            "username" => {
                url.set_username(part).map_err(|_| bad())?;
                url.username().to_owned()
            }
            "password" => {
                url.set_password(Some(part)).map_err(|_| bad())?;
                url.password().unwrap_or_default().to_owned()
            }
            _ => part.to_owned(),
        };
        for ch in encoded.chars() {
            if pattern && r"\:*+?{}()".contains(ch) {
                out.push('\\')
            }
            out.push(ch);
        }
        Ok(())
    };
    if !pattern {
        append(&mut out, &value)?;
    } else {
        let mut chars = value.chars().peekable();
        let mut fixed = String::new();
        while let Some(c) = chars.next() {
            if c == '\\' {
                fixed.push(chars.next().ok_or_else(bad)?);
                continue;
            }
            if !":*+?{}()".contains(c) {
                fixed.push(c);
                continue;
            }
            append(&mut out, &fixed)?;
            fixed.clear();
            out.push(c);
            if c == ':' {
                while let Some(d) =
                    chars.next_if(|d| d.is_ascii_alphanumeric() || matches!(d, '_' | '$'))
                {
                    out.push(d);
                }
            } else if c == '(' {
                let mut class = false;
                loop {
                    let d = chars.next().ok_or_else(bad)?;
                    out.push(d);
                    match d {
                        '\\' => out.push(chars.next().ok_or_else(bad)?),
                        '[' => class = true,
                        ']' => class = false,
                        ')' if !class => break,
                        _ => {}
                    }
                }
            }
        }
        append(&mut out, &fixed)?;
    }
    Ok(JsString::from(out).into())
}
