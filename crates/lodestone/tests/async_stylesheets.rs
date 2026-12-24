//! Asynchronous `<link rel=stylesheet>` (M3.6 part 2): `http(s)` sheets fetched on the worker
//! pool in `LoadMode::Deferred`, applied by `pump()`; the render block with its 2 s deadline,
//! document-order cascade whatever the arrival order, `@import` inside a late sheet, `stop()`,
//! cancellation, `LoadFinished` ordering, the resource policy, `LoadMode::Immediate`, mutations
//! and the page cap. A gated in-process fetcher stands in for the network (no sockets).
//!
//! Pixels: `<div class=a style="width:10px;height:10px">` at the top left of a page with no
//! margin; sheets colour it with `.a{background:...}`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use lodestone::{
    AllowAll, CancelToken, Destination, Engine, EngineConfig, FetchError, FetchRequest,
    FetchResponse, Fetcher, Frame, LoadMode, ResourceDecision, ResourcePolicy, ResourceRequest,
    Url, View, ViewConfig, ViewEvent, ViewServices,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const PURPLE: [u8; 4] = [128, 0, 128, 255];

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn assert_color(f: &Frame, want: [u8; 4]) {
    let got = px(f, 3, 3);
    assert!(
        got.iter()
            .zip(want)
            .all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= 2),
        "pixel is {got:?}, want {want:?}"
    );
}

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

const BASE: &str = "http://example.test/";

fn site(name: &str) -> String {
    format!("http://example.test/{name}.css")
}

fn link(name: &str) -> String {
    format!("<link rel=stylesheet href=\"{}\">", site(name))
}

fn page(head: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head>{head}</head><body style=\"margin:0\">\
         <div class=a style=\"width:10px;height:10px\"></div></body></html>"
    )
}

/// What a gated sheet does once the test decides.
#[derive(Clone)]
enum Gate {
    Waiting,
    Body(String),
    Fail,
}

/// A fetcher that holds each URL until the test answers it, and records what it saw.
struct Gated {
    state: Mutex<HashMap<String, Gate>>,
    changed: Condvar,
    started: Mutex<Vec<String>>,
    cancelled: Mutex<Vec<String>>,
    running: AtomicUsize,
    max_running: AtomicUsize,
}

impl Gated {
    fn new() -> Arc<Gated> {
        Arc::new(Gated {
            state: Mutex::new(HashMap::new()),
            changed: Condvar::new(),
            started: Mutex::new(Vec::new()),
            cancelled: Mutex::new(Vec::new()),
            running: AtomicUsize::new(0),
            max_running: AtomicUsize::new(0),
        })
    }

    fn answer(&self, name: &str, gate: Gate) {
        self.state.lock().unwrap().insert(site(name), gate);
        self.changed.notify_all();
    }

    fn release(&self, name: &str, css: &str) {
        self.answer(name, Gate::Body(css.to_string()));
    }

    fn started(&self) -> Vec<String> {
        self.started.lock().unwrap().clone()
    }

    fn cancelled(&self, name: &str) -> bool {
        self.cancelled.lock().unwrap().contains(&site(name))
    }
}

impl Fetcher for Gated {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        let url = req.url.to_string();
        self.started.lock().unwrap().push(url.clone());
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_running.fetch_max(now, Ordering::SeqCst);
        let end = Instant::now() + Duration::from_secs(10);
        let mut result = Err(FetchError::TimedOut);
        let mut state = self.state.lock().unwrap();
        while Instant::now() < end {
            if cancel.is_cancelled() {
                self.cancelled.lock().unwrap().push(url.clone());
                result = Err(FetchError::Cancelled);
                break;
            }
            match state.get(&url).cloned().unwrap_or(Gate::Waiting) {
                Gate::Waiting => {}
                Gate::Fail => {
                    result = Err(FetchError::Network("refused".into()));
                    break;
                }
                Gate::Body(css) => {
                    result = Ok(FetchResponse::new(
                        200,
                        vec![("Content-Type".into(), "text/css".into())],
                        Box::new(std::io::Cursor::new(css.into_bytes())),
                    ));
                    break;
                }
            }
            state = self
                .changed
                .wait_timeout(state, Duration::from_millis(5))
                .unwrap()
                .0;
        }
        self.running.fetch_sub(1, Ordering::SeqCst);
        result
    }
}

impl Drop for Gated {
    fn drop(&mut self) {
        self.changed.notify_all();
    }
}

fn deferred(fetcher: &Arc<Gated>, policy: Option<Arc<dyn ResourcePolicy>>) -> View {
    deferred_with(fetcher, policy, false)
}

fn deferred_with(
    fetcher: &Arc<Gated>,
    policy: Option<Arc<dyn ResourcePolicy>>,
    scripting: bool,
) -> View {
    let f: Arc<dyn Fetcher> = fetcher.clone();
    let engine = Engine::new(EngineConfig {
        scripting,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 100,
            height: 60,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(f),
            policy,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v
}

/// Loads `html` in a deferred view and pumps once (the build runs inside the pump).
fn load(v: &mut View, html: &str) {
    v.load_html(html, u(BASE));
    v.pump(Instant::now());
}

/// Pumps until `done` holds (5 s at most).
fn pump_until(v: &mut View, mut done: impl FnMut(&View) -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        v.pump(Instant::now());
        if done(v) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out");
}

fn wait_for(mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out");
}

fn finished(events: &[ViewEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        .count()
}

fn invalidated(events: &[ViewEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ViewEvent::FrameInvalidated))
        .count()
}

/// The first paint waits for the pending sheet; past the deadline the page paints without it
/// and restyles when it arrives; `LoadFinished` comes after that last rendering update.
#[test]
fn the_first_paint_waits_until_the_deadline_then_the_late_sheet_restyles() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    let start = Instant::now();
    load(
        &mut v,
        &page(&format!(
            "<style>.a{{background:green}}</style>{}",
            link("slow")
        )),
    );
    assert_eq!(v.pending_subresources(), 1);
    assert_eq!(v.stylesheet_stats().pending, 1);
    // Blocked: a blank page, no frame wanted, and the wake-up is the deadline (2 s from the
    // build).
    let early = v.drain_events();
    assert_eq!(invalidated(&early), 0, "{early:?}");
    let status = v.pump(Instant::now());
    assert!(!status.wants_frame);
    let wake = status.next_wakeup.expect("deadline");
    assert!(wake >= start + Duration::from_secs(2));
    assert!(wake <= Instant::now() + Duration::from_secs(2));
    assert_color(&v.render(), WHITE);

    // The deadline passes: the page paints with what it has (the author's own sheet).
    let status = v.pump(wake);
    assert!(status.wants_frame);
    assert_eq!(status.next_wakeup, None);
    let events = v.drain_events();
    assert_eq!(invalidated(&events), 1, "{events:?}");
    assert_eq!(finished(&events), 0, "LoadFinished waits for the sheet");
    assert_color(&v.render(), GREEN);

    // The sheet arrives later: restyle, relayout, a new frame, then LoadFinished.
    let before = v.debug_counters();
    gate.release("slow", ".a{background:red}");
    let mut events = Vec::new();
    pump_until(&mut v, |v| {
        v.pending_subresources() == 0 && v.stylesheet_stats().applied == 1
    });
    events.extend(v.drain_events());
    let after = v.debug_counters();
    assert_eq!(after.restyles, before.restyles);
    assert!(after.incremental_restyles > before.incremental_restyles);
    assert!(after.relayouts > before.relayouts);
    assert_color(&v.render(), RED);
    let inval = events
        .iter()
        .position(|e| matches!(e, ViewEvent::FrameInvalidated))
        .expect("a frame is wanted");
    let done = events
        .iter()
        .position(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        .expect("LoadFinished");
    assert!(inval < done, "{events:?}");
    assert_eq!(finished(&events), 1);
}

/// A sheet that arrives before the deadline is part of the first paint.
#[test]
fn a_sheet_that_arrives_in_time_is_in_the_first_frame() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    load(
        &mut v,
        &page(&format!(
            "<style>.a{{background:green}}</style>{}",
            link("fast")
        )),
    );
    assert_color(&v.render(), WHITE);
    gate.release("fast", ".a{background:red}");
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    let events = v.drain_events();
    assert_eq!(invalidated(&events), 1, "{events:?}");
    assert_eq!(finished(&events), 1);
    // The very first frame already has the sheet: green was never shown.
    assert_color(&v.render(), RED);
    assert_eq!(v.pump(Instant::now()).next_wakeup, None);
}

/// Two sheets that arrive in reverse order still cascade in document order.
#[test]
fn document_order_wins_over_arrival_order() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    load(&mut v, &page(&format!("{}{}", link("a"), link("b"))));
    assert_eq!(v.pending_subresources(), 2);
    // `b` (later in the document) arrives first and is applied alone.
    gate.release("b", ".a{background:blue}");
    pump_until(&mut v, |v| v.stylesheet_stats().applied == 1);
    v.pump(Instant::now() + Duration::from_secs(3));
    assert_color(&v.render(), BLUE);
    // `a` arrives second but sits before `b`: `b` still wins. Appending would make it red.
    gate.release("a", ".a{background:red}");
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_eq!(v.stylesheet_stats().applied, 2);
    assert_color(&v.render(), BLUE);
}

/// An `@import` inside a late sheet loads asynchronously, once the sheet is known, and keeps
/// its place before the importing sheet's own rules.
#[test]
fn an_import_in_a_late_sheet_loads_async_and_keeps_its_position() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    load(&mut v, &page(&link("s")));
    wait_for(|| gate.started() == [site("s")]);
    gate.release("s", "@import \"i.css\"; .a{background:red}");
    pump_until(&mut v, |v| v.stylesheet_stats().applied == 1);
    // The import is discovered only now, and is pending.
    wait_for(|| gate.started().contains(&site("i")));
    assert_eq!(v.pending_subresources(), 1);
    assert_eq!(v.stylesheet_stats().pending, 1);
    assert!(
        v.drain_events()
            .iter()
            .all(|e| !matches!(e, ViewEvent::LoadFinished { .. }))
    );
    v.pump(Instant::now() + Duration::from_secs(3));
    assert_color(&v.render(), RED);
    // The import's rule is earlier in the cascade than the sheet's own: red keeps winning, and
    // the import's other property shows (it moves the box).
    gate.release("i", ".a{background:blue;margin-left:20px}");
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_eq!(v.stylesheet_stats().applied, 2);
    let frame = v.render();
    assert_eq!(px(&frame, 3, 3), WHITE);
    assert_eq!(px(&frame, 25, 3), RED);
    assert_eq!(finished(&v.drain_events()), 1);
}

/// `stop()` gives up pending sheets: cancelled, counted failed, `LoadFinished`, late results
/// dropped, and the page paints.
#[test]
fn stop_cancels_pending_sheets() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    load(
        &mut v,
        &page(&format!(
            "<style>.a{{background:green}}</style>{}",
            link("slow")
        )),
    );
    wait_for(|| gate.started().len() == 1);
    assert_color(&v.render(), WHITE);
    v.drain_events();
    v.stop();
    let events = v.drain_events();
    assert_eq!(finished(&events), 1, "{events:?}");
    assert_eq!(invalidated(&events), 1, "the blocked page is released");
    assert_eq!(v.pending_subresources(), 0);
    wait_for(|| gate.cancelled("slow"));
    v.pump(Instant::now());
    assert_eq!(v.stylesheet_stats().failed, 1);
    assert_eq!(v.stylesheet_stats().pending, 0);
    assert_color(&v.render(), GREEN);
    // A late answer is dropped.
    gate.release("slow", ".a{background:red}");
    std::thread::sleep(Duration::from_millis(50));
    v.pump(Instant::now());
    assert_color(&v.render(), GREEN);
    assert_eq!(v.stylesheet_stats().applied, 0);
}

/// A new navigation cancels the previous page's sheet fetches and drops their results.
#[test]
fn a_new_navigation_cancels_pending_sheets() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    load(&mut v, &page(&link("slow")));
    wait_for(|| gate.started().len() == 1);
    v.load_html(&page("<style>.a{background:blue}</style>"), u(BASE));
    v.pump(Instant::now());
    wait_for(|| gate.cancelled("slow"));
    assert_eq!(v.pending_subresources(), 0);
    gate.release("slow", ".a{background:red}");
    std::thread::sleep(Duration::from_millis(50));
    v.pump(Instant::now());
    assert_color(&v.render(), BLUE);
    assert_eq!(v.stylesheet_stats().links, 0);
}

/// A failing sheet is skipped as before: counted failed, the page goes on and finishes.
#[test]
fn a_failed_sheet_is_skipped_and_the_load_finishes() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    load(
        &mut v,
        &page(&format!(
            "<style>.a{{background:green}}</style>{}",
            link("bad")
        )),
    );
    gate.answer("bad", Gate::Fail);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    let s = v.stylesheet_stats();
    assert_eq!((s.failed, s.applied, s.blocked), (1, 0, 0));
    assert_color(&v.render(), GREEN);
    assert_eq!(finished(&v.drain_events()), 1);
}

struct BlockAds;
impl ResourcePolicy for BlockAds {
    fn resource_request(&self, request: &ResourceRequest) -> ResourceDecision {
        if request.url.path().contains("ads") {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

/// The resource policy is asked on the worker; a blocked sheet is never requested, is reported
/// once and does not stop the page.
#[test]
fn a_blocked_sheet_is_reported_and_never_fetched() {
    let gate = Gated::new();
    let mut v = deferred(&gate, Some(Arc::new(BlockAds)));
    load(
        &mut v,
        &page(&format!(
            "<style>.a{{background:green}}</style>{}{}",
            link("ads"),
            link("ok")
        )),
    );
    gate.release("ok", ".a{background:blue}");
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    let events = v.drain_events();
    let blocked: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ResourceBlocked {
                url, destination, ..
            } => Some((url.to_string(), *destination)),
            _ => None,
        })
        .collect();
    assert_eq!(blocked, [(site("ads"), Destination::Style)]);
    assert_eq!(finished(&events), 1);
    let s = v.stylesheet_stats();
    assert_eq!((s.applied, s.failed, s.blocked), (1, 1, 1));
    assert_eq!(gate.started(), [site("ok")]);
    assert_color(&v.render(), BLUE);
}

/// `LoadMode::Immediate` stays deterministic: `http(s)` sheets are fetched inline during the
/// load, so the page is complete, painted and finished when `load_html` returns.
#[test]
fn immediate_mode_fetches_inline() {
    let gate = Gated::new();
    gate.release("a", ".a{background:red}");
    let f: Arc<dyn Fetcher> = gate.clone();
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 100,
            height: 60,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(f),
            policy: None,
        },
    );
    assert_eq!(v.load_mode(), LoadMode::Immediate);
    v.load_html(&page(&link("a")), u(BASE));
    assert_eq!(v.pending_subresources(), 0);
    assert_eq!(v.stylesheet_stats().applied, 1);
    let events = v.drain_events();
    assert_eq!(finished(&events), 1);
    assert_color(&v.render(), RED);
    // No worker was needed (the fetch ran on this thread).
    assert_eq!(gate.max_running.load(Ordering::SeqCst), 1);
}

/// In `Immediate` mode a sheet that finds the 2 s budget used up is fetched asynchronously and
/// restyles the page when it arrives (it is neither dropped nor blocks longer).
#[test]
fn immediate_mode_hands_over_sheets_past_the_budget() {
    let gate = Gated::new();
    // `slow` answers (with an error) only after the 2 s budget is gone; `late` is then async.
    gate.release("late", ".a{background:red}");
    let g = gate.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2200));
        g.answer("slow", Gate::Fail);
    });
    let f: Arc<dyn Fetcher> = gate.clone();
    let engine = Engine::new(EngineConfig::default());
    let mut v = engine.create_view_with(
        ViewConfig {
            width: 100,
            height: 60,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(f),
            policy: None,
        },
    );
    let start = Instant::now();
    v.load_html(&page(&format!("{}{}", link("slow"), link("late"))), u(BASE));
    assert!(start.elapsed() >= Duration::from_secs(2));
    assert_eq!(v.stylesheet_stats().failed, 1);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_eq!(v.stylesheet_stats().applied, 1);
    assert_color(&v.render(), RED);
}

/// The sheet that was on its way when the budget ended is not lost either: the end of the budget
/// says nothing about it.
#[test]
fn immediate_mode_finishes_the_sheet_the_budget_cut_off() {
    let gate = Gated::new();
    let g = gate.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2200));
        g.release("slow", ".a{background:red}");
    });
    let f: Arc<dyn Fetcher> = gate.clone();
    let mut v = Engine::new(EngineConfig::default()).create_view_with(
        ViewConfig {
            width: 100,
            height: 60,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(f),
            policy: None,
        },
    );
    v.load_html(&page(&link("slow")), u(BASE));
    assert_eq!(v.stylesheet_stats().failed, 0);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_eq!(v.stylesheet_stats().applied, 1);
    assert_color(&v.render(), RED);
}

/// A `<link>` whose `href` changes, or that is inserted, after the load starts an async load;
/// a removed one drops its sheet at the next restyle.
#[test]
fn link_mutations_load_async_and_removal_drops_the_sheet() {
    let gate = Gated::new();
    gate.release("a", ".a{background:red}");
    let mut v = deferred(&gate, None);
    load(
        &mut v,
        &page(&format!(
            "<link id=l rel=stylesheet href=\"{}\">",
            site("a")
        )),
    );
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    v.pump(Instant::now());
    assert_color(&v.render(), RED);

    // href changes to a sheet that is not there yet: restyled without it, then with it.
    v.mutate(|d| {
        let l = d.element_by_id("l").unwrap();
        d.set_attribute(l, "href", &site("b"));
    });
    v.pump(Instant::now());
    assert_eq!(v.pending_subresources(), 1);
    assert_color(&v.render(), WHITE);
    gate.release("b", ".a{background:blue}");
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_color(&v.render(), BLUE);

    // A new link is inserted.
    v.mutate(|d| {
        let head = d.elements_by_tag("head")[0];
        let l = d.create_element("link");
        d.set_attribute(l, "id", "n");
        d.set_attribute(l, "rel", "stylesheet");
        d.set_attribute(l, "href", &site("c"));
        d.append_child(head, l);
    });
    v.pump(Instant::now());
    assert_eq!(v.pending_subresources(), 1);
    gate.release("c", ".a{background:green}");
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_color(&v.render(), GREEN);

    // Removing the inserted link drops its sheet.
    v.mutate(|d| {
        let n = d.element_by_id("n").unwrap();
        d.detach(n);
    });
    v.pump(Instant::now());
    assert_color(&v.render(), BLUE);
}

/// 1100 links: at most 1024 sheets are loaded, with at most `MAX_CONCURRENT_FETCHES_PER_VIEW`
/// fetches at a time; the rest is counted as skipped.
#[test]
fn the_page_cap_holds_for_async_sheets() {
    let gate = Gated::new();
    for i in 0..100 {
        gate.release(&format!("s{i}"), ".a{background:red}");
    }
    let mut v = deferred(&gate, None);
    // Each arrival collects all the sheets, so most of them come with the page.
    let mut links = "<link rel=stylesheet href='data:text/css,.b{color:red}'>".repeat(1000);
    links.extend((0..100).map(|i| link(&format!("s{i}"))));
    load(&mut v, &page(&links));
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    let s = v.stylesheet_stats();
    assert_eq!(s.applied, 1024, "{s:?}");
    assert_eq!(s.imports_skipped, 76, "{s:?}");
    assert!(gate.max_running.load(Ordering::SeqCst) <= 6);
    assert_eq!(gate.started().len(), 24);
    assert_color(&v.render(), RED);
}

/// A sheet that is only preloaded does not hold up the first paint and applies nothing; `load`
/// waits for it. Once a link applies it while it is still on its way, it is an ordinary sheet.
#[test]
fn a_preloaded_sheet_does_not_hold_up_the_first_paint() {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let gate = Gated::new();
            let mut v = deferred_with(&gate, None, true);
            let head = format!(
                "<style>.a{{background:blue}}</style>\
                 <link id=l rel=preload as=style href=\"{}\">",
                site("late")
            );
            load(&mut v, &page(&head));
            assert_color(&v.render(), BLUE);
            assert_eq!(v.pending_subresources(), 1);
            assert_eq!(v.stylesheet_stats().links, 0);
            assert!(v.evaluate_script("document.getElementById('l').rel='stylesheet'"));
            v.pump(Instant::now());
            assert_color(&v.render(), BLUE);
            gate.release("late", ".a{background:red}");
            pump_until(&mut v, |v| v.pending_subresources() == 0);
            assert_color(&v.render(), RED);
            assert_eq!(gate.started().len(), 1);
        })
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

/// The late sheet of the `@starting-style` tests: `.a` is blue, transitions its background, and
/// starts red.
const FADE_SHEET: &str = ".a{background:rgb(0,0,255);transition:background-color 1s linear}\
                          @starting-style{.a{background:rgb(255,0,0)}}";

/// Pumps at the fixed instant `t0` until no subresource is pending (5 s at most), so that a
/// transition the late sheet starts starts at `t0`.
fn pump_at_until_loaded(v: &mut View, t0: Instant) {
    let end = Instant::now() + Duration::from_secs(5);
    while v.pending_subresources() > 0 {
        assert!(Instant::now() < end, "timed out");
        v.pump(t0);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// `@starting-style` rules in a sheet that arrives before the first paint: the sheet is part
/// of the document's first styles, so the page has no before-change styles and `.a` fades in
/// from its starting style (red). The transitions of the styles computed at the build are
/// dropped.
#[test]
fn starting_styles_of_a_sheet_that_arrives_before_the_first_paint() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    load(&mut v, &page(&link("fade")));
    assert_color(&v.render(), WHITE);
    gate.release("fade", FADE_SHEET);
    let t0 = Instant::now();
    pump_at_until_loaded(&mut v, t0);
    let status = v.pump(t0);
    assert!(status.next_wakeup.is_some(), "a transition runs");
    // From the starting style (red), half way at 500 ms, blue at the end.
    assert_color(&v.render(), RED);
    v.pump(t0 + Duration::from_millis(500));
    assert_color(&v.render(), PURPLE);
    let status = v.pump(t0 + Duration::from_millis(1000));
    assert_color(&v.render(), BLUE);
    assert_eq!(status.next_wakeup, None);
}

/// A sheet that arrives before the first paint is part of the first styles: the styles the
/// build computed are no before-change style, so a transition declared in the sheet does not
/// start from them (green) without a starting style; blue applies at once.
#[test]
fn a_sheet_that_arrives_before_the_first_paint_has_no_before_change_style() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    load(
        &mut v,
        &page(&format!(
            "<style>.a{{background:rgb(0,128,0);transition:background-color 1s linear}}</style>{}",
            link("late")
        )),
    );
    assert_color(&v.render(), WHITE);
    gate.release("late", ".a{background:rgb(0,0,255)}");
    let t0 = Instant::now();
    pump_at_until_loaded(&mut v, t0);
    let status = v.pump(t0);
    assert_eq!(status.next_wakeup, None, "no transition starts");
    assert_color(&v.render(), BLUE);
}

/// A transition the styles of the build started from a starting style is dropped when a sheet
/// arrives before the first paint: the first styles transition from the starting style of the
/// new sheets (red to blue, now 2 s), starting at the arrival, not from where the build's
/// transition had got.
#[test]
fn a_sheet_that_arrives_before_the_first_paint_restarts_the_first_transition() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    let start = Instant::now();
    load(
        &mut v,
        &page(&format!(
            "<style>body{{margin:0}}.a{{width:10px;height:10px;background:rgb(0,0,255);\
             transition:background-color 1s linear}}\
             @starting-style{{.a{{background:rgb(255,0,0)}}}}</style>{}",
            link("late")
        )),
    );
    // The build's transition (red to blue, 1 s) runs while the first paint waits.
    let status = v.pump(start + Duration::from_millis(500));
    assert!(status.next_wakeup.is_some(), "the build's transition runs");
    assert_color(&v.render(), WHITE);
    gate.release("late", ".a{transition-duration:2s}");
    let t0 = start + Duration::from_millis(600);
    pump_at_until_loaded(&mut v, t0);
    let status = v.pump(t0);
    assert!(status.next_wakeup.is_some(), "a transition runs");
    // Restarted at the arrival from red (not 60% of the way to blue).
    assert_color(&v.render(), RED);
    v.pump(t0 + Duration::from_millis(500));
    assert_color(&v.render(), [191, 0, 64, 255]);
    v.pump(t0 + Duration::from_millis(1000));
    assert_color(&v.render(), PURPLE);
    v.pump(t0 + Duration::from_millis(1500));
    assert_color(&v.render(), [64, 0, 191, 255]);
    let status = v.pump(t0 + Duration::from_millis(2000));
    assert_color(&v.render(), BLUE);
    assert_eq!(status.next_wakeup, None);
}

/// A sheet that arrives after the page was painted without it: `.a` was rendered, so it has a
/// before-change style and transitions from it (transparent), not from its starting style.
#[test]
fn starting_styles_of_a_sheet_that_arrives_after_the_first_paint() {
    let gate = Gated::new();
    let mut v = deferred(&gate, None);
    load(&mut v, &page(&link("fade")));
    let wake = v.pump(Instant::now()).next_wakeup.expect("deadline");
    v.pump(wake);
    assert_color(&v.render(), WHITE);
    gate.release("fade", FADE_SHEET);
    let t0 = wake + Duration::from_millis(100);
    pump_at_until_loaded(&mut v, t0);
    v.pump(t0);
    assert_color(&v.render(), WHITE);
    v.pump(t0 + Duration::from_millis(500));
    assert_color(&v.render(), [128, 128, 255, 255]);
    let status = v.pump(t0 + Duration::from_millis(1000));
    assert_color(&v.render(), BLUE);
    assert_eq!(status.next_wakeup, None);
}

/// A page without a script gets its script context late. An image or a sheet that is there
/// before says so all the same, to the handler in its attribute.
#[test]
fn handlers_of_a_page_without_scripts_hear_of_what_arrives_before_it_is_parsed() {
    let gate = Gated::new();
    let mut v = deferred_with(&gate, None, true);
    gate.release("early", ".b{color:red}");
    let image = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='9' height='9'/>";
    let body = format!(
        "<img src=\"{image}\" onload='console.log(`image`)'>\
         <link rel=stylesheet href='{}' onload='console.log(`sheet`)'>{}<p>text</p>",
        site("early"),
        link("late")
    );
    load(&mut v, &format!("<!DOCTYPE html><body>{body}"));
    let mut said = Vec::new();
    let mut hear = |v: &mut View| {
        said.extend(v.drain_events().into_iter().filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        }));
        said.sort();
        said.clone()
    };
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(200) {
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
    hear(&mut v);
    gate.release("late", ".a{color:red}");
    let mut end = false;
    pump_until(&mut v, |v| {
        end |= v.pending_subresources() == 0;
        end
    });
    v.pump(Instant::now());
    v.pump(Instant::now());
    assert_eq!(hear(&mut v), ["image", "sheet"]);
}
