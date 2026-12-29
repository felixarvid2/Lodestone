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
    guarded(headers, |value| {
        value
            .bytes()
            .all(|b| b == b'\t' || (0x20..=0x7e).contains(&b))
    })
}

/// A local Fetch ByteString can contain bytes the transport will refuse.
/// The byte budget, forbidden names and coalescing are the same in both cases.
pub(super) fn local(headers: Headers) -> Result<Headers, Failure> {
    guarded(headers, |value| {
        value
            .chars()
            .all(|c| c <= '\u{ff}' && !matches!(c, '\0' | '\r' | '\n'))
    })
}

fn guarded(headers: Headers, permitted: impl Fn(&str) -> bool) -> Result<Headers, Failure> {
    if !bounded(&headers) {
        return Err(Failure::Network);
    }
    let mut out = Vec::new();
    for (name, value) in headers {
        let name = name.to_ascii_lowercase();
        if !token(&name) || !permitted(&value) {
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
    // Parse the combined exposure list once, even with repeated fields.
    // In a credentialed request "*" is a literal header name.
    let mut exposed = std::collections::BTreeSet::new();
    if cors {
        for name in tokens(headers, "access-control-expose-headers") {
            exposed.insert(name.to_ascii_lowercase());
        }
    }
    let wildcard = !include && exposed.contains("*");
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
            || wildcard
            || exposed.contains(&name)
        {
            coalesce(&mut out, name, value.trim_matches([' ', '\t']));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_cors_exposure_uses_the_credentials_mode_and_filters_cookies() {
        let headers: Headers = [
            ("Access-Control-Expose-Headers", "*, X-one"),
            ("access-control-expose-headers", "X-TWO, x-One, set-cookie"),
            ("X-ONE", "1"),
            ("x-two", "2"),
            ("x-three", "3"),
            ("*", "literal"),
            ("Set-Cookie", "a=1"),
            ("Set-Cookie2", "b=1"),
            ("Content-Language", "sv"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        for include in [false, true] {
            let names = visible(&headers, true, include)
                .ok()
                .unwrap()
                .into_iter()
                .map(|(k, _)| k)
                .collect::<Vec<_>>();
            for exposed in ["x-one", "x-two", "*", "content-language"] {
                assert!(names.iter().any(|k| k == exposed));
            }
            assert_eq!(names.iter().any(|k| k == "x-three"), !include);
            assert!(!names.iter().any(|k| k.starts_with("set-cookie")));
        }
    }
}
