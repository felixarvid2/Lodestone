//! A panic inside the JavaScript engine (a Boa 0.22 bug a page can reach) never escapes to the
//! embedder: the context that panicked is dropped, scripting ends for its document only, and the
//! view keeps pumping and rendering (`ScriptHost::guarded`).

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, CancelToken, Engine, EngineConfig, FetchError, FetchRequest, FetchResponse, Fetcher,
    LoadMode, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/page";
const HTML: (&str, &str) = ("Content-Type", "text/html");

/// A stale prototype slot after a lazy global was installed: the reviewer's trigger. The global
/// is `o`'s prototype; the flush at the checkpoint after `ImageData` (canvas, a lazy binding)
/// redefines its placeholders.
const LAZY_GLOBAL: &str = "const o = Object.create(window); window.zzz = 1; \
    const f = () => o.zzz; f(); f(); ImageData; setTimeout(f);";

/// The same Boa bug with no lazy binding: the page turns its own prototype accessor into a data
/// property after a site cached a property found after it.
const OWN_ACCESSOR: &str = "const p = { get a() { return 1 } }; \
    for (let i = 0; i < 20; i++) p['k' + i] = i; \
    const o = Object.create(p); const f = () => o.k19; f(); \
    Object.defineProperty(p, 'a', { value: 2 }); f();";

/// `boom()` panics in Boa when called (the [`OWN_ACCESSOR`] bug inside one function).
const BOOM: &str = "function boom() { const p = { get a() { return 1 } }; \
    for (let i = 0; i < 20; i++) p['k' + i] = i; \
    const o = Object.create(p); const f = () => o.k19; f(); \
    Object.defineProperty(p, 'a', { value: 2 }); return f(); }";

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn srcdoc(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;")
}

fn view(html: &str) -> View {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    view_with(mock)
}

fn view_with(fetcher: Arc<dyn Fetcher>) -> View {
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = e.create_view_with(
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

/// Pumps until `done` holds for the events so far (or a few seconds pass).
fn pump_until(v: &mut View, done: impl Fn(&[ViewEvent]) -> bool) -> Vec<ViewEvent> {
    let start = Instant::now();
    let mut events = Vec::new();
    while !done(&events) && start.elapsed() < Duration::from_secs(5) {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        std::thread::sleep(Duration::from_millis(2));
    }
    events
}

fn console(events: &[ViewEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.as_str()),
            _ => None,
        })
        .collect()
}

fn engine_errors(events: &[ViewEvent]) -> usize {
    events
        .iter()
        .filter(|e| {
            matches!(e, ViewEvent::ScriptError { message } if message.contains("internal engine error"))
        })
        .count()
}

/// A frame that logs `tick` every few milliseconds, to show it keeps running.
fn ticking_frame() -> String {
    format!(
        r#"<iframe srcdoc="{}"></iframe>"#,
        srcdoc("<script>let n = 0; setInterval(() => console.log('tick ' + n++), 5)</script>")
    )
}

fn check_page_panic(script: &str) {
    let html = format!(
        "<p>page</p>{}<script>setTimeout(() => console.log('page later'), 200); {script}</script>",
        ticking_frame()
    );
    let mut v = view(&html);
    let mut events = pump_until(&mut v, |e| engine_errors(e) > 0);
    assert_eq!(engine_errors(&events), 1, "{events:?}");
    // The view goes on: the frame's timer keeps firing, the page's own timer never does, a new
    // page script does not run, and the page renders.
    let ticks = console(&events)
        .iter()
        .filter(|m| m.starts_with("tick"))
        .count();
    events.extend(pump_until(&mut v, |e| {
        console(e).iter().filter(|m| m.starts_with("tick")).count() > 5
    }));
    std::thread::sleep(Duration::from_millis(250));
    v.pump(Instant::now());
    events.extend(v.drain_events());
    let lines = console(&events);
    assert!(
        lines.iter().filter(|m| m.starts_with("tick")).count() > ticks + 5,
        "{lines:?}"
    );
    assert!(!lines.contains(&"page later"), "{lines:?}");
    assert!(!v.evaluate_script("console.log('again')"));
    let frame = v.render();
    assert!(
        frame.width > 0 && frame.rgba.iter().any(|&b| b != 255),
        "{frame:?}"
    );
    assert_eq!(engine_errors(&events), 1, "{events:?}");
}

#[test]
fn a_panic_in_a_page_timer_ends_the_pages_scripting_only() {
    big_stack(|| check_page_panic(LAZY_GLOBAL));
}

#[test]
fn a_panic_while_the_page_is_parsed_ends_the_pages_scripting_only() {
    big_stack(|| check_page_panic(OWN_ACCESSOR));
}

#[test]
fn a_panic_in_a_frame_ends_that_frames_scripting_only() {
    big_stack(|| {
        let html = format!(
            r#"<iframe srcdoc="{}"></iframe>{}
            <script>let n = 0; setInterval(() => console.log('page ' + n++), 5)</script>"#,
            srcdoc(&format!("<script>{LAZY_GLOBAL}</script>")),
            ticking_frame()
        );
        let mut v = view(&html);
        let events = pump_until(&mut v, |e| {
            engine_errors(e) > 0
                && console(e).iter().filter(|m| m.starts_with("page")).count() > 5
                && console(e).iter().filter(|m| m.starts_with("tick")).count() > 5
        });
        assert_eq!(engine_errors(&events), 1, "{events:?}");
        let lines = console(&events);
        assert!(
            lines.iter().filter(|m| m.starts_with("page")).count() > 5,
            "{lines:?}"
        );
        assert!(
            lines.iter().filter(|m| m.starts_with("tick")).count() > 5,
            "{lines:?}"
        );
        assert!(v.evaluate_script("console.log('page again')"));
        let frame = v.render();
        assert!(frame.width > 0, "{frame:?}");
    });
}

#[test]
fn a_panic_in_a_domcontentloaded_listener_ends_the_pages_scripting_only() {
    big_stack(|| {
        check_page_panic(&format!(
            "{BOOM}; document.addEventListener('DOMContentLoaded', boom);"
        ))
    });
}

fn ticks(events: &[ViewEvent], prefix: &str) -> usize {
    console(events)
        .iter()
        .filter(|m| m.starts_with(prefix))
        .count()
}

/// A frame whose `listen` script makes it panic later, next to a page and a frame that tick.
fn check_frame_panic(listen: &str, page: &str, act: impl FnOnce(&mut View) -> Vec<ViewEvent>) {
    let html = format!(
        r#"<iframe srcdoc="{}"></iframe>{}
        <script>let n = 0; setInterval(() => console.log('page ' + n++), 5); {page}</script>"#,
        srcdoc(&format!(
            "<script>{BOOM}; {listen}; console.log('frame ready')</script>"
        )),
        ticking_frame()
    );
    let mut v = view(&html);
    let mut events = pump_until(&mut v, |e| console(e).contains(&"frame ready"));
    assert_eq!(engine_errors(&events), 0, "{events:?}");
    events.extend(act(&mut v));
    let (page, tick) = (ticks(&events, "page"), ticks(&events, "tick"));
    events.extend(pump_until(&mut v, |e| {
        engine_errors(e) > 0 && ticks(e, "page") > 5 && ticks(e, "tick") > 5
    }));
    assert_eq!(engine_errors(&events), 1, "{events:?}");
    assert!(ticks(&events, "page") > page + 5, "{events:?}");
    assert!(ticks(&events, "tick") > tick + 5, "{events:?}");
    assert!(v.evaluate_script("console.log('page again')"));
    assert!(v.render().width > 0);
}

#[test]
fn a_panic_in_a_frames_visibilitychange_listener_ends_that_frames_scripting_only() {
    big_stack(|| {
        check_frame_panic("document.onvisibilitychange = boom", "", |v| {
            // Hidden pages run their timers slowly: show it again once the frame has panicked.
            v.set_visible(false);
            let events = pump_until(v, |e| engine_errors(e) > 0);
            v.set_visible(true);
            events
        });
    });
}

#[test]
fn a_panic_in_a_frames_message_listener_ends_that_frames_scripting_only() {
    big_stack(|| {
        check_frame_panic("onmessage = boom", "", |v| {
            assert!(v.evaluate_script(
                "document.querySelector('iframe').contentWindow.postMessage('x', '*')"
            ));
            Vec::new()
        });
    });
}

/// Answers `/slow.js` only when cancelled (or after 20 s).
struct Hang(Arc<MockFetcher>);

impl Fetcher for Hang {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.url.path() == "/slow.js" {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(20) {
                if cancel.is_cancelled() {
                    return Err(FetchError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.0.fetch(req, cancel)
    }
}

#[test]
fn a_frame_that_panicked_gives_up_its_script_loads() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let html = format!(
            r#"<iframe srcdoc="{}"></iframe>"#,
            srcdoc(&format!(
                "<script async src=/slow.js></script><script>{BOOM}; boom()</script>"
            ))
        );
        mock.respond(PAGE, 200, &[HTML], html.as_bytes());
        let mut v = view_with(Arc::new(Hang(mock)));
        let events = pump_until(&mut v, |e| {
            e.iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        });
        assert_eq!(engine_errors(&events), 1, "{events:?}");
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. })),
            "the page's load finishes: {events:?}"
        );
        assert_eq!(v.pending_subresources(), 0);
    });
}
