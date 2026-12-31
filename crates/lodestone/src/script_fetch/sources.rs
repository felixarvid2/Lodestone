//! EventSource shares the script Fetch request budget, policy and worker pool.
//! A source occupies a slot through backoff. Each new GET spends one of the
//! page's total attempts. The view clock drives retries without sleeping on
//! the network pool or exposing a timer to page script.

mod pipe;

use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    time::{Duration, Instant},
};

use lode_dom::Document;
use lode_js::dom::fetch::{
    Failure, FetchHost, RedirectMode, Request, SourceError, SourceEvent, SourceTask,
};
use lode_net::{CacheMode, FetchError, Url, redirect::FinalResponse, sniff::mime_essence};

use super::{
    MAX_REQUESTS, ScriptFetch,
    sse::{MAX_RETRY_MS, Parser},
};
use pipe::{End, Pipe, Reader};

const MAX_SOURCES: usize = 2;
const DEFAULT_RETRY_MS: u64 = 3000;
const MAX_MESSAGES: u64 = 4096;

enum State {
    Reading(Reader),
    Waiting(Instant),
    Closed,
}

struct Source {
    id: u64,
    document: Url,
    url: Url,
    credentials: bool,
    state: State,
    last_id: String,
    retry_ms: u64,
    backoff_ms: u64,
    /// Its worker has no room for its events.
    held: bool,
}

impl Source {
    fn request(&self) -> Request {
        let mut headers = vec![("accept".into(), "text/event-stream".into())];
        if !self.last_id.is_empty() {
            headers.push(("last-event-id".into(), self.last_id.clone()));
        }
        Request {
            url: self.url.clone(),
            method: "GET".into(),
            headers,
            body: None,
            mode: "cors".into(),
            credentials: if self.credentials {
                "include"
            } else {
                "same-origin"
            }
            .into(),
            referrer_policy: String::new(),
            use_cors_preflight: false,
            redirect: RedirectMode::Follow,
            progress: false,
            script: None,
        }
    }

    fn next(&mut self, now: Instant) -> Option<SourceEvent> {
        if self.held {
            return None;
        }
        let item = match &self.state {
            State::Waiting(_) => return None,
            State::Closed => return Some(SourceEvent::Closed),
            State::Reading(reader) => reader.next()?,
        };
        Some(match item {
            Ok(event) => {
                if matches!(event, SourceEvent::Message { .. }) {
                    self.backoff_ms = 0;
                }
                event
            }
            Err(End::Closed) => SourceEvent::Closed,
            Err(End::Retry { id, retry_ms }) => {
                self.last_id = id;
                if let Some(delay) = retry_ms {
                    self.retry_ms = delay;
                }
                let delay = self.backoff_ms.max(self.retry_ms);
                self.backoff_ms = (delay * 2).min(MAX_RETRY_MS);
                self.state = State::Waiting(now + Duration::from_millis(delay));
                SourceEvent::Reconnecting
            }
        })
    }
}

#[derive(Default)]
pub(super) struct Sources(VecDeque<Source>);

impl Sources {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn has_ready(&self) -> bool {
        self.0.iter().any(|s| match &s.state {
            _ if s.held => false,
            State::Reading(reader) => reader.ready(),
            State::Waiting(_) => false,
            State::Closed => true,
        })
    }

    pub fn hold(&mut self, id: u64, on: bool) {
        for source in self.0.iter_mut().filter(|s| s.id == id) {
            source.held = on;
        }
    }

    pub fn close(&mut self, id: u64) {
        self.0.retain(|s| s.id != id);
    }

    pub fn stop(&mut self) {
        for s in &mut self.0 {
            s.state = State::Closed;
        }
    }
}

impl ScriptFetch {
    pub(super) fn start_source(
        &self,
        doc: &Document,
        document: &Url,
        url: Url,
        credentials: bool,
    ) -> Result<u64, SourceError> {
        let id = self.reserve_id().map_err(|_| SourceError::Quota)?;
        if self.sources.borrow().len() >= MAX_SOURCES {
            return Err(SourceError::Quota);
        }
        let mut source = Source {
            id,
            document: document.clone(),
            url,
            credentials,
            state: State::Closed,
            last_id: String::new(),
            retry_ms: DEFAULT_RETRY_MS,
            backoff_ms: 0,
            held: false,
        };
        self.connect(doc, &mut source);
        self.sources.borrow_mut().0.push_back(source);
        Ok(id)
    }

    fn connect(&self, doc: &Document, source: &mut Source) {
        let id = self.next_id.get();
        if id < MAX_REQUESTS {
            self.next_id.set(id + 1);
            if let Ok(reader) = self.start_reader(doc, source) {
                source.state = State::Reading(reader);
                return;
            }
        }
        source.state = State::Closed;
        self.hub.wake();
    }

    fn start_reader(&self, doc: &Document, source: &Source) -> Result<Reader, Failure> {
        let mut request = source.request();
        self.normalize(&mut request)?;
        let document = source.document.clone();
        let (client, mut req, csp) = self.prepare(doc, &document, request)?;
        req.cache_mode = CacheMode::NoStore;
        let mut parser = Parser::new(source.last_id.clone());
        let pipe = Pipe::new(self.hub.clone());
        let reader = Reader(pipe.clone());
        self.pool
            .submit(crate::net::Place::default(), Box::new(move || {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    let (response, body, _) =
                        client.open(req, &document, &csp, &pipe.cancel, false)?;
                    let mime = response
                        .headers
                        .iter()
                        .find(|(k, _)| k == "content-type")
                        .and_then(|(_, v)| mime_essence(v));
                    if response.status != 200 || mime.as_deref() != Some("text/event-stream") {
                        return Err(FetchError::Cancelled);
                    }
                    read(body.ok_or(FetchError::Cancelled)?, &pipe, &mut parser)
                }));
                let end = match result {
                    Ok(
                        Ok(())
                        | Err(FetchError::Network(_) | FetchError::Io(_) | FetchError::TimedOut),
                    ) => End::Retry {
                        id: parser.id,
                        retry_ms: parser.retry_ms,
                    },
                    _ => End::Closed,
                };
                pipe.finish(end);
            }))
            .map_err(|_| Failure::Network)?;
        Ok(reader)
    }

    pub(crate) fn retry_sources(&self, doc: &Document, now: Instant) {
        for source in &mut self.sources.borrow_mut().0 {
            if matches!(source.state, State::Waiting(deadline) if deadline <= now) {
                self.connect(doc, source);
            }
        }
    }

    pub(crate) fn next_retry(&self) -> Option<Instant> {
        self.sources
            .borrow()
            .0
            .iter()
            .filter_map(|s| match s.state {
                State::Waiting(at) => Some(at),
                _ => None,
            })
            .min()
    }

    pub(crate) fn next_source(&self, now: Instant) -> Option<SourceTask> {
        let mut sources = self.sources.borrow_mut();
        // Round-robin, including when both sources continuously have data.
        for _ in 0..sources.len() {
            let mut s = sources.0.pop_front()?;
            let id = s.id;
            let event = s.next(now);
            if !matches!(event, Some(SourceEvent::Closed)) {
                sources.0.push_back(s);
            }
            if let Some(event) = event {
                return Some(SourceTask { id, event });
            }
        }
        None
    }
}

fn read(body: FinalResponse, pipe: &Pipe, parser: &mut Parser) -> Result<(), FetchError> {
    body.check_body_budget()?;
    let origin = body.url.origin().ascii_serialization();
    pipe.send(SourceEvent::Open { origin })?;
    let mut messages = 0;
    body.read_body_chunks(|chunk| {
        parser.feed(chunk, |event| {
            if messages >= MAX_MESSAGES {
                return Err(FetchError::TooLarge {
                    limit: MAX_MESSAGES,
                });
            }
            messages += 1;
            pipe.send(event)
        })
    })
}
