//! CORS preflight (Fetch Standard, "CORS-preflight fetch"): asks a server of another origin
//! whether a request may come before anything of it is sent.
//!
//! [`Preflight`] is a [`Fetcher`] around a transport, for one hop at a time: the redirect driver
//! ([`crate::redirect::fetch_with_redirects`]) calls it again for the next one. It is used by
//! script `fetch()` and, for a sandboxed page, by the network service itself. Repeated fields of a
//! request have been combined.

use std::time::Instant;

use crate::cors;
use crate::policy::BlockReason;
use crate::request::{
    CancelToken, CredentialsMode, Destination, FetchError, FetchRequest, FetchResponse, Fetcher,
    Method, RequestMode,
};

/// Most header fields that are looked at, and their bytes together.
const MAX_HEADERS: usize = 128;
const MAX_HEADER_BYTES: usize = 64 * 1024;

/// Whether `name` is an HTTP token.
pub fn token(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_\x60|~".contains(&b))
}

/// Whether `headers` are few and short enough to be looked at.
pub fn bounded(headers: &[(String, String)]) -> bool {
    headers.len() <= MAX_HEADERS
        && headers
            .iter()
            .try_fold(0usize, |n, (k, v)| {
                n.checked_add(k.len())?.checked_add(v.len())
            })
            .is_some_and(|n| n <= MAX_HEADER_BYTES)
}

/// Whether a header may be sent without a preflight ("CORS-safelisted request-header"). `name` is
/// in lowercase.
pub fn safe(name: &str, value: &str) -> bool {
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

/// The names of the headers of `request` that need a preflight, in lowercase and sorted.
pub fn unsafe_names(request: &FetchRequest) -> Vec<String> {
    let mut names: Vec<_> = request
        .headers
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v))
        .filter(|(k, v)| !safe(k, v))
        .map(|(k, _)| k)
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

/// Whether a method needs no preflight of its own ("CORS-safelisted method").
pub fn safe_method(method: Method) -> bool {
    matches!(method, Method::Get | Method::Head | Method::Post)
}

/// The tokens of a comma-separated header, over all its fields.
pub fn tokens<'a>(
    headers: &'a [(String, String)],
    field: &'a str,
) -> impl Iterator<Item = &'a str> {
    headers
        .iter()
        .filter(move |(k, _)| k.eq_ignore_ascii_case(field))
        .flat_map(|(_, v)| v.split(','))
        .map(|v| v.trim_matches([' ', '\t']))
        .filter(|v| token(v))
}

/// Whether the answer to the preflight allows the method and the headers called `names`.
fn grant(req: &FetchRequest, names: &[String], headers: &[(String, String)]) -> bool {
    if !bounded(headers) {
        return false;
    }
    let any = req.credentials != CredentialsMode::Include;
    let methods_ok = safe_method(req.method)
        || tokens(headers, "access-control-allow-methods")
            .any(|v| v == req.method.as_str() || (any && v == "*"));
    methods_ok
        && names.iter().all(|name| {
            // `*` never stands for `Authorization` ("CORS non-wildcard request-header name").
            let any = any && name != "authorization";
            tokens(headers, "access-control-allow-headers")
                .any(|v| v.eq_ignore_ascii_case(name) || (any && v == "*"))
        })
}

/// A transport that asks first where that is needed. It runs inside the redirect loop, after the
/// hop passed the checks of its URL. A preflight never follows redirects and never sends cookies.
pub struct Preflight<'a> {
    pub fetcher: &'a dyn Fetcher,
    /// The request itself is not sent after this.
    pub deadline: Instant,
    /// The use-CORS-preflight flag: ask even for a safelisted method and headers.
    pub force: bool,
}

impl std::fmt::Debug for Preflight<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Preflight")
            .field("force", &self.force)
            .finish_non_exhaustive()
    }
}

impl Fetcher for Preflight<'_> {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.cors_tainting && !self.fetcher.asks_first() {
            let names = unsafe_names(req);
            if self.force || !safe_method(req.method) || !names.is_empty() {
                let mut options = FetchRequest::new(req.url.clone(), Destination::Connect);
                options.method = Method::Options;
                options.mode = RequestMode::Cors;
                options.credentials = CredentialsMode::Omit;
                options.cors_tainting = true;
                options.tainted_origin = req.tainted_origin;
                options.initiator = req.initiator.clone();
                options.referrer = req.referrer.clone();
                options.referrer_policy = req.referrer_policy;
                options.top_level_url = req.top_level_url.clone();
                options.headers.push((
                    "Access-Control-Request-Method".into(),
                    req.method.as_str().into(),
                ));
                if !names.is_empty() {
                    options
                        .headers
                        .push(("Access-Control-Request-Headers".into(), names.join(",")))
                }
                let response = self.fetcher.fetch(&options, cancel)?;
                cors::check_response(req, &response.headers).map_err(FetchError::Cors)?;
                if !(200..300).contains(&response.status) || !grant(req, &names, &response.headers)
                {
                    return Err(FetchError::Blocked(BlockReason::Embedder));
                }
                if cancel.is_cancelled() {
                    return Err(FetchError::Cancelled);
                }
                if Instant::now() >= self.deadline {
                    return Err(FetchError::TimedOut);
                }
            }
        }
        self.fetcher.fetch(req, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engines_own_headers_need_no_preflight_however_they_are_written() {
        let mut req = FetchRequest::new(
            url::Url::parse("https://b.example/a.woff2").unwrap(),
            Destination::Font,
        );
        req.headers = vec![
            ("Accept".into(), "font/woff2,*/*;q=0.1".into()),
            ("ACCEPT-LANGUAGE".into(), "sv, en;q=0.5".into()),
        ];
        assert!(unsafe_names(&req).is_empty());
        req.headers.push(("X-Token".into(), "k".into()));
        req.headers.push(("x-a".into(), "1".into()));
        req.content_type = Some("application/json".into());
        assert_eq!(unsafe_names(&req), ["content-type", "x-a", "x-token"]);
        req.content_type = Some("text/plain".into());
        assert_eq!(unsafe_names(&req), ["x-a", "x-token"]);
    }

    #[test]
    fn a_star_does_not_stand_for_authorization() {
        let mut req = FetchRequest::new(
            url::Url::parse("https://b.example/cart").unwrap(),
            Destination::Connect,
        );
        req.credentials = CredentialsMode::Omit;
        req.headers = vec![
            ("Authorization".into(), "Bearer a".into()),
            ("X-Token".into(), "k".into()),
        ];
        let names = unsafe_names(&req);
        assert_eq!(names, ["authorization", "x-token"]);
        for (list, granted) in [
            ("*", false),
            ("x-token, authorization", true),
            ("*, Authorization", true),
            ("x-token", false),
        ] {
            let headers = [("Access-Control-Allow-Headers".to_owned(), list.to_owned())];
            assert_eq!(grant(&req, &names, &headers), granted, "{list}");
        }
    }
}
