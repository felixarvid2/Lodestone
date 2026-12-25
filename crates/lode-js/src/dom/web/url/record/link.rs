//! HTML's encoding-parsing and serializing of hyperlinks. Only the query of
//! an explicit reference can use the document encoding. An inherited query
//! is already serialized. Fragments and the URL constructor always use UTF-8.
use std::fmt::Write;

use encoding_rs::{EncoderResult, Encoding, UTF_8};
use url::Url;

use super::{Record, clean, parse};

pub(in crate::dom) fn hyperlink(input: &str, base: Option<Url>, charset: &str) -> Option<String> {
    let base = base.map(Record::new);
    let mut record = parse(base.as_ref(), input).ok()?;
    if matches!(record.inner.scheme(), "http" | "https" | "ftp" | "file")
        && let Some(encoding) = Encoding::for_label(charset.as_bytes())
        && encoding.output_encoding() != UTF_8
        && let Some((_, query)) = input
            .trim_matches(|c| c <= ' ')
            .split('#')
            .next()?
            .split_once('?')
    {
        let query = encode_query(&clean(query), encoding);
        record.inner.set_query(Some(&query));
    }
    Some(record.href().into_owned())
}

/// Keep one encoder through all chunks (including a stateful ISO-2022-JP
/// switch). Escape the delimiters of *generated* numeric references only.
/// Url::set_query handles the special-query percent-encode set on ASCII.
fn encode_query(mut text: &str, encoding: &'static Encoding) -> String {
    let mut encoder = encoding.new_encoder();
    let mut out = String::with_capacity(text.len());
    let mut bytes = [0; 512];
    loop {
        let (result, read, written) =
            encoder.encode_from_utf8_without_replacement(text, &mut bytes, true);
        for &byte in &bytes[..written] {
            if byte.is_ascii() && !byte.is_ascii_control() {
                out.push(char::from(byte));
            } else {
                let _ = write!(out, "%{byte:02X}");
            }
        }
        text = &text[read..];
        match result {
            EncoderResult::InputEmpty => return out,
            EncoderResult::OutputFull => continue,
            EncoderResult::Unmappable(c) => {
                let _ = write!(out, "%26%23{}%3B", u32::from(c));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyperlinks_use_legacy_query_bytes_only_when_required() {
        for (charset, input, expected) in [
            ("windows-1252", "†&q=你;", "%86&q=%26%2320320%3B;"),
            ("big5", "†", "%26%238224%3B"),
            ("euc-kr", "†", "%A2%D3"),
            ("iso-2022-jp", "‾\\", "%1B(J~%1B(B\\"),
            ("iso-2022-jp", "\u{e}A", "%26%2365533%3BA"),
            ("gb18030", "\u{e5e5}", "%26%2358853%3B"),
            ("shift_jis", "−", "%81|"),
            ("utf-16le", "†", "%E2%80%A0"),
        ] {
            let link = format!("https://example.test/†?{input}#†");
            let expected = format!("https://example.test/%E2%80%A0?{expected}#%E2%80%A0");
            assert_eq!(
                hyperlink(&link, None, charset).unwrap(),
                expected,
                "{charset}"
            );
        }
        let base = Url::parse("https://example.test/?%E2%80%A0").unwrap();
        assert_eq!(
            hyperlink("#?†", Some(base), "windows-1252").unwrap(),
            "https://example.test/?%E2%80%A0#?%E2%80%A0"
        );
        assert_eq!(
            hyperlink("custom:x?†", None, "windows-1252").unwrap(),
            "custom:x?%E2%80%A0"
        );
    }
}
