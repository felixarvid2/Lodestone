//! `LoadMode::Deferred`: the page is shown before its deferred scripts and `DOMContentLoaded`,
//! which then run in later pumps, in order, without blocking the view. A gated in-process fetcher
//! stands in for the network.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use lode_net::ReferrerPolicy;
use lodestone::{
    AllowAll, CancelToken, Engine, EngineConfig, FetchError, FetchRequest, FetchResponse, Fetcher,
    LoadMode, View, ViewConfig, ViewEvent, ViewServices,
};

pub(crate) const GREEN: [u8; 4] = [0, 128, 0, 255];
pub(crate) const RED: [u8; 4] = [255, 0, 0, 255];

/// Holds each request until the test answers it: `None` fails.
#[derive(Default)]
pub(crate) struct Gated {
    state: Mutex<HashMap<String, Option<String>>>,
    changed: Condvar,
    policies: Mutex<HashMap<String, ReferrerPolicy>>,
}

impl Gated {
    pub(crate) fn answer(&self, name: &str, body: Option<&str>) {
        let url = format!("http://example.test/{name}");
        let mut state = self.state.lock().unwrap();
        state.insert(url, body.map(str::to_owned));
        self.changed.notify_all();
    }

    /// The referrer policy of the last request for the file `name`.
    pub(crate) fn policy(&self, name: &str) -> Option<ReferrerPolicy> {
        let url = format!("http://example.test/{name}");
        self.policies.lock().unwrap().get(&url).copied()
    }
}

impl Fetcher for Gated {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        let end = Instant::now() + Duration::from_secs(10);
        (self.policies.lock().unwrap()).insert(req.url.to_string(), req.referrer_policy);
        let mut state = self.state.lock().unwrap();
        while Instant::now() < end && !cancel.is_cancelled() {
            match state.get(req.url.as_str()) {
                Some(Some(body)) => {
                    let kind = match req.url.path().rsplit('.').next() {
                        Some("css") => "text/css",
                        Some("js") => "text/javascript",
                        _ => "text/html",
                    };
                    return Ok(FetchResponse::new(
                        200,
                        vec![("Content-Type".into(), kind.into())],
                        Box::new(std::io::Cursor::new(body.clone().into_bytes())),
                    ));
                }
                Some(None) => return Err(FetchError::Network("refused".into())),
                None => {}
            }
            state = (self.changed.wait_timeout(state, Duration::from_millis(5)))
                .unwrap()
                .0;
        }
        Err(FetchError::Cancelled)
    }
}

/// A view that has `html` built, before the first pump that can show it.
fn load(head: &str) -> (View, Arc<Gated>) {
    load_page(
        head,
        "<body style='margin:0'><div id=box style='height:40px;background:green'></div>",
    )
}

pub(crate) fn load_page(head: &str, body: &str) -> (View, Arc<Gated>) {
    load_page_paced(head, body, false)
}

/// With rendering updates at the pace of frames, as in the shell, or at every pump.
pub(crate) fn load_page_paced(head: &str, body: &str, paced: bool) -> (View, Arc<Gated>) {
    let gated = Arc::new(Gated::default());
    let engine = Engine::new(EngineConfig {
        scripting: true,
        frame_pacing: paced,
        ..Default::default()
    });
    let mut view = engine.create_view_with(
        ViewConfig {
            width: 40,
            height: 40,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(gated.clone()),
            policy: None,
        },
    );
    view.set_subresource_mode(LoadMode::Deferred);
    gated.answer(
        "",
        Some(&format!(
            "<!DOCTYPE html><head><title>-</title><script>
               const note = what => document.title += ' ' + what;
               document.addEventListener('DOMContentLoaded',
                 () => note('dcl:' + document.readyState));
               addEventListener('load', () => note('load'));
             </script>{head}</head>{body}"
        )),
    );
    view.load_url("http://example.test/");
    (view, gated)
}

pub(crate) fn color(view: &mut View) -> [u8; 4] {
    view.render().rgba[..4].try_into().unwrap()
}

pub(crate) fn title(view: &View) -> String {
    view.title().unwrap_or_default()
}

pub(crate) fn pump_for(view: &mut View, time: Duration) {
    let end = Instant::now() + time;
    while Instant::now() < end {
        view.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub(crate) fn pump_until(view: &mut View, want: &str) {
    let end = Instant::now() + Duration::from_secs(5);
    while title(view) != want {
        assert!(Instant::now() < end, "{:?}, want {want:?}", title(view));
        view.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub(crate) fn finished(view: &mut View) -> bool {
    let events = view.drain_events();
    (events.iter()).any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
}

pub(crate) const RED_BOX: &str = "document.getElementById('box').style.background = 'red'";

#[test]
fn the_page_is_shown_while_its_deferred_scripts_are_fetched() {
    let (mut view, net) = load(
        "<script defer src=a.js></script><script type=module src=m.js></script>
         <script defer src=b.js></script>",
    );
    assert!(view.pump(Instant::now()).wants_frame);
    assert_eq!(color(&mut view), GREEN);
    // Later ones that are there wait for the first.
    net.answer("m.js", Some("note('m')"));
    net.answer("b.js", Some("note('b')"));
    pump_for(&mut view, Duration::from_millis(60));
    assert_eq!(title(&view), "-");
    assert!(!finished(&mut view), "the load waits for them");
    assert!(view.pending_subresources() > 0);
    net.answer(
        "a.js",
        Some(&format!("note('a:' + document.readyState); {RED_BOX}")),
    );
    pump_until(&mut view, "- a:interactive m b dcl:interactive load");
    assert_eq!(color(&mut view), RED);
    pump_for(&mut view, Duration::from_millis(5));
    assert!(finished(&mut view));
    assert_eq!(view.pending_subresources(), 0);
}

#[test]
fn an_arriving_deferred_script_wakes_the_embedder() {
    let (mut view, net) = load("<script defer src=a.js></script>");
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    view.set_waker(Arc::new(move || {
        let _ = tx.lock().unwrap().send(());
    }));
    pump_for(&mut view, Duration::from_millis(20));
    while rx.try_recv().is_ok() {}
    net.answer("a.js", Some("note('a')"));
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    pump_until(&mut view, "- a dcl:interactive load");
}

#[test]
fn the_first_frame_comes_before_scripts_that_are_ready() {
    let (mut view, _net) = load(&format!(
        "<script>document.addEventListener('DOMContentLoaded', () => {{ {RED_BOX} }});</script>"
    ));
    let now = Instant::now();
    let status = view.pump(now);
    assert!(status.wants_frame);
    assert_eq!(status.next_wakeup, Some(now));
    assert_eq!(color(&mut view), GREEN);
    assert_eq!(title(&view), "-");
    view.pump(Instant::now());
    assert_eq!(color(&mut view), RED);
    assert_eq!(title(&view), "- dcl:interactive load");
}

#[test]
fn deferred_scripts_wait_for_the_style_sheets() {
    let (mut view, net) = load("<link rel=stylesheet href=s.css><script defer src=a.js></script>");
    net.answer(
        "a.js",
        Some("note(getComputedStyle(document.getElementById('box')).width)"),
    );
    pump_for(&mut view, Duration::from_millis(60));
    assert_eq!(title(&view), "-");
    net.answer("s.css", Some("#box { width: 7px }"));
    pump_until(&mut view, "- 7px dcl:interactive load");
}

#[test]
fn a_deferred_script_that_fails_does_not_hold_the_rest() {
    let (mut view, net) = load(
        "<script defer src=a.js onerror=\"note('error')\"></script>
         <script type=module src=m.js onerror=\"note('error')\"></script>
         <script defer src=b.js></script>",
    );
    net.answer("a.js", None);
    net.answer("m.js", None);
    net.answer("b.js", Some("note('b')"));
    pump_until(&mut view, "- error error b dcl:interactive load");
}

#[test]
fn stopping_the_load_gives_up_the_deferred_scripts() {
    let (mut view, net) = load("<script defer src=a.js></script>");
    view.pump(Instant::now());
    view.stop();
    assert_eq!(title(&view), "- dcl:interactive load");
    assert!(finished(&mut view));
    net.answer("a.js", Some("note('a')"));
    pump_for(&mut view, Duration::from_millis(30));
    assert_eq!(title(&view), "- dcl:interactive load");
}

#[test]
fn a_deferred_script_that_never_ends_ends_only_scripting() {
    let (mut view, net) = load("<script defer src=a.js></script><script defer src=b.js></script>");
    net.answer("a.js", Some("note('a'); for (;;) {}"));
    net.answer("b.js", Some("note('b')"));
    let end = Instant::now() + Duration::from_secs(20);
    while !finished(&mut view) {
        assert!(Instant::now() < end);
        view.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(title(&view), "- a");
    assert_eq!(color(&mut view), GREEN);
}
