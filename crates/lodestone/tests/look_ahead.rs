//! Fetches that start before the parser comes to their elements (the `preload` module), besides
//! those in `preload_scan.rs`: modules, images and what each policy lets through.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use lode_net::MockFetcher;
use lodestone::{
    CancelToken, FetchError, FetchRequest, FetchResponse, Fetcher, LoadMode, ScriptLimits,
    ViewEvent,
};

use crate::script_modules::{big_stack, console, page, start_in};

const JS: (&str, &str) = ("Content-Type", "text/javascript");
const CSS: (&str, &str) = ("Content-Type", "text/css");

/// Answers `/first.js` once `others` other subresources have been asked for, or says in its
/// place how many there were when that takes too long.
struct FirstLast {
    mock: Arc<MockFetcher>,
    others: usize,
    asked: Mutex<Vec<String>>,
    changed: Condvar,
}

impl FirstLast {
    fn new(mock: Arc<MockFetcher>, others: usize) -> Arc<Self> {
        Arc::new(FirstLast {
            mock,
            others,
            asked: Mutex::default(),
            changed: Condvar::new(),
        })
    }

    fn asked(&self) -> Vec<String> {
        let mut asked = self.asked.lock().unwrap().clone();
        asked.sort();
        asked
    }
}

impl Fetcher for FirstLast {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        let path = req.url.path();
        if path == "/first.js" {
            let asked = self.asked.lock().unwrap();
            let (_asked, timeout) = self
                .changed
                .wait_timeout_while(asked, Duration::from_secs(3), |a| a.len() < self.others)
                .unwrap();
            if timeout.timed_out() {
                return Err(FetchError::TimedOut);
            }
        } else if path != "/app/page" {
            self.asked.lock().unwrap().push(path.to_owned());
            self.changed.notify_all();
        }
        self.mock.fetch(req, cancel)
    }
}

fn answer(mock: &MockFetcher, path: &str, ty: (&str, &str), body: &str) {
    let url = format!("https://a.test{path}");
    mock.respond(&url, 200, &[ty], body.as_bytes());
}

/// The first pixel of the page.
fn corner(v: &mut lodestone::View) -> [u8; 4] {
    v.render().rgba[..4].try_into().unwrap()
}

fn settled(fetcher: Arc<FirstLast>) -> (lodestone::View, Vec<ViewEvent>) {
    let mut v = start_in(LoadMode::Deferred, fetcher, ScriptLimits::default());
    let begin = std::time::Instant::now();
    let mut events = Vec::new();
    while !(events.iter()).any(|e| matches!(e, ViewEvent::LoadFinished { .. })) {
        assert!(begin.elapsed() < Duration::from_secs(8), "still pending");
        v.pump(std::time::Instant::now());
        events.extend(v.drain_events());
        std::thread::sleep(Duration::from_millis(1));
    }
    (v, events)
}

#[test]
fn the_first_script_does_not_hold_up_the_other_fetches() {
    big_stack(|| {
        let mock = page(
            "<!doctype html><base href=/r/><script src=/first.js></script>\
             <script src=second.js></script><script type=module src=module.js></script>\
             <link rel=stylesheet href=a.css><script defer src=last.js></script>\
             <body style='margin:0'><p><img src=i.png>",
            "",
        );
        answer(&mock, "/first.js", JS, "console.log('first')");
        answer(&mock, "/r/second.js", JS, "console.log('second')");
        answer(&mock, "/r/module.js", JS, "console.log('module')");
        answer(&mock, "/r/last.js", JS, "console.log('last')");
        answer(&mock, "/r/a.css", CSS, "body{background:rgb(0,128,0)}");
        mock.respond("https://a.test/r/i.png", 404, &[], b"");
        let fetcher = FirstLast::new(mock, 5);
        let (mut v, events) = settled(fetcher.clone());
        assert_eq!(console(&events), ["first", "second", "module", "last"]);
        assert_eq!(corner(&mut v), [0, 128, 0, 255], "the sheet applies");
        // Each was fetched once.
        assert_eq!(
            fetcher.asked(),
            [
                "/r/a.css",
                "/r/i.png",
                "/r/last.js",
                "/r/module.js",
                "/r/second.js"
            ]
        );
    });
}

/// A preloaded font is there for the face that uses it, which does not fetch it again. A link
/// that asks for it in another way than a face does is left alone.
#[test]
fn a_preloaded_font_is_fetched_once_and_early() {
    const SERIF: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");
    let html = "<!doctype html><link rel=preload as=font type=font/ttf crossorigin href=/w.ttf>\
        <link rel=preload as=font href=/plain.ttf>\
        <link rel=preload as=font crossorigin=use-credentials href=/credentials.ttf>\
        <link rel=preload as=font crossorigin type=font/collection href=/type.ttf>\
        <link rel=preload as=font crossorigin media=print href=/print.ttf>\
        <script src=/first.js></script>\
        <style>@font-face{font-family:W;src:url(/w.ttf)} p{font-family:W}</style><p>text";
    big_stack(|| {
        let mock = page(html, "");
        answer(&mock, "/first.js", JS, "console.log('first')");
        mock.respond("https://a.test/w.ttf", 200, &[], SERIF);
        let fetcher = FirstLast::new(mock, 1);
        let (v, events) = settled(fetcher.clone());
        assert_eq!(console(&events), ["first"]);
        assert_eq!(fetcher.asked(), ["/w.ttf"]);
        assert_eq!((v.font_stats().loaded, v.font_stats().failed), (1, 0));

        // The policy of the page holds for the preload too.
        let mock = page(html, "font-src 'none'");
        answer(&mock, "/first.js", JS, "console.log('first')");
        let fetcher = FirstLast::new(mock, 0);
        let (v, events) = settled(fetcher.clone());
        assert_eq!(console(&events), ["first"]);
        assert_eq!(fetcher.asked(), [""; 0]);
        assert_eq!(v.font_stats().failed, 1);
    });
}

/// What a script removes from the page before the parser comes to it changes nothing, and holds
/// up neither the first paint nor the load.
#[test]
fn what_the_page_does_not_use_has_no_effect() {
    big_stack(|| {
        let mock = page(
            "<!doctype html><script src=/first.js></script><script src=/no.js></script>\
             <link rel=stylesheet href=/no.css><p>text",
            "",
        );
        // The rest of the document becomes the text of an element that runs nothing.
        answer(&mock, "/first.js", JS, "document.write('<textarea>')");
        answer(&mock, "/no.js", JS, "console.log('no')");
        answer(&mock, "/no.css", CSS, "body{background:rgb(255,0,0)}");
        let (mut v, events) = settled(FirstLast::new(mock, 2));
        assert_eq!(console(&events), [""; 0]);
        assert_eq!(corner(&mut v), [255, 255, 255, 255]);
    });
}

/// A policy in the document applies from its place on, to what is fetched early too.
#[test]
fn a_policy_in_the_document_applies() {
    big_stack(|| {
        let mock = page(
            "<!doctype html><script src=/ok.js></script>\
             <meta http-equiv=Content-Security-Policy content=\"script-src https://a.test/ok.js; style-src 'none'\">\
             <script src=/no.js></script><link rel=stylesheet href=/no.css><p>text",
            "",
        );
        answer(&mock, "/ok.js", JS, "console.log('ok')");
        answer(&mock, "/no.js", JS, "console.log('no')");
        answer(&mock, "/no.css", CSS, "body{background:rgb(255,0,0)}");
        let fetcher = FirstLast::new(mock, 0);
        let (mut v, events) = settled(fetcher.clone());
        assert_eq!(console(&events), ["ok"]);
        assert_eq!(corner(&mut v), [255, 255, 255, 255]);
        assert_eq!(fetcher.asked(), ["/ok.js"]);
    });
}

/// The image that a `<picture>` or a `<link rel=preload as=image>` chooses is requested ahead,
/// and once, also when the page has many `data:` images.
#[test]
fn images_of_pictures_and_links_are_fetched_early() {
    big_stack(|| {
        let mut html = String::from(
            "<!doctype html><link rel=preload as=image href=/hero.png>\
             <link rel=preload as=image href=/print.png media=print>\
             <script src=/first.js></script><body><img src=/hero.png>\
             <picture><source srcset=/no.png media=print><source srcset=/yes.png><img src=/no2.png></picture>",
        );
        for i in 0..4 {
            html += &"<img src='data:,'>".repeat(9);
            html += &format!("<img src=/{i}.png>");
        }
        let mock = page(&html, "");
        answer(&mock, "/first.js", JS, "console.log('first')");
        for path in ["hero", "yes", "0", "1", "2", "3"] {
            mock.respond(&format!("https://a.test/{path}.png"), 404, &[], b"");
        }
        let fetcher = FirstLast::new(mock, 4);
        let (_, events) = settled(fetcher.clone());
        assert_eq!(console(&events), ["first"]);
        let all = [
            "/0.png",
            "/1.png",
            "/2.png",
            "/3.png",
            "/hero.png",
            "/yes.png",
        ];
        assert_eq!(fetcher.asked(), all);
    });
}
