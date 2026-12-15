//! Fetch header guards, CORS preflight classification and response filtering.
//! Header names passed into the checks have been lowercased and repeated
//! fields combined. The transport owns cookies, framing, origin and referrer.

use lode_net::{CredentialsMode, FetchRequest, Method};

use super::Failure;

const MAX_HEADERS: usize = 128;
const MAX_HEADER_BYTES: usize = 64 * 1024;

type Headers = Vec<(String, String)>;

fn token(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_\x60|~".contains(&b))
}

fn bounded(headers: &[(String, String)]) -> bool {
    headers.len() <= MAX_HEADERS
        && headers
            .iter()
            .try_fold(0usize, |n, (k, v)| {
                n.checked_add(k.len())?.checked_add(v.len())
            })
            .is_some_and(|n| n <= MAX_HEADER_BYTES)
}

fn forbidden(name: &str) -> bool {
    name.starts_with("sec-")
        || name.starts_with("proxy-")
        || matches!(
            name,
            "accept-charset"
                | "accept-encoding"
                | "access-control-request-headers"
                | "access-control-request-method"
                | "access-control-request-private-network"
                | "authorization"
                | "connection"
                | "content-length"
                | "cookie"
                | "cookie2"
                | "date"
                | "dnt"
                | "expect"
                | "host"
                | "keep-alive"
                | "origin"
                | "permissions-policy"
                | "referer"
                | "set-cookie"
                | "set-cookie2"
                | "te"
                | "trailer"
                | "transfer-encoding"
                | "upgrade"
                | "via"
                | "x-http-method"
                | "x-http-method-override"
                | "x-method-override"
        )
}

fn coalesce(out: &mut Headers, name: String, value: &str) {
    if let Some((_, current)) = out.iter_mut().find(|(k, _)| *k == name) {
        current.push_str(", ");
        current.push_str(value);
    } else {
        out.push((name, value.to_owned()));
    }
}

pub(super) fn request(headers: Headers) -> Result<Headers, Failure> {
    if !bounded(&headers) {
        return Err(Failure::Network);
    }
    let mut out = Vec::new();
    for (name, value) in headers {
        let name = name.to_ascii_lowercase();
        if !token(&name)
            || !value
                .bytes()
                .all(|b| b == b'\t' || (0x20..=0x7e).contains(&b))
        {
            return Err(Failure::Network);
        }
        if !forbidden(&name) {
            coalesce(&mut out, name, value.trim_matches([' ', '\t']));
        }
    }
    Ok(out)
}

pub(super) fn safe(name: &str, value: &str) -> bool {
    if value.len() > 128 {
        return false;
    }
    let unsafe_bytes = || {
        value
            .bytes()
            .any(|b| (b < 32 && b != 9) || b == 127 || b"\"():<>?@[\\]{}".contains(&b))
    };
    match name {
        "accept" => !unsafe_bytes(),
        "accept-language" | "content-language" => value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(&b)),
        "content-type" => {
            !unsafe_bytes()
                && matches!(
                    value
                        .split(';')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase()
                        .as_str(),
                    "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
                )
        }
        "range" => value
            .strip_prefix("bytes=")
            .and_then(|v| v.split_once('-'))
            .is_some_and(|(first, last)| {
                let Ok(a) = first.parse::<u64>() else {
                    return false;
                };
                first.bytes().all(|b| b.is_ascii_digit())
                    && last.bytes().all(|b| b.is_ascii_digit())
                    && (last.is_empty() || last.parse::<u64>().is_ok_and(|b| b >= a))
            }),
        _ => false,
    }
}

pub(super) fn unsafe_names(request: &FetchRequest) -> Vec<String> {
    let mut names: Vec<_> = request
        .headers
        .iter()
        .filter(|(k, v)| !safe(k, v))
        .map(|(k, _)| k.clone())
        .collect();
    if let Some(ct) = &request.content_type
        && !safe("content-type", ct)
    {
        names.push("content-type".into());
    }
    names.sort();
    names.dedup();
    names
}

pub(super) fn safe_method(method: Method) -> bool {
    matches!(method, Method::Get | Method::Head | Method::Post)
}

fn tokens<'a>(headers: &'a [(String, String)], field: &'a str) -> impl Iterator<Item = &'a str> {
    headers
        .iter()
        .filter(move |(k, _)| k.eq_ignore_ascii_case(field))
        .flat_map(|(_, v)| v.split(','))
        .map(|v| v.trim_matches([' ', '\t']))
        .filter(|v| token(v))
}

pub(super) fn grant(req: &FetchRequest, names: &[String], headers: &[(String, String)]) -> bool {
    if !bounded(headers) {
        return false;
    }
    let any = req.credentials != CredentialsMode::Include;
    let methods_ok = safe_method(req.method)
        || tokens(headers, "access-control-allow-methods")
            .any(|v| v == req.method.as_str() || (any && v == "*"));
    methods_ok
        && names.iter().all(|name| {
            tokens(headers, "access-control-allow-headers")
                .any(|v| v.eq_ignore_ascii_case(name) || (any && v == "*"))
        })
}

pub(super) fn visible(
    headers: &[(String, String)],
    cors: bool,
    include: bool,
) -> Result<Headers, Failure> {
    if !bounded(headers) {
        return Err(Failure::Network);
    }
    let mut out = Vec::new();
    for (name, value) in headers {
        let name = name.to_ascii_lowercase();
        if !token(&name)
            || matches!(name.as_str(), "set-cookie" | "set-cookie2")
            || value.contains(['\0', '\r', '\n'])
        {
            continue;
        }
        if !cors
            || matches!(
                name.as_str(),
                "cache-control"
                    | "content-language"
                    | "content-length"
                    | "content-type"
                    | "expires"
                    | "last-modified"
                    | "pragma"
            )
            || tokens(headers, "access-control-expose-headers")
                .any(|v| v.eq_ignore_ascii_case(&name) || (!include && v == "*"))
        {
            coalesce(&mut out, name, value.trim_matches([' ', '\t']));
        }
    }
    Ok(out)
}
