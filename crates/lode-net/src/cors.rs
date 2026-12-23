//! CORS (Fetch Standard, "CORS check", request modes and the CORS parts of redirects).
//!
//! The redirect driver ([`crate::redirect::fetch_with_redirects`]) enforces the request mode of
//! a [`FetchRequest`]; a [`Fetcher`](crate::Fetcher) only has to send the `Origin` header
//! ([`FetchRequest::origin_header`]) and honour the credentials mode
//! ([`FetchRequest::include_credentials`]).
//!
//! - [`RequestMode::NoCors`] and [`RequestMode::Navigate`]: nothing changes.
//! - [`RequestMode::SameOrigin`]: a request or redirect hop to another origin fails
//!   ([`CorsError::NotSameOrigin`]).
//! - [`RequestMode::Cors`]: once the current URL is cross-origin with the initiator (and for the
//!   rest of the redirect chain) the request has "cors tainting": it sends `Origin` and every
//!   response, redirects included, must pass [`cors_check`]. A redirect to a URL with
//!   credentials fails; a cross-origin redirect taints the request origin, so later hops send
//!   `Origin: null`. A same-origin request in `cors` mode sends no `Origin` and needs no
//!   `Access-Control-Allow-Origin`. A `cors` request without an initiator fails
//!   ([`CorsError::NoRequestOrigin`]): there is no origin to check against.
//!
//! The script Fetch adapter in lodestone runs CORS preflight ([`crate::preflight`]) inside the
//! redirect loop, then filters the response headers visible to the page. These primitives perform
//! the origin and credentials checks for both preflights and actual requests.
//!
//! Header parsing is bounded: only `Access-Control-Allow-Origin` and
//! `Access-Control-Allow-Credentials` are looked at, and a value longer than
//! [`MAX_CORS_VALUE_BYTES`] fails the check.

use std::fmt;

use url::Url;

use crate::origin::Origin;
use crate::request::{CredentialsMode, FetchRequest, RequestMode};

/// Longest `Access-Control-Allow-Origin` / `-Credentials` value looked at, bytes (a serialized
/// origin is far shorter); a longer one fails the check.
pub const MAX_CORS_VALUE_BYTES: usize = 1024;

/// Why a request mode refused a load.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CorsError {
    /// A `cors`-mode request has no initiator, so there is no request origin.
    NoRequestOrigin,
    /// `same-origin` mode and the URL (or a redirect target) has another origin.
    NotSameOrigin,
    /// `cors` mode, a redirect target with a username or password.
    CredentialsInRedirect,
    /// No `Access-Control-Allow-Origin` header.
    MissingAllowOrigin,
    /// More than one `Access-Control-Allow-Origin` header, or a value with a comma.
    MultipleAllowOrigin,
    /// `Access-Control-Allow-Origin: *` while credentials are included.
    WildcardWithCredentials,
    /// The header names another origin (or is not an origin at all).
    OriginMismatch { allowed: String, request: String },
    /// Credentials are included and `Access-Control-Allow-Credentials` is not `true`.
    MissingAllowCredentials,
    /// A header value over [`MAX_CORS_VALUE_BYTES`].
    ValueTooLong,
}

impl fmt::Display for CorsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CorsError::NoRequestOrigin => f.write_str("cors request without an origin"),
            CorsError::NotSameOrigin => f.write_str("cross-origin request in same-origin mode"),
            CorsError::CredentialsInRedirect => {
                f.write_str("redirect to a URL with credentials in cors mode")
            }
            CorsError::MissingAllowOrigin => f.write_str("no Access-Control-Allow-Origin header"),
            CorsError::MultipleAllowOrigin => {
                f.write_str("more than one Access-Control-Allow-Origin value")
            }
            CorsError::WildcardWithCredentials => {
                f.write_str("Access-Control-Allow-Origin * with credentials")
            }
            CorsError::OriginMismatch { allowed, request } => {
                write!(
                    f,
                    "Access-Control-Allow-Origin {allowed:?} does not match {request:?}"
                )
            }
            CorsError::MissingAllowCredentials => {
                f.write_str("Access-Control-Allow-Credentials is not true")
            }
            CorsError::ValueTooLong => f.write_str("CORS header value too long"),
        }
    }
}

impl std::error::Error for CorsError {}

/// The values of every header called `name`, in order.
fn values<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
        .collect()
}

/// The CORS check (Fetch Standard): `request_origin` is the serialized request origin (`"null"`
/// for an opaque or tainted origin), `credentials_include` whether the credentials mode is
/// `include`, `headers` the response headers.
///
/// 1. Exactly one `Access-Control-Allow-Origin` value, else failure.
/// 2. `*` passes unless credentials are included.
/// 3. Otherwise the value must be byte-equal to `request_origin`.
/// 4. Without credentials that is a pass; with them `Access-Control-Allow-Credentials` must be
///    exactly `true`.
pub fn cors_check(
    request_origin: &str,
    credentials_include: bool,
    headers: &[(String, String)],
) -> Result<(), CorsError> {
    let allow = values(headers, "access-control-allow-origin");
    let value = match allow.as_slice() {
        [] => return Err(CorsError::MissingAllowOrigin),
        [one] => one.trim_matches([' ', '\t']),
        _ => return Err(CorsError::MultipleAllowOrigin),
    };
    if value.len() > MAX_CORS_VALUE_BYTES {
        return Err(CorsError::ValueTooLong);
    }
    if value.contains(',') {
        return Err(CorsError::MultipleAllowOrigin);
    }
    if value == "*" {
        return if credentials_include {
            Err(CorsError::WildcardWithCredentials)
        } else {
            Ok(())
        };
    }
    if value != request_origin {
        return Err(CorsError::OriginMismatch {
            allowed: value.to_owned(),
            request: request_origin.to_owned(),
        });
    }
    if !credentials_include {
        return Ok(());
    }
    let creds = values(headers, "access-control-allow-credentials");
    match creds.as_slice() {
        [one] if one.len() <= MAX_CORS_VALUE_BYTES && one.trim_matches([' ', '\t']) == "true" => {
            Ok(())
        }
        _ => Err(CorsError::MissingAllowCredentials),
    }
}

/// [`cors_check`] for `req` (which carries the origin, its taint and the credentials mode).
pub fn check_response(req: &FetchRequest, headers: &[(String, String)]) -> Result<(), CorsError> {
    let origin = req.origin_header().unwrap_or_else(|| "null".to_owned());
    cors_check(
        &origin,
        req.credentials == CredentialsMode::Include,
        headers,
    )
}

fn includes_credentials(url: &Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

/// Applies the request mode to `req`'s *current* URL before it is sent: `same-origin` fails a
/// cross-origin URL, `cors` sets [`FetchRequest::cors_tainting`] for a cross-origin one.
pub(crate) fn prepare(req: &mut FetchRequest) -> Result<(), CorsError> {
    match req.mode {
        RequestMode::Cors | RequestMode::SameOrigin => {
            let Some(init) = &req.initiator else {
                return Err(CorsError::NoRequestOrigin);
            };
            if *init != Origin::of(&req.url) {
                if req.mode == RequestMode::SameOrigin {
                    return Err(CorsError::NotSameOrigin);
                }
                req.cors_tainting = true;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The CORS rules of one redirect hop from `req.url` to `next` (call before the URL is
/// replaced): the credentials rule, and the taint of the request origin. Then [`prepare`] runs
/// on the new URL.
pub(crate) fn redirect(req: &mut FetchRequest, next: &Url) -> Result<(), CorsError> {
    if req.mode != RequestMode::Cors {
        return Ok(());
    }
    let next_origin = Origin::of(next);
    let cur_origin = Origin::of(&req.url);
    // Fetch: a redirect target with credentials fails once the request is cross-origin (cors
    // tainting, now or because of this hop).
    let tainted = req.cors_tainting || req.initiator.as_ref().is_none_or(|i| *i != next_origin);
    if tainted && includes_credentials(next) {
        return Err(CorsError::CredentialsInRedirect);
    }
    // Fetch: a cross-origin redirect from a cross-origin URL taints the origin (`Origin: null`).
    if cur_origin != next_origin && req.initiator.as_ref().is_none_or(|i| *i != cur_origin) {
        req.tainted_origin = true;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
            .collect()
    }

    const A: &str = "https://a.test";

    #[test]
    fn wildcard_passes_without_credentials_only() {
        let hs = h(&[("Access-Control-Allow-Origin", "*")]);
        assert_eq!(cors_check(A, false, &hs), Ok(()));
        assert_eq!(
            cors_check(A, true, &hs),
            Err(CorsError::WildcardWithCredentials)
        );
        // A `null` origin is also covered by `*` without credentials.
        assert_eq!(cors_check("null", false, &hs), Ok(()));
    }

    #[test]
    fn exact_origin_passes_and_others_fail() {
        let ok = h(&[("access-control-allow-origin", A)]);
        assert_eq!(cors_check(A, false, &ok), Ok(()));
        for bad in [
            "https://b.test",
            "https://a.test/",
            "http://a.test",
            "https://a.test:8443",
            "HTTPS://A.TEST",
            "null",
            "",
        ] {
            let hs = h(&[("Access-Control-Allow-Origin", bad)]);
            assert!(
                matches!(
                    cors_check(A, false, &hs),
                    Err(CorsError::OriginMismatch { .. })
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_missing_header_fails() {
        assert_eq!(
            cors_check(A, false, &[]),
            Err(CorsError::MissingAllowOrigin)
        );
        let other = h(&[("Access-Control-Allow-Credentials", "true")]);
        assert_eq!(
            cors_check(A, true, &other),
            Err(CorsError::MissingAllowOrigin)
        );
    }

    #[test]
    fn credentials_need_allow_credentials_true() {
        let mut hs = h(&[("Access-Control-Allow-Origin", A)]);
        assert_eq!(
            cors_check(A, true, &hs),
            Err(CorsError::MissingAllowCredentials)
        );
        for bad in ["True", "TRUE", "1", "yes", "false", "", "true, true"] {
            let mut with = hs.clone();
            with.push(("Access-Control-Allow-Credentials".into(), bad.into()));
            assert_eq!(
                cors_check(A, true, &with),
                Err(CorsError::MissingAllowCredentials),
                "{bad:?}"
            );
        }
        hs.push(("access-control-allow-credentials".into(), "true".into()));
        assert_eq!(cors_check(A, true, &hs), Ok(()));
        // Without the credentials flag the header is not needed (and not harmful).
        assert_eq!(cors_check(A, false, &hs), Ok(()));
        // Two Allow-Credentials headers do not count as `true`.
        hs.push(("Access-Control-Allow-Credentials".into(), "true".into()));
        assert_eq!(
            cors_check(A, true, &hs),
            Err(CorsError::MissingAllowCredentials)
        );
    }

    #[test]
    fn a_null_origin_matches_only_null() {
        let null = h(&[("Access-Control-Allow-Origin", "null")]);
        assert_eq!(cors_check("null", false, &null), Ok(()));
        assert!(cors_check(A, false, &null).is_err());
        let a = h(&[("Access-Control-Allow-Origin", A)]);
        assert!(cors_check("null", false, &a).is_err());
    }

    #[test]
    fn several_values_fail() {
        let two = h(&[
            ("Access-Control-Allow-Origin", A),
            ("Access-Control-Allow-Origin", A),
        ]);
        assert_eq!(
            cors_check(A, false, &two),
            Err(CorsError::MultipleAllowOrigin)
        );
        let list = h(&[(
            "Access-Control-Allow-Origin",
            "https://a.test, https://b.test",
        )]);
        assert_eq!(
            cors_check(A, false, &list),
            Err(CorsError::MultipleAllowOrigin)
        );
        let star_and = h(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Origin", A),
        ]);
        assert!(cors_check(A, false, &star_and).is_err());
    }

    #[test]
    fn hostile_values_are_bounded() {
        let long = "x".repeat(MAX_CORS_VALUE_BYTES + 1);
        let hs = h(&[("Access-Control-Allow-Origin", &long)]);
        assert_eq!(cors_check(A, false, &hs), Err(CorsError::ValueTooLong));
        let hs = h(&[
            ("Access-Control-Allow-Origin", A),
            ("Access-Control-Allow-Credentials", &long),
        ]);
        assert!(cors_check(A, true, &hs).is_err());
    }

    fn req(url: &str, init: &str, mode: RequestMode) -> FetchRequest {
        let mut r = FetchRequest::new(Url::parse(url).unwrap(), crate::Destination::Font);
        r.initiator = Some(Origin::of(&Url::parse(init).unwrap()));
        r.mode = mode;
        r
    }

    #[test]
    fn prepare_sets_tainting_and_enforces_same_origin() {
        let mut r = req("https://a.test/f", "https://a.test/", RequestMode::Cors);
        prepare(&mut r).unwrap();
        assert!(!r.cors_tainting);
        assert_eq!(r.origin_header(), None);
        let mut r = req("https://b.test/f", "https://a.test/", RequestMode::Cors);
        prepare(&mut r).unwrap();
        assert!(r.cors_tainting);
        assert_eq!(r.origin_header().as_deref(), Some("https://a.test"));
        let mut r = req(
            "https://b.test/f",
            "https://a.test/",
            RequestMode::SameOrigin,
        );
        assert_eq!(prepare(&mut r), Err(CorsError::NotSameOrigin));
        let mut r = req("https://b.test/f", "https://a.test/", RequestMode::NoCors);
        prepare(&mut r).unwrap();
        assert!(!r.cors_tainting);
        let mut r = FetchRequest::new(
            Url::parse("https://b.test/f").unwrap(),
            crate::Destination::Font,
        );
        r.mode = RequestMode::Cors;
        assert_eq!(prepare(&mut r), Err(CorsError::NoRequestOrigin));
    }

    #[test]
    fn an_opaque_initiator_is_cross_origin_with_every_url() {
        // A sandboxed document's request for a URL of the origin its URL has: still a CORS
        // request with `Origin: null`, no credentials in `same-origin` mode, and only `*` (without
        // credentials) or `null` passes.
        let mut r = FetchRequest::new(
            Url::parse("https://a.test/f").unwrap(),
            crate::Destination::Font,
        );
        r.initiator = Some(Origin::opaque());
        let mut r = r.with_cors(CredentialsMode::SameOrigin);
        prepare(&mut r).unwrap();
        assert!(r.cors_tainting);
        assert_eq!(r.origin_header().as_deref(), Some("null"));
        assert!(!r.include_credentials());
        assert!(check_response(&r, &[]).is_err());
        let acao = |v: &str| h(&[("Access-Control-Allow-Origin", v)]);
        assert!(check_response(&r, &acao(A)).is_err());
        assert_eq!(check_response(&r, &acao("*")), Ok(()));
        assert_eq!(check_response(&r, &acao("null")), Ok(()));
        // `same-origin` mode fails outright.
        let mut r = FetchRequest::new(
            Url::parse("https://a.test/f").unwrap(),
            crate::Destination::Font,
        );
        r.initiator = Some(Origin::opaque());
        r.mode = RequestMode::SameOrigin;
        assert_eq!(prepare(&mut r), Err(CorsError::NotSameOrigin));
    }

    #[test]
    fn a_cross_origin_redirect_taints_the_origin_after_a_cross_origin_url() {
        // a -> b (cross-origin, but the request came from a): origin kept.
        let mut r = req("https://b.test/f", "https://a.test/", RequestMode::Cors);
        r.credentials = CredentialsMode::Omit;
        prepare(&mut r).unwrap();
        redirect(&mut r, &Url::parse("https://c.test/f").unwrap()).unwrap();
        // b -> c: from a cross-origin URL to another origin: tainted.
        assert!(r.tainted_origin);
        r.url = Url::parse("https://c.test/f").unwrap();
        assert_eq!(r.origin_header().as_deref(), Some("null"));
        // A null origin matches only ACAO: null.
        assert!(
            check_response(&r, &h(&[("Access-Control-Allow-Origin", "https://a.test")])).is_err()
        );
        assert_eq!(
            check_response(&r, &h(&[("Access-Control-Allow-Origin", "null")])),
            Ok(())
        );
        // Same-origin start, same-origin redirect: no taint.
        let mut r = req("https://a.test/f", "https://a.test/", RequestMode::Cors);
        prepare(&mut r).unwrap();
        redirect(&mut r, &Url::parse("https://a.test/g").unwrap()).unwrap();
        assert!(!r.tainted_origin);
        // a (same-origin) -> b: the first hop does not taint.
        redirect(&mut r, &Url::parse("https://b.test/g").unwrap()).unwrap();
        assert!(!r.tainted_origin);
    }

    #[test]
    fn redirect_credentials_fail_in_cors_mode_only() {
        let target = Url::parse("https://user:pw@b.test/f").unwrap();
        let mut r = req("https://a.test/f", "https://a.test/", RequestMode::Cors);
        prepare(&mut r).unwrap();
        assert_eq!(
            redirect(&mut r, &target),
            Err(CorsError::CredentialsInRedirect)
        );
        // Same-origin target with credentials is fine for a same-origin chain.
        let same = Url::parse("https://u:p@a.test/f").unwrap();
        assert_eq!(redirect(&mut r, &same), Ok(()));
        let mut r = req("https://a.test/f", "https://a.test/", RequestMode::NoCors);
        assert_eq!(redirect(&mut r, &target), Ok(()));
    }

    #[test]
    fn include_credentials_follows_the_mode() {
        let mut r = req("https://a.test/f", "https://a.test/", RequestMode::Cors);
        r.credentials = CredentialsMode::Omit;
        assert!(!r.include_credentials());
        r.credentials = CredentialsMode::Include;
        assert!(r.include_credentials());
        r.credentials = CredentialsMode::SameOrigin;
        assert!(r.include_credentials());
        let mut r = req("https://b.test/f", "https://a.test/", RequestMode::Cors);
        r.credentials = CredentialsMode::SameOrigin;
        assert!(!r.include_credentials());
        r.credentials = CredentialsMode::Include;
        assert!(r.include_credentials());
    }
}
