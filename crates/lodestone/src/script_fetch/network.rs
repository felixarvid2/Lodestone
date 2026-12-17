//! CORS, CSP, embedder policy and response filtering for Fetch. The
//! redirect driver owns redirect limits, referrer policy and origin taint.

use std::{sync::Arc, time::Instant};

use lode_js::dom::fetch::{Failure, Request, Response};
use lode_net::{
    BlockReason, CancelToken, CredentialsMode, Csp, Destination, FetchError, FetchRequest,
    FetchResponse, Fetcher, Initiator, Method, Origin, ReferrerPolicy, RequestMode, Url, cors,
    redirect::{FetchLimits, FinalResponse, HopDecision, PolicyContext, fetch_with_redirects},
    timing::ResourceTiming,
};

use super::{MAX_RESPONSE_BYTES, headers, method};
use crate::{ResourceDecision, ResourcePolicy, ResourceRequest};

pub(crate) fn valid_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= lode_js::dom::navigation::MAX_URL_BYTES
}

pub(super) fn build(
    input: Request,
    top_level: &Url,
    origin: Origin,
    policy: ReferrerPolicy,
) -> Result<FetchRequest, Failure> {
    let mut req = FetchRequest::new(input.url, Destination::Connect);
    req.url.set_fragment(None);
    req.mode = match input.mode.as_str() {
        "cors" => RequestMode::Cors,
        "same-origin" => RequestMode::SameOrigin,
        "no-cors" => RequestMode::NoCors,
        _ => return Err(Failure::Network),
    };
    req.credentials = match input.credentials.as_str() {
        "include" => CredentialsMode::Include,
        "same-origin" => CredentialsMode::SameOrigin,
        "omit" => CredentialsMode::Omit,
        _ => return Err(Failure::Network),
    };
    req.method = method(&input.method)?;
    req.initiator = Some(origin);
    req.top_level_url = Some(top_level.clone());
    req.referrer_policy = policy;
    req.body = input.body;
    for (name, value) in input.headers {
        if name == "content-type" {
            req.content_type = Some(value)
        } else {
            req.headers.push((name, value))
        }
    }
    if req.mode == RequestMode::NoCors && !headers::unsafe_names(&req).is_empty() {
        return Err(Failure::Network);
    }
    Ok(req)
}

#[derive(Clone)]
pub(super) struct Client {
    pub(super) reports: crate::csp::Reports,
    pub origin: Origin,
    pub fetcher: Arc<dyn Fetcher>,
    pub policy: Option<Arc<dyn ResourcePolicy>>,
    /// The page's URL for a frame's requests (see `ScriptNet::top_level`).
    pub top_level: Option<Url>,
}

impl Client {
    fn allowed(
        &self,
        source: &Url,
        csp: &Csp,
        mode: RequestMode,
        url: &Url,
        redirected: bool,
    ) -> bool {
        valid_url(url)
            && self.reports.observe(
                Destination::Connect,
                url,
                source,
                redirected,
                csp.allows_url(Destination::Connect, url, source, redirected),
                || csp.refused_url(Destination::Connect, url, source, redirected),
            )
            && self.policy.as_ref().is_none_or(|policy| {
                policy.resource_request(&ResourceRequest {
                    destination: Destination::Connect,
                    url: url.clone(),
                    document_url: source.clone(),
                    initiator: self.origin.clone(),
                    redirected,
                    mode,
                }) == ResourceDecision::Allow
            })
    }

    pub(super) fn fetch(
        &self,
        req: FetchRequest,
        source: &Url,
        csp: &Csp,
        cancel: &CancelToken,
    ) -> Result<(Response, lode_js::dom::ResourceTiming), Failure> {
        let name = req.url.clone();
        let (mut response, body, mut timing) = self
            .open(req, source, csp, cancel)
            .map_err(|_| Failure::Network)?;
        if let Some(mut body) = body {
            response.body = body.read_body().map_err(|_| Failure::Network)?;
            timing = body.timing().clone();
        }
        // Filtered by the TAO result of every hop, including an opaque response's.
        Ok((response, crate::net::timing_record(&name, "fetch", &timing)))
    }

    /// The one HTTP entry for both delivery modes. No body leaves this
    /// function until the redirect driver checked every hop (including CORS)
    /// and the final status, header budget and response visibility are known.
    pub(super) fn open(
        &self,
        req: FetchRequest,
        source: &Url,
        csp: &Csp,
        cancel: &CancelToken,
    ) -> Result<(Response, Option<FinalResponse>, ResourceTiming), FetchError> {
        let mode = req.mode;
        let include = req.credentials == CredentialsMode::Include;
        let head = req.method == Method::Head;
        if !self.allowed(source, csp, mode, &req.url, false) {
            return Err(FetchError::Blocked(BlockReason::Embedder));
        }
        let mut policy = PolicyContext::new(Initiator::Document(source));
        policy.referrer_source = Some(source);
        let limits = FetchLimits::new(MAX_RESPONSE_BYTES, cancel.clone());
        let transport = Preflight {
            fetcher: &*self.fetcher,
            deadline: Instant::now() + limits.timeout,
        };
        let mut result = fetch_with_redirects(
            &transport,
            req,
            policy,
            &mut |hop| {
                if self.allowed(source, csp, mode, hop.to, true) {
                    HopDecision::Follow
                } else {
                    HopDecision::Deny
                }
            },
            &limits,
        )?;
        let timing = result.timing().clone();
        let cross = result
            .chain
            .iter()
            .chain(std::iter::once(&result.url))
            .any(|url| Origin::of(url) != self.origin);
        if cross && mode == RequestMode::NoCors {
            // Do not expose redirects, headers, status or bytes of an opaque response.
            return Ok((
                Response {
                    url: String::new(),
                    status: 0,
                    kind: "opaque",
                    redirected: false,
                    headers: vec![],
                    body: vec![],
                },
                None,
                timing,
            ));
        }
        let status = result.response.status;
        if !(200..=599).contains(&status) {
            return Err(FetchError::Blocked(BlockReason::Embedder));
        }
        let headers = headers::visible(&result.response.headers, cross, include)
            .map_err(|_| FetchError::Blocked(BlockReason::Embedder))?;
        result.url.set_fragment(None);
        let response = Response {
            kind: if cross { "cors" } else { "basic" },
            status,
            headers,
            body: vec![],
            redirected: result.redirected(),
            url: result.url.to_string(),
        };
        let has_body = !head && !matches!(status, 204 | 205 | 304);
        Ok((response, has_body.then_some(result), timing))
    }
}

/// Runs inside the redirect loop, after that hop passed URL, embedder and
/// CSP checks. A preflight never follows redirects and never sends cookies.
struct Preflight<'a> {
    fetcher: &'a dyn Fetcher,
    deadline: Instant,
}

impl Fetcher for Preflight<'_> {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.cors_tainting {
            let names = headers::unsafe_names(req);
            if !headers::safe_method(req.method) || !names.is_empty() {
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
                if !(200..300).contains(&response.status)
                    || !headers::grant(req, &names, &response.headers)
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
