//! Fetch header guards and response filtering. What needs a CORS preflight is in
//! [`lode_net::preflight`].
//! Header names passed into the checks have been lowercased and repeated
//! fields combined. The transport owns cookies, framing, origin and referrer.

use lode_net::preflight::{bounded, token, tokens};
pub(super) use lode_net::preflight::{safe, safe_method, unsafe_names};

use super::Failure;

type Headers = Vec<(String, String)>;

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
