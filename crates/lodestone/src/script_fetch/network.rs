//! CORS, CSP, embedder policy and response filtering for Fetch. The
//! redirect driver owns redirect limits, referrer policy and origin taint.

use std::{
    io::Read,
    sync::{Arc, mpsc::Sender},
    time::{Duration, Instant},
};

use lode_js::dom::fetch::{
    Failure, FetchProgress, Progress, RedirectMode, Request, Response, WorkerScript,
};
use lode_net::{
    BlockReason, CancelToken, CredentialsMode, Csp, Destination, FetchError, FetchRequest, Fetcher,
    Initiator, Method, Origin, ReferrerPolicy, RequestMode, Url,
    preflight::Preflight,
    redirect::{
        FetchLimits, FinalResponse, HopDecision, PolicyContext, fetch_with_redirects,
        is_redirect_status,
    },
    timing::ResourceTiming,
};

use super::{MAX_RESPONSE_BYTES, Task, headers, method};
use crate::{ResourceDecision, ResourcePolicy, ResourceRequest, net::WakeHub};

/// Least time between two body progress notifications of one request (XHR's "roughly 50ms").
pub(super) const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);
/// Most body progress notifications of one request, whatever its size and pacing.
pub(super) const MAX_BODY_NOTICES: u32 = 64;

/// Sends the progress notifications of one request through the completion channel, so none
/// can arrive after its completion, and none once it is cancelled.
#[derive(Clone)]
pub(super) struct Notifier {
    pub(super) id: u64,
    pub(super) tx: Sender<Task>,
    pub(super) hub: Arc<WakeHub>,
    pub(super) cancel: CancelToken,
}

impl Notifier {
    fn send(&self, event: Progress) {
        if !self.cancel.is_cancelled()
            && self
                .tx
                .send(Task::Progress(FetchProgress { id: self.id, event }))
                .is_ok()
        {
            self.hub.wake()
        }
    }
}

/// Counts the body bytes the limited reader takes and reports, throttled and capped, the bytes
/// received before the latest chunk: never the final count, which the completion carries.
struct Counted {
    inner: Box<dyn Read + Send>,
    notify: Notifier,
    loaded: u64,
    last: Option<Instant>,
    sent: u32,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            let before = self.loaded;
            self.loaded = self.loaded.saturating_add(n as u64);
            if before > 0
                && self.sent < MAX_BODY_NOTICES
                && self.last.is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL)
            {
                self.sent += 1;
                self.last = Some(Instant::now());
                self.notify.send(Progress::Body(before));
            }
        }
        Ok(n)
    }
}

/// Whether `content_type` names JavaScript.
pub(super) fn javascript(content_type: &str) -> bool {
    lode_net::sniff::mime_essence(content_type)
        .is_some_and(|s| crate::script::is_javascript_type(&s))
}

pub(crate) fn valid_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= lode_js::dom::navigation::MAX_URL_BYTES
}

pub(super) fn destination(script: Option<WorkerScript>) -> Destination {
    match script {
        None => Destination::Connect,
        Some(WorkerScript::Font) => Destination::Font,
        Some(_) => Destination::Script,
    }
}

pub(super) fn build(
    input: Request,
    top_level: &Url,
    origin: Origin,
    policy: ReferrerPolicy,
) -> Result<FetchRequest, Failure> {
    let destination = destination(input.script);
    let mut req = FetchRequest::new(input.url, destination);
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
    req.referrer_policy = match input.referrer_policy.as_str() {
        "" => policy,
        name => ReferrerPolicy::from_token(name).ok_or(Failure::Network)?,
    };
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
    /// What the request loads for a worker (see [`Request::script`]).
    pub script: Option<WorkerScript>,
    /// See [`Request::redirect`].
    pub redirect: RedirectMode,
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
        let destination = destination(self.script);
        let refused = || match self.script {
            Some(WorkerScript::Main) => csp.refused_worker_url(url, source, redirected),
            _ => csp.refused_url(destination, url, source, redirected),
        };
        let allowed = match self.script {
            Some(WorkerScript::Main) => refused().is_none(),
            _ => csp.allows_url(destination, url, source, redirected),
        };
        if !valid_url(url) {
            return false;
        }
        self.reports
            .monitor(csp, destination, url, source, redirected);
        self.reports
            .observe(destination, url, source, redirected, allowed, refused)
            && self.policy.as_ref().is_none_or(|policy| {
                policy.resource_request(&ResourceRequest {
                    destination,
                    url: url.clone(),
                    document_url: source.clone(),
                    initiator: self.origin.clone(),
                    redirected,
                    mode,
                }) == ResourceDecision::Allow
            })
    }

    /// `preflight` is the request's use-CORS-preflight flag. With `notify`, progress is reported
    /// only once `open` accepted the final response: no notification for a failed request.
    pub(super) fn fetch(
        &self,
        req: FetchRequest,
        source: &Url,
        csp: &Csp,
        cancel: &CancelToken,
        preflight: bool,
        notify: Option<Notifier>,
    ) -> Result<(Response, lode_js::dom::ResourceTiming), Failure> {
        let name = req.url.clone();
        let uploading = req.body.is_some();
        let (mut response, body, mut timing) = self
            .open(req, source, csp, cancel, preflight)
            .map_err(|_| Failure::Network)?;
        // A declared length over the cap (or an expired deadline) fails before script hears
        // of the head, as without notifications.
        if let Some(body) = &body {
            body.check_body_budget().map_err(|_| Failure::Network)?;
        }
        let notify = notify.filter(|_| response.kind != "opaque");
        if let Some(notify) = &notify {
            if uploading {
                notify.send(Progress::Upload);
            }
            notify.send(Progress::Head(Response {
                url: response.url.clone(),
                status: response.status,
                kind: response.kind,
                redirected: response.redirected,
                headers: response.headers.clone(),
                body: vec![],
            }));
        }
        if let Some(mut body) = body {
            if let Some(notify) = notify {
                let inner = std::mem::replace(&mut body.response.body, Box::new(std::io::empty()));
                body.response.body = Box::new(Counted {
                    inner,
                    notify,
                    loaded: 0,
                    last: None,
                    sent: 0,
                });
            }
            response.body = body.read_body().map_err(|_| Failure::Network)?;
            timing = body.timing().clone();
        }
        // Filtered by the TAO result of every hop, including an opaque response's.
        Ok((response, crate::net::timing_record(&name, "fetch", &timing)))
    }

    /// The one HTTP entry for both delivery modes. No body leaves this
    /// function until the redirect driver checked every hop (including CORS)
    /// and the final status, header budget and response visibility are known.
    ///
    /// `preflight` forces a CORS preflight before every cross-origin hop (Fetch's
    /// use-CORS-preflight flag, set by XHR's upload listener flag), before any body byte is sent.
    pub(super) fn open(
        &self,
        req: FetchRequest,
        source: &Url,
        csp: &Csp,
        cancel: &CancelToken,
        preflight: bool,
    ) -> Result<(Response, Option<FinalResponse>, ResourceTiming), FetchError> {
        let mode = req.mode;
        let include = req.credentials == CredentialsMode::Include;
        let head = req.method == Method::Head;
        if !self.allowed(source, csp, mode, &req.url, false) {
            return Err(FetchError::Blocked(BlockReason::Embedder));
        }
        // Fetch: a no-cors request to another origin cannot tell a redirect from a response.
        if self.redirect != RedirectMode::Follow
            && mode == RequestMode::NoCors
            && Origin::of(&req.url) != self.origin
        {
            return Err(FetchError::Blocked(BlockReason::Embedder));
        }
        let mut policy = PolicyContext::new(Initiator::Document(source));
        policy.referrer_source = Some(source);
        let mut limits = FetchLimits::new(MAX_RESPONSE_BYTES, cancel.clone());
        // Keep the first response on the normal fetch path. The redirect
        // driver checks CORS and enforces this limit before another hop.
        match self.redirect {
            RedirectMode::Follow => {}
            RedirectMode::Error => limits.max_redirects = 0,
            RedirectMode::Manual => limits.stop_at_redirect = true,
        }
        let transport = Preflight {
            fetcher: &*self.fetcher,
            deadline: Instant::now() + limits.timeout,
            force: preflight,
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
        if self.script.is_some()
            && !((200..=299).contains(&result.response.status)
                && (self.script == Some(WorkerScript::Font)
                    || javascript(result.response.header("content-type").unwrap_or_default())))
        {
            return Err(FetchError::Blocked(BlockReason::Embedder));
        }
        // A worker's script runs whoever sent it; its bytes stay out of reach of the page.
        if cross && mode == RequestMode::NoCors && self.script.is_none() {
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
        if self.redirect == RedirectMode::Manual && is_redirect_status(status) {
            // The page learns that there was a redirect: not its kind, headers or target.
            result.url.set_fragment(None);
            return Ok((
                Response {
                    url: result.url.to_string(),
                    status: 0,
                    kind: "opaqueredirect",
                    redirected: false,
                    headers: vec![],
                    body: vec![],
                },
                None,
                timing,
            ));
        }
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

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::net::{NetState, WorkerPool};

    /// One byte per read.
    struct Trickle(usize);

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0 == 0 || buf.is_empty() {
                return Ok(0);
            }
            self.0 -= 1;
            buf[0] = b'x';
            Ok(1)
        }
    }

    fn counted(bytes: usize, cancel: CancelToken) -> (Counted, mpsc::Receiver<Task>) {
        let net = NetState::new(Arc::new(WorkerPool::new()), None, None);
        let (tx, rx) = mpsc::channel();
        let notify = Notifier {
            id: 7,
            tx,
            hub: net.script_net().hub.clone(),
            cancel,
        };
        let reader = Counted {
            inner: Box::new(Trickle(bytes)),
            notify,
            loaded: 0,
            last: None,
            sent: 0,
        };
        (reader, rx)
    }

    fn bodies(rx: &mpsc::Receiver<Task>) -> Vec<u64> {
        rx.try_iter()
            .map(|t| match t {
                Task::Progress(FetchProgress {
                    id: 7,
                    event: Progress::Body(n),
                }) => n,
                other => panic!("unexpected {other:?}"),
            })
            .collect()
    }

    #[test]
    fn body_progress_is_throttled_and_never_reports_the_final_count() {
        let (mut reader, rx) = counted(500, CancelToken::new());
        let mut out = vec![];
        reader.read_to_end(&mut out).unwrap();
        assert_eq!(out.len(), 500);
        // 500 back-to-back chunks: one notification (the second chunk), then the interval.
        assert_eq!(bodies(&rx), [1]);
        // A single-chunk body reports nothing: the completion carries the count.
        let (mut reader, rx) = counted(1, CancelToken::new());
        reader.read_to_end(&mut out).unwrap();
        assert!(bodies(&rx).is_empty());
    }

    #[test]
    fn body_progress_is_capped_per_request_and_silent_once_cancelled() {
        let (mut reader, rx) = counted(1000, CancelToken::new());
        let mut byte = [0u8; 1];
        // Pretend every chunk arrives after the interval.
        while reader.read(&mut byte).unwrap() == 1 {
            reader.last = None;
        }
        let seen = bodies(&rx);
        assert_eq!(seen.len(), MAX_BODY_NOTICES as usize);
        assert!(seen.windows(2).all(|w| w[0] < w[1]));
        assert!(seen.iter().all(|&n| n < 1000));
        let cancel = CancelToken::new();
        let (mut reader, rx) = counted(10, cancel.clone());
        cancel.cancel();
        while reader.read(&mut byte).unwrap() == 1 {
            reader.last = None;
        }
        assert!(bodies(&rx).is_empty());
    }
}
