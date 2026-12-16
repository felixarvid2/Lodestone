//! Fetch Body.formData(). Parse a single, already exposed body. Part headers
//! describe local fields only. They never go back through a transport or
//! influence the response headers, origin checks, or navigation.
use super::{
    FormPart, MAX_BODY_BYTES, MAX_FORM_PARTS, MAX_HEADER_BYTES, MAX_HEADER_PAIRS, illegal, text,
    type_error,
};
use boa_engine::{
    Context, JsResult, JsString, JsValue,
    object::builtins::{JsArray, JsArrayBuffer},
};

/// Read the binding's private buffer. Do not materialize JS files before
/// validating the entire message, including its final delimiter.
pub(super) fn decode(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let invalid = || type_error("Invalid or oversized form body");
    let ty = text(&args[1], MAX_HEADER_BYTES, ctx)?;
    let buffer = JsArrayBuffer::from_object(args[0].as_object().ok_or_else(illegal)?)?;
    let parts = parse(&buffer.data().ok_or_else(invalid)?, &ty).ok_or_else(invalid)?;
    let mut flat = Vec::with_capacity(parts.len() * 4);
    for part in parts {
        match part {
            FormPart::Text { name, value } => flat.extend([
                JsString::from(name).into(),
                JsString::from(value).into(),
                JsValue::undefined(),
                JsValue::undefined(),
            ]),
            FormPart::File {
                name,
                bytes,
                filename,
                content_type,
            } => {
                let data = JsArrayBuffer::new(bytes.len(), ctx)?;
                data.data_mut().ok_or_else(illegal)?.copy_from_slice(&bytes);
                flat.extend([
                    JsString::from(name).into(),
                    data.into(),
                    JsString::from(filename).into(),
                    JsString::from(content_type).into(),
                ]);
            }
        }
    }
    Ok(JsArray::from_iter(flat, ctx).into())
}

fn parse(body: &[u8], ty: &str) -> Option<Vec<FormPart>> {
    if body.len() > MAX_BODY_BYTES || ty.len() > MAX_HEADER_BYTES {
        return None;
    }
    let (essence, params) = fields(ty);
    if essence.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
        let mut parts = Vec::new();
        for (name, value) in url::form_urlencoded::parse(body) {
            if parts.len() == MAX_FORM_PARTS {
                return None;
            }
            parts.push(FormPart::Text {
                name: name.into_owned(),
                value: value.into_owned(),
            });
        }
        return Some(parts);
    }
    if !essence.eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    let mut boundary = None;
    parameters(params, |k, v| {
        if k.eq_ignore_ascii_case("boundary") && boundary.replace(v).is_some() {
            return None;
        }
        Some(())
    })?;
    let boundary = boundary?;
    // RFC 2046 §5.1.1. Spaces may occur inside a quoted boundary.
    if boundary.is_empty()
        || boundary.len() > 70
        || boundary.ends_with(' ')
        || !boundary
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"'()+_,-./:=? ".contains(&b))
    {
        return None;
    }
    multipart(body, format!("--{boundary}").as_bytes())
}

fn trim(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

fn fields(s: &str) -> (&str, &str) {
    let (main, params) = s.split_at(s.find(';').unwrap_or(s.len()));
    (trim(main), params)
}

fn token(v: &str) -> bool {
    !v.is_empty()
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+.^_\x60|~-".contains(&b))
}

/// Read parameters in one pass. Quoted semicolons and escaped quotes
/// belong to the value. No map or duplicate search over unknown keys.
fn parameters(mut rest: &str, mut visit: impl FnMut(&str, String) -> Option<()>) -> Option<()> {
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

struct PartHeader {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
}

fn header(bytes: &[u8]) -> Option<PartHeader> {
    if bytes
        .iter()
        .any(|&b| b.is_ascii_control() && !matches!(b, b'\t' | b'\r' | b'\n'))
    {
        return None;
    }
    let raw = String::from_utf8_lossy(bytes);
    let (mut name, mut filename, mut content_type) = (None, None, None);
    for (i, line) in raw.split("\r\n").enumerate() {
        if i == MAX_HEADER_PAIRS || line.contains(['\n', '\r']) {
            return None;
        }
        let (key, value) = line.split_once(':')?;
        if !token(key) {
            return None;
        }
        if key.eq_ignore_ascii_case("content-disposition") {
            let (kind, params) = fields(value);
            if name.is_some() || !kind.eq_ignore_ascii_case("form-data") {
                return None;
            }
            parameters(params, |k, v| {
                if k.eq_ignore_ascii_case("name") {
                    if name.replace(v).is_some() {
                        return None;
                    }
                } else if k.eq_ignore_ascii_case("filename") && filename.replace(v).is_some() {
                    return None;
                }
                Some(())
            })?;
            name.as_ref()?;
        } else if key.eq_ignore_ascii_case("content-type")
            && content_type.replace(trim(value).to_owned()).is_some()
        {
            return None;
        }
    }
    Some(PartHeader {
        name: name?,
        filename,
        content_type,
    })
}

/// Only a complete delimiter line ends a part. A prefix followed by
/// other data, even at the start of a line, is part of the file.
fn delimiter<'a>(input: &'a [u8], marker: &[u8]) -> Option<(bool, &'a [u8])> {
    let rest = input.strip_prefix(marker)?;
    let final_line = rest.starts_with(b"--");
    let mut rest = if final_line { &rest[2..] } else { rest };
    while matches!(rest.first(), Some(b' ' | b'\t')) {
        rest = &rest[1..];
    }
    if final_line && rest.is_empty() {
        return Some((true, rest));
    }
    Some((final_line, rest.strip_prefix(b"\r\n")?))
}

fn multipart(input: &[u8], marker: &[u8]) -> Option<Vec<FormPart>> {
    let mut parts = Vec::new();
    // The CRLF before a delimiter belongs to the delimiter, not the field.
    let (mut done, mut rest) = delimiter(input, marker)?;
    while !done {
        if parts.len() == MAX_FORM_PARTS {
            return None;
        }
        let end = rest[..rest.len().min(MAX_HEADER_BYTES + 4)]
            .windows(4)
            .position(|w| w == b"\r\n\r\n")?;
        let PartHeader {
            name,
            filename,
            content_type,
        } = header(&rest[..end])?;
        let input = &rest[end + 4..];
        let (bytes, last, after) = input.windows(2).enumerate().find_map(|(at, pair)| {
            if pair != b"\r\n" {
                return None;
            }
            let (last, after) = delimiter(&input[at + 2..], marker)?;
            Some((&input[..at], last, after))
        })?;
        let part = if let Some(filename) = filename {
            FormPart::File {
                name,
                filename,
                content_type: content_type.unwrap_or_else(|| "text/plain".into()),
                bytes: bytes.to_vec(),
            }
        } else {
            FormPart::Text {
                name,
                value: String::from_utf8_lossy(bytes).into_owned(),
            }
        };
        parts.push(part);
        (done, rest) = (last, after);
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dom::fetch::encode_form_data_with_boundary;

    const TYPE: &str = "multipart/form-data; boundary=b";
    const URL: &str = "application/x-www-form-urlencoded";
    const HEAD: &str = "Content-Disposition: form-data; name=\"x\"";

    #[test]
    fn rejects_truncations_and_preserves_binary_false_delimiters() {
        let file = FormPart::File {
            name: "x".into(),
            filename: "".into(),
            content_type: "text/plain".into(),
            bytes: b"\0\xff\r\n--b!\r\n--b--extra\r\n--b \t\n".to_vec(),
        };
        let mut body = format!("--b\r\n{HEAD}; filename=\"\"\r\n\r\n").into_bytes();
        if let FormPart::File { bytes, .. } = &file {
            body.extend(bytes);
        }
        body.extend(b"\r\n--b--");
        for end in 0..body.len() {
            // Truncating the false delimiter "--b--extra" exactly
            // after "--b--" leaves a complete, shorter message.
            let prefix = &body[..end];
            assert_eq!(
                parse(prefix, TYPE).is_some(),
                prefix.ends_with(b"\r\n--b--"),
                "{end}"
            );
        }
        assert_eq!(parse(&body, TYPE), Some(vec![file]));
    }

    #[test]
    fn quoted_boundary_parameters_and_case_insensitive_header_names() {
        let ty = "Multipart/Form-Data; x=\"a;b\"; BOUNDARY=\"C :?\"";
        let body =
            b"--C :?\t\r\ncOnTent-DISPOSITION: Form-Data; Name=\"n;\\\"x\"; FILENAME=\"a b\"\r\n\
                   Content-Type: image/png\r\nIgnored: x\r\n\r\n\xff\0\r\n--C :?--\r\n";
        assert_eq!(
            parse(body, ty),
            Some(vec![FormPart::File {
                name: "n;\"x".into(),
                filename: "a b".into(),
                content_type: "image/png".into(),
                bytes: vec![255, 0]
            }])
        );
    }

    #[test]
    fn malformed_or_ambiguous_metadata_is_not_a_partial_success() {
        for ty in [
            "",
            "text/plain",
            "multipart/form-data",
            "multipart/form-data; boundary=b; boundary=b",
            "multipart/form-data; boundary=\"b",
            "multipart/form-data; boundary=b garbage",
        ] {
            assert_eq!(parse(b"--b--", ty), None, "{ty}");
        }
        for meta in [
            "",
            "X: y",
            "Content-Disposition: attachment; name=x",
            "Content-Disposition: form-data",
            "Content-Disposition: form-data; name=\"bad",
            "Content-Disposition: form-data; name=x; name=y",
            "Content-Disposition: form-data; name=x; filename=f; filename=g",
            "Content-Disposition: form-data; name=x\r\nContent-Disposition: form-data; name=y",
            "Content-Disposition: form-data; name=x\r\nContent-Type: x\r\ncontent-type: y",
            "Content-Disposition: form-data; name=x\nContent-Type: y",
            "Content-Disposition: form-data; name=\"x\0\"",
        ] {
            let body = format!("--b\r\n{HEAD}\r\n\r\nok\r\n--b\r\n{meta}\r\n\r\nv\r\n--b--");
            assert_eq!(parse(body.as_bytes(), TYPE), None, "{meta}");
        }
    }

    #[test]
    fn byte_field_boundary_and_header_limits_are_inclusive() {
        for extra in 0..=1 {
            let fits = extra == 0;
            assert_eq!(
                parse(&vec![b'x'; MAX_BODY_BYTES + extra], URL).is_some(),
                fits
            );
            let fields = "x=1&".repeat(MAX_FORM_PARTS + extra);
            assert_eq!(parse(fields.as_bytes(), URL).is_some(), fits);
            let parts =
                format!("--b\r\n{HEAD}\r\n\r\nx\r\n").repeat(MAX_FORM_PARTS + extra) + "--b--";
            assert_eq!(parse(parts.as_bytes(), TYPE).is_some(), fits);
            let boundary = "x".repeat(70 + extra);
            let ty = format!("multipart/form-data; boundary={boundary}");
            assert_eq!(
                parse(format!("--{boundary}--").as_bytes(), &ty).is_some(),
                fits
            );
            for headers in [
                "\r\nX:".repeat(MAX_HEADER_PAIRS - 1 + extra),
                format!(
                    "\r\nX:{}",
                    "x".repeat(MAX_HEADER_BYTES - HEAD.len() - 4 + extra)
                ),
            ] {
                let body = format!("--b\r\n{HEAD}{headers}\r\n\r\nx\r\n--b--");
                assert_eq!(parse(body.as_bytes(), TYPE).is_some(), fits);
            }
        }
    }

    #[test]
    fn encoded_form_preserves_order_and_binary_values() {
        let parts = vec![
            FormPart::Text {
                name: "".into(),
                value: "".into(),
            },
            FormPart::File {
                name: "f".into(),
                filename: "å;🙂".into(),
                content_type: "application/octet-stream".into(),
                bytes: (0..=255).collect(),
            },
            FormPart::Text {
                name: "f".into(),
                value: "first\r\nsecond".into(),
            },
        ];
        let (body, ty) = encode_form_data_with_boundary(&parts, "First-Second").unwrap();
        assert_eq!(parse(&body, &ty), Some(parts));
    }
}
