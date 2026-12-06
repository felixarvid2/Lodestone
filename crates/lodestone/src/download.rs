//! Downloads: when a response or a link becomes a download, and the suggested file name.
//!
//! The engine never writes a file and never fetches a download body: it ends the navigation
//! (the page stays, no history entry) and tells the embedder with
//! [`crate::ViewEvent::DownloadRequested`]. The embedder decides whether, where and how to save,
//! and must treat the name as a suggestion from an untrusted server (see `SECURITY_MODEL.md`).
//!
//! Triggers:
//! - a document response with `Content-Disposition: attachment` (`text/html` included); the
//!   body is not read;
//! - a document response whose type the engine cannot render (the old `NotRenderable` case);
//! - an `<a download>` link, activated by click or Enter, whose URL is same-origin with the
//!   document (the response is then fetched for its headers only and always becomes a download,
//!   whatever its type) or a `data:` URL (no fetch). A cross-origin link with `download` is a
//!   normal navigation, as the HTML Standard allows. `<area download>` is not supported because
//!   the engine has no image maps.
//!
//! `Content-Disposition: inline` (with or without a filename) is treated as no header.
//!
//! File name, first usable of: `filename*` (RFC 8187, `UTF-8` only), `filename` (RFC 6266), the
//! `download` attribute value (the header wins, as in the HTML Standard), the last non-empty
//! path segment of the URL (percent-decoded; never for `data:`), `"download"`. Each candidate is
//! sanitised by [`sanitize_filename`].
//!
//! Caps: the header is parsed up to [`MAX_HEADER_BYTES`] bytes; a name is at most
//! [`MAX_FILENAME_BYTES`] bytes.

use lode_net::Url;

/// Only this many bytes of a `Content-Disposition` value are looked at.
pub(crate) const MAX_HEADER_BYTES: usize = 8 * 1024;
/// The longest suggested file name, in bytes (the extension is kept when the name is cut).
pub(crate) const MAX_FILENAME_BYTES: usize = 200;
/// The longest extension kept when a name is cut.
const MAX_EXTENSION_BYTES: usize = 20;

/// A parsed `Content-Disposition` value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Disposition {
    /// The disposition type is `attachment` (ASCII case-insensitive).
    pub attachment: bool,
    /// `filename*` if it decoded, else `filename`; not yet sanitised.
    pub filename: Option<String>,
}

fn is_ows(c: char) -> bool {
    matches!(c, ' ' | '\t')
}

/// Splits on `;` outside quoted strings.
fn split_params(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut quoted, mut escaped) = (0, false, false);
    for (i, c) in s.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
        } else if c == '"' {
            quoted = true;
        } else if c == ';' {
            parts.push(&s[start..i]);
            start = i + 1;
        }
    }
    parts.push(&s[start..]);
    parts
}

fn unquote(value: &str) -> String {
    let value = value.trim_matches(is_ows);
    let Some(inner) = value.strip_prefix('"') else {
        return value.to_string();
    };
    let mut out = String::new();
    let mut escaped = false;
    for c in inner.chars() {
        if escaped {
            out.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '"' {
            break;
        } else {
            out.push(c);
        }
    }
    out
}

fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(out)
}

/// The `filename*` value: `charset'language'percent-encoded`; only `UTF-8` is accepted.
fn decode_ext_value(value: &str) -> Option<String> {
    let value = value.trim_matches(is_ows);
    let (charset, rest) = value.split_once('\'')?;
    let (_lang, encoded) = rest.split_once('\'')?;
    if !charset.eq_ignore_ascii_case("utf-8") {
        return None;
    }
    String::from_utf8(percent_decode(encoded)?).ok()
}

/// Parses a `Content-Disposition` value (RFC 6266). Never fails: unusable parts are ignored.
pub(crate) fn parse_content_disposition(value: &str) -> Disposition {
    let mut end = value.len().min(MAX_HEADER_BYTES);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    let parts = split_params(&value[..end]);
    let mut iter = parts.into_iter();
    let kind = iter.next().unwrap_or("").trim_matches(is_ows);
    let mut out = Disposition {
        attachment: kind.eq_ignore_ascii_case("attachment"),
        filename: None,
    };
    let (mut plain, mut ext) = (None, None);
    for param in iter {
        let Some((name, val)) = param.split_once('=') else {
            continue;
        };
        match name.trim_matches(is_ows).to_ascii_lowercase().as_str() {
            "filename" if plain.is_none() => plain = Some(unquote(val)),
            "filename*" if ext.is_none() => ext = decode_ext_value(val),
            _ => {}
        }
    }
    out.filename = ext.or(plain);
    out
}

/// Whether a `Content-Disposition` value asks for a download.
pub(crate) fn is_attachment(value: &str) -> bool {
    parse_content_disposition(value).attachment
}

fn is_bidi_or_invisible(c: char) -> bool {
    matches!(c,
        '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}')
}

fn is_reserved_device(stem: &str) -> bool {
    let s = stem.trim_end_matches(' ').to_ascii_uppercase();
    matches!(
        s.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ((s.starts_with("COM") || s.starts_with("LPT"))
        && s.len() == 4
        && matches!(s.as_bytes()[3], b'1'..=b'9'))
}

/// Makes `raw` safe as a single path component, or `None` if nothing usable is left.
///
/// Only the last non-empty component after `/` or `\` is kept. Control characters, bidi
/// controls and zero-width characters are dropped; `< > : " | ? *` become `_`; whitespace runs
/// collapse to one space; leading dots and spaces and trailing dots and spaces go; a Windows
/// device name (`CON`, `NUL`, `COM1`, ... with or without extension) gets a `_` prefix; the
/// result is cut to [`MAX_FILENAME_BYTES`] bytes on a char boundary, keeping a short extension.
pub(crate) fn sanitize_filename(raw: &str) -> Option<String> {
    let base = raw.rsplit(['/', '\\']).find(|p| !p.trim().is_empty())?;
    let mut name = String::with_capacity(base.len().min(MAX_FILENAME_BYTES * 2));
    let mut space = false;
    for c in base.chars() {
        if is_bidi_or_invisible(c) {
            continue;
        }
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if c.is_control() {
            continue;
        }
        if space && !name.is_empty() {
            name.push(' ');
        }
        space = false;
        name.push(if "<>:\"|?*".contains(c) { '_' } else { c });
    }
    let mut name = name.trim_matches(['.', ' ']).to_string();
    if name.is_empty() {
        return None;
    }
    if is_reserved_device(name.split('.').next().unwrap_or("")) {
        name.insert(0, '_');
    }
    if name.len() > MAX_FILENAME_BYTES {
        name = truncate_keeping_extension(&name);
    }
    (!name.is_empty()).then_some(name)
}

fn truncate_at(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn truncate_keeping_extension(name: &str) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= MAX_EXTENSION_BYTES => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let stem = truncate_at(stem, MAX_FILENAME_BYTES - ext.len());
    let stem = stem.trim_end_matches(['.', ' ']);
    format!("{stem}{ext}")
}

/// The name from the last non-empty path segment of `url`, percent-decoded (lossily).
fn url_filename(url: &Url) -> Option<String> {
    if url.scheme() == "data" {
        return None;
    }
    let segment = url.path_segments()?.rfind(|s| !s.is_empty())?;
    Some(String::from_utf8_lossy(&percent_decode(segment)?).into_owned())
}

/// The suggested file name: see the module documentation for the order. Never empty.
pub(crate) fn suggest_filename(
    content_disposition: Option<&str>,
    hint: Option<&str>,
    url: &Url,
) -> String {
    let header = content_disposition.and_then(|v| parse_content_disposition(v).filename);
    [header, hint.map(str::to_string), url_filename(url)]
        .into_iter()
        .flatten()
        .find_map(|c| sanitize_filename(&c))
        .unwrap_or_else(|| "download".to_string())
}

/// The media type of a `data:` URL (`data:text/plain;base64,...`), lowercased; `None` when it
/// has none or is not of `type/subtype` form.
pub(crate) fn data_url_mime(url: &Url) -> Option<String> {
    let head = url.path().split(',').next()?;
    lode_net::sniff::mime_essence(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(h: Option<&str>, hint: Option<&str>, url: &str) -> String {
        suggest_filename(h, hint, &Url::parse(url).unwrap())
    }

    fn s_(n: &str) -> String {
        sanitize_filename(n).unwrap()
    }

    #[test]
    fn attachment_detection() {
        assert!(is_attachment("attachment"));
        assert!(is_attachment("Attachment; filename=a.txt"));
        assert!(is_attachment("  ATTACHMENT ;filename=\"a;b.txt\""));
        assert!(!is_attachment("inline"));
        assert!(!is_attachment("inline; filename=a.txt"));
        assert!(!is_attachment("attachments"));
        assert!(!is_attachment(""));
        assert!(!is_attachment("filename=a.txt"));
    }

    #[test]
    fn parses_filename_forms() {
        let f = |v: &str| parse_content_disposition(v).filename;
        assert_eq!(f("attachment; filename=a.txt").as_deref(), Some("a.txt"));
        assert_eq!(
            f("attachment; filename=\"a b.txt\"").as_deref(),
            Some("a b.txt")
        );
        assert_eq!(
            f("attachment; filename=\"a;b.txt\"; x=1").as_deref(),
            Some("a;b.txt")
        );
        assert_eq!(
            f(r#"attachment; filename="a\"b.txt""#).as_deref(),
            Some("a\"b.txt")
        );
        assert_eq!(f("attachment; FILENAME = a.txt").as_deref(), Some("a.txt"));
        assert_eq!(f("attachment"), None);
        assert_eq!(f("attachment; filename"), None);
    }

    #[test]
    fn extended_filename_wins_and_only_utf8() {
        let f = |v: &str| parse_content_disposition(v).filename;
        assert_eq!(
            f("attachment; filename=\"fallback.txt\"; filename*=UTF-8''%E2%82%AC%20rates.txt")
                .as_deref(),
            Some("€ rates.txt")
        );
        // Order does not matter.
        assert_eq!(
            f("attachment; filename*=utf-8'en'a%20b.txt; filename=\"x.txt\"").as_deref(),
            Some("a b.txt")
        );
        // Other charsets and bad encodings are ignored: the plain filename is used.
        assert_eq!(
            f("attachment; filename*=ISO-8859-1''%A3.txt; filename=\"x.txt\"").as_deref(),
            Some("x.txt")
        );
        assert_eq!(
            f("attachment; filename*=UTF-8''%FF%FE; filename=x.txt").as_deref(),
            Some("x.txt")
        );
        assert_eq!(
            f("attachment; filename*=UTF-8''%zz; filename=x.txt").as_deref(),
            Some("x.txt")
        );
        assert_eq!(f("attachment; filename*=UTF-8''%4"), None);
        assert_eq!(f("attachment; filename*=nonsense"), None);
    }

    #[test]
    fn header_is_capped() {
        let long = format!(
            "attachment; x=\"{}\"; filename=late.txt",
            "a".repeat(MAX_HEADER_BYTES)
        );
        let d = parse_content_disposition(&long);
        assert!(d.attachment);
        assert_eq!(d.filename, None);
        // A cut inside a multi-byte char must not panic.
        let multi = format!("attachment; x={}", "€".repeat(MAX_HEADER_BYTES));
        assert!(parse_content_disposition(&multi).attachment);
    }

    #[test]
    fn sanitises_hostile_names() {
        let s = |n: &str| sanitize_filename(n);
        assert_eq!(s("../../etc/passwd").as_deref(), Some("passwd"));
        assert_eq!(
            s("..\\..\\windows\\system32\\cmd.exe").as_deref(),
            Some("cmd.exe")
        );
        assert_eq!(s(".."), None);
        assert_eq!(s("."), None);
        assert_eq!(s("/"), None);
        assert_eq!(s("a/").as_deref(), Some("a"));
        assert_eq!(s(".bashrc").as_deref(), Some("bashrc"));
        assert_eq!(s("...hidden.txt").as_deref(), Some("hidden.txt"));
        assert_eq!(s("a\0b.txt").as_deref(), Some("ab.txt"));
        assert_eq!(s("\0"), None);
        assert_eq!(s("a\x01\x1b[31mb.txt").as_deref(), Some("a[31mb.txt"));
        assert_eq!(s("   "), None);
        assert_eq!(s("a   b \t c.txt").as_deref(), Some("a b c.txt"));
        assert_eq!(s("name. . ").as_deref(), Some("name"));
        assert_eq!(s("a:b<c>d|e?f*g\"h").as_deref(), Some("a_b_c_d_e_f_g_h"));
        assert_eq!(s("file.txt:stream").as_deref(), Some("file.txt_stream"));
    }

    #[test]
    fn strips_bidi_and_invisible_controls() {
        // Right-to-left override disguising an executable as a document.
        assert_eq!(s_("invoice\u{202E}fdp.exe"), "invoicefdp.exe");
        assert_eq!(
            s_("a\u{200B}b\u{FEFF}c\u{2066}d\u{2069}e\u{061C}f"),
            "abcdef"
        );
        assert_eq!(sanitize_filename("\u{202E}\u{200F}"), None);
    }

    #[test]
    fn windows_reserved_names() {
        assert_eq!(s_("CON"), "_CON");
        assert_eq!(s_("nul.txt"), "_nul.txt");
        assert_eq!(s_("Com1"), "_Com1");
        assert_eq!(s_("LPT9.tar.gz"), "_LPT9.tar.gz");
        assert_eq!(s_("aux."), "_aux");
        assert_eq!(s_("COM0"), "COM0");
        assert_eq!(s_("COM10"), "COM10");
        assert_eq!(s_("console.txt"), "console.txt");
    }

    #[test]
    fn long_names_are_cut_on_a_char_boundary_keeping_the_extension() {
        let long = format!("{}.pdf", "a".repeat(1000));
        let n = s_(&long);
        assert_eq!(n.len(), MAX_FILENAME_BYTES);
        assert!(n.ends_with(".pdf"));
        // Multi-byte characters: 3 bytes each, never split.
        let euro = format!("{}.txt", "€".repeat(500));
        let n = s_(&euro);
        assert!(n.len() <= MAX_FILENAME_BYTES);
        assert!(n.ends_with(".txt"));
        assert!(n.starts_with('€'));
        // No extension, and an absurd extension.
        assert_eq!(s_(&"b".repeat(5000)).len(), MAX_FILENAME_BYTES);
        let odd = format!("x.{}", "e".repeat(300));
        assert!(s_(&odd).len() <= MAX_FILENAME_BYTES);
        let only_ext = format!(".{}", "e".repeat(300));
        assert!(s_(&only_ext).len() <= MAX_FILENAME_BYTES);
    }

    #[test]
    fn preference_order() {
        let url = "https://x.test/files/report%20final.pdf?v=1";
        let cd = "attachment; filename=\"header.bin\"";
        assert_eq!(name(Some(cd), Some("hint.txt"), url), "header.bin");
        assert_eq!(name(None, Some("hint.txt"), url), "hint.txt");
        assert_eq!(name(Some("attachment"), Some("hint.txt"), url), "hint.txt");
        assert_eq!(name(None, None, url), "report final.pdf");
        assert_eq!(name(None, Some(""), url), "report final.pdf");
        assert_eq!(name(None, None, "https://x.test/"), "download");
        assert_eq!(name(None, None, "https://x.test/a/b/"), "b");
        assert_eq!(name(None, None, "data:text/plain,hello"), "download");
        // An unusable header name falls through to the next candidate.
        assert_eq!(
            name(Some("attachment; filename=\"..\""), Some("h.txt"), url),
            "h.txt"
        );
        assert_eq!(
            name(Some("attachment; filename=\"..\""), None, "https://x.test/"),
            "download"
        );
    }

    #[test]
    fn url_names_are_sanitised_too() {
        assert_eq!(
            name(None, None, "https://x.test/a/..%2F..%2Fetc%2Fpasswd"),
            "passwd"
        );
        assert_eq!(name(None, None, "https://x.test/%2e%2e"), "download");
        assert_eq!(name(None, None, "https://x.test/%00x"), "x");
        assert_eq!(
            name(None, None, "https://x.test/%FF%FE"),
            "\u{FFFD}\u{FFFD}"
        );
    }

    #[test]
    fn data_url_media_type() {
        let m = |u: &str| data_url_mime(&Url::parse(u).unwrap());
        assert_eq!(
            m("data:text/plain;base64,aGk=").as_deref(),
            Some("text/plain")
        );
        assert_eq!(
            m("data:Application/PDF,x").as_deref(),
            Some("application/pdf")
        );
        assert_eq!(m("data:,hi"), None);
        assert_eq!(m("data:;base64,aGk="), None);
    }
}
