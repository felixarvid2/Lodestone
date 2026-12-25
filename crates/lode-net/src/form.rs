//! Form submission body encodings (HTML Standard §4.10.21.7, "Form submission algorithm").
//!
//! The entry list is a list of `(name, value)` pairs that are already normalised (newlines are
//! CRLF, see `lode_dom::forms::entry_list`). Strings are UTF-8, the only encoding the engine
//! submits in.
//!
//! - [`urlencoded`]: the `application/x-www-form-urlencoded` serializer (URL Standard):
//!   `name=value` pairs joined by `&`; the bytes `*`, `-`, `.`, `_` and ASCII alphanumerics stay,
//!   a space becomes `+`, every other byte becomes `%XX` (uppercase hex).
//! - [`text_plain`]: the `text/plain` encoding, `name=value` and CRLF per pair, no escaping
//!   (meant for people, not for parsers).
//!
//! `multipart/form-data` bodies are built by `lode_js::dom::fetch::encode_form_data`, the one
//! encoder that script Fetch and form navigation share (it needs binary file parts and a random
//! boundary); see `lodestone::submit`.

/// The media type of [`urlencoded`] bodies.
pub const URLENCODED: &str = "application/x-www-form-urlencoded";
/// The media type of [`text_plain`] bodies.
pub const TEXT_PLAIN: &str = "text/plain";

/// Turns text into the bytes of an encoding other than UTF-8. A character that it does not have
/// becomes a decimal reference, `&#937;`.
pub type Encode = dyn Fn(&str) -> Vec<u8>;

fn percent_into(out: &mut String, s: &str, encode: Option<&Encode>) {
    let encoded = encode.filter(|_| !s.is_ascii()).map(|f| f(s));
    for &b in encoded.as_deref().unwrap_or(s.as_bytes()) {
        match b {
            b' ' => out.push('+'),
            b'*' | b'-' | b'.' | b'_' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => {
                out.push(char::from(b));
            }
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(char::from(HEX[usize::from(b >> 4)]));
                out.push(char::from(HEX[usize::from(b & 15)]));
            }
        }
    }
}

/// The `application/x-www-form-urlencoded` serialization of `pairs`.
pub fn urlencoded<N: AsRef<str>, V: AsRef<str>>(pairs: &[(N, V)]) -> String {
    urlencoded_in(pairs, None)
}

/// [`urlencoded`] with the text in another encoding than UTF-8.
pub fn urlencoded_in<N: AsRef<str>, V: AsRef<str>>(
    pairs: &[(N, V)],
    encode: Option<&Encode>,
) -> String {
    let mut out = String::new();
    for (i, (name, value)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        percent_into(&mut out, name.as_ref(), encode);
        out.push('=');
        percent_into(&mut out, value.as_ref(), encode);
    }
    out
}

/// The `text/plain` encoding of `pairs`.
pub fn text_plain<N: AsRef<str>, V: AsRef<str>>(pairs: &[(N, V)]) -> String {
    let mut out = String::new();
    for (name, value) in pairs {
        out.push_str(name.as_ref());
        out.push('=');
        out.push_str(value.as_ref());
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_list_is_empty() {
        assert_eq!(urlencoded::<&str, &str>(&[]), "");
        assert_eq!(text_plain::<&str, &str>(&[]), "");
    }

    #[test]
    fn plain_pairs_and_order() {
        assert_eq!(
            urlencoded(&[("a", "1"), ("b", "2"), ("a", "3")]),
            "a=1&b=2&a=3"
        );
        assert_eq!(urlencoded(&[("k", "")]), "k=");
        assert_eq!(urlencoded(&[("", "v")]), "=v");
    }

    #[test]
    fn space_is_plus_and_unreserved_stay() {
        assert_eq!(urlencoded(&[("q", "a b  c")]), "q=a+b++c");
        assert_eq!(urlencoded(&[("q", "*-._AZaz09")]), "q=*-._AZaz09");
    }

    #[test]
    fn reserved_and_special_characters_are_escaped() {
        assert_eq!(urlencoded(&[("a&b", "c=d")]), "a%26b=c%3Dd");
        assert_eq!(
            urlencoded(&[("q", "+/?#%~!'()")]),
            "q=%2B%2F%3F%23%25%7E%21%27%28%29"
        );
        // The set is exactly: everything but alphanumerics and `*-._` (space is `+`).
        for b in 0u8..=127 {
            let c = char::from(b);
            let s = c.to_string();
            let enc = urlencoded(&[("", s.as_str())]);
            let keep = c.is_ascii_alphanumeric() || "*-._".contains(c);
            let want = if keep {
                format!("={c}")
            } else if c == ' ' {
                "=+".to_owned()
            } else {
                format!("=%{b:02X}")
            };
            assert_eq!(enc, want, "byte {b}");
        }
    }

    #[test]
    fn crlf_is_escaped() {
        assert_eq!(urlencoded(&[("t", "a\r\nb")]), "t=a%0D%0Ab");
    }

    #[test]
    fn non_ascii_is_utf8_percent_encoded() {
        assert_eq!(urlencoded(&[("n", "é")]), "n=%C3%A9");
        assert_eq!(urlencoded(&[("n", "日本")]), "n=%E6%97%A5%E6%9C%AC");
        assert_eq!(urlencoded(&[("n", "😀")]), "n=%F0%9F%98%80");
        assert_eq!(
            urlencoded(&[("ключ", "да")]),
            "%D0%BA%D0%BB%D1%8E%D1%87=%D0%B4%D0%B0"
        );
    }

    #[test]
    fn text_plain_is_unescaped_with_crlf() {
        assert_eq!(
            text_plain(&[("a", "x y&z"), ("b", "é")]),
            "a=x y&z\r\nb=é\r\n"
        );
    }
}
