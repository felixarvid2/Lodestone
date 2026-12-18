//! A frame document collects its author sheets again when its scripts change them: an inserted,
//! edited or removed `<style>`, an inserted `<link rel=stylesheet>` (loaded as at the build), a
//! CSSOM edit of a `<style>` sheet, adopted sheets and a changed `<base>`, under the frame's own
//! CSP (the build-time policy for inline `<style>`, the policy in force for links).

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::{CancelToken, FetchError, FetchRequest, FetchResponse, Fetcher, MockFetcher};
use lodestone::{
    AllowAll, Destination, Engine, EngineConfig, LoadMode, ResourceDecision, ResourcePolicy,
    ResourceRequest, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/page";
const FRAME: &str = "https://a.test/frame";
const HTML: (&str, &str) = ("Content-Type", "text/html");
const CSS: (&str, &str) = ("Content-Type", "text/css");

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn messages(v: &mut View) -> Vec<String> {
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
            _ => None,
        })
        .collect()
}

/// A page with one 100x100 frame at the top left whose document is `frame` (served with the
/// extra `headers`). The frame's `#a` and `#b` boxes are red unless its scripts say otherwise.
fn view(mock: &Arc<MockFetcher>, headers: &[(&str, &str)], frame: &str) -> View {
    let mut frame_headers = vec![HTML];
    frame_headers.extend_from_slice(headers);
    mock.respond(FRAME, 200, &frame_headers, frame.as_bytes());
    start(mock, mock.clone(), &[FRAME])
}

/// A page with a 100x100 frame for each of `frames`, one below the other, fetched through
/// `fetcher` (`mock` serves the page).
fn start(mock: &Arc<MockFetcher>, fetcher: Arc<dyn Fetcher>, frames: &[&str]) -> View {
    let mut v = start_keeping_events(mock, fetcher, frames);
    messages(&mut v);
    v
}

/// [`start`] with the events of the load left in the queue.
fn start_keeping_events(
    mock: &Arc<MockFetcher>,
    fetcher: Arc<dyn Fetcher>,
    frames: &[&str],
) -> View {
    let iframes: String = frames
        .iter()
        .map(|f| format!("<iframe src={f}></iframe>"))
        .collect();
    mock.respond(
        PAGE,
        200,
        &[HTML],
        format!(
            "<style>body{{margin:0}}iframe{{border:0;width:100px;height:100px;display:block}}\
             </style>{iframes}"
        )
        .as_bytes(),
    );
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
    v.load_url(PAGE);
    v
}

/// The frame's base styles: no margin, two red 50x50 boxes (`#a` at y 0, `#b` at y 50).
const BOXES: &str = "body{margin:0}div{width:50px;height:50px;background:rgb(255,0,0)}";

/// Pumps until the frame logged `done` (or a few seconds passed), then a little longer.
fn wait_done(v: &mut View) {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut out = messages(v);
    while !out.iter().any(|m| m == "done") && Instant::now() < deadline {
        v.pump(Instant::now());
        out.extend(messages(v));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(out.iter().any(|m| m == "done"), "{out:?}");
    // Sheets a script inserted arrive from the worker pool on a later pump.
    let tail = Instant::now();
    while tail.elapsed() < Duration::from_millis(300) {
        v.pump(Instant::now());
        messages(v);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn pixel(v: &mut View, x: usize, y: usize) -> [u8; 4] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    f.rgba[i..i + 4].try_into().unwrap()
}

/// The colours of `#a` and `#b`.
fn boxes(v: &mut View) -> ([u8; 4], [u8; 4]) {
    (pixel(v, 10, 10), pixel(v, 10, 60))
}

fn fetched(mock: &MockFetcher, url: &str) -> bool {
    mock.calls().iter().any(|r| r.url.as_str() == url)
}

/// A frame document whose script (run after its `load`) is `script`, then logs `done`.
fn frame(head: &str, script: &str) -> String {
    format!(
        "<head><style nonce=n>{BOXES}</style>{head}</head><body><div id=a></div><div id=b></div>\
         <script nonce=n>onload=()=>{{{script};console.log('done')}};</script></body>"
    )
}

#[test]
fn an_inserted_style_applies() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut v = view(
            &mock,
            &[],
            &frame(
                "",
                "const s=document.createElement('style');\
                 s.textContent='#a{background:rgb(0,0,255)}';document.head.appendChild(s)",
            ),
        );
        wait_done(&mut v);
        assert_eq!(boxes(&mut v), (BLUE, RED));
    });
}

#[test]
fn an_edited_style_applies_its_new_text() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut v = view(
            &mock,
            &[],
            &frame(
                "<style id=s>#a{background:rgb(0,0,255)}</style>",
                "document.getElementById('s').firstChild.data='#a{background:rgb(0,255,0)}'",
            ),
        );
        wait_done(&mut v);
        assert_eq!(boxes(&mut v), (GREEN, RED));
    });
}

#[test]
fn a_removed_style_stops_applying() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut v = view(
            &mock,
            &[],
            &frame(
                "<style id=s>#a{background:rgb(0,0,255)}</style>",
                "document.getElementById('s').remove()",
            ),
        );
        wait_done(&mut v);
        assert_eq!(boxes(&mut v), (RED, RED));
    });
}

#[test]
fn an_inserted_link_loads_and_applies() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#b{background:rgb(0,0,255)}",
        );
        let mut v = view(
            &mock,
            &[],
            &frame(
                "",
                "const l=document.createElement('link');l.rel='stylesheet';l.href='/blue.css';\
                 document.head.appendChild(l)",
            ),
        );
        wait_done(&mut v);
        assert!(fetched(&mock, "https://a.test/blue.css"));
        assert_eq!(boxes(&mut v), (RED, BLUE));
        // Fetched for the frame, with the page as the top-level site (cookies).
        let call = mock
            .calls()
            .into_iter()
            .find(|r| r.url.as_str() == "https://a.test/blue.css")
            .unwrap();
        assert_eq!(call.top_level_url.unwrap().as_str(), PAGE);
    });
}

#[test]
fn a_link_whose_disabled_attribute_changes_stops_and_starts_applying() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,0,255)}",
        )
        .respond(
            "https://a.test/green.css",
            200,
            &[CSS],
            b"#b{background:rgb(0,255,0)}",
        );
        let mut v = view(
            &mock,
            &[],
            &frame(
                "<link id=on rel=stylesheet href=/blue.css>\
                 <link id=off rel=stylesheet href=/green.css disabled>",
                "document.getElementById('on').disabled=true;\
                 document.getElementById('off').disabled=false",
            ),
        );
        wait_done(&mut v);
        assert_eq!(boxes(&mut v), (RED, GREEN));
        // Collecting the sheets again reads the frame's sheet cache: nothing is fetched twice.
        let calls = mock.calls();
        for url in ["https://a.test/blue.css", "https://a.test/green.css"] {
            assert_eq!(calls.iter().filter(|r| r.url.as_str() == url).count(), 1);
        }
    });
}

#[test]
fn an_inserted_style_without_the_nonce_is_not_applied() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut v = view(
            &mock,
            &[("Content-Security-Policy", "style-src 'self' 'nonce-n'")],
            &frame(
                "",
                "const s=document.createElement('style');\
                 s.textContent='#a{background:rgb(0,255,0)}';document.head.appendChild(s);\
                 const t=document.createElement('style');t.setAttribute('nonce','n');\
                 t.textContent='#b{background:rgb(0,0,255)}';document.head.appendChild(t)",
            ),
        );
        wait_done(&mut v);
        // The nonce'd one applies, so the sheets were collected again.
        assert_eq!(boxes(&mut v), (RED, BLUE));
    });
}

#[test]
fn an_inserted_link_the_csp_blocks_is_not_fetched() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#b{background:rgb(0,0,255)}",
        )
        .respond(
            "https://b.test/green.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,255,0)}",
        );
        let mut v = view(
            &mock,
            &[("Content-Security-Policy", "style-src 'self' 'nonce-n'")],
            &frame(
                "",
                "for(const h of ['https://b.test/green.css','/blue.css']){\
                 const l=document.createElement('link');l.rel='stylesheet';l.href=h;\
                 document.head.appendChild(l)}",
            ),
        );
        wait_done(&mut v);
        assert!(!fetched(&mock, "https://b.test/green.css"));
        assert!(fetched(&mock, "https://a.test/blue.css"));
        assert_eq!(boxes(&mut v), (RED, BLUE));
    });
}

#[test]
fn a_late_meta_policy_blocks_a_link_inserted_after_it() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,0,255)}",
        );
        let mut v = view(
            &mock,
            &[],
            &frame(
                "",
                "const m=document.createElement('meta');\
                 m.setAttribute('http-equiv','Content-Security-Policy');\
                 m.setAttribute('content',\"style-src 'unsafe-inline'\");\
                 document.head.appendChild(m);\
                 const l=document.createElement('link');l.rel='stylesheet';l.href='/blue.css';\
                 document.head.appendChild(l);\
                 const s=document.createElement('style');\
                 s.textContent='#b{background:rgb(0,255,0)}';document.head.appendChild(s)",
            ),
        );
        wait_done(&mut v);
        assert!(!fetched(&mock, "https://a.test/blue.css"));
        assert_eq!(boxes(&mut v), (RED, GREEN));
    });
}

#[test]
fn cssom_edits_of_a_style_sheet_and_adopted_sheets_apply() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut v = view(
            &mock,
            &[],
            &frame(
                "<style id=s></style>",
                "document.getElementById('s').sheet.insertRule('#a{background:rgb(0,0,255)}',0);\
                 const c=new CSSStyleSheet();c.replaceSync('#b{background:rgb(0,255,0)}');\
                 document.adoptedStyleSheets=[c]",
            ),
        );
        wait_done(&mut v);
        assert_eq!(boxes(&mut v), (BLUE, GREEN));
    });
}

#[test]
fn a_changed_base_resolves_links_against_it() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/one/x.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,0,255)}",
        )
        .respond(
            "https://a.test/two/x.css",
            200,
            &[CSS],
            b"#b{background:rgb(0,255,0)}",
        );
        let mut v = view(
            &mock,
            &[],
            &frame(
                "<base id=base href=/one/><link rel=stylesheet href=x.css>",
                "document.getElementById('base').setAttribute('href','/two/')",
            ),
        );
        wait_done(&mut v);
        assert!(fetched(&mock, "https://a.test/two/x.css"));
        assert_eq!(boxes(&mut v), (RED, GREEN));
    });
}

/// Holds every `/slow*.css` for `delay` (or until the fetch is cancelled), then answers as
/// `mock` does.
struct Slow {
    mock: Arc<MockFetcher>,
    delay: Duration,
}

impl Fetcher for Slow {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.url.path().starts_with("/slow") {
            let start = Instant::now();
            while start.elapsed() < self.delay {
                if cancel.is_cancelled() {
                    return Err(FetchError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.mock.fetch(req, cancel)
    }
}

/// A frame document at `url` whose script inserts a `<link>` to `href` (and logs `done`).
fn inserting(mock: &MockFetcher, url: &str, href: &str) {
    mock.respond(
        url,
        200,
        &[HTML],
        frame(
            "",
            &format!(
                "const l=document.createElement('link');l.rel='stylesheet';l.href='{href}';\
                 document.head.appendChild(l)"
            ),
        )
        .as_bytes(),
    );
}

#[test]
fn a_slow_inserted_link_never_blocks_a_pump_and_applies_when_it_arrives() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/slow.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,0,255)}",
        );
        inserting(&mock, FRAME, "/slow.css");
        let slow = Arc::new(Slow {
            mock: mock.clone(),
            delay: Duration::from_millis(1500),
        });
        let mut v = start(&mock, slow, &[FRAME]);
        let begin = Instant::now();
        let mut longest = Duration::ZERO;
        let mut seen = Vec::new();
        loop {
            // A pump and a render (which synchronises the frames) together.
            let t = Instant::now();
            v.pump(Instant::now());
            let shown = boxes(&mut v).0;
            longest = longest.max(t.elapsed());
            seen.extend(messages(&mut v));
            if shown == BLUE || begin.elapsed() > Duration::from_secs(10) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(seen.iter().any(|m| m == "done"), "{seen:?}");
        assert!(
            longest < Duration::from_millis(500),
            "a pump and render took {longest:?}"
        );
        // The sheet applied on a later pump, after its fetch.
        assert!(begin.elapsed() >= Duration::from_millis(1000));
        assert_eq!(boxes(&mut v), (BLUE, RED));
    });
}

#[test]
fn a_frames_link_loads_while_a_sibling_frames_link_hangs() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/slow.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,255,0)}",
        )
        .respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,0,255)}",
        );
        inserting(&mock, FRAME, "/slow.css");
        inserting(&mock, "https://a.test/frame2", "/blue.css");
        let slow = Arc::new(Slow {
            mock: mock.clone(),
            delay: Duration::from_secs(30),
        });
        let mut v = start(&mock, slow, &[FRAME, "https://a.test/frame2"]);
        let begin = Instant::now();
        while pixel(&mut v, 10, 110) != BLUE && begin.elapsed() < Duration::from_secs(8) {
            v.pump(Instant::now());
            messages(&mut v);
            std::thread::sleep(Duration::from_millis(5));
        }
        // The second frame's `#a` is blue; the first frame's is still red.
        assert_eq!(pixel(&mut v, 10, 110), BLUE);
        assert_eq!(pixel(&mut v, 10, 10), RED);
        assert!(
            begin.elapsed() < Duration::from_secs(5),
            "{:?}",
            begin.elapsed()
        );
    });
}

/// A page `html` loaded in `LoadMode::Deferred` through `fetcher` (`mock` serves the page).
fn deferred(mock: &Arc<MockFetcher>, fetcher: Arc<dyn Fetcher>, html: &str) -> View {
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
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

/// A `srcdoc` frame (100x100 at the top left) whose `#a` is red until `/slow.css` makes it
/// blue.
const SLOW_SRCDOC: &str = "<style>body{margin:0}div{width:50px;height:50px;\
     background:rgb(255,0,0)}</style><link rel=stylesheet href=/slow.css><div id=a></div>";

const FRAME_STYLE: &str =
    "<style>body{margin:0}iframe{border:0;width:100px;height:100px;display:block}</style>";

fn slow_sheet(delay: Duration) -> (Arc<MockFetcher>, Arc<Slow>) {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        "https://a.test/slow.css",
        200,
        &[CSS],
        b"#a{background:rgb(0,0,255)}",
    );
    let slow = Arc::new(Slow {
        mock: mock.clone(),
        delay,
    });
    (mock, slow)
}

#[test]
fn a_script_inserted_srcdoc_frame_never_waits_for_its_sheets_in_deferred_mode() {
    big_stack(|| {
        let (mock, slow) = slow_sheet(Duration::from_millis(1500));
        let mut v = deferred(
            &mock,
            slow,
            &format!(
                "{FRAME_STYLE}<body><script>setTimeout(()=>{{\
                 const f=document.createElement('iframe');\
                 f.setAttribute('srcdoc','{SLOW_SRCDOC}');\
                 document.body.append(f);console.log('done')}},50)</script></body>"
            ),
        );
        let begin = Instant::now();
        let mut longest = Duration::ZERO;
        let mut seen = Vec::new();
        loop {
            let t = Instant::now();
            v.pump(Instant::now());
            let shown = pixel(&mut v, 10, 10);
            longest = longest.max(t.elapsed());
            seen.extend(messages(&mut v));
            if shown == BLUE || begin.elapsed() > Duration::from_secs(10) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(seen.iter().any(|m| m == "done"), "{seen:?}");
        assert!(
            longest < Duration::from_millis(500),
            "a pump and render took {longest:?}"
        );
        assert!(begin.elapsed() >= Duration::from_millis(1000));
        assert_eq!(pixel(&mut v, 10, 10), BLUE);
    });
}

#[test]
fn a_frames_pending_sheet_holds_load_finished_and_counts_as_pending() {
    big_stack(|| {
        let (mock, slow) = slow_sheet(Duration::from_millis(1500));
        let mut v = deferred(
            &mock,
            slow,
            &format!("{FRAME_STYLE}<iframe srcdoc=\"{SLOW_SRCDOC}\"></iframe>",),
        );
        let begin = Instant::now();
        let mut pending_seen = false;
        let mut finished = false;
        while !finished && begin.elapsed() < Duration::from_secs(10) {
            v.pump(Instant::now());
            v.render();
            for e in v.drain_events() {
                finished |= matches!(e, ViewEvent::LoadFinished { .. });
            }
            if !finished && begin.elapsed() > Duration::from_millis(500) {
                // The frame is built by now and its sheet is still being fetched.
                pending_seen |= v.pending_subresources() > 0;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(finished);
        assert!(pending_seen);
        assert!(
            begin.elapsed() >= Duration::from_millis(1000),
            "{:?}",
            begin.elapsed()
        );
        assert_eq!(v.pending_subresources(), 0);
        assert_eq!(pixel(&mut v, 10, 10), BLUE);
    });
}

/// Pumps and renders until `stop` (or 8 s), then 300 ms more, and returns the URLs of the
/// stylesheets reported as `ResourceBlocked` meanwhile, in order.
fn blocked_sheets(v: &mut View, stop: &dyn Fn(&mut View, &[String]) -> bool) -> Vec<String> {
    let (mut logged, mut blocked) = (Vec::new(), Vec::new());
    let mut take = |v: &mut View, logged: &mut Vec<String>| {
        for e in v.drain_events() {
            match e {
                ViewEvent::Console { message, .. } => logged.push(message),
                ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
                ViewEvent::ResourceBlocked {
                    url,
                    destination: Destination::Style,
                    ..
                } => blocked.push(url.to_string()),
                _ => {}
            }
        }
    };
    let begin = Instant::now();
    let mut tail = None;
    loop {
        v.pump(Instant::now());
        v.render();
        take(v, &mut logged);
        if tail.is_none() && (stop(v, &logged) || begin.elapsed() > Duration::from_secs(8)) {
            tail = Some(Instant::now());
        }
        if tail.is_some_and(|t| t.elapsed() > Duration::from_millis(300)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(stop(v, &logged), "{logged:?}");
    blocked
}

/// A frame's sheet its CSP blocks is reported like the page's: one `ResourceBlocked` with
/// destination `Style` per URL, whether its build checked it on the embedder thread (a markup
/// link in `LoadMode::Immediate`) or a worker did (a link its script inserts), and not again
/// when the frame collects its sheets again or another link names the same URL.
#[test]
fn a_frames_sheet_its_csp_blocks_is_reported_once() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        for u in ["https://b.test/inline.css", "https://b.test/worker.css"] {
            mock.respond(u, 200, &[CSS], b"#a{background:rgb(0,0,255)}");
        }
        let insert = "const l=document.createElement('link');l.rel='stylesheet';\
                      l.href='https://b.test/worker.css';document.head.appendChild(l)";
        mock.respond(
            FRAME,
            200,
            &[
                HTML,
                ("Content-Security-Policy", "style-src 'self' 'nonce-n'"),
            ],
            frame(
                "<link rel=stylesheet href=https://b.test/inline.css>",
                &format!(
                    "{insert};setTimeout(()=>{{{insert};\
                     document.head.append(document.createElement('style'));\
                     console.log('again')}},300)"
                ),
            )
            .as_bytes(),
        );
        // Not `view`, which drains the events of the load (where the build reports).
        let mut v = start_keeping_events(&mock, mock.clone(), &[FRAME]);
        let blocked = blocked_sheets(&mut v, &|_, logged| logged.iter().any(|m| m == "again"));
        assert_eq!(
            blocked,
            ["https://b.test/inline.css", "https://b.test/worker.css"]
        );
        assert!(!fetched(&mock, "https://b.test/inline.css"));
        assert!(!fetched(&mock, "https://b.test/worker.css"));
        assert_eq!(boxes(&mut v), (RED, RED));
    });
}

/// Blocks every request whose path contains `blocked`.
struct BlockSome;

impl ResourcePolicy for BlockSome {
    fn resource_request(&self, request: &ResourceRequest) -> ResourceDecision {
        if request.url.path().contains("blocked") {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

/// In `LoadMode::Deferred` a frame's build sends its sheets to the worker pool, where the
/// embedder's resource policy blocks one: it is reported once, the other sheet applies.
#[test]
fn a_frames_sheet_the_embedder_policy_blocks_on_a_worker_is_reported() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/blocked.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,255,0)}",
        )
        .respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,0,255)}",
        )
        .respond(
            PAGE,
            200,
            &[HTML],
            format!(
                "{FRAME_STYLE}<iframe srcdoc=\"<style>body{{margin:0}}div{{width:50px;\
                 height:50px;background:rgb(255,0,0)}}</style>\
                 <link rel=stylesheet href=/blocked.css><link rel=stylesheet href=/blue.css>\
                 <div id=a></div>\"></iframe>"
            )
            .as_bytes(),
        );
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view_with(
            ViewConfig::default(),
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(mock.clone()),
                policy: Some(Arc::new(BlockSome)),
            },
        );
        v.set_load_mode(LoadMode::Deferred);
        v.load_url(PAGE);
        let blocked = blocked_sheets(&mut v, &|v, _| pixel(v, 10, 10) == BLUE);
        assert_eq!(blocked, ["https://a.test/blocked.css"]);
        assert!(!fetched(&mock, "https://a.test/blocked.css"));
        assert!(fetched(&mock, "https://a.test/blue.css"));
        assert_eq!(pixel(&mut v, 10, 10), BLUE);
    });
}

/// Holds every `/slow*` request until `open` is set (or the fetch is cancelled), then answers
/// as `mock` does.
struct Gated {
    mock: Arc<MockFetcher>,
    open: std::sync::atomic::AtomicBool,
}

impl Fetcher for Gated {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.url.path().starts_with("/slow") {
            while !self.open.load(std::sync::atomic::Ordering::SeqCst) {
                if cancel.is_cancelled() {
                    return Err(FetchError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.mock.fetch(req, cancel)
    }
}

/// Hanging sheet fetches that fill the engine's worker pool and its queue (4 frames insert 6
/// links each: 24 jobs for 4 workers and 16 queue slots) delay a later frame's sheet instead
/// of failing it for good: it is submitted again once the pool has room, and applies.
#[test]
fn a_frames_sheet_the_full_pool_refuses_loads_once_the_pool_has_room() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut frames = Vec::new();
        for f in 0..4 {
            let url = format!("https://a.test/hang{f}");
            let links: String = (0..6)
                .map(|i| {
                    format!(
                        "{{const l=document.createElement('link');l.rel='stylesheet';\
                         l.href='/slow{f}-{i}.css';document.head.appendChild(l)}}"
                    )
                })
                .collect();
            mock.respond(&url, 200, &[HTML], frame("", &links).as_bytes());
            for i in 0..6 {
                mock.respond(&format!("https://a.test/slow{f}-{i}.css"), 200, &[CSS], b"");
            }
            frames.push(url);
        }
        mock.respond(
            "https://a.test/blue.css",
            200,
            &[CSS],
            b"#a{background:rgb(0,0,255)}",
        );
        // The last frame inserts its link once the others have filled the pool.
        mock.respond(
            "https://a.test/late",
            200,
            &[HTML],
            frame(
                "",
                "setTimeout(()=>{const l=document.createElement('link');l.rel='stylesheet';\
                 l.href='/blue.css';document.head.appendChild(l);console.log('inserted')},300)",
            )
            .as_bytes(),
        );
        frames.push("https://a.test/late".into());
        let gated = Arc::new(Gated {
            mock: mock.clone(),
            open: false.into(),
        });
        let names: Vec<&str> = frames.iter().map(String::as_str).collect();
        let mut v = start(&mock, gated.clone(), &names);
        // The late frame's `#a` is at y 400.
        let begin = Instant::now();
        let mut inserted = false;
        while begin.elapsed() < Duration::from_secs(8) {
            v.pump(Instant::now());
            inserted |= messages(&mut v).iter().any(|m| m == "inserted");
            if inserted {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(inserted);
        // While the pool is full the sheet waits (it is not requested) and nothing applies.
        let wait = Instant::now();
        while wait.elapsed() < Duration::from_millis(500) {
            v.pump(Instant::now());
            messages(&mut v);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!fetched(&mock, "https://a.test/blue.css"));
        assert_eq!(pixel(&mut v, 10, 410), RED);
        assert!(v.pending_subresources() > 0);
        // The burst ends: the refused sheet is submitted again and applies.
        gated.open.store(true, std::sync::atomic::Ordering::SeqCst);
        let open = Instant::now();
        while pixel(&mut v, 10, 410) != BLUE && open.elapsed() < Duration::from_secs(8) {
            v.pump(Instant::now());
            messages(&mut v);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(pixel(&mut v, 10, 410), BLUE);
        assert!(fetched(&mock, "https://a.test/blue.css"));
    });
}
