//! What a document asks for is requested when its beginning is there (see `preload::Ahead`).

use std::cell::RefCell;
use std::io::{self, Read};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    CancelToken, EmbedderDelegate, Engine, EngineConfig, FetchError, FetchRequest, FetchResponse,
    Fetcher, LoadMode, NavigationDecision, NavigationRequest, View, ViewConfig, ViewEvent,
    ViewServices,
};

use crate::script_modules::{big_stack, console};

const PAGE: &str = "https://a.test/page";
const JS: (&str, &str) = ("Content-Type", "text/javascript");
const CSS: (&str, &str) = ("Content-Type", "text/css");

/// The paths asked for besides the page's.
#[derive(Default)]
struct Asked {
    paths: Mutex<Vec<String>>,
    changed: Condvar,
}

impl Asked {
    fn sorted(&self) -> Vec<String> {
        let mut asked = self.paths.lock().unwrap().clone();
        asked.sort();
        asked
    }

    /// Whether `count` paths are asked for within `most`.
    fn wait(&self, count: usize, most: Duration) -> bool {
        let paths = self.paths.lock().unwrap();
        let wait = (self.changed).wait_timeout_while(paths, most, |p| p.len() < count);
        !wait.unwrap().1.timed_out()
    }
}

/// Sends the second half of the page once the first has led to `needs` requests, or nothing more
/// when that takes too long. With `needs` 0 it gives them some time to come.
struct Halves {
    mock: MockFetcher,
    headers: Vec<(String, String)>,
    halves: [String; 2],
    needs: usize,
    asked: Arc<Asked>,
}

struct Body {
    halves: Vec<Vec<u8>>,
    needs: usize,
    asked: Arc<Asked>,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.halves.len() == 1 {
            let come = match self.needs {
                0 => !self.asked.wait(1, Duration::from_millis(150)),
                n => self.asked.wait(n, Duration::from_secs(4)),
            };
            if !come {
                return Err(io::Error::other("not what was expected before the end"));
            }
        }
        let Some(half) = self.halves.pop() else {
            return Ok(0);
        };
        assert!(half.len() <= buf.len());
        buf[..half.len()].copy_from_slice(&half);
        Ok(half.len())
    }
}

impl Fetcher for Halves {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.url.path() == "/from" {
            let to = vec![("Location".into(), "/page".into())];
            return Ok(FetchResponse::new(302, to, Box::new(io::empty())));
        }
        if req.url.path() == "/page" {
            let halves = (self.halves.iter().rev())
                .map(|h| h.clone().into_bytes())
                .collect();
            let body = Body {
                halves,
                needs: self.needs,
                asked: self.asked.clone(),
            };
            return Ok(FetchResponse::new(
                200,
                self.headers.clone(),
                Box::new(body),
            ));
        }
        let path = req.url.path().to_owned();
        self.asked.paths.lock().unwrap().push(path);
        self.asked.changed.notify_all();
        self.mock.fetch(req, cancel)
    }
}

/// `first` is made long enough to be looked at.
fn halves(first: &str, second: &str, needs: usize) -> Halves {
    Halves {
        mock: MockFetcher::new(),
        headers: vec![("Content-Type".into(), "text/html; charset=utf-8".into())],
        halves: [
            format!("{first}<!-- {} -->", " ".repeat(1024)),
            second.to_owned(),
        ],
        needs,
        asked: Arc::default(),
    }
}

fn answer(halves: &Halves, path: &str, ty: (&str, &str), body: &str) {
    let url = format!("https://a.test{path}");
    halves.mock.respond(&url, 200, &[ty], body.as_bytes());
}

/// Refuses `/page`, and counts how often it is asked about.
#[derive(Clone, Default)]
struct Delegate {
    refuses: bool,
    asked: Rc<RefCell<Vec<String>>>,
}

impl EmbedderDelegate for Delegate {
    fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
        self.asked.borrow_mut().push(r.url.path().to_owned());
        match self.refuses && r.url.path() == "/page" {
            true => NavigationDecision::Deny,
            false => NavigationDecision::Allow,
        }
    }
}

fn load(fetcher: Halves, delegate: Delegate, url: &str) -> (View, Vec<ViewEvent>) {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let services = ViewServices {
        delegate: Box::new(delegate),
        fetcher: Some(Arc::new(fetcher)),
        policy: None,
    };
    let mut view = engine.create_view_with(ViewConfig::default(), services);
    view.set_load_mode(LoadMode::Deferred);
    view.load_url(url);
    let begin = Instant::now();
    let mut events = Vec::new();
    while !(events.iter()).any(|e| {
        matches!(
            e,
            ViewEvent::LoadFinished { .. } | ViewEvent::LoadFailed { .. }
        )
    }) {
        assert!(begin.elapsed() < Duration::from_secs(8), "still pending");
        view.pump(Instant::now());
        events.extend(view.drain_events());
        std::thread::sleep(Duration::from_millis(1));
    }
    (view, events)
}

fn failed(events: &[ViewEvent]) -> bool {
    (events.iter()).any(|e| matches!(e, ViewEvent::LoadFailed { .. }))
}

#[test]
fn the_beginning_requests_what_it_names() {
    big_stack(|| {
        let page = halves(
            "<!doctype html><link rel=stylesheet href=a.css><script src=one.js></script>\
             <script type=module src=module.js></script>",
            "<script src=two.js></script><body style='margin:0'><p>text",
            3,
        );
        answer(&page, "/a.css", CSS, "body{background:rgb(0,128,0)}");
        answer(&page, "/one.js", JS, "console.log('one')");
        answer(&page, "/two.js", JS, "console.log('two')");
        answer(&page, "/module.js", JS, "console.log('module')");
        let asked = page.asked.clone();
        let (mut view, events) = load(page, Delegate::default(), PAGE);
        assert!(!failed(&events), "{events:?}");
        assert_eq!(console(&events), ["one", "two", "module"]);
        assert_eq!(view.render().rgba[..4], [0, 128, 0, 255]);
        // The page took the requests over.
        assert_eq!(
            asked.sorted(),
            ["/a.css", "/module.js", "/one.js", "/two.js"]
        );
    });
}

/// A page without scripts requests its sheets early too.
#[test]
fn a_page_without_scripts_has_its_sheets_early() {
    big_stack(|| {
        let page = halves(
            "<!doctype html><link rel=stylesheet href=a.css>",
            "<body style='margin:0'><p>text",
            1,
        );
        answer(&page, "/a.css", CSS, "body{background:rgb(0,128,0)}");
        let asked = page.asked.clone();
        let (mut view, events) = load(page, Delegate::default(), PAGE);
        assert!(!failed(&events), "{events:?}");
        assert_eq!(view.render().rgba[..4], [0, 128, 0, 255]);
        assert_eq!(asked.sorted(), ["/a.css"]);
    });
}

#[test]
fn the_policy_of_the_headers_holds_for_the_beginning() {
    big_stack(|| {
        let mut page = halves(
            "<!doctype html><script src=no.js></script><link rel=stylesheet href=no.css>",
            "<p>text",
            0,
        );
        let csp = "script-src 'none'; style-src 'none'".to_owned();
        page.headers.push(("Content-Security-Policy".into(), csp));
        let asked = page.asked.clone();
        let (_, events) = load(page, Delegate::default(), PAGE);
        assert!(!failed(&events), "{events:?}");
        assert_eq!(asked.sorted(), [""; 0]);
    });
}

/// A policy further down is one for the sheets of the whole page: they are requested under it.
#[test]
fn a_policy_in_the_rest_of_the_document_holds_for_the_page() {
    big_stack(|| {
        let page = halves(
            "<!doctype html><link rel=stylesheet href=a.css><script src=one.js></script>",
            "<meta http-equiv=Content-Security-Policy content=\"script-src 'none'\">\
             <script src=two.js></script><body style='margin:0'><p>text",
            2,
        );
        answer(&page, "/a.css", CSS, "body{background:rgb(0,128,0)}");
        answer(&page, "/one.js", JS, "console.log('one')");
        answer(&page, "/two.js", JS, "console.log('two')");
        let asked = page.asked.clone();
        let (mut view, events) = load(page, Delegate::default(), PAGE);
        assert!(!failed(&events), "{events:?}");
        assert_eq!(console(&events), ["one"]);
        assert_eq!(view.render().rgba[..4], [0, 128, 0, 255]);
        assert!(!asked.sorted().contains(&"/two.js".to_owned()));
    });
}

#[test]
fn a_redirect_is_allowed_before_anything_is_requested() {
    big_stack(|| {
        for refuses in [true, false] {
            let page = halves(
                "<!doctype html><script src=one.js></script>",
                "<p>text",
                usize::from(!refuses),
            );
            answer(&page, "/one.js", JS, "console.log('one')");
            let asked = page.asked.clone();
            let delegate = Delegate {
                refuses,
                ..Default::default()
            };
            let (_, events) = load(page, delegate.clone(), "https://a.test/from");
            assert_eq!(failed(&events), refuses, "{events:?}");
            assert_eq!(asked.sorted().is_empty(), refuses);
            assert_eq!(*delegate.asked.borrow(), ["/from", "/page"], "asked once");
        }
    });
}
