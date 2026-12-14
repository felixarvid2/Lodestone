//! Page Fetch requests. One bridge per document, no worker owns the page or
//! the JS context. All network decisions are made here and in the redirect
//! driver. Callbacks return to the view through the script task queue.

mod headers;
mod network;
pub(crate) use network::valid_url;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
};

use lode_dom::Document;
use lode_js::dom::fetch::{Completion, Failure, FetchHost, MAX_REQUEST_BODY_BYTES, Request};
use lode_net::{CancelToken, Csp, Method, Origin, ReferrerPolicy, Url};

use crate::{
    net::{ScriptNet, WakeHub, WorkerPool},
    referrer,
};

const MAX_IN_FLIGHT: usize = 8;
const MAX_REQUESTS: u64 = 256;
const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) struct ScriptFetch {
    pool: Arc<WorkerPool>,
    hub: Arc<WakeHub>,
    client: Option<network::Client>,
    header_policy: ReferrerPolicy,
    policy: RefCell<(Arc<Csp>, Option<ReferrerPolicy>)>,
    tx: Sender<Completion>,
    rx: Receiver<Completion>,
    next_id: Cell<u64>,
    pending: RefCell<HashMap<u64, CancelToken>>,
    ready: RefCell<VecDeque<Completion>>,
}

impl ScriptFetch {
    pub(crate) fn new(net: &ScriptNet, origin: Origin, header_policy: ReferrerPolicy) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            pool: net.pool.clone(),
            hub: net.hub.clone(),
            client: net
                .fetcher
                .as_ref()
                .filter(|_| !origin.is_opaque())
                .map(|fetcher| network::Client {
                    origin,
                    fetcher: fetcher.clone(),
                    policy: net.policy.clone(),
                    top_level: net.top_level.clone(),
                }),
            header_policy,
            policy: RefCell::new((Arc::new(Csp::default()), None)),
            tx,
            rx,
            next_id: Cell::new(0),
            pending: RefCell::default(),
            ready: RefCell::default(),
        }
    }

    /// Take a policy snapshot before the script runs, including the first
    /// parser-blocking script and the end-of-parse DOMContentLoaded event.
    pub(crate) fn set_policy(&self, csp: Csp, finished: Option<&Document>) {
        *self.policy.borrow_mut() = (
            Arc::new(csp),
            finished.map(|doc| referrer::document_policy(doc, self.header_policy)),
        );
    }

    pub(crate) fn cancel(&self) {
        let mut ready = self.ready.borrow_mut();
        for item in ready.iter_mut() {
            item.result = Err(Failure::Aborted);
        }
        for (id, token) in self.pending.borrow_mut().drain() {
            token.cancel();
            ready.push_back(Completion {
                id,
                result: Err(Failure::Aborted),
            });
        }
        if !ready.is_empty() {
            self.hub.wake()
        }
    }

    pub(crate) fn next(&self) -> Option<Completion> {
        if let Some(item) = self.ready.borrow_mut().pop_front() {
            return Some(item);
        }
        while let Ok(item) = self.rx.try_recv() {
            if self.pending.borrow_mut().remove(&item.id).is_some() {
                return Some(item);
            }
        }
        None
    }

    /// Preserve a completion at the task budget boundary. Do not busy-poll
    /// inflight requests: the worker wakes the embedder on arrival.
    pub(crate) fn has_ready(&self) -> bool {
        if !self.ready.borrow().is_empty() {
            return true;
        }
        if let Some(item) = self.next() {
            self.ready.borrow_mut().push_back(item);
            return true;
        }
        false
    }
}

impl Drop for ScriptFetch {
    fn drop(&mut self) {
        for token in self.pending.get_mut().values() {
            token.cancel()
        }
    }
}

fn method(name: &str) -> Result<Method, Failure> {
    Ok(match name {
        "GET" => Method::Get,
        "HEAD" => Method::Head,
        "POST" => Method::Post,
        "PATCH" => Method::Patch,
        "PUT" => Method::Put,
        "DELETE" => Method::Delete,
        _ => return Err(Failure::Network),
    })
}

/// Whether the request body is over [`MAX_REQUEST_BODY_BYTES`]. Bodies are bytes (string bodies
/// as UTF-8, `FormData` bodies with file parts as encoded by
/// [`lode_js::dom::fetch::encode_form_data`]); the host checks the cap itself, in `normalize` and
/// again in `start`, so no binding can hand the transport a larger body.
fn oversized(request: &Request) -> bool {
    request
        .body
        .as_ref()
        .is_some_and(|b| b.len() > MAX_REQUEST_BODY_BYTES)
}

impl FetchHost for ScriptFetch {
    fn abort(&self, id: u64) {
        if let Some(token) = self.pending.borrow_mut().remove(&id) {
            token.cancel();
        }
        self.ready.borrow_mut().retain(|v| v.id != id);
    }

    fn normalize(&self, request: &mut Request) -> Result<(), Failure> {
        request.method.make_ascii_uppercase();
        let method = method(&request.method)?;
        if !network::valid_url(&request.url)
            || !matches!(request.mode.as_str(), "cors" | "same-origin" | "no-cors")
            || !matches!(
                request.credentials.as_str(),
                "include" | "same-origin" | "omit"
            )
            || (matches!(method, Method::Get | Method::Head) && request.body.is_some())
            || oversized(&request)
            || (request.mode == "no-cors" && !headers::safe_method(method))
        {
            return Err(Failure::Network);
        }
        request.headers = headers::request(std::mem::take(&mut request.headers))?;
        if request.body.is_some() && !request.headers.iter().any(|(k, _)| k == "content-type") {
            request
                .headers
                .push(("content-type".into(), "text/plain;charset=UTF-8".into()));
        }
        Ok(())
    }

    fn start(&self, doc: &Document, source: &Url, request: Request) -> Result<u64, Failure> {
        let client = self.client.clone().ok_or(Failure::Network)?;
        let id = self.next_id.get();
        if id >= MAX_REQUESTS
            || oversized(&request)
            || self.pending.borrow().len() + self.ready.borrow().len() >= MAX_IN_FLIGHT
            || !client.origin.same_origin(&Origin::of(source))
        {
            return Err(Failure::Network);
        }
        let (csp, policy) = self.policy.borrow().clone();
        let policy = policy.unwrap_or_else(|| referrer::document_policy(doc, self.header_policy));
        let req = network::build(
            request,
            client.top_level.as_ref().unwrap_or(source),
            client.origin.clone(),
            policy,
        )?;
        let source = source.clone();
        let tx = self.tx.clone();
        let hub = self.hub.clone();
        let token = CancelToken::new();
        let cancel = token.clone();
        self.pool
            .submit(Box::new(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    client.fetch(req, &source, &csp, &cancel)
                }))
                .unwrap_or(Err(Failure::Network));
                if !cancel.is_cancelled() && tx.send(Completion { id, result }).is_ok() {
                    hub.wake()
                }
            }))
            .map_err(|_| Failure::Network)?;
        self.pending.borrow_mut().insert(id, token);
        self.next_id.set(id + 1);
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use lode_js::dom::fetch::{FormPart, encode_form_data};
    use lode_net::MockFetcher;

    use super::*;
    use crate::net::{NetState, WorkerPool};

    const PAGE: &str = "https://a.test/page";

    fn host(mock: &Arc<MockFetcher>) -> ScriptFetch {
        let net = NetState::new(Arc::new(WorkerPool::new()), Some(mock.clone()), None);
        let page = Url::parse(PAGE).unwrap();
        ScriptFetch::new(
            &net.script_net(),
            Origin::of(&page),
            ReferrerPolicy::default(),
        )
    }

    fn post(body: Vec<u8>, content_type: String) -> Request {
        Request {
            url: Url::parse("https://a.test/upload").unwrap(),
            method: "post".into(),
            headers: vec![("Content-Type".into(), content_type)],
            body: Some(body),
            mode: "cors".into(),
            credentials: "same-origin".into(),
        }
    }

    fn file(len: usize) -> FormPart {
        FormPart::File {
            name: "upload".into(),
            filename: "data.bin".into(),
            content_type: "application/x-test".into(),
            bytes: (0..len).map(|i| i as u8).collect(),
        }
    }

    #[test]
    fn binary_form_bodies_reach_the_transport_unchanged() {
        let mock = Arc::new(MockFetcher::new());
        mock.respond("https://a.test/upload", 200, &[], b"ok");
        let fetch = host(&mock);
        let (body, ty) = encode_form_data(&[
            FormPart::Text {
                name: "note".into(),
                value: "hi".into(),
            },
            file(300),
        ])
        .unwrap();
        let mut request = post(body.clone(), ty.clone());
        fetch.normalize(&mut request).unwrap();
        let doc = lode_html::parse("");
        let page = Url::parse(PAGE).unwrap();
        let id = fetch.start(&doc, &page, request).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let done = loop {
            if let Some(done) = fetch.next() {
                break done;
            }
            assert!(Instant::now() < deadline, "no completion");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(done.id, id);
        assert_eq!(done.result.unwrap().body, b"ok");
        let calls = mock.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].body.as_deref(), Some(&body[..]));
        assert_eq!(calls[0].content_type.as_deref(), Some(ty.as_str()));
    }

    #[test]
    fn oversized_encoded_bodies_are_refused_before_transport() {
        let mock = Arc::new(MockFetcher::new());
        mock.respond("https://a.test/upload", 200, &[], b"ok");
        let fetch = host(&mock);
        // Raw bytes under the cap whose encoding is over it: the encoder refuses.
        assert_eq!(
            encode_form_data(&[file(MAX_REQUEST_BODY_BYTES - 8)]),
            Err(Failure::Network)
        );
        // A body over the cap handed to the host directly: refused by `normalize` and `start`.
        let big = vec![0u8; MAX_REQUEST_BODY_BYTES + 1];
        let mut request = post(big, "application/octet-stream".into());
        assert_eq!(fetch.normalize(&mut request), Err(Failure::Network));
        let doc = lode_html::parse("");
        let page = Url::parse(PAGE).unwrap();
        assert_eq!(
            fetch.start(&doc, &page, request).err(),
            Some(Failure::Network)
        );
        // Exactly at the cap is fine.
        let mut request = post(vec![0u8; MAX_REQUEST_BODY_BYTES], "text/plain".into());
        fetch.normalize(&mut request).unwrap();
        assert!(mock.calls().is_empty(), "nothing reached the fetcher");
    }
}
