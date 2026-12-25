//! MIME Sniffing parsing and serialization for Fetch, XHR and data URLs.
//! Callers bound their input. This crate has no transport or scripting dependencies.
use std::fmt;

/// A parsed MIME type (MIME Sniffing "parse a MIME type"). Type, subtype and parameter names are
/// ASCII lower-case; parameters keep their first occurrence and source order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MimeType {
    pub type_: String,
    pub subtype: String,
    pub parameters: Vec<(String, String)>,
}

impl MimeType {
    /// `type/subtype`.
    pub fn essence(&self) -> String {
        format!("{}/{}", self.type_, self.subtype)
    }

    /// The value of the parameter `name`, if present.
    pub fn parameter(&self, name: &str) -> Option<&str> {
        self.parameters
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// MIME type serialization (MIME Sniffing "serialize a MIME type").
impl fmt::Display for MimeType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.type_, self.subtype)?;
        for (n, v) in &self.parameters {
            write!(f, ";{n}=")?;
            if v.is_empty() || !v.chars().all(is_token_char) {
                f.write_str("\"")?;
                for c in v.chars() {
                    if c == '"' || c == '\\' {
                        f.write_str("\\")?;
                    }
                    write!(f, "{c}")?;
                }
                f.write_str("\"")?;
            } else {
                f.write_str(v)?;
            }
        }
        Ok(())
    }
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

fn is_quoted_string_token_char(c: char) -> bool {
    matches!(c, '\t' | ' '..='~' | '\u{80}'..='\u{FF}')
}

/// HTTP whitespace: tab, LF, CR, space.
fn is_http_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' ')
}

/// Parses a MIME type. `None` is the spec's failure.
pub fn parse_mime_type(input: &str) -> Option<MimeType> {
    let input = input.trim_matches(is_http_ws);
    let (type_, rest) = input.split_once('/')?;
    if type_.is_empty() || !type_.chars().all(is_token_char) {
        return None;
    }
    let (subtype, mut rest) = match rest.find(';') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let subtype = subtype.trim_end_matches(is_http_ws);
    if subtype.is_empty() || !subtype.chars().all(is_token_char) {
        return None;
    }
    let mut mime = MimeType {
        type_: type_.to_ascii_lowercase(),
        subtype: subtype.to_ascii_lowercase(),
        parameters: Vec::new(),
    };
    let mut names = std::collections::HashSet::new();
    while !rest.is_empty() {
        // rest starts with ';'
        rest = rest[1..].trim_start_matches(is_http_ws);
        let name_end = rest.find([';', '=']).unwrap_or(rest.len());
        let name = rest[..name_end].to_ascii_lowercase();
        rest = &rest[name_end..];
        if rest.starts_with(';') {
            continue;
        }
        if rest.is_empty() {
            break;
        }
        rest = &rest[1..]; // '='
        if rest.is_empty() {
            break;
        }
        let value: String;
        if let Some(quoted) = rest.strip_prefix('"') {
            let (v, after) = collect_quoted(quoted);
            value = v;
            // Discard anything up to the next ';'.
            rest = match after.find(';') {
                Some(i) => &after[i..],
                None => "",
            };
        } else {
            let end = rest.find(';').unwrap_or(rest.len());
            value = rest[..end].trim_end_matches(is_http_ws).to_string();
            rest = &rest[end..];
            if value.is_empty() {
                continue;
            }
        }
        if !name.is_empty()
            && name.chars().all(is_token_char)
            && value.chars().all(is_quoted_string_token_char)
            && names.insert(name.clone())
        {
            mime.parameters.push((name, value));
        }
    }
    Some(mime)
}

/// Collects an HTTP quoted string body (after the opening quote) and returns it with the rest
/// after the closing quote.
fn collect_quoted(s: &str) -> (String, &str) {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return (out, &s[i + 1..]),
            '\\' => match chars.next() {
                Some((_, n)) => out.push(n),
                None => {
                    out.push('\\');
                    return (out, "");
                }
            },
            _ => out.push(c),
        }
    }
    (out, "")
}

/// Extracts the MIME type of a combined Content-Type field (Fetch).
/// A later value of the same essence can inherit the earlier charset.
/// Quoted commas, including ones after escaped quotes, stay in the value.
pub fn extract_mime_type(header: &str) -> Option<MimeType> {
    let mut quoted = false;
    let mut escaped = false;
    let parts = header.split(|c| {
        if escaped {
            escaped = false;
        } else if c == '\\' && quoted {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if c == ',' && !quoted {
            return true;
        }
        false
    });
    let mut last: Option<MimeType> = None;
    for mut ty in parts.filter_map(parse_mime_type) {
        if ty.type_ == "*" && ty.subtype == "*" {
            continue;
        }
        if let Some(prev) = last
            && prev.type_ == ty.type_
            && prev.subtype == ty.subtype
            && ty.parameter("charset").is_none()
            && let Some(charset) = prev.parameters.into_iter().find(|(k, _)| k == "charset")
        {
            ty.parameters.push(charset);
        }
        last = Some(ty);
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_duplicate_wins_and_serialization_preserves_quoted_bytes() {
        let t =
            parse_mime_type(" TEXT/PLAIN;Foo=\"a\\\"b;C\";foo=lost;empty=\"\";bad;CHARSET=GBK ")
                .unwrap();
        assert_eq!(t.essence(), "text/plain");
        assert_eq!(t.parameter("charset"), Some("GBK"));
        assert_eq!(
            t.to_string(),
            "text/plain;foo=\"a\\\"b;C\";empty=\"\";charset=GBK"
        );
    }

    #[test]
    fn extraction_splits_fields_outside_quoted_values_and_inherits_only_the_charset() {
        let t = extract_mime_type(
            "text/html;charset=GBK;x=1, */*, bad, TEXT/html;x=\"a\\\",b\", */*;charset=ignored",
        )
        .unwrap();
        assert_eq!(t.to_string(), "text/html;x=\"a\\\",b\";charset=GBK");
        assert_eq!(
            extract_mime_type("text/plain;charset=GBK, text/html, text/plain")
                .unwrap()
                .to_string(),
            "text/plain"
        );
        assert!(extract_mime_type("no-slash, */*, ,").is_none());
    }
}
