//! Bounded `multipart/form-data` request bodies with binary file parts (HTML Standard,
//! "multipart/form-data encoding algorithm"), for the `FormData` bodies of `fetch()` and
//! `XMLHttpRequest`.
//!
//! The encoder is the only way a binding turns file parts into a request body. It checks every
//! bound before it allocates the body: at most [`MAX_FORM_PARTS`] parts, and at most
//! [`MAX_REQUEST_BODY_BYTES`] for the **encoded** body (boundaries and part headers included),
//! so a part list whose raw bytes fit but whose encoding does not is refused. The script Fetch
//! host checks the same byte cap again for every request body before transport.
//!
//! Names and file names have `"`, CR and LF escaped as `%22`, `%0D` and `%0A`, so they cannot
//! close the quoted parameter or start a new header line. A part content type that is not
//! printable ASCII (the File API's rule for `Blob.type`) becomes `application/octet-stream`, so
//! no header can be injected through it. The boundary is random (128 bits from the operating
//! system); a part whose content contains the delimiter is refused rather than sent ambiguous.

use super::{Failure, MAX_BODY_BYTES};

/// Most bytes of an encoded request body (the cap of string bodies too).
pub const MAX_REQUEST_BODY_BYTES: usize = MAX_BODY_BYTES;
/// Most parts in one `multipart/form-data` body.
pub const MAX_FORM_PARTS: usize = 1024;

/// One entry of a form data set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormPart {
    /// A string field. Line breaks in the name and value are normalized to CRLF.
    Text { name: String, value: String },
    /// A file field with binary contents, sent as they are.
    File {
        name: String,
        filename: String,
        /// The file's type (`Blob.type`); empty means `application/octet-stream`.
        content_type: String,
        bytes: Vec<u8>,
    },
}

/// Encodes `parts` with a fresh random boundary. Returns the body and its `Content-Type`.
pub fn encode_form_data(parts: &[FormPart]) -> Result<(Vec<u8>, String), Failure> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|_| Failure::Network)?;
    // The File API lowercases Blob.type, parameters included. Preserve
    // the case-sensitive delimiter when a Fetch body goes through blob().
    let mut boundary = String::from("----lodestoneformboundary");
    for b in random {
        boundary.push_str(&format!("{b:02x}"));
    }
    encode_form_data_with_boundary(parts, &boundary)
}

/// Encodes `parts` with `boundary` (1 to 70 characters of RFC 2046 `bchars`, without the
/// space). Fails, before allocating the body, when a bound is exceeded or a part contains the
/// delimiter.
pub fn encode_form_data_with_boundary(
    parts: &[FormPart],
    boundary: &str,
) -> Result<(Vec<u8>, String), Failure> {
    if boundary.is_empty()
        || boundary.len() > 70
        || !boundary
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"'()+_,-./:=?".contains(&b))
        || parts.len() > MAX_FORM_PARTS
    {
        return Err(Failure::Network);
    }
    let delimiter = format!("--{boundary}");
    let mut heads = Vec::with_capacity(parts.len());
    let mut total = delimiter.len() + 4; // the closing delimiter, "--" and CRLF
    for part in parts {
        let head = part_head(&delimiter, part);
        let content_len = match part {
            FormPart::Text { value, .. } => crlf_len(value),
            FormPart::File { bytes, .. } => bytes.len(),
        };
        total = total
            .checked_add(head.len())
            .and_then(|t| t.checked_add(content_len))
            .and_then(|t| t.checked_add(2))
            .filter(|&t| t <= MAX_REQUEST_BODY_BYTES)
            .ok_or(Failure::Network)?;
        heads.push(head);
    }
    let mut body = Vec::with_capacity(total);
    for (part, head) in parts.iter().zip(heads) {
        body.extend_from_slice(head.as_bytes());
        let start = body.len();
        match part {
            FormPart::Text { value, .. } => body.extend_from_slice(crlf(value).as_bytes()),
            FormPart::File { bytes, .. } => body.extend_from_slice(bytes),
        }
        if contains(&body[start..], delimiter.as_bytes()) {
            return Err(Failure::Network);
        }
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(delimiter.as_bytes());
    body.extend_from_slice(b"--\r\n");
    debug_assert_eq!(body.len(), total);
    Ok((body, format!("multipart/form-data; boundary={boundary}")))
}

/// The delimiter line and the headers of `part`, up to the empty line.
fn part_head(delimiter: &str, part: &FormPart) -> String {
    match part {
        FormPart::Text { name, .. } => format!(
            "{delimiter}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n",
            escape(&crlf(name))
        ),
        FormPart::File {
            name,
            filename,
            content_type,
            ..
        } => {
            let printable = !content_type.is_empty()
                && content_type.bytes().all(|b| (0x20..=0x7e).contains(&b));
            let ty = if printable {
                content_type.to_ascii_lowercase()
            } else {
                "application/octet-stream".to_owned()
            };
            format!(
                "{delimiter}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\n\
                 Content-Type: {ty}\r\n\r\n",
                escape(&crlf(name)),
                escape(filename)
            )
        }
    }
}

/// `"`, CR and LF percent-escaped (HTML's multipart name escaping).
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("%22"),
            '\r' => out.push_str("%0D"),
            '\n' => out.push_str("%0A"),
            c => out.push(c),
        }
    }
    out
}

/// Line breaks (CR, LF, CRLF) normalized to CRLF.
fn crlf(s: &str) -> String {
    let mut out = String::with_capacity(crlf_len(s));
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            c => out.push(c),
        }
    }
    out
}

/// The length of [`crlf`]`(s)` in bytes, without building it.
fn crlf_len(s: &str) -> usize {
    let b = s.as_bytes();
    let mut n = b.len();
    for (i, &c) in b.iter().enumerate() {
        // A lone LF or a lone CR grows by one byte; CRLF stays.
        let lone_lf = c == b'\n' && (i == 0 || b[i - 1] != b'\r');
        let lone_cr = c == b'\r' && b.get(i + 1) != Some(&b'\n');
        if lone_lf || lone_cr {
            n += 1;
        }
    }
    n
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: &str = "XyZ";

    fn file(bytes: Vec<u8>) -> FormPart {
        FormPart::File {
            name: "f".into(),
            filename: "a.bin".into(),
            content_type: String::new(),
            bytes,
        }
    }

    #[test]
    fn text_and_binary_parts_are_encoded_exactly() {
        let parts = [
            FormPart::Text {
                name: "a\"b\nc".into(),
                value: "1\n2\r3\r\n".into(),
            },
            FormPart::File {
                name: "up".into(),
                filename: "x\"\r\n.png".into(),
                content_type: "Image/PNG".into(),
                bytes: vec![0, 0xff, b'\r', 0x80],
            },
        ];
        let (body, ty) = encode_form_data_with_boundary(&parts, B).unwrap();
        assert_eq!(ty, "multipart/form-data; boundary=XyZ");
        let mut want = b"--XyZ\r\nContent-Disposition: form-data; name=\"a%22b%0D%0Ac\"\r\n\r\n\
            1\r\n2\r\n3\r\n\r\n--XyZ\r\nContent-Disposition: form-data; name=\"up\"; \
            filename=\"x%22%0D%0A.png\"\r\nContent-Type: image/png\r\n\r\n"
            .to_vec();
        want.extend_from_slice(&[0, 0xff, b'\r', 0x80]);
        want.extend_from_slice(b"\r\n--XyZ--\r\n");
        assert_eq!(body, want);
        let (empty, _) = encode_form_data_with_boundary(&[], B).unwrap();
        assert_eq!(empty, b"--XyZ--\r\n");
    }

    #[test]
    fn content_types_that_could_inject_headers_become_octet_stream() {
        for ty in ["", "text/plain\r\nX-Evil: 1", "t\u{e9}xt/plain", "a\0b"] {
            let part = FormPart::File {
                name: "f".into(),
                filename: "f".into(),
                content_type: ty.into(),
                bytes: vec![1],
            };
            let (body, _) = encode_form_data_with_boundary(&[part], B).unwrap();
            let text = String::from_utf8_lossy(&body);
            assert!(
                text.contains("Content-Type: application/octet-stream\r\n\r\n"),
                "{ty:?}: {text}"
            );
            assert!(!text.contains("X-Evil"));
        }
    }

    #[test]
    fn the_encoded_size_is_bounded_before_the_body_is_built() {
        let overhead = encode_form_data_with_boundary(&[file(vec![])], B)
            .unwrap()
            .0
            .len();
        let fits = MAX_REQUEST_BODY_BYTES - overhead;
        let (body, _) = encode_form_data_with_boundary(&[file(vec![7; fits])], B).unwrap();
        assert_eq!(body.len(), MAX_REQUEST_BODY_BYTES);
        // One more byte, or raw bytes under the cap whose encoding is over it: refused.
        assert_eq!(
            encode_form_data_with_boundary(&[file(vec![7; fits + 1])], B),
            Err(Failure::Network)
        );
        let raw = MAX_REQUEST_BODY_BYTES - 16;
        assert_eq!(
            encode_form_data_with_boundary(&[file(vec![7; raw])], B),
            Err(Failure::Network)
        );
        // Text values count with their CRLF normalization.
        let lf = "\n".repeat(MAX_REQUEST_BODY_BYTES / 2 + 1);
        assert_eq!(
            encode_form_data_with_boundary(
                &[FormPart::Text {
                    name: "n".into(),
                    value: lf
                }],
                B
            ),
            Err(Failure::Network)
        );
    }

    #[test]
    fn part_count_boundary_and_delimiter_collisions_are_refused() {
        let many = vec![file(vec![]); MAX_FORM_PARTS + 1];
        assert_eq!(
            encode_form_data_with_boundary(&many, B),
            Err(Failure::Network)
        );
        assert!(encode_form_data_with_boundary(&many[1..], B).is_ok());
        for bad in ["", "a b", "a\r\nb", &"x".repeat(71)] {
            assert_eq!(
                encode_form_data_with_boundary(&[], bad),
                Err(Failure::Network),
                "{bad:?}"
            );
        }
        assert_eq!(
            encode_form_data_with_boundary(&[file(b"..\r\n--XyZ--\r\n".to_vec())], B),
            Err(Failure::Network)
        );
    }

    #[test]
    fn crlf_len_matches_crlf() {
        for s in ["", "\r", "\n", "\r\n", "\n\r", "a\r\r\nb\n\n", "\u{e9}\r"] {
            assert_eq!(crlf_len(s), crlf(s).len(), "{s:?}");
        }
    }

    #[test]
    fn random_boundaries_differ() {
        let (_, a) = encode_form_data(&[]).unwrap();
        let (_, b) = encode_form_data(&[]).unwrap();
        assert_ne!(a, b);
        assert_eq!(a, a.to_ascii_lowercase());
        assert!(a.len() <= "multipart/form-data; boundary=".len() + 70);
    }
}
