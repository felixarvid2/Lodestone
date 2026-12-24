//! A worker's module graphs, on its own thread. The page fetches each module like a script of
//! `importScripts`, one request per module and none that the worker waits in; the graph is
//! complete before the engine sees any of it, as on a page. A module worker's own graph is one,
//! and so is every `import()`, in a classic worker too.
use super::pipe::{Imported, Out, Pipe};
use crate::modules::{Import, ImportHost, ImportMap, ModuleType, Resolver, graph_requests};
use crate::{JsContext, Limits};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
};
use url::Url;

/// Distinct modules of one worker, and `import()` requests of it: a page's bounds.
const MAX_MODULES: usize = crate::modules::MAX_MODULES;
/// Module requests without an answer; the rest wait their turn.
const MAX_IN_FLIGHT: usize = 16;

enum Entry {
    /// Queued or with the page.
    Fetching,
    Fetched {
        source: Rc<str>,
        /// The response URL: `import.meta.url` and the base of its imports.
        base: String,
        /// The keys of its static imports.
        statics: Vec<String>,
    },
    Failed,
}

#[derive(Default)]
struct Asked {
    imports: Vec<Import>,
    issued: usize,
}

pub(super) struct Graphs {
    pipe: Arc<Pipe>,
    limits: Limits,
    /// Bytes of module source that the worker may still load.
    bytes_left: usize,
    entries: HashMap<String, Entry>,
    queue: VecDeque<String>,
    in_flight: HashMap<u64, String>,
    next: u64,
    /// What `import()` asked for since the last [`Self::poll`].
    asked: Rc<RefCell<Asked>>,
    waiting: Vec<Import>,
}

/// A worker has no import map, so a bare specifier is a `TypeError`.
pub(super) fn resolver() -> Resolver {
    Rc::new(|base, specifier| {
        let base = Url::parse(base).map_err(|_| format!("invalid base URL for {specifier:?}"))?;
        let mut url = ImportMap::default().resolve(specifier, &base)?;
        url.set_fragment(None);
        if !matches!(url.scheme(), "http" | "https" | "blob") {
            return Err(format!(
                "cannot import {url}: only http and https modules load"
            ));
        }
        Ok(url.into())
    })
}

impl Graphs {
    pub(super) fn new(pipe: Arc<Pipe>, limits: Limits, bytes: usize) -> Self {
        Self {
            pipe,
            limits,
            bytes_left: bytes,
            entries: HashMap::new(),
            queue: VecDeque::new(),
            in_flight: HashMap::new(),
            next: 0,
            asked: Rc::default(),
            waiting: Vec::new(),
        }
    }

    /// The engine can submit a request, never fetch.
    pub(super) fn host(&self) -> ImportHost {
        let asked = self.asked.clone();
        Rc::new(move |import| {
            let mut asked = asked.borrow_mut();
            if asked.issued >= MAX_MODULES {
                return false;
            }
            asked.issued += 1;
            asked.imports.push(import);
            true
        })
    }

    /// The worker's own script, which it already has, as the module `key`.
    pub(super) fn root(&mut self, key: &str, base: &str, source: &str) {
        let entry = self.scan(source, base);
        self.entries.insert(key.to_owned(), entry);
        self.send();
    }

    fn scan(&mut self, source: &str, base: &str) -> Entry {
        let Some(left) = self.bytes_left.checked_sub(source.len()) else {
            return Entry::Failed;
        };
        // Syntax errors are left to the engine. JSON and CSS modules do not load in a worker.
        let requests = match graph_requests(source, &self.limits) {
            Ok(requests) if requests.typed.is_empty() => requests,
            _ => return Entry::Failed,
        };
        self.bytes_left = left;
        let resolve = resolver();
        // What does not resolve is left out: the engine throws for it when it links.
        let statics: Vec<String> = requests
            .statics
            .iter()
            .filter_map(|name| resolve(base, name).ok())
            .collect();
        for key in &statics {
            self.want(key);
        }
        Entry::Fetched {
            source: source.into(),
            base: base.to_owned(),
            statics,
        }
    }

    fn want(&mut self, key: &str) {
        if self.entries.contains_key(key) {
            return;
        }
        let fetch =
            self.entries.len() < MAX_MODULES && ModuleType::split(key).0 == ModuleType::JavaScript;
        let entry = match fetch {
            true => Entry::Fetching,
            false => Entry::Failed,
        };
        self.entries.insert(key.to_owned(), entry);
        if fetch {
            self.queue.push_back(key.to_owned());
        }
    }

    fn send(&mut self) {
        while self.in_flight.len() < MAX_IN_FLIGHT
            && let Some(key) = self.queue.pop_front()
        {
            let ticket = self.next;
            self.next += 1;
            let url = Url::parse(&key).ok();
            if url.is_some_and(|url| self.pipe.send(Out::Module(ticket, url))) {
                self.in_flight.insert(ticket, key);
            } else {
                self.entries.insert(key, Entry::Failed);
            }
        }
    }

    /// The page's answer to one request.
    pub(super) fn received(&mut self, ticket: u64, script: Option<Imported>) {
        let Some(key) = self.in_flight.remove(&ticket) else {
            return;
        };
        let entry = match script {
            Some(mut script) => {
                script.url.set_fragment(None);
                self.scan(&script.text, script.url.as_str())
            }
            None => Entry::Failed,
        };
        self.entries.insert(key, entry);
        self.send();
    }

    /// The modules that `root` reaches, once none of them is being fetched; `None` inside when
    /// one of them failed.
    pub(super) fn settle(&self, root: &str) -> Option<Option<Vec<String>>> {
        let mut seen = HashSet::new();
        let mut order = Vec::new();
        let mut todo = vec![root];
        let mut failed = false;
        while let Some(key) = todo.pop() {
            if !seen.insert(key) {
                continue;
            }
            match self.entries.get(key) {
                Some(Entry::Fetched { statics, .. }) => {
                    order.push(key.to_owned());
                    todo.extend(statics.iter().map(String::as_str));
                }
                Some(Entry::Fetching) => return None,
                Some(Entry::Failed) | None => failed = true,
            }
        }
        Some((!failed).then_some(order))
    }

    /// Gives the engine the sources of a settled graph. Its module map keeps the first of each.
    pub(super) fn install(&self, keys: &[String], js: &mut JsContext) {
        for key in keys {
            if let Some(Entry::Fetched { source, base, .. }) = self.entries.get(key) {
                js.add_module_source_at(key, base, source);
            }
        }
    }

    /// Requests what `import()` asked for and gives those whose graph is settled.
    pub(super) fn poll(&mut self) -> Vec<(Import, Option<Vec<String>>)> {
        let asked = std::mem::take(&mut self.asked.borrow_mut().imports);
        for import in asked {
            self.want(&import.key);
            self.waiting.push(import);
        }
        self.send();
        let mut done = Vec::new();
        for import in std::mem::take(&mut self.waiting) {
            match self.settle(&import.key) {
                Some(keys) => done.push((import, keys)),
                None => self.waiting.push(import),
            }
        }
        done
    }
}
