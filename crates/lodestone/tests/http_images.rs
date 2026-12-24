//! Asynchronous `http(s)` images (M3.7 part 2): `<img>` and `background-image` fetched on the
//! worker pool through a `MockFetcher` (no network), applied by `pump()`. Pixels: a block
//! image or box at the top left of a page with no margin.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, CancelToken, Destination, Engine, EngineConfig, FetchError, FetchRequest,
    FetchResponse, Fetcher, Frame, ResourceDecision, ResourcePolicy, ResourceRequest, Url, View,
    ViewConfig, ViewEvent, ViewServices,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn png(w: u32, h: u32, c: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let data: Vec<u8> = (0..w * h).flat_map(|_| c).collect();
        writer.write_image_data(&data).unwrap();
    }
    out
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn assert_px(f: &Frame, want: [u8; 4]) {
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

fn view_with(fetcher: Option<Arc<dyn Fetcher>>, policy: Option<Arc<dyn ResourcePolicy>>) -> View {
    let engine = Engine::new(EngineConfig::default());
    engine.create_view_with(
        ViewConfig {
            width: 100,
            height: 60,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher,
            policy,
        },
    )
}

fn img_page(imgs: &str) -> String {
    format!("<!DOCTYPE html><html><body style=\"margin:0\">{imgs}</body></html>")
}

fn block_img(src: &str) -> String {
    format!("<img src=\"{src}\" width=10 height=10 style=\"display:block\">")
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

fn settle(v: &mut View) {
    pump_until(v, |v| v.pending_subresources() == 0);
}

fn finished(events: &[ViewEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        .count()
}

fn requests_for(fetcher: &MockFetcher, url: &str) -> usize {
    fetcher
        .calls()
        .iter()
        .filter(|c| c.url.as_str() == url)
        .count()
}

#[test]
fn an_http_image_appears_after_pumping_and_load_finished_waits_for_it() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond(
        "http://example.test/a.png",
        200,
        &[("Content-Type", "image/png")],
        &png(4, 4, RED),
    );
    let mut v = view_with(Some(fetcher.clone()), None);
    v.load_html(
        &img_page(&block_img("http://example.test/a.png")),
        u("http://example.test/"),
    );
    // Pending: the specified 10x10 box is there but the image is not.
    assert_eq!(v.pending_subresources(), 1);
    assert_eq!(v.image_stats().pending, 1);
    assert_px(&v.render(), WHITE);
    let early = v.drain_events();
    assert_eq!(finished(&early), 0, "LoadFinished waits for the image");

    let mut events = Vec::new();
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    events.extend(v.drain_events());
    assert_eq!(finished(&events), 1);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ViewEvent::FrameInvalidated))
    );
    let frame = v.render();
    assert_px(&frame, RED);
    // The image is scaled to the specified 10x10 box and only there.
    assert_eq!(px(&frame, 9, 9), RED);
    assert_eq!(px(&frame, 11, 11), WHITE);
    let s = v.image_stats();
    assert_eq!((s.decoded, s.failed, s.pending, s.urls), (1, 0, 0, 1));
    let calls = fetcher.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].destination, Destination::Image);
}

#[test]
fn two_elements_with_one_url_make_one_fetch() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("http://example.test/a.png", 200, &[], &png(2, 2, BLUE));
    let mut v = view_with(Some(fetcher.clone()), None);
    let imgs = format!(
        "{}{}",
        block_img("http://example.test/a.png"),
        block_img("/a.png#frag")
    );
    v.load_html(&img_page(&imgs), u("http://example.test/"));
    settle(&mut v);
    let frame = v.render();
    assert_eq!(px(&frame, 3, 3), BLUE);
    assert_eq!(px(&frame, 3, 13), BLUE, "the second element got it too");
    assert_eq!(requests_for(&fetcher, "http://example.test/a.png"), 1);
    assert_eq!(v.image_stats().decoded, 1);
}

#[test]
fn mixed_content_images_are_fetched_over_https() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("https://cdn.test/a.png", 200, &[], &png(2, 2, RED));
    // No answer for the http URL: it must not be asked.
    let mut v = view_with(Some(fetcher.clone()), None);
    v.load_html(
        &img_page(&block_img("http://cdn.test/a.png")),
        u("https://example.test/"),
    );
    settle(&mut v);
    assert_px(&v.render(), RED);
    let calls = fetcher.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].url.as_str(), "https://cdn.test/a.png");
}

struct BlockContaining(&'static str);

impl ResourcePolicy for BlockContaining {
    fn resource_request(&self, request: &ResourceRequest) -> ResourceDecision {
        assert_eq!(request.destination, Destination::Image);
        if request.url.as_str().contains(self.0) {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

#[test]
fn the_resource_policy_blocks_an_image_and_reports_it() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("http://example.test/ads.png", 200, &[], &png(2, 2, RED));
    fetcher.respond("http://example.test/ok.png", 200, &[], &png(2, 2, BLUE));
    let mut v = view_with(
        Some(fetcher.clone()),
        Some(Arc::new(BlockContaining("ads"))),
    );
    let imgs = format!(
        "{}{}",
        block_img("http://example.test/ads.png"),
        block_img("http://example.test/ok.png")
    );
    let nav = v.load_html(&img_page(&imgs), u("http://example.test/"));
    settle(&mut v);
    let events = v.drain_events();
    let blocked: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ResourceBlocked {
                nav: n,
                url,
                destination,
            } => {
                assert_eq!((*n, *destination), (nav, Destination::Image));
                Some(url.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(blocked, ["http://example.test/ads.png"]);
    let frame = v.render();
    assert_eq!(px(&frame, 3, 3), WHITE, "blocked image stays broken");
    assert_eq!(px(&frame, 3, 13), BLUE);
    assert_eq!(requests_for(&fetcher, "http://example.test/ads.png"), 0);
    assert_eq!(
        finished(&events),
        1,
        "a blocked image still settles the load"
    );
}

/// A fetcher that answers every URL with a red PNG once released, and records whether it saw
/// the cancel token fire while waiting.
struct Gated {
    started: AtomicUsize,
    running: AtomicUsize,
    max_running: AtomicUsize,
    open: AtomicBool,
    saw_cancel: AtomicBool,
    honour_cancel: bool,
    body: Vec<u8>,
    seen: Mutex<Vec<Url>>,
}

impl Gated {
    fn new(honour_cancel: bool) -> Arc<Gated> {
        Arc::new(Gated {
            started: AtomicUsize::new(0),
            running: AtomicUsize::new(0),
            max_running: AtomicUsize::new(0),
            open: AtomicBool::new(false),
            saw_cancel: AtomicBool::new(false),
            honour_cancel,
            body: png(2, 2, RED),
            seen: Mutex::new(Vec::new()),
        })
    }
}

impl Fetcher for Gated {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        self.seen.lock().unwrap().push(req.url.clone());
        self.started.fetch_add(1, Ordering::SeqCst);
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_running.fetch_max(now, Ordering::SeqCst);
        let end = Instant::now() + Duration::from_secs(10);
        let mut result = Err(FetchError::TimedOut);
        while Instant::now() < end {
            if self.honour_cancel && cancel.is_cancelled() {
                self.saw_cancel.store(true, Ordering::SeqCst);
                result = Err(FetchError::Cancelled);
                break;
            }
            if self.open.load(Ordering::SeqCst) {
                result = Ok(FetchResponse::new(
                    200,
                    Vec::new(),
                    Box::new(std::io::Cursor::new(self.body.clone())),
                ));
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.running.fetch_sub(1, Ordering::SeqCst);
        result
    }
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

#[test]
fn a_new_navigation_cancels_pending_images() {
    let gate = Gated::new(true);
    let mut v = view_with(Some(gate.clone()), None);
    v.load_html(
        &img_page(&block_img("http://example.test/slow.png")),
        u("http://example.test/"),
    );
    wait_for(|| gate.started.load(Ordering::SeqCst) == 1);
    assert_eq!(v.pending_subresources(), 1);
    let first = v.drain_events();
    assert_eq!(finished(&first), 0);

    v.load_html(&img_page(""), u("http://example.test/other"));
    wait_for(|| gate.saw_cancel.load(Ordering::SeqCst));
    assert_eq!(v.pending_subresources(), 0);
    let events = v.drain_events();
    assert_eq!(
        finished(&events),
        1,
        "only the new page's load finishes, the old one never does"
    );
    for _ in 0..5 {
        v.pump(Instant::now());
    }
    assert_eq!(v.image_stats().decoded, 0);
    assert_px(&v.render(), WHITE);
}

#[test]
fn a_late_result_of_the_old_page_never_applies_to_the_new_one() {
    // The fetcher ignores the cancel token and answers after the navigation.
    let gate = Gated::new(false);
    let mut v = view_with(Some(gate.clone()), None);
    let imgs = block_img("http://example.test/slow.png");
    v.load_html(&img_page(&imgs), u("http://example.test/"));
    wait_for(|| gate.started.load(Ordering::SeqCst) == 1);
    v.load_html(
        "<!DOCTYPE html><body style=\"margin:0\">no images",
        u("http://example.test/other"),
    );
    gate.open.store(true, Ordering::SeqCst);
    wait_for(|| gate.running.load(Ordering::SeqCst) == 0);
    for _ in 0..5 {
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(v.image_stats().urls, 0);
    assert_eq!(v.image_stats().decoded, 0);
    assert_px(&v.render(), WHITE);
}

#[test]
fn stop_gives_up_pending_images_and_finishes_the_load() {
    let gate = Gated::new(true);
    let mut v = view_with(Some(gate.clone()), None);
    v.load_html(
        &img_page(&block_img("http://example.test/slow.png")),
        u("http://example.test/"),
    );
    wait_for(|| gate.started.load(Ordering::SeqCst) == 1);
    v.drain_events();
    v.stop();
    assert_eq!(v.pending_subresources(), 0);
    assert_eq!(finished(&v.drain_events()), 1);
    wait_for(|| gate.saw_cancel.load(Ordering::SeqCst));
    assert_eq!(v.image_stats().failed, 1);
}

#[test]
fn a_404_and_a_non_image_stay_broken() {
    let fetcher = Arc::new(MockFetcher::new());
    // A valid PNG body with a 404 status is not used.
    fetcher.respond("http://example.test/missing.png", 404, &[], &png(2, 2, RED));
    fetcher.respond(
        "http://example.test/page.png",
        200,
        &[("Content-Type", "image/png")],
        b"<html>not an image</html>",
    );
    fetcher.fail(
        "http://example.test/down.png",
        FetchError::Network("refused".into()),
    );
    let mut v = view_with(Some(fetcher.clone()), None);
    let imgs = format!(
        "{}{}{}",
        block_img("http://example.test/missing.png"),
        block_img("http://example.test/page.png"),
        block_img("http://example.test/down.png")
    );
    v.load_html(&img_page(&imgs), u("http://example.test/"));
    settle(&mut v);
    let frame = v.render();
    for y in [3, 13, 23] {
        assert_eq!(px(&frame, 3, y), WHITE, "row {y}");
    }
    let s = v.image_stats();
    assert_eq!((s.decoded, s.failed, s.pending), (0, 3, 0));
    assert_eq!(finished(&v.drain_events()), 1);
}

#[test]
fn the_size_caps_apply() {
    let fetcher = Arc::new(MockFetcher::new());
    // Over the 16 MiB encoded limit.
    fetcher.respond(
        "http://example.test/huge.png",
        200,
        &[],
        &vec![0u8; 16 * 1024 * 1024 + 1],
    );
    // A small file that claims more than 65535 pixels on a side.
    fetcher.respond(
        "http://example.test/wide.png",
        200,
        &[],
        &png(65536, 1, RED),
    );
    fetcher.respond("http://example.test/ok.png", 200, &[], &png(2, 2, BLUE));
    let mut v = view_with(Some(fetcher.clone()), None);
    let imgs = format!(
        "{}{}{}",
        block_img("http://example.test/huge.png"),
        block_img("http://example.test/wide.png"),
        block_img("http://example.test/ok.png")
    );
    v.load_html(&img_page(&imgs), u("http://example.test/"));
    settle(&mut v);
    let frame = v.render();
    assert_eq!(px(&frame, 3, 3), WHITE);
    assert_eq!(px(&frame, 3, 13), WHITE);
    assert_eq!(px(&frame, 3, 23), BLUE);
    let s = v.image_stats();
    assert_eq!((s.decoded, s.failed), (1, 2));
}

#[test]
fn an_http_background_image_loads_too() {
    let fetcher = Arc::new(MockFetcher::new());
    // `bg.png` resolves against the document: http://example.test/dir/bg.png
    fetcher.respond("http://example.test/dir/bg.png", 200, &[], &png(2, 2, RED));
    let mut v = view_with(Some(fetcher.clone()), None);
    v.load_html(
        "<!DOCTYPE html><body style=\"margin:0\"><div style=\"width:10px;height:10px;\
         background-image:url(bg.png)\"></div></body>",
        u("http://example.test/dir/"),
    );
    assert_eq!(v.pending_subresources(), 1);
    assert_px(&v.render(), WHITE);
    settle(&mut v);
    assert_px(&v.render(), RED);
    assert_eq!(requests_for(&fetcher, "http://example.test/dir/bg.png"), 1);
}

#[test]
fn an_img_and_a_background_share_one_fetch() {
    let fetcher = Arc::new(MockFetcher::new());
    fetcher.respond("http://example.test/a.png", 200, &[], &png(2, 2, RED));
    let mut v = view_with(Some(fetcher.clone()), None);
    v.load_html(
        "<!DOCTYPE html><body style=\"margin:0\"><div style=\"width:10px;height:10px;\
         background-image:url(a.png)\"></div>\
         <img src=a.png width=10 height=10 style=\"display:block\"></body>",
        u("http://example.test/"),
    );
    settle(&mut v);
    let frame = v.render();
    assert_eq!(px(&frame, 3, 3), RED);
    assert_eq!(px(&frame, 3, 13), RED);
    assert_eq!(requests_for(&fetcher, "http://example.test/a.png"), 1);
}

#[test]
fn without_a_fetcher_http_images_stay_broken() {
    let mut v = view_with(None, None);
    v.load_html(
        &img_page(&block_img("http://example.test/a.png")),
        u("http://example.test/"),
    );
    assert_eq!(v.pending_subresources(), 0);
    assert_eq!(finished(&v.drain_events()), 1);
    let s = v.image_stats();
    assert_eq!((s.decoded, s.failed, s.pending), (0, 1, 0));
    assert_px(&v.render(), WHITE);
}

#[test]
fn the_in_flight_cap_queues_the_rest() {
    let gate = Gated::new(true);
    let mut v = view_with(Some(gate.clone()), None);
    let total = 20;
    let imgs: String = (0..total)
        .map(|i| format!("<img src=\"http://example.test/{i}.png\" width=1 height=1>"))
        .collect();
    v.load_html(&img_page(&imgs), u("http://example.test/"));
    assert_eq!(v.pending_subresources(), total);
    // Fetches start, but never more than the per-view cap (6; the pool has 4 threads).
    wait_for(|| gate.started.load(Ordering::SeqCst) >= 4);
    std::thread::sleep(Duration::from_millis(100));
    let started = gate.started.load(Ordering::SeqCst);
    assert!(
        started <= 6,
        "{started} fetches started before any finished"
    );
    assert_eq!(v.pending_subresources(), total);
    // Releasing them lets the queue drain; every image settles.
    gate.open.store(true, Ordering::SeqCst);
    settle(&mut v);
    assert_eq!(gate.seen.lock().unwrap().len(), total);
    assert!(gate.max_running.load(Ordering::SeqCst) <= 6);
    let s = v.image_stats();
    assert_eq!((s.decoded, s.pending), (total, 0));
    assert_eq!(finished(&v.drain_events()), 1);
}

#[test]
fn svg_is_an_inert_image_and_requires_its_declared_network_type() {
    let m = Arc::new(MockFetcher::new());
    let svg = br#"<svg width="10" height="10" onload="fetch('/ignored')">
        <script>fetch('/ignored')</script><style>@import url('/ignored')</style>
        <rect width="10" height="10" fill="red"/><image href="/ignored"/>
        <use href="https://a.test/ignored"/></svg>"#;
    let a = "https://a.test/s.svg";
    let b = "https://a.test/not.svg";
    let guard = ("X-Content-Type-Options", "nosniff");
    m.respond(
        a,
        200,
        &[("Content-Type", "image/svg+xml; charset=utf-8"), guard],
        svg,
    )
    .respond(b, 200, &[("Content-Type", "image/png"), guard], svg);
    let mut v = view_with(Some(m.clone()), None);
    v.load_html(
        &img_page(&(block_img(a) + &block_img(b))),
        Url::parse("https://a.test/").unwrap(),
    );
    settle(&mut v);
    assert_eq!(m.calls().len(), 2);
    let frame = v.render();
    assert_eq!(px(&frame, 5, 5), RED);
    assert_ne!(px(&frame, 5, 15), RED);
    assert_eq!(v.image_stats().failed, 1);
}

/// `View::stop` gives up the running and the queued image fetches (more images than the
/// workers take at once, and a CSS background) of a page and of a frame document; pumping,
/// painting, resizing (a relayout) and the late answers after it never start one again.
#[test]
fn stop_never_restarts_running_or_queued_image_fetches_in_pages_or_frames() {
    for frame in [false, true] {
        let gate = Gated::new(true);
        let mut v = view_with(Some(gate.clone()), None);
        let mut imgs: String = (0..10)
            .map(|i| block_img(&format!("http://example.test/{i}.png")))
            .collect();
        imgs.push_str("<div style=\"width:10px;height:10px;background-image:url(http://example.test/bg.png)\"></div>");
        let html = if frame {
            img_page(&format!(
                "<iframe style=\"width:90px;height:50px\" srcdoc='{}'></iframe>",
                img_page(&imgs).replace('"', "&quot;")
            ))
        } else {
            img_page(&imgs)
        };
        v.load_html(&html, u("http://example.test/"));
        // Until no more fetches start: a worker that has its job but has not run yet (on a busy
        // machine) would count after the stop.
        let (mut before, mut still) = (0, 0);
        while before == 0 || still < 50 {
            v.pump(Instant::now());
            std::thread::sleep(Duration::from_millis(4));
            let n = gate.started.load(Ordering::SeqCst);
            still = if n == before { still + 1 } else { 0 };
            before = n;
        }
        v.stop();
        for i in 0..20 {
            v.pump(Instant::now());
            let _ = v.render();
            if i == 5 {
                v.resize(ViewConfig {
                    width: 120,
                    height: 80,
                    scale_factor: 1.0,
                });
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        gate.open.store(true, Ordering::SeqCst);
        for _ in 0..20 {
            v.pump(Instant::now());
            let _ = v.render();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(before < 11, "{before}");
        assert_eq!(
            gate.started.load(Ordering::SeqCst),
            before,
            "frame: {frame}"
        );
        assert_eq!(gate.seen.lock().unwrap().len(), before);
        assert_eq!(v.pending_subresources(), 0);
    }
}

// ---- a full worker pool -----------------------------------------------------------------------

/// Serves `mock`, but a request whose path starts with `/slow` hangs until `open` is set.
struct SlowPaths {
    mock: Arc<MockFetcher>,
    open: AtomicBool,
}

impl Fetcher for SlowPaths {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.url.path().starts_with("/slow") {
            while !self.open.load(Ordering::SeqCst) {
                if cancel.is_cancelled() {
                    return Err(FetchError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.mock.fetch(req, cancel)
    }
}

const BLUE_PNG: &str = "http://example.test/blue.png";

/// An engine whose worker pool and queue are full of hanging image fetches (14 views of 6 images
/// each: 84 jobs for 16 workers and 64 queue slots; the views are returned, they must live as
/// long as the test needs the pool full), a fetcher for more views of it (`blue.png` answers
/// at once) and the gate of the hanging fetches.
fn full_engine() -> (Engine, Arc<SlowPaths>, Arc<MockFetcher>, Vec<View>) {
    let mock = Arc::new(MockFetcher::new());
    let red = png(2, 2, RED);
    for f in 0..14 {
        for i in 0..6 {
            let url = format!("http://example.test/slow{f}-{i}.png");
            mock.respond(&url, 200, &[("Content-Type", "image/png")], &red);
        }
    }
    mock.respond(
        BLUE_PNG,
        200,
        &[("Content-Type", "image/png")],
        &png(2, 2, BLUE),
    );
    let slow = Arc::new(SlowPaths {
        mock: mock.clone(),
        open: AtomicBool::new(false),
    });
    let engine = Engine::new(EngineConfig::default());
    let mut fillers: Vec<View> = (0..14)
        .map(|f| {
            let mut v = view_on(&engine, slow.clone());
            let imgs: String = (0..6)
                .map(|i| block_img(&format!("http://example.test/slow{f}-{i}.png")))
                .collect();
            v.load_html(&img_page(&imgs), u("http://example.test/"));
            v
        })
        .collect();
    // Jobs the queue refused before the workers took theirs are submitted again by the
    // fillers' pumps until the queue is full.
    let fill = Instant::now();
    while fill.elapsed() < Duration::from_millis(400) {
        for v in &mut fillers {
            v.pump(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        fillers
            .iter()
            .map(View::pending_subresources)
            .sum::<usize>(),
        84
    );
    (engine, slow, mock, fillers)
}

fn view_on(engine: &Engine, fetcher: Arc<dyn Fetcher>) -> View {
    engine.create_view_with(
        ViewConfig {
            width: 100,
            height: 60,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher),
            policy: None,
        },
    )
}

/// Pumps `v` on the real clock for `ms` milliseconds, keeping its events.
fn pump_for(v: &mut View, ms: u64, events: &mut Vec<ViewEvent>) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A page image the engine's full worker queue refuses waits (pending, holding `LoadFinished`)
/// instead of failing for good, and loads once the pool has room.
#[test]
fn a_page_image_the_full_pool_refuses_loads_once_the_pool_has_room() {
    let (engine, slow, mock, _fillers) = full_engine();
    let mut v = view_on(&engine, slow.clone());
    v.load_html(&img_page(&block_img(BLUE_PNG)), u("http://example.test/"));
    let mut events = v.drain_events();
    pump_for(&mut v, 500, &mut events);
    assert_eq!(requests_for(&mock, BLUE_PNG), 0);
    assert_eq!(v.pending_subresources(), 1);
    assert_eq!(v.image_stats().failed, 0);
    assert_eq!(finished(&events), 0);
    assert_px(&v.render(), WHITE);
    // The burst ends: the refused image is submitted again and arrives.
    slow.open.store(true, Ordering::SeqCst);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    events.extend(v.drain_events());
    assert_eq!(finished(&events), 1);
    assert_eq!(requests_for(&mock, BLUE_PNG), 1);
    assert_eq!((v.image_stats().decoded, v.image_stats().failed), (1, 0));
    assert_px(&v.render(), BLUE);
}

/// The images of a document that wait for the full pool fail together once the pump clock (the
/// embedder's, here ahead of real time) passes the document's deadline, and the load finishes.
#[test]
fn a_page_image_fails_when_the_pool_stays_full_past_the_pump_clock_deadline() {
    let (engine, slow, mock, _fillers) = full_engine();
    let mut v = view_on(&engine, slow.clone());
    let imgs = format!(
        "{}{}",
        block_img(BLUE_PNG),
        block_img("http://example.test/b2.png")
    );
    v.load_html(&img_page(&imgs), u("http://example.test/"));
    let t = Instant::now() + Duration::from_secs(3600);
    let mut events = v.drain_events();
    v.pump(t);
    v.pump(t + Duration::from_secs(9));
    events.extend(v.drain_events());
    assert_eq!(v.pending_subresources(), 2);
    assert_eq!(finished(&events), 0);
    v.pump(t + Duration::from_secs(10));
    events.extend(v.drain_events());
    assert_eq!(v.pending_subresources(), 0);
    assert_eq!(v.image_stats().failed, 2);
    assert_eq!(finished(&events), 1);
    assert_eq!(requests_for(&mock, BLUE_PNG), 0);
    // Later room in the pool does not bring them back.
    slow.open.store(true, Ordering::SeqCst);
    pump_for(&mut v, 200, &mut events);
    assert_eq!(requests_for(&mock, BLUE_PNG), 0);
    assert_px(&v.render(), WHITE);
}

/// `View::stop` gives up an image that waits for the full pool: it stays broken and is never
/// requested.
#[test]
fn stop_gives_up_an_image_waiting_for_the_full_pool() {
    let (engine, slow, mock, _fillers) = full_engine();
    let mut v = view_on(&engine, slow.clone());
    v.load_html(&img_page(&block_img(BLUE_PNG)), u("http://example.test/"));
    v.pump(Instant::now());
    v.drain_events();
    assert_eq!(v.pending_subresources(), 1);
    v.stop();
    assert_eq!(v.pending_subresources(), 0);
    assert_eq!(finished(&v.drain_events()), 1);
    slow.open.store(true, Ordering::SeqCst);
    let mut events = Vec::new();
    pump_for(&mut v, 300, &mut events);
    assert_eq!(requests_for(&mock, BLUE_PNG), 0);
    assert_eq!(v.image_stats().failed, 1);
}

/// A frame's image the full pool refuses waits like the page's (counted in
/// `pending_subresources`) and loads once the pool has room.
#[test]
fn a_frames_image_the_full_pool_refuses_loads_once_the_pool_has_room() {
    let (engine, slow, mock, _fillers) = full_engine();
    let mut v = view_on(&engine, slow.clone());
    let frame = format!(
        "<style>body{{margin:0}}</style>{}",
        block_img(BLUE_PNG).replace('"', "'")
    );
    v.load_html(
        &img_page(&format!(
            "<iframe srcdoc=\"{frame}\" style=\"border:0;width:50px;height:50px;display:block\">\
             </iframe>"
        )),
        u("http://example.test/"),
    );
    let mut events = v.drain_events();
    pump_for(&mut v, 500, &mut events);
    assert_eq!(requests_for(&mock, BLUE_PNG), 0);
    assert_eq!(v.pending_subresources(), 1);
    assert_eq!(finished(&events), 0);
    assert_px(&v.render(), WHITE);
    slow.open.store(true, Ordering::SeqCst);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    events.extend(v.drain_events());
    assert_eq!(finished(&events), 1);
    assert_eq!(requests_for(&mock, BLUE_PNG), 1);
    assert_px(&v.render(), BLUE);
}

/// An image whose box has its own size is shown without a layout, and the page is as after one.
#[test]
fn an_image_that_cannot_move_anything_needs_no_layout() {
    let size = "width:20px;height:10px";
    // The page, the place of a red pixel (if any) and whether it is laid out again.
    type Case = (&'static str, Option<(u32, u32)>, bool);
    let cases: &[Case] = &[
        (
            "<img src=/a.png style='display:block;SIZE'>",
            Some((3, 3)),
            false,
        ),
        ("ab <img src=/a.png style='SIZE'> cd<p>e</p>", None, false),
        (
            "<div style='position:relative'><img src=/a.png \
             style='position:absolute;left:5px;top:5px;max-width:50%;SIZE'></div>",
            Some((8, 8)),
            false,
        ),
        (
            "<table><tr><td><img src=/a.png srcset='/a.png 2x' style='SIZE'><td>x</table>",
            None,
            false,
        ),
        (
            "<img src=/a.png style='display:none'><img src=/gone.png alt=text style='display:none'>",
            None,
            false,
        ),
        (
            "<div style='SIZE;background-image:url(/a.png)'></div>",
            Some((3, 3)),
            false,
        ),
        (
            "<img src=/a.png style='display:block'><p>x</p>",
            Some((1, 1)),
            true,
        ),
        (
            "<img src=/a.png style='display:block;width:20px'>x",
            Some((3, 3)),
            true,
        ),
        (
            "<div style='display:flex'><img src=/a.png style='SIZE'>x</div>",
            Some((3, 3)),
            true,
        ),
        ("<img src=/gone.png alt=text style='SIZE'>", None, true),
    ];
    for &(html, red, layout) in cases {
        let html = html.replace("SIZE", size);
        let fetcher = Arc::new(MockFetcher::new());
        fetcher.respond("http://example.test/a.png", 200, &[], &png(4, 8, RED));
        fetcher.respond("http://example.test/gone.png", 404, &[], b"");
        let mut v = view_with(Some(fetcher), None);
        v.load_html(&img_page(&html), u("http://example.test/"));
        let before = v.debug_counters();
        settle(&mut v);
        let n = v.debug_counters().relayouts - before.relayouts;
        assert_eq!(n > 0, layout, "{html}: {n} layouts");
        let frame = v.render();
        if let Some((x, y)) = red {
            assert_eq!(px(&frame, x, y), RED, "{html}");
        }
        if !html.contains("background-image") {
            v.debug_check_incremental_layout()
                .unwrap_or_else(|e| panic!("{html}: {e}"));
        }
    }
}

#[test]
fn content_images_that_arrive_late_move_what_follows() {
    // Before the image is there its place is empty; then the text box is as wide as it, in the
    // page and in a frame.
    let page = |src: &str| {
        format!(
            "<!DOCTYPE html><style>body{{margin:0;line-height:0}}p{{margin:0}}\
             p::before{{content:url({src})}}i{{display:inline-block;width:10px;height:10px;\
             background:#00f}}</style><p><i></i></p>"
        )
    };
    let site = "http://example.test/";
    let late = || {
        let fetcher = Arc::new(MockFetcher::new());
        fetcher.respond(&format!("{site}a.png"), 200, &[], &png(30, 10, RED));
        view_with(Some(fetcher), None)
    };
    let row = |v: &mut View| {
        let f = v.render();
        [px(&f, 5, 5), px(&f, 35, 5), px(&f, 45, 5)]
    };
    let mut v = late();
    v.load_html(&page("a.png"), u(site));
    assert_eq!(row(&mut v), [BLUE, WHITE, WHITE]);
    settle(&mut v);
    assert_eq!(row(&mut v), [RED, BLUE, WHITE]);

    let mut v = late();
    let frame = page("a.png").replace('"', "&quot;");
    v.load_html(
        &format!(
            "<!DOCTYPE html><body style='margin:0'><iframe style='border:0;width:90px;\
             height:40px' srcdoc=\"{frame}\"></iframe>"
        ),
        u(site),
    );
    settle(&mut v);
    pump_until(&mut v, |v| v.pending_subresources() == 0);
    assert_eq!(row(&mut v), [RED, BLUE, WHITE]);
}
