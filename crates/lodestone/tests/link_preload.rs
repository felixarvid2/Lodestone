//! `<link rel=preload>` for fonts, scripts and images: what is fetched, the events, and that the
//! page's own request finds the file in the HTTP cache.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::{CachingFetcher, Destination, Fetcher, MockFetcher};
use lodestone::{
    AllowAll, Engine, EngineConfig, LoadMode, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/index.html";
const HTML: (&str, &str) = ("content-type", "text/html");
const KEEP: (&str, &str) = ("cache-control", "max-age=600");

fn server(html: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    let js = ("content-type", "text/javascript");
    mock.respond(
        "https://a.test/s.js",
        200,
        &[js, KEEP],
        b"console.log('ran')",
    );
    let font = ("content-type", "font/woff2");
    mock.respond("https://a.test/f.woff2", 200, &[font, KEEP], b"not a font");
    let png = ("content-type", "image/png");
    mock.respond("https://a.test/i.png", 200, &[png, KEEP], b"not an image");
    mock
}

fn view(fetcher: Arc<dyn Fetcher>) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    v
}

/// The console lines, sorted, once `count` have come and nothing more did for 60 ms.
fn lines(v: &mut View, count: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let (mut lines, mut loaded, mut quiet) = (Vec::new(), false, 0);
    while quiet < 60 {
        assert!(Instant::now() < deadline, "still pending: {lines:?}");
        v.pump(Instant::now());
        let before = lines.len();
        for e in v.drain_events() {
            match e {
                ViewEvent::Console { message, .. } => lines.push(message),
                ViewEvent::ScriptError { message } => panic!("{message}"),
                ViewEvent::LoadFinished { .. } => loaded = true,
                _ => {}
            }
        }
        let idle = loaded && lines.len() == before && lines.len() >= count;
        quiet = if idle { quiet + 1 } else { 0 };
        std::thread::sleep(Duration::from_millis(1));
    }
    lines.sort();
    lines
}

/// The console lines of `html` with a caching fetcher, and the files fetched.
fn run(html: &str, count: usize) -> (Vec<String>, Vec<(String, Destination)>) {
    let mock = server(html);
    let caching = CachingFetcher::new(SharedMock(mock.clone()));
    let lines = lines(&mut view(Arc::new(caching)), count);
    (lines, fetched(&mock))
}

fn fetched(mock: &MockFetcher) -> Vec<(String, Destination)> {
    let mut calls: Vec<_> = (mock.calls().iter())
        .filter(|r| r.url.as_str() != PAGE)
        .map(|r| (r.url.path()[1..].to_owned(), r.destination))
        .collect();
    calls.sort_by(|a, b| a.0.cmp(&b.0));
    calls
}

struct SharedMock(Arc<MockFetcher>);

impl Fetcher for SharedMock {
    fn fetch(
        &self,
        req: &lode_net::FetchRequest,
        cancel: &lode_net::CancelToken,
    ) -> Result<lode_net::FetchResponse, lode_net::FetchError> {
        self.0.fetch(req, cancel)
    }
}

const REPORT: &str =
    "onload=\"console.log(this.as+' load')\" onerror=\"console.log(this.as+' error')\"";

#[test]
fn files_are_fetched_once_and_report() {
    let html = format!(
        "<!doctype html><link rel=preload as=script href=s.js {REPORT}>\
         <link rel=preload as=font type=font/woff2 crossorigin href=f.woff2 {REPORT}>\
         <link rel=preload as=image href=i.png {REPORT}>\
         <link rel=preload as=image href=missing.png onerror=\"console.log('missing')\">\
         <style>@font-face{{font-family:F;src:url(f.woff2)}}p{{font-family:F}}</style>\
         <p>x<img src=i.png><script src=s.js></script>\
         <script>console.log(document.createElement('link').relList.supports('preload'))</script>"
    );
    let (lines, fetched) = run(&html, 6);
    assert_eq!(
        lines,
        [
            "font load",
            "image load",
            "missing",
            "ran",
            "script load",
            "true"
        ]
    );
    assert_eq!(
        fetched,
        [
            ("f.woff2".to_owned(), Destination::Font),
            ("i.png".to_owned(), Destination::Image),
            // For the scan ahead of the parser and for the link: a failure is not kept.
            ("missing.png".to_owned(), Destination::Image),
            ("missing.png".to_owned(), Destination::Image),
            ("s.js".to_owned(), Destination::Script),
        ]
    );
}

#[test]
fn a_script_preloads_a_file_and_then_uses_it() {
    let (lines, fetched) = run(
        "<!doctype html><script>const l=document.createElement('link');l.rel='preload';\
         l.as='script';l.href='s.js';l.onload=()=>{console.log('loaded');\
         const s=document.createElement('script');s.src=l.href;document.head.append(s)};\
         document.head.append(l)</script>",
        2,
    );
    assert_eq!(lines, ["loaded", "ran"]);
    assert_eq!(fetched, [("s.js".to_owned(), Destination::Script)]);
}

#[test]
fn links_that_nothing_would_use_load_nothing() {
    let html = format!(
        "<!doctype html><link rel=preload as=font href=f.woff2 {REPORT}>\
         <link rel=preload as=font type=font/collection crossorigin href=f.woff2 {REPORT}>\
         <link rel=preload as=image type=image/avif href=i.png {REPORT}>\
         <link rel=preload as=image media=print href=i.png {REPORT}>\
         <link rel=preload as=image imagesrcset='i.png 2x' href=i.png {REPORT}>\
         <link rel=preload as=fetch crossorigin href=s.js {REPORT}>\
         <link rel=preload href=s.js {REPORT}><p>x"
    );
    assert_eq!(run(&html, 0), (vec![], vec![]));
}

#[test]
fn a_policy_that_refuses_the_file_is_kept() {
    let page = |policy: &str| {
        format!(
            "<!doctype html><meta http-equiv=content-security-policy content=\"{policy}\">\
             <link rel=preload as=image href=i.png><link rel=preload as=script href=s.js><p>x"
        )
    };
    let none = page("img-src 'none'; script-src 'nonce-a'");
    assert_eq!(run(&none, 0).1, []);
    let some = page("img-src 'none'; script-src 'self'");
    assert_eq!(run(&some, 0).1, [("s.js".to_owned(), Destination::Script)]);
}

#[test]
fn nothing_is_preloaded_without_a_cache() {
    let html = format!(
        "<!doctype html><link rel=preload as=script href=s.js {REPORT}>\
         <script>console.log(document.createElement('link').relList.supports('preload'))</script>"
    );
    let mock = server(&html);
    assert_eq!(lines(&mut view(mock.clone()), 1), ["false"]);
    assert_eq!(fetched(&mock), []);
}
