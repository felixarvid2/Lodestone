//! Fuzz targets for the networking surface (phase 6 M3.12): the MIME sniffer, response
//! header handling, the redirect driver and URL policy with origins and referrers.
//!
//! The inputs use the [`wire`](crate::wire) format; the matching generators are in
//! [`generate`](crate::generate). Every target checks invariants of `docs/SECURITY_MODEL.md`
//! besides "does not panic".

use std::io::Cursor;
use std::time::{Duration, Instant};

use lode_net::policy::{BlockReason, Verdict, check_request};
use lode_net::redirect::{FetchLimits, HopDecision, PolicyContext, fetch_with_redirects};
use lode_net::sniff::{
    DocumentType, ImageKind, SNIFF_BYTES, has_nosniff, mime_essence, sniff_document, sniff_image,
    stylesheet_allowed,
};
use lode_net::{
    CancelToken, CredentialsMode, Destination, FetchError, FetchRequest, FetchResponse, Initiator,
    MockFetcher, Origin, RequestMode, Site, Url,
};

use crate::wire::Reader;

pub const DESTINATIONS: [Destination; 4] = [
    Destination::Document,
    Destination::Style,
    Destination::Image,
    Destination::Font,
];

fn is_unknown(essence: Option<&str>) -> bool {
    matches!(
        essence,
        None | Some("unknown/unknown" | "application/unknown" | "*/*")
    )
}

/// The MIME sniffer. Input: flags (bit 0 `nosniff`, bit 1 a `Content-Type` follows), the
/// `Content-Type` string if present, then the body.
///
/// Invariants: a declared type that is known (not missing, not unknown) is never changed:
/// `text/html` and `text/plain` stay themselves and everything else stays `Other(essence)`, so
/// nothing is ever upgraded to HTML or text; sniffing happens only for a missing or unknown
/// type and never under `nosniff`; only the first `SNIFF_BYTES` bytes matter; an image kind
/// needs its signature and, under `nosniff`, a matching declared type; a stylesheet is allowed
/// only as `text/css` or without any type and without `nosniff`.
pub fn fuzz_sniff(data: &[u8]) {
    let mut r = Reader::new(data);
    let flags = r.u8();
    let nosniff = flags & 1 != 0;
    let ct = (flags & 2 != 0).then(|| r.string());
    let body = r.rest();
    let ct = ct.as_deref();

    let essence = ct.and_then(mime_essence);
    if let Some(e) = &essence {
        assert!(e.is_ascii() && e.matches('/').count() == 1, "essence {e:?}");
        assert!(!e.contains(|c: char| c.is_whitespace() || c == ';' || c.is_ascii_uppercase()));
        assert_eq!(mime_essence(e).as_ref(), Some(e), "essence not idempotent");
        // Only HTTP whitespace is trimmed around the essence (not NBSP or other Unicode space).
        let raw = ct.unwrap_or("").split(';').next().unwrap_or("");
        let raw = raw.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
        assert!(raw.eq_ignore_ascii_case(e), "essence {e:?} from {ct:?}");
    }
    let unknown = is_unknown(essence.as_deref());

    let doc = sniff_document(ct, nosniff, body);
    assert_eq!(
        doc,
        sniff_document(ct, nosniff, &body[..body.len().min(SNIFF_BYTES)]),
        "bytes past SNIFF_BYTES changed the result"
    );
    let head = &body[..body.len().min(SNIFF_BYTES)];
    match &doc {
        DocumentType::Html => assert!(
            essence.as_deref() == Some("text/html")
                || (unknown && !nosniff && head.contains(&b'<')),
            "HTML from {ct:?} nosniff={nosniff}"
        ),
        DocumentType::PlainText => assert!(
            essence.as_deref() == Some("text/plain") || (unknown && !nosniff),
            "text from {ct:?} nosniff={nosniff}"
        ),
        DocumentType::Other(t) if !unknown => {
            assert_eq!(Some(t), essence.as_ref(), "declared type changed");
            assert!(t != "text/html" && t != "text/plain");
        }
        DocumentType::Other(t) => assert!(
            t == "application/octet-stream"
                || (!nosniff && t.starts_with("image/") && head.len() >= 2),
            "unknown type became {t:?} (nosniff={nosniff})"
        ),
        _ => {}
    }

    if let Some(kind) = sniff_image(ct, nosniff, body) {
        let sig = match kind {
            ImageKind::Png => head.starts_with(b"\x89PNG\r\n\x1a\n"),
            ImageKind::Jpeg => head.starts_with(b"\xff\xd8\xff"),
            ImageKind::Gif => head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a"),
            ImageKind::Webp => head.len() >= 14 && head.starts_with(b"RIFF"),
            ImageKind::Bmp => head.starts_with(b"BM"),
            ImageKind::Svg => {
                essence.as_deref() == Some("image/svg+xml")
                    && head
                        .strip_prefix(b"\xef\xbb\xbf")
                        .unwrap_or(head)
                        .trim_ascii_start()
                        .starts_with(b"<")
            }
            _ => true,
        };
        assert!(sig, "{kind:?} without its signature");
        if nosniff {
            let declared = essence.as_deref().map(|e| match e {
                "image/jpg" => "image/jpeg",
                other => other,
            });
            assert_eq!(declared, Some(kind.mime()), "nosniff image type mismatch");
        }
    }

    if stylesheet_allowed(ct, nosniff) {
        assert!(
            essence.as_deref() == Some("text/css")
                || (essence.is_none()
                    && !nosniff
                    && ct.is_none_or(|c| c
                        .trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
                        .is_empty())),
            "stylesheet allowed for {ct:?} nosniff={nosniff}"
        );
    }
}

/// Response header handling of the engine: header lookup, `nosniff`, the `Content-Length`
/// pre-check and the bounded body read, then the sniffer on the declared type. Input: a limit
/// selector, flags (bit 0 cancelled token, bit 1 expired deadline), a header count, that many
/// name and value strings, then the body.
///
/// Invariants: `read_limited` never returns more than the limit; a `Content-Length` over the
/// limit or a longer body is `TooLarge`; a body and a `Content-Length` within the limit are
/// returned whole (absent a cancelled token or an expired deadline).
pub fn fuzz_http_headers(data: &[u8]) {
    const LIMITS: [u64; 6] = [0, 1, 16, 100, 4096, u64::MAX];
    let mut r = Reader::new(data);
    let limit = LIMITS[r.below(LIMITS.len())];
    let flags = r.u8();
    let n = r.below(9);
    let headers: Vec<(String, String)> = (0..n).map(|_| (r.string(), r.string())).collect();
    let body = r.rest().to_vec();

    let first = |name: &str| {
        headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    };
    let mut resp = FetchResponse::new(200, headers.clone(), Box::new(Cursor::new(body.clone())));
    assert_eq!(
        resp.header("content-type"),
        first("Content-Type").as_deref()
    );
    assert_eq!(
        resp.header("CONTENT-LENGTH"),
        first("content-length").as_deref()
    );
    let nosniff = has_nosniff(&headers);
    let expected_nosniff = first("x-content-type-options")
        .and_then(|v| {
            v.split(',')
                .next()
                .map(|s| s.trim().eq_ignore_ascii_case("nosniff"))
        })
        .unwrap_or(false);
    assert_eq!(nosniff, expected_nosniff);
    let _ = sniff_document(resp.header("content-type"), nosniff, &body);
    let _ = stylesheet_allowed(resp.header("content-type"), nosniff);

    let declared = first("content-length").and_then(|v| v.trim().parse::<u64>().ok());
    let cancel = CancelToken::new();
    let cancelled = flags & 1 != 0;
    if cancelled {
        cancel.cancel();
    }
    let expired = flags & 2 != 0;
    let deadline = if expired {
        Instant::now()
    } else {
        Instant::now() + Duration::from_secs(60)
    };
    let too_large = declared.is_some_and(|d| d > limit) || body.len() as u64 > limit;
    match resp.read_limited(limit, deadline, &cancel) {
        Ok(b) => {
            assert!(b.len() as u64 <= limit && !too_large && !cancelled && !expired);
            assert_eq!(b, body);
        }
        Err(FetchError::TooLarge { limit: l }) => {
            assert_eq!(l, limit);
            // A body only counts when it is read, and a cancel or deadline stops that first.
            let declared_over = declared.is_some_and(|d| d > limit);
            assert!(declared_over || (too_large && !cancelled && !expired));
        }
        Err(FetchError::Cancelled) => assert!(cancelled),
        Err(FetchError::TimedOut) => assert!(expired && !cancelled),
        Err(e) => panic!("unexpected error {e:?}"),
    }
}

fn initiator_of(kind: u8, doc: &Option<Url>) -> Initiator<'_> {
    match (kind % 2, doc) {
        (1, Some(d)) => Initiator::Document(d),
        _ => Initiator::Embedder,
    }
}

fn is_trustworthy(u: &Url) -> bool {
    lode_net::policy::is_potentially_trustworthy(u)
}

/// The redirect driver over a `MockFetcher`. Input: initiator kind, destination, hop limit,
/// the hop at which the embedder hook denies (or never), the document URL, then entries of
/// (URL, status, `Location` present, `Location`); the first entry is requested. Locations
/// point back into the pool (chains, loops), or are relative, odd-scheme or huge.
///
/// Invariants: at most `max_redirects + 1` requests; every URL the fetcher saw passes
/// `check_request` as `Allow` (so no `file:`, bad port, unsupported scheme or mixed content was
/// ever requested), and every redirect target is `http(s)`; a successful result has one more
/// request than chain entries, the chain in request order and the hook called once per hop;
/// `TooManyRedirects` means exactly `max_redirects + 1` requests; an embedder denial stops at
/// the denied hop; every `Referer` is `http(s)`, free of credentials and fragment, and never
/// sent from `https` to a non-trustworthy `http` URL.
///
/// Request modes (`lode_net::cors`): the request mode, the credentials mode and random
/// `Access-Control-Allow-*` headers are part of the input. In `no-cors` mode no request has cors
/// tainting or an `Origin` header; in `same-origin` mode every request is to the initiator's
/// origin; in `cors` mode a request has `Origin` exactly when it has cors tainting, a tainted
/// origin sends `null`, a redirect target with credentials is never requested once the request
/// is cross-origin, no request is made without an initiator, and a successful cross-origin
/// result carries exactly one `Access-Control-Allow-Origin` that is `*` (without credentials)
/// or the serialized request origin.
pub fn fuzz_redirects(data: &[u8]) {
    let mut r = Reader::new(data);
    let init_kind = r.u8();
    let destination = DESTINATIONS[r.below(DESTINATIONS.len())];
    let max_redirects = u32::from(r.u8() % 26);
    let deny_at = r.u8();
    let doc = Url::parse(&r.string()).ok();
    let initiator = initiator_of(init_kind, &doc);
    let entries = 1 + r.below(8);
    let mode = [
        RequestMode::NoCors,
        RequestMode::Cors,
        RequestMode::SameOrigin,
    ][r.below(3)];
    let credentials = [
        CredentialsMode::Omit,
        CredentialsMode::SameOrigin,
        CredentialsMode::Include,
    ][r.below(3)];

    let mock = MockFetcher::new();
    let mut first: Option<Url> = None;
    for _ in 0..entries {
        let url = r.string();
        let status = [200, 301, 302, 303, 307, 308, 300, 304, 404, 500, 399, 0][r.below(12)];
        let has_location = !r.u8().is_multiple_of(8);
        let location = r.string();
        let mut headers: Vec<(&str, &str)> = if has_location {
            vec![("Location", location.as_str())]
        } else {
            Vec::new()
        };
        let cors_kind = r.u8();
        let allow = r.string();
        match cors_kind % 6 {
            0 => headers.push(("Access-Control-Allow-Origin", "*")),
            1 => headers.push(("Access-Control-Allow-Origin", allow.as_str())),
            2 => {
                headers.push(("Access-Control-Allow-Origin", allow.as_str()));
                headers.push(("Access-Control-Allow-Credentials", "true"));
            }
            3 => {
                headers.push(("Access-Control-Allow-Origin", "*"));
                headers.push(("Access-Control-Allow-Origin", allow.as_str()));
            }
            _ => {}
        }
        mock.respond(&url, status, &headers, b"body");
        if first.is_none() {
            first = Url::parse(&url).ok();
        }
    }
    let Some(first) = first else { return };

    let mut request = FetchRequest::new(first, destination);
    request.initiator = doc.as_ref().map(Origin::of);
    request.mode = mode;
    request.credentials = credentials;
    let request_origin = request.initiator.clone();
    let mut limits = FetchLimits::new(1 << 20, CancelToken::new());
    limits.max_redirects = max_redirects;
    let mut ctx = PolicyContext::new(initiator);
    ctx.referrer_source = doc.as_ref();
    let mut hook_calls = 0u32;
    let mut denied = false;
    let result = fetch_with_redirects(
        &mock,
        request,
        ctx,
        &mut |hop| {
            hook_calls += 1;
            assert_eq!(hop.hop, hook_calls);
            assert!(matches!(hop.to.scheme(), "http" | "https"));
            assert!(matches!(hop.status, 301 | 302 | 303 | 307 | 308));
            if !deny_at.is_multiple_of(32) && u32::from(deny_at % 32) == hook_calls {
                denied = true;
                HopDecision::Deny
            } else {
                HopDecision::Follow
            }
        },
        &limits,
    );

    let calls = mock.calls();
    assert!(
        calls.len() as u32 <= max_redirects + 1,
        "hop limit exceeded"
    );
    for (i, c) in calls.iter().enumerate() {
        assert_eq!(
            check_request(&c.url, destination, initiator),
            Verdict::Allow,
            "requested {} (initiator {initiator:?}, {destination:?})",
            c.url
        );
        if i > 0 {
            assert!(
                matches!(c.url.scheme(), "http" | "https"),
                "hop to {}",
                c.url
            );
        }
        if let Some(rf) = &c.referrer {
            assert!(matches!(rf.scheme(), "http" | "https"));
            assert!(rf.username().is_empty() && rf.password().is_none());
            assert!(rf.fragment().is_none());
            if rf.scheme() == "https" {
                assert!(c.url.scheme() == "https" || is_trustworthy(&c.url));
            }
        }
    }
    check_cors_invariants(
        &calls,
        mode,
        credentials,
        request_origin.as_ref(),
        result.as_ref().ok().map(|f| &f.response.headers),
    );
    match result {
        Ok(fin) => {
            assert_eq!(calls.len(), fin.chain.len() + 1);
            assert_eq!(hook_calls as usize, fin.chain.len());
            for (c, u) in calls.iter().zip(fin.chain.iter()) {
                assert_eq!(&c.url, u);
            }
            let last = &calls[calls.len() - 1].url;
            assert_eq!(
                last.as_str().split('#').next(),
                fin.url.as_str().split('#').next()
            );
            assert!(!matches!(fin.response.status, 301 | 302 | 303 | 307 | 308));
        }
        Err(FetchError::TooManyRedirects) => {
            assert_eq!(calls.len() as u32, max_redirects + 1)
        }
        Err(FetchError::Blocked(BlockReason::Embedder)) => {
            assert!(denied);
            assert_eq!(calls.len() as u32, hook_calls);
        }
        Err(_) => {}
    }
}

/// The request-mode invariants of [`fuzz_redirects`]; `final_headers` are the headers of a
/// successful result.
fn check_cors_invariants(
    calls: &[FetchRequest],
    mode: RequestMode,
    credentials: CredentialsMode,
    initiator: Option<&Origin>,
    final_headers: Option<&Vec<(String, String)>>,
) {
    if matches!(mode, RequestMode::Cors | RequestMode::SameOrigin) && initiator.is_none() {
        assert!(
            calls.is_empty(),
            "a {mode:?} request without an initiator was sent"
        );
    }
    let mut tainting_seen = false;
    for c in calls {
        match mode {
            RequestMode::NoCors | RequestMode::Navigate => {
                assert!(!c.cors_tainting && !c.tainted_origin);
                assert_eq!(c.origin_header(), None);
            }
            RequestMode::SameOrigin => {
                assert_eq!(
                    Some(&Origin::of(&c.url)),
                    initiator,
                    "cross-origin {}",
                    c.url
                );
                assert!(!c.cors_tainting);
            }
            _ => {
                let cross = initiator.is_some_and(|i| *i != Origin::of(&c.url));
                // Tainting is sticky and starts at the first cross-origin URL.
                assert_eq!(c.cors_tainting, cross || tainting_seen, "{}", c.url);
                tainting_seen |= c.cors_tainting;
                assert_eq!(c.origin_header().is_some(), c.cors_tainting);
                if c.tainted_origin {
                    assert_eq!(c.origin_header().as_deref(), Some("null"));
                }
                if c.cors_tainting && calls.first().is_some_and(|f| !std::ptr::eq(f, c)) {
                    assert!(c.url.username().is_empty() && c.url.password().is_none());
                }
            }
        }
        if credentials == CredentialsMode::Omit {
            assert!(!c.include_credentials());
        }
    }
    if mode == RequestMode::Cors
        && let (Some(last), Some(headers)) = (calls.last(), final_headers)
        && last.cors_tainting
    {
        let allow: Vec<&str> = headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("access-control-allow-origin"))
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(allow.len(), 1, "passed without exactly one ACAO");
        let own = last.origin_header().unwrap_or_default();
        if credentials == CredentialsMode::Include {
            assert_eq!(allow[0].trim_matches([' ', '\t']), own);
        } else {
            assert!(
                allow[0].trim_matches([' ', '\t']) == "*"
                    || allow[0].trim_matches([' ', '\t']) == own
            );
        }
    }
}

/// URL parsing, URL policy, origins and referrers. Input: destination, initiator kind, the
/// document URL, the target URL and a relative reference to resolve against the document.
///
/// Invariants (for every destination, `Font` included): a URL that does not reparse to itself is
/// always blocked (`NonCanonicalUrl` unless an earlier scheme or port check refused it);
/// unsupported schemes and bad ports are never allowed; `file:` is never allowed or upgraded
/// for a document that is not `file:`; a page-initiated `data:` navigation is blocked; on an
/// `https` document a non-trustworthy `http` URL is never `Allow` for a subresource (an image
/// is upgraded to the same URL on `https`, a stylesheet or font is blocked); tuple origins are
/// the `http(s)` ones and survive a serialization round trip, opaque origins equal only
/// themselves; a `Referer` has no credentials or fragment, goes only `http(s)` to `http(s)`,
/// never downgrades and is origin-only across origins.
pub fn fuzz_url_policy(data: &[u8]) {
    let mut r = Reader::new(data);
    let destination = DESTINATIONS[r.below(DESTINATIONS.len())];
    let init_kind = r.u8();
    let doc = Url::parse(&r.string()).ok();
    let target_text = r.string();
    let relative = r.string();
    let target = Url::parse(&target_text)
        .ok()
        .or_else(|| doc.as_ref().and_then(|d| lode_net::join_url(d, &relative)));
    let Some(target) = target else { return };

    let initiator = initiator_of(init_kind, &doc);
    let verdict = check_request(&target, destination, initiator);
    if !lode_net::policy::is_canonical(&target) {
        assert!(
            matches!(
                verdict,
                Verdict::Block(
                    BlockReason::NonCanonicalUrl
                        | BlockReason::UnsupportedScheme
                        | BlockReason::BadPort
                )
            ),
            "non-canonical {target} got {verdict:?}"
        );
        return;
    }
    let scheme = target.scheme();
    let doc_scheme = match initiator {
        Initiator::Document(d) => Some(d.scheme()),
        _ => None,
    };

    if !matches!(scheme, "http" | "https" | "file" | "data" | "about") {
        assert_eq!(verdict, Verdict::Block(BlockReason::UnsupportedScheme));
    }
    if lode_net::policy::has_bad_port(&target) {
        assert!(matches!(verdict, Verdict::Block(_)), "bad port {target}");
    }
    if scheme == "file" && doc_scheme.is_some_and(|s| s != "file") {
        assert!(
            matches!(verdict, Verdict::Block(_)),
            "file: from {doc_scheme:?}"
        );
    }
    if scheme == "data" && destination == Destination::Document && doc_scheme.is_some() {
        assert!(matches!(verdict, Verdict::Block(_)), "data: navigation");
    }
    if doc_scheme == Some("https")
        && scheme == "http"
        && destination != Destination::Document
        && !is_trustworthy(&target)
    {
        match (&verdict, destination) {
            (Verdict::Upgrade(u), Destination::Image) => {
                assert_eq!(u.scheme(), "https");
                // Same host, path, query, fragment and credentials, and the same port:
                assert_eq!(u.host_str(), target.host_str());
                // An explicit port is kept; the default 80 becomes the default 443 (and `:443`
                // is the default of `https`, which the serialization elides).
                let wanted = target.port().filter(|p| *p != 443);
                assert_eq!(u.port(), wanted);
                assert_eq!(
                    (
                        u.path(),
                        u.query(),
                        u.fragment(),
                        u.username(),
                        u.password()
                    ),
                    (
                        target.path(),
                        target.query(),
                        target.fragment(),
                        target.username(),
                        target.password()
                    ),
                    "upgrade changed more than the scheme"
                );
            }
            (Verdict::Block(_), _) => {}
            other => panic!("mixed content passed: {other:?} for {target}"),
        }
    }
    if let Verdict::Upgrade(u) = &verdict {
        assert_eq!((scheme, u.scheme()), ("http", "https"));
    }

    // Origins and sites.
    let origin = Origin::of(&target);
    // A `blob:` URL takes the origin of the URL inside it; it is blocked by policy anyway.
    if scheme != "blob" {
        assert_eq!(
            origin.is_opaque(),
            !matches!(scheme, "http" | "https" | "ws" | "wss" | "ftp")
        );
    }
    assert!(origin.same_origin(&origin.clone()));
    assert_eq!(Site::of(&target).is_opaque(), origin.is_opaque());
    if origin.is_opaque() {
        assert!(origin != Origin::of(&target) && origin != Origin::opaque());
        assert_eq!(origin.ascii_serialization(), "null");
    } else {
        assert_eq!(origin, Origin::of(&target));
        let back = Url::parse(&origin.ascii_serialization()).expect("origin reparses");
        assert_eq!(Origin::of(&back), origin, "origin round trip");
    }

    // Referrer.
    if let Some(d) = &doc
        && let Some(rf) = lode_net::referrer::referrer_for(d, &target)
    {
        assert!(matches!(d.scheme(), "http" | "https") && matches!(scheme, "http" | "https"));
        assert!(rf.username().is_empty() && rf.password().is_none() && rf.fragment().is_none());
        if d.scheme() == "https" {
            assert!(
                scheme == "https" || is_trustworthy(&target),
                "downgrade referrer"
            );
        }
        if Origin::of(d) != Origin::of(&target) {
            assert!(
                rf.path() == "/" && rf.query().is_none(),
                "cross-origin referrer {rf}"
            );
        }
    }
}
