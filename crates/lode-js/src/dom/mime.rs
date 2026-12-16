//! Bounded MIME parameters shared by FileReader and Fetch multipart parts.
//! Callers limit the header size before parsing. No transport decisions.
use boa_engine::{Context, JsResult, JsString, JsValue};

pub(super) fn trim(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

pub(super) fn fields(s: &str) -> (&str, &str) {
    let (main, params) = s.split_at(s.find(';').unwrap_or(s.len()));
    (trim(main), params)
}

pub(super) fn token(v: &str) -> bool {
    !v.is_empty()
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+.^_\x60|~-".contains(&b))
}

/// Read parameters in one pass. Quoted semicolons and escaped quotes
/// belong to the value. No map or duplicate search over unknown keys.
pub(super) fn parameters(
    mut rest: &str,
    mut visit: impl FnMut(&str, String) -> Option<()>,
) -> Option<()> {
    while !rest.is_empty() {
        rest = rest.strip_prefix(';')?.trim_start_matches([' ', '\t']);
        if rest.is_empty() {
            break;
        }
        let end = rest.find(['=', ';'])?;
        let key = trim(&rest[..end]);
        if !token(key) {
            return None;
        }
        rest = rest[end..]
            .strip_prefix('=')?
            .trim_start_matches([' ', '\t']);
        let value = if let Some(quoted) = rest.strip_prefix('"') {
            let mut chars = quoted.chars();
            let mut out = String::new();
            loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => out.push(chars.next()?),
                    c => out.push(c),
                }
            }
            rest = chars.as_str().trim_start_matches([' ', '\t']);
            out
        } else {
            let value;
            (value, rest) = fields(rest);
            if !token(value) {
                return None;
            }
            value.to_owned()
        };
        visit(key, value)?;
    }
    Some(())
}

/// First charset parameter of a syntactically valid Blob media type.
/// Invalid types and metadata beyond 64 KiB provide no encoding hint.
pub(super) fn charset(_: &JsValue, args: &[JsValue], _: &mut Context) -> JsResult<JsValue> {
    let Some(ty) = args
        .first()
        .and_then(JsValue::as_string)
        .filter(|s| s.len() <= 64 * 1024)
    else {
        return Ok(JsValue::undefined());
    };
    let mime = ty.to_std_string_lossy();
    let (essence, params) = fields(&mime);
    let mut result = JsValue::undefined();
    if essence
        .split_once('/')
        .is_some_and(|(a, b)| token(a) && token(b))
        && parameters(params, |k, v| {
            if result.is_undefined() && k.eq_ignore_ascii_case("charset") {
                result = JsString::from(v).into();
            }
            Some(())
        })
        .is_some()
    {
        return Ok(result);
    }
    Ok(JsValue::undefined())
}
