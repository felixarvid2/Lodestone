//! The redirect driver (M3.3): follows 301/302/303/307/308 with URL policy re-run on every hop.
//!
//! The [`Fetcher`] never follows redirects; this driver does, so a redirect to `file:`, to a bad
//! port or to mixed content is caught by the same code as a direct request. Per hop it
//! 1. resolves `Location` against the current URL (a missing, empty or unparsable `Location` is
//!    [`FetchError::BadRedirect`]; the Fetch Standard would hand the 3xx back as is, but the
//!    engine has no use for a redirect status without a target),
//! 2. carries the fragment of the previous URL over if `Location` has none (Fetch Standard),
//! 3. refuses non-`http(s)` targets (Fetch: a redirect may only lead to `http` or `https`; a
//!    redirect to `file:` is [`BlockReason::FileAccess`], whatever the initiator),
//! 4. runs [`check_request`] (scheme, bad ports, `file:`/`data:` gating, mixed content: an
//!    `Upgrade` verdict replaces the URL, a `Block` verdict fails the fetch),
//! 5. asks the embedder's hook, which can veto the hop ([`BlockReason::Embedder`]),
//! 6. recomputes `Referer` from the original referrer source under the request's
//!    `referrer_policy` ([`referrer_for_policy`]); a `Referrer-Policy` header on a redirect
//!    response replaces the policy for the following hops, and the source of those hops is then
//!    the referrer sent so far (so a redirect can tighten the referrer, never widen it).
//!
//! Method (Fetch Standard, "HTTP-redirect fetch"): after 301 or 302 a `POST` becomes `GET`, and
//! after 303 every method except `GET` does; the body and its `Content-Type` are dropped with
//! it. 307 and 308 keep method and body. A `POST` body larger than
//! [`limits::MAX_REQUEST_BODY_BYTES`] is refused before the first request
//! ([`FetchError::TooLarge`]).
//!
//! A hop to another origin drops an `Authorization` header, for the rest of the chain.
//!
//! Request modes ([`crate::cors`]): in `cors` mode a cross-origin response (redirect responses
//! included) must pass the CORS check, a redirect to a URL with credentials fails and a
//! cross-origin redirect taints the `Origin` header to `null`; in `same-origin` mode a
//! cross-origin URL or hop fails. All of it is decided here, so any [`Fetcher`] gets it.
//!
//! After [`FetchLimits::max_redirects`] followed hops the next redirect response is
//! [`FetchError::TooManyRedirects`]; this cap is also the loop detector.

use std::time::{Duration, Instant};

use url::Url;

use crate::policy::{BlockReason, Initiator, Verdict, check_request};
use crate::referrer::{ReferrerPolicy, referrer_for_policy};
use crate::request::{
    CancelToken, Destination, FetchError, FetchRequest, FetchResponse, Fetcher, Method,
};
use crate::sniff;
use crate::timing::{ResourceTiming, TaoState};
use crate::{cors, limits};

/// Who the request is for, from the engine's point of view.
#[derive(Clone, Copy, Debug)]
pub struct PolicyContext<'a> {
    /// Who causes the request (input of [`check_request`]).
    pub initiator: Initiator<'a>,
    /// The document whose `Referer` is computed per hop. `None` keeps the request's own
    /// `referrer` for the first request and tightens it (never widens) for later hops.
    pub referrer_source: Option<&'a Url>,
}

impl<'a> PolicyContext<'a> {
    pub fn new(initiator: Initiator<'a>) -> PolicyContext<'a> {
        PolicyContext {
            initiator,
            referrer_source: None,
        }
    }
}

/// Limits of one [`fetch_with_redirects`] call.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct FetchLimits {
    /// Redirect hops followed before [`FetchError::TooManyRedirects`].
    pub max_redirects: u32,
    /// The first redirect response is the final one (Fetch's redirect mode "manual"). It has
    /// passed every check of a response, its `Location` none: the caller must not show either.
    pub stop_at_redirect: bool,
    /// Body limit applied by [`FinalResponse::read_body`].
    pub max_body_bytes: u64,
    /// Total time for all hops and the body ([`FinalResponse::read_body`] uses the same deadline).
    pub timeout: Duration,
    /// Checked before every hop and every body chunk.
    pub cancel: CancelToken,
}

impl FetchLimits {
    /// The design defaults: 20 hops, 120 s, the given body limit.
    pub fn new(max_body_bytes: u64, cancel: CancelToken) -> FetchLimits {
        FetchLimits {
            max_redirects: limits::MAX_REDIRECTS,
            stop_at_redirect: false,
            max_body_bytes,
            timeout: limits::TOTAL_TIMEOUT,
            cancel,
        }
    }
}

/// One redirect hop, shown to the embedder hook before it is followed.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RedirectHop<'a> {
    /// The URL that answered with a redirect.
    pub from: &'a Url,
    /// The next URL, after fragment inheritance and a mixed-content upgrade.
    pub to: &'a Url,
    pub status: u16,
    /// 1 for the first redirect.
    pub hop: u32,
    pub destination: Destination,
}

/// The embedder's answer for a hop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HopDecision {
    Follow,
    /// Fails the fetch with [`BlockReason::Embedder`].
    Deny,
}

/// The embedder hook (stand-in for `ResourcePolicy::resource_request` and `navigation_request`).
pub type HopHook<'a> = dyn FnMut(&RedirectHop<'_>) -> HopDecision + 'a;

/// The final, non-redirect response with where it came from.
#[non_exhaustive]
pub struct FinalResponse {
    /// Referrer after applying the request and redirect policies on the final hop.
    pub referrer: Option<Url>,
    /// Status and headers are final; the body is not read yet.
    pub response: FetchResponse,
    /// The URL that produced `response`, with the inherited fragment.
    pub url: Url,
    /// The URLs requested before `url`, in order (the first is the original request URL, after
    /// a possible upgrade). Empty without redirects.
    pub chain: Vec<Url>,
    timing: ResourceTiming,
    max_body_bytes: u64,
    deadline: Instant,
    cancel: CancelToken,
}

impl std::fmt::Debug for FinalResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FinalResponse")
            .field("url", &self.url)
            .field("chain", &self.chain)
            .field("response", &self.response)
            .finish_non_exhaustive()
    }
}

impl FinalResponse {
    /// Whether any redirect was followed.
    pub fn redirected(&self) -> bool {
        !self.chain.is_empty()
    }

    /// The raw `Content-Type` header.
    pub fn content_type(&self) -> Option<&str> {
        self.response.header("content-type")
    }

    /// Whether `X-Content-Type-Options: nosniff` is set.
    pub fn nosniff(&self) -> bool {
        sniff::has_nosniff(&self.response.headers)
    }

    /// Check the declared size and remaining budget before announcing an
    /// incremental response. Reading still checks the actual bytes and time.
    pub fn check_body_budget(&self) -> Result<(), FetchError> {
        self.response.check_length(self.max_body_bytes)?;
        if self.cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        if Instant::now() >= self.deadline {
            return Err(FetchError::TimedOut);
        }
        Ok(())
    }

    /// Consume the final response incrementally, with the same Content-Length,
    /// actual byte, cancellation and deadline checks as [`Self::read_body`].
    /// Only call this after the final response passes caller-specific checks.
    pub fn read_body_chunks(
        mut self,
        visit: impl FnMut(&[u8]) -> Result<(), FetchError>,
    ) -> Result<(), FetchError> {
        self.check_body_budget()?;
        crate::body::read_chunks(
            &mut self.response.body,
            self.max_body_bytes,
            self.deadline,
            &self.cancel,
            visit,
        )
    }

    /// Reads the body under the limits of the fetch (size, remaining time, cancel token), and
    /// records its end and sizes in [`FinalResponse::timing`].
    pub fn read_body(&mut self) -> Result<Vec<u8>, FetchError> {
        self.read_body_watched(|_| ())
    }

    /// [`FinalResponse::read_body`], which shows `watch` all that is there each time more
    /// arrives. The body can still fail after that.
    pub fn read_body_watched(
        &mut self,
        mut watch: impl FnMut(&[u8]),
    ) -> Result<Vec<u8>, FetchError> {
        self.response.check_length(self.max_body_bytes)?;
        let mut body = Vec::new();
        crate::body::read_chunks(
            &mut self.response.body,
            self.max_body_bytes,
            self.deadline,
            &self.cancel,
            |chunk| {
                body.extend_from_slice(chunk);
                watch(&body);
                Ok(())
            },
        )?;
        self.timing.finish(
            body.len() as u64,
            self.response.transfer.encoded_bytes(),
            Instant::now(),
        );
        Ok(body)
    }

    /// The Resource Timing data of this fetch, with the TAO result of every hop (see
    /// [`crate::timing`]). The end and sizes are known after [`FinalResponse::read_body`].
    pub fn timing(&self) -> &ResourceTiming {
        &self.timing
    }
}

/// Reads the short body of a redirect to its end: its connection can then take the next request,
/// often the very one that it leads to. A body without a length may go on for as long as the
/// server works on something, so its connection is given up.
fn finish(mut response: FetchResponse, deadline: Instant, cancel: &CancelToken) {
    let short = response
        .header("content-length")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .is_some_and(|n| n <= limits::MAX_REDIRECT_BODY_BYTES);
    if short {
        // How it ends does not matter.
        let _ = response.read_limited(limits::MAX_REDIRECT_BODY_BYTES, deadline, cancel);
    }
}

/// Whether a response of this status is a redirect.
pub fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

/// Applies the URL policy verdict: the URL to use, or the error.
fn apply_policy(
    url: Url,
    destination: Destination,
    initiator: Initiator<'_>,
) -> Result<Url, FetchError> {
    match check_request(&url, destination, initiator) {
        Verdict::Allow => Ok(url),
        Verdict::Upgrade(upgraded) => Ok(upgraded),
        Verdict::Block(reason) => Err(FetchError::Blocked(reason)),
    }
}

/// Fetches `request`, following redirects. See the module docs for the per-hop checks.
///
/// URL policy also runs on the first URL (an `Upgrade` verdict replaces it); the hook runs for
/// redirect hops only, because the first request is the embedder's own decision.
pub fn fetch_with_redirects(
    fetcher: &dyn Fetcher,
    request: FetchRequest,
    policy_ctx: PolicyContext<'_>,
    hooks: &mut HopHook<'_>,
    limits: &FetchLimits,
) -> Result<FinalResponse, FetchError> {
    let start = Instant::now();
    let deadline = start + limits.timeout;
    let destination = request.destination;
    let mut referrer_source = policy_ctx
        .referrer_source
        .or(request.referrer.as_ref())
        .cloned();
    let mut policy: ReferrerPolicy = request.referrer_policy;
    let mut req = request;
    let mut chain: Vec<Url> = Vec::new();

    req.url = apply_policy(req.url.clone(), destination, policy_ctx.initiator)?;
    req.tainted_origin = false;
    req.cors_tainting = false;
    cors::prepare(&mut req).map_err(FetchError::Cors)?;
    let mut tao = TaoState::new(req.initiator.clone(), req.mode);
    tao.visit(&req.url);
    let mut post_redirect_start = start;
    if let Some(src) = policy_ctx.referrer_source {
        req.referrer = referrer_for_policy(src, &req.url, policy);
    }

    if req
        .body
        .as_ref()
        .is_some_and(|b| b.len() > limits::MAX_REQUEST_BODY_BYTES)
    {
        return Err(FetchError::TooLarge {
            limit: limits::MAX_REQUEST_BODY_BYTES as u64,
        });
    }

    let mut hops: u32 = 0;
    loop {
        if limits.cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(FetchError::TimedOut);
        }
        let request_start = Instant::now();
        let response = fetcher.fetch(&req, &limits.cancel)?;
        let response_start = Instant::now();
        if req.cors_tainting {
            cors::check_response(&req, &response.headers).map_err(FetchError::Cors)?;
        }
        // Every response, redirects included: one failure hides the timings for good.
        tao.check(&response.headers);
        if limits.stop_at_redirect || !is_redirect_status(response.status) {
            let timing = ResourceTiming {
                start,
                redirected: !chain.is_empty(),
                post_redirect_start,
                request_start,
                response_start,
                end: None,
                allowed: tao.passed(),
                tainting: tao.tainting(),
                status: response.status,
                secure: req.url.scheme() == "https",
                cache: response.transfer.cache,
                encoded: 0,
                decoded: 0,
            };
            return Ok(FinalResponse {
                timing,
                response,
                url: req.url,
                referrer: req.referrer,
                chain,
                max_body_bytes: limits.max_body_bytes,
                deadline,
                cancel: limits.cancel.clone(),
            });
        }
        let status = response.status;
        let redirect_policy = response
            .header("referrer-policy")
            .map(ReferrerPolicy::parse_header)
            .filter(|p| *p != ReferrerPolicy::Default);
        let location = response
            .header("location")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        finish(response, deadline, &limits.cancel);
        let Some(location) = location else {
            return Err(FetchError::BadRedirect(format!(
                "status {status} without a Location header"
            )));
        };
        if hops >= limits.max_redirects {
            return Err(FetchError::TooManyRedirects);
        }
        let mut next = crate::join_url(&req.url, &location)
            .ok_or_else(|| FetchError::BadRedirect(format!("unparsable Location {location:?}")))?;
        if next.fragment().is_none() {
            next.set_fragment(req.url.fragment());
        }
        // Fetch: a redirect can only lead to http(s). `file:` gets its own reason.
        match next.scheme() {
            "http" | "https" => {}
            "file" => return Err(FetchError::Blocked(BlockReason::FileAccess)),
            _ => return Err(FetchError::Blocked(BlockReason::UnsupportedScheme)),
        }
        let next = apply_policy(next, destination, policy_ctx.initiator)?;
        if next.origin() != req.url.origin() {
            // Fetch: what a page's script says to one server is not for the next, not even when
            // the chain comes back.
            req.headers
                .retain(|(name, _)| !name.eq_ignore_ascii_case("authorization"));
        }
        cors::redirect(&mut req, &next).map_err(FetchError::Cors)?;
        hops += 1;
        if (matches!(status, 301 | 302) && req.method == Method::Post)
            || (status == 303 && !matches!(req.method, Method::Get | Method::Head))
        {
            req.method = Method::Get;
            req.body = None;
            req.content_type = None;
            req.headers.retain(|(name, _)| {
                !matches!(
                    name.to_ascii_lowercase().as_str(),
                    "content-type" | "content-language" | "content-location" | "content-encoding"
                )
            });
        }
        let hop = RedirectHop {
            from: &req.url,
            to: &next,
            status,
            hop: hops,
            destination,
        };
        if hooks(&hop) == HopDecision::Deny {
            return Err(FetchError::Blocked(BlockReason::Embedder));
        }
        if let Some(p) = redirect_policy {
            // Fetch: the redirect response's policy replaces the request's. The new policy
            // applies to the referrer sent so far, not to the original source (no widening).
            policy = p;
            referrer_source = req.referrer.clone();
        }
        req.referrer = referrer_source
            .as_ref()
            .and_then(|src| referrer_for_policy(src, &next, policy));
        req.referrer_policy = policy;
        tao.visit(&next);
        chain.push(std::mem::replace(&mut req.url, next));
        cors::prepare(&mut req).map_err(FetchError::Cors)?;
        post_redirect_start = Instant::now();
    }
}
