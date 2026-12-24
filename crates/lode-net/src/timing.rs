//! Resource Timing data of one fetch: the Fetch "TAO check" over every hop and the phase
//! times and byte counts the redirect driver measures.
//!
//! The redirect driver ([`crate::redirect::fetch_with_redirects`]) runs the TAO check on every
//! response it receives, redirect responses included. One failure sets a sticky flag (Fetch
//! "timing allow failed flag"), so a later hop cannot restore access: a chain same-origin →
//! cross-origin without `Timing-Allow-Origin` → same-origin with `Timing-Allow-Origin: *` stays
//! opaque. The request origin is serialized as `null` once the URL list is redirect-tainted
//! (Fetch "serializing a request origin"), so after same → cross → same only `*` or `null`
//! passes on the last hop.
//!
//! The only way to read the data is [`ResourceTiming::report`], which applies the Fetch "fetch
//! response handover" filter. A failed check gives an opaque report: start and end times only,
//! no phase times, no sizes, and status 0 for an opaque response.
//!
//! What is measured (with [`Instant`], on the thread that runs the driver):
//! - start: before the first request; the post-redirect start: when the last redirect was
//!   followed (equal to the start without redirects);
//! - request start: just before the transport is called for the final hop; response start:
//!   when the transport returned the final status and headers; end: when the body was read.
//!
//! The [`crate::Fetcher`] interface does not report DNS, connection or TLS phases (the built-in
//! `HttpFetcher` cannot read them from its HTTP client). They are inside the interval from
//! request start to response start. The report gives them the value Fetch's "clamp and coarsen
//! connection timing info" gives a reused connection: the post-redirect start time.

use std::time::Instant;

use url::Url;

use crate::origin::Origin;
use crate::request::{CacheState, RequestMode};

/// The `Timing-Allow-Origin` values of `headers` (Fetch "get, decode, and split").
fn allow_values(headers: &[(String, String)]) -> impl Iterator<Item = String> {
    let joined = headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case("timing-allow-origin"))
        .map(|(_, v)| v.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    get_decode_split(&joined).into_iter()
}

/// Fetch's "get, decode, and split" of a combined header value: commas inside an HTTP quoted
/// string do not split, and the quotes (and backslash escapes) are removed from the value, so
/// `"x,*,y"` is one value that matches nothing.
fn get_decode_split(input: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut value = String::new();
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                // A quoted string, to its closing quote or the end of the input.
                value.push('"');
                while let Some(q) = chars.next() {
                    match q {
                        '\\' => {
                            if let Some(e) = chars.next() {
                                value.push(e);
                            }
                        }
                        '"' => break,
                        q => value.push(q),
                    }
                }
                value.push('"');
            }
            ',' => values.push(std::mem::take(&mut value)),
            c => value.push(c),
        }
    }
    values.push(value);
    values
        .into_iter()
        .map(|v| v.trim_matches([' ', '\t']).to_owned())
        .collect()
}

/// How a response may be read (Fetch "response tainting").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tainting {
    /// Every URL had the request origin.
    Basic,
    /// A `cors` request reached another origin and passed the CORS check.
    Cors,
    /// A `no-cors` (or navigation) request reached another origin: nothing is readable.
    Opaque,
}

/// The TAO state of a request as it goes through redirects. Owned by the redirect driver.
#[derive(Clone, Debug)]
pub(crate) struct TaoState {
    origin: Option<Origin>,
    mode: RequestMode,
    /// The URL before the current one.
    last: Option<Url>,
    /// Fetch "redirect-taint" is not `same-origin`.
    tainted: bool,
    /// Some URL had another origin than the request (response tainting is not `basic`).
    cross: bool,
    failed: bool,
}

impl TaoState {
    pub(crate) fn new(origin: Option<Origin>, mode: RequestMode) -> TaoState {
        TaoState {
            origin,
            mode,
            last: None,
            tainted: false,
            cross: false,
            failed: false,
        }
    }

    fn same_as_request(&self, url: &Url) -> bool {
        self.origin.as_ref().is_some_and(|o| *o == Origin::of(url))
    }

    /// The request is now for `url` (the first URL, or a redirect target).
    pub(crate) fn visit(&mut self, url: &Url) {
        if let Some(last) = &self.last
            && Origin::of(url) != Origin::of(last)
            && !self.same_as_request(last)
        {
            self.tainted = true;
        }
        // Fetch main fetch: a navigation keeps `basic` tainting.
        if !self.same_as_request(url) && self.mode != RequestMode::Navigate {
            self.cross = true;
        }
        self.last = Some(url.clone());
    }

    /// Fetch "TAO check" for a response of the current URL; a failure is sticky.
    pub(crate) fn check(&mut self, headers: &[(String, String)]) {
        if self.failed {
            return;
        }
        // Fetch "serializing a request origin". A request without one (the embedder's own)
        // matches only `*`.
        let serialized = self.origin.as_ref().map(|o| {
            if self.tainted {
                "null".to_owned()
            } else {
                o.ascii_serialization()
            }
        });
        let pass = if allow_values(headers)
            .any(|v| v == "*" || Some(v.as_str()) == serialized.as_deref())
        {
            true
        } else if self.mode == RequestMode::Navigate
            && self.last.as_ref().is_some_and(|u| !self.same_as_request(u))
        {
            false
        } else {
            self.tainting() == Tainting::Basic
        };
        self.failed = !pass;
    }

    pub(crate) fn passed(&self) -> bool {
        !self.failed
    }

    pub(crate) fn tainting(&self) -> Tainting {
        match (self.cross, self.mode) {
            (false, _) => Tainting::Basic,
            (true, RequestMode::Cors) => Tainting::Cors,
            (true, _) => Tainting::Opaque,
        }
    }
}

/// The phase times and byte counts of one fetch, with its verified TAO result. Read it through
/// [`ResourceTiming::report`].
#[derive(Clone, Debug)]
pub struct ResourceTiming {
    pub(crate) start: Instant,
    pub(crate) redirected: bool,
    pub(crate) post_redirect_start: Instant,
    pub(crate) request_start: Instant,
    pub(crate) response_start: Instant,
    pub(crate) end: Option<Instant>,
    pub(crate) allowed: bool,
    pub(crate) tainting: Tainting,
    pub(crate) status: u16,
    pub(crate) secure: bool,
    pub(crate) cache: CacheState,
    pub(crate) encoded: u64,
    pub(crate) decoded: u64,
}

/// Phase times a page may see after a passed TAO check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TimingPhases {
    /// `redirectStart` and `redirectEnd`, when a redirect was followed.
    pub redirect: Option<(Instant, Instant)>,
    /// `fetchStart`: the post-redirect start. `domainLookupStart`/`End` and
    /// `connectStart`/`End` have this value too (not measured, see the module docs).
    pub fetch_start: Instant,
    /// `requestStart`.
    pub request_start: Instant,
    /// `responseStart` (and `finalResponseHeadersStart`; no interim response is reported).
    pub response_start: Instant,
    /// The final URL is `https`: `secureConnectionStart` is the connect start, else 0.
    pub secure: bool,
}

/// The filtered Resource Timing values of one fetch (Fetch "fetch response handover").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TimingReport {
    /// `startTime`.
    pub start: Instant,
    /// `responseEnd`.
    pub end: Instant,
    /// `None` after a failed TAO check on any hop (Fetch "opaque timing info").
    pub phases: Option<TimingPhases>,
    /// `responseStatus`: 0 for an opaque response.
    pub status: u16,
    /// `transferSize`, `encodedBodySize`, `decodedBodySize`.
    pub transfer_size: u64,
    pub encoded_body_size: u64,
    pub decoded_body_size: u64,
}

/// Resource Timing's stand-in for the header bytes of a response from the network or a
/// validation (`transferSize`).
pub const HEADER_ALLOWANCE: u64 = 300;

impl ResourceTiming {
    /// Records the end of the body: `decoded` bytes were read, at `at`.
    pub(crate) fn finish(&mut self, decoded: u64, encoded: Option<u64>, at: Instant) {
        self.decoded = decoded;
        self.encoded = encoded.unwrap_or(decoded);
        self.end = Some(at);
    }

    /// Whether the TAO check passed on every hop.
    pub fn timing_allow_passed(&self) -> bool {
        self.allowed
    }

    /// What the page may see of the fetch of its own document (Navigation Timing). The timing
    /// allow check says only whether the redirects before it can be seen.
    pub fn navigation_report(&self, now: Instant) -> TimingReport {
        let own = ResourceTiming {
            allowed: true,
            tainting: Tainting::Basic,
            redirected: self.redirected && self.allowed,
            ..self.clone()
        };
        own.report(now)
    }

    /// What the page may see. A body that was never read ends at `now`.
    ///
    /// Sizes are exposed only after a passed TAO check and for a response that is not opaque:
    /// an opaque response has an empty body info in Fetch, and a failed check keeps the sizes
    /// zero here too (stricter than Fetch for a CORS response, which only hides the times).
    pub fn report(&self, now: Instant) -> TimingReport {
        let end = self.end.unwrap_or(now).max(self.start);
        let readable = self.tainting != Tainting::Opaque;
        let status = if readable { self.status } else { 0 };
        if !self.allowed {
            return TimingReport {
                start: self.start,
                end,
                phases: None,
                status,
                transfer_size: 0,
                encoded_body_size: 0,
                decoded_body_size: 0,
            };
        }
        let (encoded, decoded) = if readable {
            (self.encoded, self.decoded)
        } else {
            (0, 0)
        };
        let transfer_size = match self.cache {
            CacheState::Local => 0,
            CacheState::Validated => HEADER_ALLOWANCE,
            CacheState::Network => encoded + HEADER_ALLOWANCE,
        };
        TimingReport {
            start: self.start,
            end,
            phases: Some(TimingPhases {
                redirect: self
                    .redirected
                    .then_some((self.start, self.post_redirect_start)),
                fetch_start: self.post_redirect_start,
                request_start: self.request_start,
                response_start: self.response_start,
                secure: self.secure,
            }),
            status,
            transfer_size,
            encoded_body_size: encoded,
            decoded_body_size: decoded,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn h(v: &[&str]) -> Vec<(String, String)> {
        v.iter()
            .map(|v| ("Timing-Allow-Origin".to_owned(), (*v).to_owned()))
            .collect()
    }

    fn chain(mode: RequestMode, hops: &[(&str, &[&str])]) -> TaoState {
        let mut t = TaoState::new(Some(Origin::of(&u("https://a.test/"))), mode);
        for (url, tao) in hops {
            t.visit(&u(url));
            t.check(&h(tao));
        }
        t
    }

    #[test]
    fn same_origin_passes_without_a_header() {
        let t = chain(RequestMode::NoCors, &[("https://a.test/x", &[])]);
        assert!(t.passed());
        assert_eq!(t.tainting(), Tainting::Basic);
    }

    #[test]
    fn a_cross_origin_hop_without_the_header_fails_for_good() {
        let t = chain(
            RequestMode::NoCors,
            &[
                ("https://a.test/1", &[]),
                ("https://b.test/2", &[]),
                ("https://a.test/3", &["*"]),
            ],
        );
        assert!(!t.passed());
        assert_eq!(t.tainting(), Tainting::Opaque);
    }

    #[test]
    fn values_are_split_and_matched_exactly() {
        for (tao, pass) in [
            (&["*"][..], true),
            (&["https://c.test, https://a.test"][..], true),
            (&["https://c.test", "https://a.test"][..], true),
            (&["https://a.test/"][..], false),
            (&["HTTPS://A.TEST"][..], false),
            (&["null"][..], false),
            (&[][..], false),
            // A comma inside a quoted string does not split (Fetch "get, decode, and split").
            (&["\"x,*,y\""][..], false),
            (&["\"https://c.test,\" , *"][..], true),
            (&["\"a\\\",*"][..], false),
        ] {
            let t = chain(RequestMode::Cors, &[("https://b.test/x", tao)]);
            assert_eq!(t.passed(), pass, "{tao:?}");
        }
    }

    #[test]
    fn a_redirect_back_from_another_origin_serializes_the_origin_as_null() {
        let hops = |last: &'static [&'static str]| {
            chain(
                RequestMode::NoCors,
                &[
                    ("https://a.test/1", &[]),
                    ("https://b.test/2", &["https://a.test"]),
                    ("https://a.test/3", last),
                ],
            )
        };
        assert!(!hops(&["https://a.test"]).passed());
        assert!(hops(&["null"]).passed());
        assert!(hops(&["*"]).passed());
    }

    #[test]
    fn no_request_origin_passes_only_with_a_wildcard() {
        let mut t = TaoState::new(None, RequestMode::NoCors);
        t.visit(&u("https://a.test/"));
        t.check(&h(&["null"]));
        assert!(!t.passed());
        let mut t = TaoState::new(None, RequestMode::NoCors);
        t.visit(&u("https://a.test/"));
        t.check(&h(&["*"]));
        assert!(t.passed());
    }

    #[test]
    fn an_opaque_report_keeps_only_start_and_end() {
        let start = Instant::now();
        let mut r = ResourceTiming {
            start,
            redirected: true,
            post_redirect_start: start,
            request_start: start,
            response_start: start,
            end: None,
            allowed: false,
            tainting: Tainting::Cors,
            status: 200,
            secure: true,
            cache: CacheState::Network,
            encoded: 0,
            decoded: 0,
        };
        r.finish(10, Some(4), start);
        let rep = r.report(start);
        assert_eq!(rep.phases, None);
        assert_eq!(
            (
                rep.transfer_size,
                rep.encoded_body_size,
                rep.decoded_body_size
            ),
            (0, 0, 0)
        );
        assert_eq!(rep.status, 200);
        r.allowed = true;
        let rep = r.report(start);
        assert_eq!(
            (
                rep.transfer_size,
                rep.encoded_body_size,
                rep.decoded_body_size
            ),
            (304, 4, 10)
        );
        r.tainting = Tainting::Opaque;
        let rep = r.report(start);
        assert!(rep.phases.is_some());
        assert_eq!((rep.status, rep.encoded_body_size), (0, 0));
        r.cache = CacheState::Local;
        r.tainting = Tainting::Basic;
        assert_eq!(r.report(start).transfer_size, 0);
    }
}
