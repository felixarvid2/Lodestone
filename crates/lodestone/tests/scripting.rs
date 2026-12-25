//! Inline scripts through the public API (decision D16): `EngineConfig::scripting` off by default,
//! scripts run while the parser reaches them, console and error events, runaway scripts, CSP,
//! `<iframe>` documents. Every test that turns scripting on runs its body on a thread with a
//! 256 MiB stack (the JavaScript parser and VM recurse on the native stack).

use std::sync::Arc;
use std::time::{Duration, Instant};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, ConsoleLevel, Destination, Engine, EngineConfig, Frame, ScriptLimits, Url, View,
    ViewConfig, ViewEvent, ViewServices,
};

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];

/// Runs `body` on a thread with a 256 MiB stack and re-raises its panic.
fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn config() -> ViewConfig {
    ViewConfig {
        width: 200,
        height: 200,
        scale_factor: 1.0,
    }
}

fn view(scripting: bool) -> View {
    let engine = Engine::new(EngineConfig {
        scripting,
        ..Default::default()
    });
    engine.create_view(config(), Box::new(AllowAll))
}

fn url() -> Url {
    Url::parse("https://a.test/").unwrap()
}

/// Loads `html` and returns the view and every event of the load.
fn load(scripting: bool, html: &str) -> (View, Vec<ViewEvent>) {
    let mut v = view(scripting);
    v.load_html(html, url());
    let events = v.drain_events();
    (v, events)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn is(f: &Frame, x: u32, y: u32, want: [u8; 4]) -> bool {
    px(f, x, y)
        .iter()
        .zip(want)
        .all(|(a, b)| a.abs_diff(b) <= 2)
}

fn console(events: &[ViewEvent]) -> Vec<(ConsoleLevel, String)> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { level, message } => Some((*level, message.clone())),
            _ => None,
        })
        .collect()
}

fn messages(events: &[ViewEvent]) -> Vec<String> {
    console(events).into_iter().map(|(_, m)| m).collect()
}

fn errors(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ScriptError { message } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

/// Whether any pixel of `f` is (nearly) `want`.
fn has_color(f: &Frame, want: [u8; 4]) -> bool {
    (0..f.height).any(|y| (0..f.width).any(|x| is(f, x, y, want)))
}

/// A page with a 50 px red `#a` box, then `rest`. The user-agent sheet hides `noscript` always
/// (the HTML rendering section does that only when scripting is on); the page shows it, so that
/// what the parser made of its content can be seen.
fn page(rest: &str) -> String {
    format!(
        "<style>noscript{{display:block}}</style>\
         <body style='margin:0'><div id=a style='height:50px;background:red'></div>{rest}</body>"
    )
}

#[test]
fn scripting_is_off_by_default() {
    assert!(!EngineConfig::default().scripting);
}

#[test]
fn flag_off_a_script_does_not_run_and_noscript_renders() {
    let html = page(
        "<script>document.getElementById('a').setAttribute('style','height:50px;background:blue');\
         console.log('ran')</script>\
         <noscript><div style='height:50px;background:green'></div></noscript>",
    );
    let (mut v, events) = load(false, &html);
    let f = v.render();
    assert!(
        is(&f, 10, 10, RED),
        "the script did not run: {:?}",
        px(&f, 10, 10)
    );
    assert!(is(&f, 10, 60, GREEN), "noscript content renders");
    assert!(console(&events).is_empty() && errors(&events).is_empty());
}

#[test]
fn flag_on_a_script_changes_the_page_and_noscript_does_not_render() {
    big_stack(|| {
        let html = page(
            "<script>document.getElementById('a').setAttribute('style','height:50px;background:blue')</script>\
             <noscript><div style='height:50px;background:green'></div></noscript>",
        );
        let (mut v, events) = load(true, &html);
        let f = v.render();
        assert!(is(&f, 10, 10, BLUE), "the script ran: {:?}", px(&f, 10, 10));
        // The content of `noscript` is raw text now: no green box (the text shows as glyphs).
        assert!(
            !has_color(&f, GREEN),
            "noscript content is not parsed as markup"
        );
        assert!(errors(&events).is_empty(), "{events:?}");
    });
}

#[test]
fn flag_on_without_scripts_the_events_are_the_same_as_flag_off() {
    big_stack(|| {
        let html = "<title>t</title><body><p>plain</p>";
        let (mut off, off_events) = load(false, html);
        let (mut on, on_events) = load(true, html);
        assert_eq!(off_events, on_events);
        assert_eq!(off.render().rgba, on.render().rgba);
    });
}

#[test]
fn scripts_run_in_document_order_and_the_second_sees_the_first() {
    big_stack(|| {
        let html = page(
            "<script>var e = document.getElementById('a'); e.setAttribute('data-x', 'one'); console.log('first')</script>\
             <script>var e = document.getElementById('a'); console.log('second sees ' + e.getAttribute('data-x')); \
             e.setAttribute('style', 'height:50px;background:blue')</script>",
        );
        let (mut v, events) = load(true, &html);
        assert_eq!(messages(&events), ["first", "second sees one"]);
        assert!(is(&v.render(), 10, 10, BLUE));
    });
}

#[test]
fn variables_persist_between_scripts_of_a_page_but_not_between_pages() {
    big_stack(|| {
        let (mut v, events) = load(
            true,
            "<script>var shared = 41</script><script>console.log(shared + 1)</script>",
        );
        assert_eq!(messages(&events), ["42"]);
        v.load_html("<script>console.log(typeof shared)</script>", url());
        assert_eq!(messages(&v.drain_events().to_vec()), ["undefined"]);
    });
}

#[test]
fn markup_insertion_paints_and_does_not_run_fragment_scripts() {
    big_stack(|| {
        let html = r#"<style>body{margin:0} .box{height:40px;background:blue}</style>
            <main><b>replace me</b></main>
            <script>
              const m = document.querySelector('main');
              m.innerHTML = '<div class=box></div><script>console.log("unexpected")<\/script>';
              m.insertAdjacentHTML('beforeend', '<script src="unused.js"><\/script>');
              console.log(m.firstChild.getBoundingClientRect().height);
            </script>
            <script>console.log(document.querySelector('.box').nodeName)</script>"#;
        let (mut v, events) = load(true, html);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["40", "DIV"]);
        assert!(is(&v.render(), 10, 10, BLUE));
        let (mut off, events) = load(false, html);
        assert!(messages(&events).is_empty());
        assert!(!has_color(&off.render(), BLUE));
    });
}

#[test]
fn the_engine_sets_the_script_limits_of_its_pages() {
    big_stack(|| {
        let engine = Engine::new(EngineConfig {
            scripting: true,
            script_limits: ScriptLimits {
                scripts: 2,
                task_deadline: Duration::from_millis(1),
                ..ScriptLimits::default()
            },
            ..Default::default()
        });
        let mut v = engine.create_view(config(), Box::new(AllowAll));
        v.load_html(
            "<script>console.log('a')</script><script>console.log('b')</script>\
             <script>console.log('c')</script>",
            url(),
        );
        let events = v.drain_events();
        assert_eq!(messages(&events), ["a", "b"]);
        assert_eq!(
            errors(&events),
            ["script not run: a page may run at most 2 scripts and 4194304 bytes of script"]
        );
        v.load_html(
            "<script>for (var i = 0; i < 500000; i++) Math.sqrt(i); console.log('done')</script>",
            url(),
        );
        let events = v.drain_events();
        assert!(messages(&events).is_empty(), "{events:?}");
        assert!(
            errors(&events)[0].starts_with("script stopped: deadline exceeded"),
            "{events:?}"
        );
    });
    assert_eq!(
        ScriptLimits::default(),
        ScriptLimits {
            task_deadline: Duration::from_secs(1),
            load_time: Duration::from_secs(5),
            scripts: 1000,
            script_bytes: 4 << 20,
            source_bytes: 1 << 20,
            fetches: 64,
            fetch_wait: Duration::from_secs(10),
        }
    );
    assert_eq!(
        ScriptLimits::renderer(),
        ScriptLimits {
            task_deadline: Duration::from_secs(10),
            load_time: Duration::from_secs(30),
            scripts: 1000,
            script_bytes: 24 << 20,
            source_bytes: 16 << 20,
            fetches: 1024,
            fetch_wait: Duration::from_secs(20),
        }
    );
}

/// Answers `slow.js` after a second and the rest at once.
#[derive(Debug)]
struct SlowScript(MockFetcher);

impl lode_net::Fetcher for SlowScript {
    fn fetch(
        &self,
        req: &lode_net::FetchRequest,
        cancel: &lode_net::CancelToken,
    ) -> Result<lode_net::FetchResponse, lode_net::FetchError> {
        if req.url.path() == "/slow.js" {
            std::thread::sleep(Duration::from_secs(1));
        }
        self.0.fetch(req, cancel)
    }
}

#[test]
fn a_page_waits_for_its_deferred_scripts_as_long_as_the_engine_says() {
    big_stack(|| {
        let mock = MockFetcher::new();
        mock.respond(
            "https://a.test/page",
            200,
            &[("Content-Type", "text/html")],
            b"<script defer src=slow.js onerror=\"console.log('no slow')\"></script>\
              <script defer src=next.js></script>",
        );
        for name in ["slow", "next"] {
            mock.respond(
                &format!("https://a.test/{name}.js"),
                200,
                &[("Content-Type", "text/javascript")],
                format!("console.log('{name}')").as_bytes(),
            );
        }
        let fetcher = Arc::new(SlowScript(mock));
        let run = |fetch_wait: Duration| {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                script_limits: ScriptLimits {
                    fetch_wait,
                    ..ScriptLimits::default()
                },
                ..Default::default()
            });
            let services = ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(fetcher.clone()),
                policy: None,
            };
            let mut v = engine.create_view_with(config(), services);
            v.load_url("https://a.test/page");
            let mut found = Vec::new();
            let end = Instant::now() + Duration::from_secs(20);
            while found.len() < 2 && Instant::now() < end {
                v.pump(Instant::now());
                found.extend(messages(&v.drain_events()));
                std::thread::sleep(Duration::from_millis(5));
            }
            found
        };
        assert_eq!(run(Duration::from_secs(10)), ["slow", "next"]);
        // The scripts that have arrived by then still run.
        let found = run(Duration::from_millis(200));
        assert_eq!(
            found[0],
            "scripts not loaded: a page may wait at most 200ms for its scripts"
        );
        assert!(found.contains(&"no slow".to_string()), "{found:?}");
        assert!(!found.contains(&"slow".to_string()), "{found:?}");
    });
}

#[test]
fn the_engine_sets_the_cap_per_script_and_on_classic_script_fetches() {
    big_stack(|| {
        let big = format!("console.log('big {}')", "x".repeat(1 << 20));
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/page",
            200,
            &[("Content-Type", "text/html")],
            b"<body><script>for (let i = 0; i < 4; i++) {\
                const s = document.createElement('script');\
                s.src = 'https://a.test/s.js?' + i;\
                s.onerror = () => console.log('error ' + i);\
                document.body.append(s);\
              }\
              const b = document.createElement('script');\
              b.src = 'https://a.test/big.js';\
              b.onerror = () => console.log('error big');\
              document.body.append(b);</script>",
        );
        for i in 0..4 {
            mock.respond(
                &format!("https://a.test/s.js?{i}"),
                200,
                &[("Content-Type", "text/javascript")],
                format!("console.log('ran {i}')").as_bytes(),
            );
        }
        mock.respond(
            "https://a.test/big.js",
            200,
            &[("Content-Type", "text/javascript")],
            big.as_bytes(),
        );
        let run = |limits: ScriptLimits| {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                script_limits: limits,
                ..Default::default()
            });
            let mut v = engine.create_view_with(
                config(),
                ViewServices {
                    delegate: Box::new(AllowAll),
                    fetcher: Some(mock.clone()),
                    policy: None,
                },
            );
            v.load_url("https://a.test/page");
            let mut events = Vec::new();
            let end = Instant::now() + Duration::from_secs(20);
            while Instant::now() < end {
                v.pump(Instant::now());
                events.extend(v.drain_events());
                if messages(&events)
                    .iter()
                    .filter(|m| !m.starts_with("script not loaded"))
                    .count()
                    >= 5
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            // The script's own logs, not the engine's warnings about the refusals.
            let mut m: Vec<String> = messages(&events)
                .into_iter()
                .filter(|m| !m.starts_with("script not loaded"))
                .map(|m| m.chars().take(12).collect())
                .collect();
            m.sort();
            m
        };
        // The defaults: a body over 1 MiB fires `error`.
        assert_eq!(
            run(ScriptLimits::default()),
            ["error big", "ran 0", "ran 1", "ran 2", "ran 3"]
        );
        // A renderer's bounds run it; three fetches refuse the fourth and the fifth.
        assert_eq!(
            run(ScriptLimits {
                fetches: 3,
                ..ScriptLimits::renderer()
            }),
            ["error 3", "error big", "ran 0", "ran 1", "ran 2"]
        );
        assert_eq!(
            run(ScriptLimits::renderer()),
            ["big xxxxxxxx", "ran 0", "ran 1", "ran 2", "ran 3"]
        );
    });
}

#[test]
fn the_global_is_a_window_and_the_document_an_html_document() {
    big_stack(|| {
        let html = r#"<script>
            const xml = new DOMParser().parseFromString('<a/>', 'text/xml');
            let illegal = false;
            try { new Window(); } catch (e) { illegal = e instanceof TypeError; }
            console.log([typeof Window, window instanceof Window, window instanceof EventTarget,
                window.constructor === Window, typeof window.addEventListener,
                document instanceof HTMLDocument, document instanceof Document,
                Object.getPrototypeOf(document) === HTMLDocument.prototype,
                xml instanceof XMLDocument, xml instanceof HTMLDocument, illegal].join());
        </script>"#;
        let (_, events) = load(true, html);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            messages(&events),
            ["function,true,true,true,function,true,true,true,true,false,true"]
        );
    });
}

#[test]
fn user_timing_measures_from_navigation_start() {
    // Next.js measures `performance.measure(name, "navigationStart", mark)` before hydration;
    // Bing reads `performance.timing.navigationStart`.
    big_stack(|| {
        let html = r#"<script>
            performance.mark("beforeRender");
            const m = performance.measure("before", "navigationStart", "beforeRender");
            const name = f => { try { f(); return "none"; } catch (e) { return e.name; } };
            const t = performance.timing;
            console.log([m.startTime === 0, m.duration >= 0,
                t.navigationStart === Math.round(performance.timeOrigin),
                t.fetchStart === t.navigationStart, t.loadEventEnd, performance.navigation.type,
                Object.keys(t.toJSON()).length,
                name(() => performance.measure("x", "domComplete")),
                name(() => performance.mark("navigationStart")),
                name(() => new PerformanceMark("fetchStart"))].join());
        </script>"#;
        let (_, events) = load(true, html);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            messages(&events),
            ["true,true,true,true,0,0,21,InvalidAccessError,SyntaxError,SyntaxError"]
        );
    });
}

#[test]
fn dom_parser_does_not_run_scripts_or_replace_the_active_document() {
    big_stack(|| {
        let html = r#"<main>live</main><script>
            const other = new DOMParser().parseFromString(
                '<main>parsed</main><script>console.log("unexpected")<\/script>', 'text/html');
            console.log(other.body.firstChild.textContent);
            console.log(document.body.firstChild.textContent);
        </script>"#;
        let (_, events) = load(true, html);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["parsed", "live"]);
    });
}

#[test]
fn markup_changes_from_a_timer_invalidate_the_rendered_page() {
    big_stack(|| {
        let html = r#"<style>body{margin:0} div{height:40px;background:red} .b{background:blue}</style>
            <div></div><script>
              setTimeout(() => {
                document.querySelector('div').outerHTML = '<div class=b></div>';
                console.log(document.querySelector('.b').nodeName);
              }, 0)
            </script>"#;
        let (mut v, events) = load(true, html);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert!(is(&v.render(), 10, 10, RED));
        v.pump(Instant::now());
        let events = v.drain_events();
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["DIV"]);
        assert!(is(&v.render(), 10, 10, BLUE));
    });
}

#[test]
fn a_script_cannot_see_an_element_after_it() {
    big_stack(|| {
        let html = "<body><script>console.log(document.getElementById('later'));\
                    console.log(document.getElementById('earlier') !== null)</script>\
                    <p id=later>x</p>";
        let html = format!("<p id=earlier>e</p>{html}");
        let (_v, events) = load(true, &html);
        assert_eq!(messages(&events), ["null", "true"]);
    });
}

#[test]
fn a_script_in_the_head_sees_no_body_yet() {
    big_stack(|| {
        let html = "<head><script>console.log(document.documentElement.firstChild.nodeName);\
                    console.log(document.documentElement.nextSibling)</script></head>\
                    <body><script>console.log(document.documentElement.firstChild.nextSibling.nodeName)</script>";
        let (_v, events) = load(true, html);
        assert_eq!(messages(&events), ["HEAD", "null", "BODY"]);
    });
}

#[test]
fn console_events_come_in_order_with_their_levels() {
    big_stack(|| {
        let html = "<script>console.log('a', 1, true); console.info('b'); console.warn('c', null);\
                    console.error('d', undefined, [1, 2]); console.debug('e', {}); console.log()</script>";
        let (_v, events) = load(true, html);
        assert_eq!(
            console(&events),
            [
                (ConsoleLevel::Log, "a 1 true".to_string()),
                (ConsoleLevel::Info, "b".to_string()),
                (ConsoleLevel::Warn, "c null".to_string()),
                (ConsoleLevel::Error, "d undefined 1,2".to_string()),
                (ConsoleLevel::Debug, "e [object Object]".to_string()),
                (ConsoleLevel::Log, String::new()),
            ]
        );
    });
}

#[test]
fn console_events_sit_between_url_changed_and_load_finished() {
    big_stack(|| {
        let (_v, events) = load(true, "<title>t</title><script>console.log('hi')</script>");
        let pos = |f: &dyn Fn(&ViewEvent) -> bool| events.iter().position(f).unwrap();
        let url_changed = pos(&|e| matches!(e, ViewEvent::UrlChanged { .. }));
        let log = pos(&|e| matches!(e, ViewEvent::Console { .. }));
        let title = pos(&|e| matches!(e, ViewEvent::TitleChanged { .. }));
        let finished = pos(&|e| matches!(e, ViewEvent::LoadFinished { .. }));
        assert!(
            url_changed < log && log < title && title < finished,
            "{events:?}"
        );
    });
}

#[test]
fn an_uncaught_error_is_reported_and_the_next_script_runs() {
    big_stack(|| {
        let html = page(
            "<script>console.log('before'); throw new Error('boom'); console.log('never')</script>\
             <script>console.log('after'); document.getElementById('a').setAttribute('style','height:50px;background:blue')</script>",
        );
        let (mut v, events) = load(true, &html);
        assert_eq!(messages(&events), ["before", "after"]);
        let errs = errors(&events);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].contains("boom"), "{}", errs[0]);
        assert!(is(&v.render(), 10, 10, BLUE));
    });
}

#[test]
fn a_thrown_non_error_and_a_type_error_are_reported() {
    big_stack(|| {
        let html = "<script>throw 'plain string'</script><script>null.x</script>\
                    <script>undefinedFunction()</script><script>console.log('alive')</script>";
        let (_v, events) = load(true, html);
        let errs = errors(&events);
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(errs[0].contains("plain string"), "{}", errs[0]);
        assert!(errs[1].contains("TypeError"), "{}", errs[1]);
        assert!(errs[2].contains("ReferenceError"), "{}", errs[2]);
        assert_eq!(messages(&events), ["alive"]);
    });
}

#[test]
fn a_syntax_error_is_reported_and_the_next_script_runs() {
    big_stack(|| {
        let html = "<script>var = ;</script><script>console.log('next')</script>\
                    <script>function (</script><script>console.log('next 2')</script>";
        let (_v, events) = load(true, html);
        let errs = errors(&events);
        assert_eq!(errs.len(), 2, "{errs:?}");
        assert!(errs.iter().all(|e| e.contains("SyntaxError")), "{errs:?}");
        assert_eq!(messages(&events), ["next", "next 2"]);
    });
}

#[test]
fn an_infinite_loop_is_stopped_later_scripts_are_skipped_and_the_page_renders() {
    big_stack(|| {
        let html = page(
            "<script>console.log('start'); while (true) {}</script>\
             <script>console.log('must not run')</script>\
             <script>document.getElementById('a').setAttribute('style','height:50px;background:blue')</script>",
        );
        let started = Instant::now();
        let (mut v, events) = load(true, &html);
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
        assert_eq!(messages(&events), ["start"]);
        let errs = errors(&events);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(
            errs[0].starts_with("script stopped:")
                && errs[0].ends_with("scripting is disabled for this page"),
            "{}",
            errs[0]
        );
        // The later scripts did not run, and the page is still shown.
        let f = v.render();
        assert!(is(&f, 10, 10, RED), "{:?}", px(&f, 10, 10));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        );
    });
}

#[test]
fn a_script_that_passes_the_deadline_poisons_the_page() {
    big_stack(|| {
        // Each call is short and the loop count stays low, so only the 1 s deadline stops it.
        let html = "<script>function f() { for (var i = 0; i < 900000; i++) {} }\
                    for (;;) { f(); }</script><script>console.log('must not run')</script>";
        let (_v, events) = load(true, html);
        assert_eq!(
            errors(&events),
            [
                "script stopped: deadline exceeded in https://a.test/; scripting is disabled for this page"
            ]
        );
        assert!(messages(&events).is_empty());
    });
}

#[test]
fn an_endless_promise_chain_ends_scripting_for_the_page() {
    big_stack(|| {
        let html = "<script>function f() { Promise.resolve().then(f); } f();</script>\
                    <script>console.log('must not run')</script>";
        let (_v, events) = load(true, html);
        // A debug build may reach the 1 s deadline before the 2 000 000 jobs of one checkpoint.
        let errs = errors(&events);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(
            errs[0]
                == "script stopped: too many promise jobs in https://a.test/; scripting is disabled for this page"
                || errs[0]
                    == "script stopped: deadline exceeded in https://a.test/; scripting is disabled for this page",
            "{}",
            errs[0]
        );
        assert!(messages(&events).is_empty());
    });
}

#[test]
fn unbounded_recursion_is_an_ordinary_error() {
    big_stack(|| {
        let html = "<script>function f() { return f() + 1 } f()</script>\
                    <script>console.log('next')</script>";
        let (_v, events) = load(true, html);
        assert_eq!(errors(&events).len(), 1);
        assert_eq!(messages(&events), ["next"]);
    });
}

#[test]
fn data_blocks_and_external_scripts_in_opaque_pages_do_not_run() {
    big_stack(|| {
        let html = "<script type=module>console.log('module')</script>\
                    <script type='text/plain'>console.log('plain')</script>\
                    <script type='application/json'>{\"a\":1}</script>\
                    <script type='text/javascript; charset=utf-8'>console.log('params')</script>\
                    <script src='a.js'>console.log('inline text of an external script')</script>\
                    <script type=module src='m.js'></script>\
                    <script type='text/plain' src='p.js'></script>\
                    <script>console.log('ran')</script>";
        let (_v, events) = load(true, html);
        assert_eq!(
            console(&events),
            [
                (
                    ConsoleLevel::Warn,
                    "external script needs a network document and a fetcher".to_string()
                ),
                (
                    ConsoleLevel::Warn,
                    "external script needs a network document and a fetcher".to_string()
                ),
                (ConsoleLevel::Log, "ran".to_string()),
                // An inline module needs no fetch; it is deferred like a module from a URL.
                (ConsoleLevel::Log, "module".to_string()),
            ]
        );
        assert!(errors(&events).is_empty());
    });
}

#[test]
fn javascript_types_and_languages_run() {
    big_stack(|| {
        let html = "<script type='text/javascript'>console.log(1)</script>\
                    <script type=' APPLICATION/JAVASCRIPT '>console.log(2)</script>\
                    <script type=''>console.log(3)</script>\
                    <script language=javascript>console.log(4)</script>\
                    <script nomodule>console.log(5)</script>\
                    <script language=vbscript>console.log(6)</script>";
        let (_v, events) = load(true, html);
        // `nomodule`: a browser with modules skips the classic fallback.
        assert_eq!(messages(&events), ["1", "2", "3", "4"]);
    });
}

#[test]
fn scripts_in_template_svg_and_unfinished_scripts_do_not_run() {
    big_stack(|| {
        let html = "<template><script>console.log('template')</script></template>\
                    <svg><script>console.log('svg')</script></svg>\
                    <script>console.log('last')</script>\
                    <script>console.log('unfinished')";
        let (_v, events) = load(true, html);
        assert_eq!(messages(&events), ["last"]);
    });
}

#[test]
fn csp_script_src_self_blocks_an_inline_script() {
    big_stack(|| {
        let html = "<head><meta http-equiv='Content-Security-Policy' content=\"script-src 'self'\"></head>\
                    <body><script>console.log('blocked')</script><script>console.log('also blocked')</script>";
        let (_v, events) = load(true, html);
        assert!(messages(&events).is_empty() && errors(&events).is_empty());
        let blocked: Vec<_> = events
            .iter()
            .filter(|e| matches!(e, ViewEvent::ResourceBlocked { .. }))
            .collect();
        // Reported once per page, with the page's URL.
        assert_eq!(blocked.len(), 1, "{events:?}");
        match blocked[0] {
            ViewEvent::ResourceBlocked {
                url, destination, ..
            } => {
                assert_eq!(url, &Url::parse("https://a.test/").unwrap());
                assert_eq!(*destination, Destination::Script);
            }
            _ => unreachable!(),
        }
    });
}

#[test]
fn csp_unsafe_inline_allows_an_inline_script() {
    big_stack(|| {
        let html = "<head><meta http-equiv='Content-Security-Policy' content=\"script-src 'unsafe-inline'\"></head>\
                    <body><script>console.log('allowed')</script>";
        let (_v, events) = load(true, html);
        assert_eq!(messages(&events), ["allowed"]);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, ViewEvent::ResourceBlocked { .. }))
        );
    });
}

#[test]
fn csp_fallback_and_mismatched_script_nonces_or_hashes_block() {
    big_stack(|| {
        for policy in [
            "default-src 'self'",
            "default-src 'none'; script-src 'self'",
            "script-src 'unsafe-inline' 'nonce-other'",
            "script-src 'unsafe-inline' 'sha256-abcdefg='",
            "script-src-elem 'none'",
        ] {
            let html = format!(
                "<head><meta http-equiv=Content-Security-Policy content=\"{policy}\"></head>\
                 <body><script nonce=abc123>console.log('ran')</script>"
            );
            let (_v, events) = load(true, &html);
            assert!(messages(&events).is_empty(), "{policy}: {events:?}");
        }
        // `default-src` with `'unsafe-inline'` allows, and `script-src` overrides `default-src`.
        for policy in [
            "default-src 'unsafe-inline'",
            "default-src 'none'; script-src 'unsafe-inline'",
            "img-src 'none'",
        ] {
            let html = format!(
                "<head><meta http-equiv=Content-Security-Policy content=\"{policy}\"></head>\
                 <body><script>console.log('ran')</script>"
            );
            let (_v, events) = load(true, &html);
            assert_eq!(messages(&events), ["ran"], "{policy}");
        }
    });
}

#[test]
fn csp_meta_after_a_script_does_not_apply_to_it_but_to_the_next() {
    big_stack(|| {
        let html = "<head><script>console.log('first')</script>\
                    <meta http-equiv='Content-Security-Policy' content=\"script-src 'self'\">\
                    <script>console.log('second')</script></head>";
        let (_v, events) = load(true, html);
        assert_eq!(messages(&events), ["first"]);
    });
}

#[test]
fn csp_header_blocks_an_inline_script() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/page",
            200,
            &[
                ("Content-Type", "text/html"),
                ("Content-Security-Policy", "script-src 'self'"),
            ],
            b"<body><script>console.log('blocked')</script>",
        );
        mock.respond(
            "https://a.test/open",
            200,
            &[("Content-Type", "text/html")],
            b"<body><script>console.log('open')</script>",
        );
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view_with(
            config(),
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(mock),
                policy: None,
            },
        );
        v.load_url("https://a.test/page");
        v.pump(Instant::now());
        let events = v.drain_events();
        assert!(messages(&events).is_empty(), "{events:?}");
        assert!(events.iter().any(|e| matches!(
            e,
            ViewEvent::ResourceBlocked {
                destination: Destination::Script,
                ..
            }
        )));
        v.load_url("https://a.test/open");
        v.pump(Instant::now());
        assert_eq!(messages(&v.drain_events().to_vec()), ["open"]);
    });
}

#[test]
fn a_script_in_an_iframe_document_runs_at_the_next_pump_in_its_own_context() {
    big_stack(|| {
        let html = "<body style='margin:0'>\
            <iframe style='display:block;border:0;width:100px;height:100px' srcdoc=\"\
            <body style='margin:0;background:red'>\
            <script>document.body.setAttribute('style','margin:0;background:blue'); console.log('in frame', typeof inPage)</script>\
            <style>noscript{display:block}</style>\
            <noscript><div style='height:40px;background:green'></div></noscript>\"></iframe>\
            <script>var inPage = 1; console.log('in page')</script>";
        let (mut v, mut events) = load(true, html);
        // The parse runs the page's scripts; the frame's wait for the pump.
        assert_eq!(messages(&events), ["in page"]);
        v.pump(std::time::Instant::now());
        events.extend(v.drain_events());
        assert_eq!(messages(&events), ["in page", "in frame undefined"]);
        assert!(errors(&events).is_empty());
        let f = v.render();
        // The frame's script ran (blue) and its `noscript` does not render: a frame document
        // with scripting is parsed with the scripting flag on.
        assert!(is(&f, 50, 80, BLUE), "{:?}", px(&f, 50, 80));
        assert!(is(&f, 50, 10, BLUE), "{:?}", px(&f, 50, 10));
    });
}

#[test]
fn an_xhtml_document_runs_no_script() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/x",
            200,
            &[("Content-Type", "application/xhtml+xml")],
            b"<html xmlns='http://www.w3.org/1999/xhtml'><body><script>console.log('xhtml')</script></body></html>",
        );
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view_with(
            config(),
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(mock),
                policy: None,
            },
        );
        v.load_url("https://a.test/x");
        v.pump(Instant::now());
        let events = v.drain_events();
        assert!(messages(&events).is_empty(), "{events:?}");
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        );
    });
}

#[test]
fn a_console_message_is_cut_at_4_kib() {
    big_stack(|| {
        let html = "<script>console.log('x'.repeat(10000)); console.log('é'.repeat(5000), 'tail');\
                    throw 'y'.repeat(10000)</script>";
        let (_v, events) = load(true, html);
        let msgs = messages(&events);
        assert_eq!(msgs.len(), 2);
        for m in &msgs {
            assert!(m.len() <= 4096 && m.ends_with("..."), "{}", m.len());
        }
        assert!(msgs[0].starts_with("xxx"));
        let errs = errors(&events);
        assert_eq!(errs.len(), 1);
        assert!(
            errs[0].len() <= 4096 && errs[0].ends_with("..."),
            "{}",
            errs[0].len()
        );
    });
}

#[test]
fn a_page_sends_at_most_1000_console_events_and_then_one_warning() {
    big_stack(|| {
        let html = "<script>for (var i = 0; i < 1500; i++) console.log(i)</script>\
                    <script>console.log('later')</script>";
        let (_v, events) = load(true, html);
        let c = console(&events);
        assert_eq!(c.len(), 1001, "1000 messages and one warning");
        assert_eq!(c[0], (ConsoleLevel::Log, "0".to_string()));
        assert_eq!(c[999], (ConsoleLevel::Log, "999".to_string()));
        assert_eq!(
            c[1000],
            (
                ConsoleLevel::Warn,
                "further console messages are dropped".to_string()
            )
        );
    });
}

#[test]
fn a_page_runs_at_most_1000_scripts() {
    big_stack(|| {
        let many = |n: usize| "<script>1</script>".repeat(n);
        let (_v, events) = load(true, &many(1000));
        assert!(errors(&events).is_empty(), "1000 scripts run");
        let (_v, events) = load(true, &many(1001));
        let errs = errors(&events);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].starts_with("script not run:"));
    });
}

#[test]
fn a_page_runs_at_most_4_mib_of_script() {
    big_stack(|| {
        // Five scripts of 1 MiB minus a little: the fifth does not fit in 4 MiB.
        let body = format!("1;{}", " ".repeat((1 << 20) - 100));
        let html = format!("<script>{body}</script>").repeat(5);
        let (_v, events) = load(true, &html);
        let errs = errors(&events);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert!(errs[0].starts_with("script not run:"));
    });
}

#[test]
fn a_script_over_the_size_limit_is_an_error_and_the_next_runs() {
    big_stack(|| {
        let big = format!("<script>{}</script>", "1;".repeat(600_000));
        let html = format!("{big}<script>console.log('next')</script>");
        let (_v, events) = load(true, &html);
        assert_eq!(errors(&events).len(), 1);
        assert_eq!(messages(&events), ["next"]);
    });
}

#[test]
fn timers_do_not_fire_while_the_page_loads_but_from_pump() {
    // Timers set while parsing never run during the load; `pump` runs them (see
    // `script_timers.rs` for the clock, ordering and budgets).
    big_stack(|| {
        let html = "<script>setTimeout(function () { console.log('timer') }, 0);\
                    var id = setInterval(function () { console.log('interval') }, 1000);\
                    console.log(typeof id)</script>\
                    <script>console.log('second script')</script>";
        let (mut v, events) = load(true, html);
        assert_eq!(messages(&events), ["number", "second script"]);
        let t0 = Instant::now();
        v.pump(t0);
        assert_eq!(messages(&v.drain_events().to_vec()), ["timer"]);
        v.pump(t0);
        assert!(messages(&v.drain_events().to_vec()).is_empty());
    });
}

#[test]
fn script_changes_survive_a_resize_and_a_later_render() {
    big_stack(|| {
        let html = page(
            "<script>document.getElementById('a').setAttribute('style','height:50px;background:blue')</script>",
        );
        let (mut v, _) = load(true, &html);
        v.resize(ViewConfig {
            width: 300,
            height: 250,
            scale_factor: 1.0,
        });
        let f = v.render();
        assert!(is(&f, 10, 10, BLUE));
        // A reload builds a fresh page with a fresh script context.
        v.reload();
        let events = v.drain_events();
        assert!(errors(&events).is_empty(), "{events:?}");
        assert!(is(&v.render(), 10, 10, BLUE));
    });
}

#[test]
fn a_wrapper_kept_in_a_global_works_in_the_next_script() {
    big_stack(|| {
        let html = "<div id=a></div><script>globalThis.keep = document.getElementById('a')</script>\
                    <script>console.log(keep.getAttribute('id'))</script>";
        let (_v, events) = load(true, html);
        // The wrapper from the first script is still valid in the second (same page, same tree).
        assert_eq!(messages(&events), ["a"]);
        assert!(errors(&events).is_empty());
    });
}

#[test]
fn views_with_scripting_can_be_dropped_and_navigated_repeatedly() {
    big_stack(|| {
        let mut v = view(true);
        for i in 0..20 {
            v.load_html(
                &format!("<div id=a></div><script>globalThis.x = document.getElementById('a'); console.log({i})</script>"),
                url(),
            );
            assert_eq!(messages(&v.drain_events().to_vec()), [i.to_string()]);
        }
        drop(v);
    });
}

#[test]
fn core_dom_bindings_change_the_painted_page() {
    // D16 wiring plus the D17 bindings: a script builds and rearranges boxes with
    // `createElement`, `appendChild`, `insertBefore`, `querySelector`, `textContent` and
    // `removeChild` (no `document.body` yet), and the frame shows the result.
    big_stack(|| {
        let html = "<!DOCTYPE html><style>body{margin:0} div{width:50px;height:50px}\
            .r{background:red} .b{background:blue} .g{background:green}</style>\
            <body><div id=old class=r></div><script>\
            const b = document.createElement('div'); b.setAttribute('class', 'b');\
            const g = document.createElement('div'); g.setAttribute('class', 'g');\
            const body = document.querySelector('body');\
            body.appendChild(g);\
            body.insertBefore(b, g);\
            const old = document.querySelector('#old');\
            old.parentNode.removeChild(old);\
            const t = document.createElement('p'); t.textContent = 'x';\
            console.log(document.querySelectorAll('div').length, b instanceof HTMLElement,\
                old instanceof Element, t.textContent);\
            </script></body>";
        let (mut v, events) = load(true, html);
        assert_eq!(messages(&events), ["2 true true x"]);
        let f = v.render();
        // Blue first (inserted before green), green second, the red box is gone.
        assert!(is(&f, 25, 25, BLUE), "{:?}", px(&f, 25, 25));
        assert!(is(&f, 25, 75, GREEN), "{:?}", px(&f, 25, 75));
        assert!(!is(&f, 25, 25, RED));
    });
}

#[test]
fn web_globals_and_formatted_console_reach_the_host() {
    big_stack(|| {
        let (_, events) = load(
            true,
            r#"<script>
            const u=new URL('/?s=ok','https://a.test');
            console.group('status');
            console.info('%s %d %c%s', new TextDecoder().decode(new TextEncoder().encode(u.searchParams.get('s'))),
                structuredClone({n:3}).n, 'color:red', atob(btoa('!')));
            console.groupEnd();
            console.assert(false,'missing %i', 4.25);
        </script>"#,
        );
        assert!(errors(&events).is_empty());
        assert_eq!(
            console(&events),
            [
                (ConsoleLevel::Log, "status".into()),
                (ConsoleLevel::Info, "  ok 3 !".into()),
                (ConsoleLevel::Error, "Assertion failed: missing 4".into())
            ]
        );
    });
}

#[test]
fn retained_class_list_and_dataset_changes_restyle_on_the_next_pump() {
    big_stack(|| {
        let html = r#"<style>body{margin:0}p{margin:0;height:50px;background:red}
        #changed.active[data-ready=yes]{background:blue}</style><p id=original></p>
        <script>
            let p=document.getElementById('original'), classes=p.classList, data=p.dataset;
            setTimeout(()=>{p.id='changed'; classes.add('active'); data.ready='yes';},0)
        </script>"#;
        let (mut view, events) = load(true, html);
        assert!(errors(&events).is_empty());
        assert!(is(&view.render(), 10, 10, RED));
        view.pump(Instant::now());
        assert!(is(&view.render(), 10, 10, BLUE));
    });
}

#[test]
fn observers_receive_host_edits_and_restyle_in_the_same_pump() {
    big_stack(|| {
        let html = r#"<style>body{margin:0}p{margin:0;height:50px;background:red}
        p.done{background:blue}</style><p id=p title=old></p><script>
        const p=document.getElementById('p');
        new MutationObserver(rs=>{
            if(rs.length===1 && rs[0].oldValue==='old') p.classList.add('done')
        }).observe(p,{attributeOldValue:true,attributeFilter:['title']});
        </script>"#;
        let (mut view, events) = load(true, html);
        assert!(errors(&events).is_empty());
        assert!(is(&view.render(), 10, 10, RED));
        view.mutate(|editor| {
            let p = editor.element_by_id("p").unwrap();
            assert!(editor.set_attribute(p, "title", "new"));
        })
        .unwrap();
        view.pump(Instant::now());
        assert!(is(&view.render(), 10, 10, BLUE));
    });
}

#[test]
fn media_queries_use_the_views_css_viewport_on_parse_resize_and_zoom() {
    big_stack(|| {
        let html = r#"<style>body{margin:0}p{margin:0;height:50px;background:red}
        @media(min-width:300px){p.wide{background:blue}}</style><p id=p></p><script>
            const p=document.getElementById('p'),m=matchMedia('(min-width: 300px)');
            console.log(innerWidth,innerHeight,m.matches);
            window.onresize=e=>console.log('size',innerWidth,devicePixelRatio,e.isTrusted);
            m.onchange=e=>{p.classList.toggle('wide',e.matches);console.log('match',e.matches,m.matches)};
        </script>"#;
        let (mut v, events) = load(true, html);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(messages(&events), ["200 200 false"]);
        v.resize(ViewConfig {
            width: 400,
            ..config()
        });
        assert!(messages(&v.drain_events()).is_empty());
        v.pump(Instant::now());
        assert_eq!(
            messages(&v.drain_events()),
            ["size 400 1 true", "match true true"]
        );
        assert!(is(&v.render(), 10, 10, BLUE));
        v.resize(ViewConfig {
            width: 420,
            ..config()
        });
        v.pump(Instant::now());
        assert_eq!(messages(&v.drain_events()), ["size 420 1 true"]);
        v.set_zoom(2.0);
        v.pump(Instant::now());
        assert_eq!(
            messages(&v.drain_events()),
            ["size 210 2 true", "match false false"]
        );
        assert!(is(&v.render(), 10, 10, RED));
        v.pump(Instant::now());
        assert!(messages(&v.drain_events()).is_empty());
    });
}

#[test]
fn frame_media_queries_use_the_content_box_instead_of_the_parent_size() {
    big_stack(|| {
        let html = r#"<body style="margin:0">
            <iframe style="display:block;border:0;width:50%;height:80px"
              srcdoc="<script>
                const m=matchMedia('(min-width: 150px)');
                console.log('frame',innerWidth,innerHeight,m.matches);
                m.addListener(e=>console.log('change',innerWidth,e.matches))
              </script>"></iframe>"#;
        let (mut view, _) = load(true, html);
        view.pump(Instant::now());
        let events = view.drain_events();
        assert_eq!(messages(&events), ["frame 100 80 false"], "{events:?}");
        // The rest of its document, and then its load.
        view.pump(Instant::now());
        view.resize(ViewConfig {
            width: 400,
            ..config()
        });
        view.pump(Instant::now());
        let events = view.drain_events();
        assert_eq!(messages(&events), ["change 200 true"], "{events:?}");
    });
}

#[test]
fn parser_checkpoint_observes_insertions_before_preparing_the_next_script() {
    big_stack(|| {
        let html = r#"<body><script>
            const observer=new MutationObserver(rs=>{
                observer.disconnect();
                console.log('seen',document.currentScript===null,rs.length,
                    rs[0].addedNodes[0].id,rs[1].addedNodes[0].id,rs[2].target.id);
                Promise.resolve().then(()=>console.log('promise'));
            });
            observer.observe(document,{subtree:true,childList:true});
        </script><p id=p></p><script id=s>console.log('next',document.currentScript.id)</script>"#;
        let (_, events) = load(true, html);
        assert_eq!(
            messages(&events),
            ["seen true 3 p s s", "promise", "next s"],
            "{events:?}"
        );
    });
}

#[test]
fn parser_checkpoint_can_remove_the_script_that_just_finished_parsing() {
    big_stack(|| {
        let html = r#"<body><script>
            const observer=new MutationObserver(()=>{
                observer.disconnect();
                document.getElementById('skip').remove();
                console.log('removed');
            });
            observer.observe(document,{subtree:true,childList:true});
        </script><script id=skip>console.log('unexpected')</script><script>console.log('next')</script>"#;
        let (_, events) = load(true, html);
        assert_eq!(messages(&events), ["removed", "next"], "{events:?}");
    });
}

#[test]
fn parser_checkpoint_obeys_policy_parsed_since_registration() {
    big_stack(|| {
        let html = r#"<head><script>
            const observer=new MutationObserver(()=>{
                observer.disconnect();
                try { eval("console.log('unexpected')") } catch { console.log('denied') }
            });
            observer.observe(document,{subtree:true,childList:true});
        </script><meta http-equiv=Content-Security-Policy content="script-src 'unsafe-inline'"><script>console.log('next')</script>"#;
        let (_, events) = load(true, html);
        assert_eq!(messages(&events), ["denied", "next"], "{events:?}");
    });
}

#[test]
fn parser_checkpoint_keeps_the_original_source_for_trusted_types() {
    big_stack(|| {
        let html = r#"<head><meta http-equiv=Content-Security-Policy content="require-trusted-types-for 'script'"><script>
            const observer=new MutationObserver(()=>{
                observer.disconnect();
                document.getElementById('t').firstChild.data='console.log("rewritten")';
                console.log('seen');
            });
            observer.observe(document,{subtree:true,childList:true});
        </script><script id=t>console.log('original')</script><script>console.log('next')</script>"#;
        let (_, events) = load(true, html);
        assert_eq!(messages(&events), ["seen", "next"], "{events:?}");
    });
}

#[test]
fn parser_checkpoint_reports_a_callback_exception_and_continues_parsing() {
    big_stack(|| {
        let html = r#"<body><script>
            window.onerror=(message,filename)=>{console.log('reported',message.includes('observer'),filename===document.URL);return true};
            const observer=new MutationObserver(()=>{observer.disconnect();throw Error('observer')});
            observer.observe(document,{subtree:true,childList:true});
        </script><script>console.log('next')</script>"#;
        let (_, events) = load(true, html);
        assert_eq!(
            messages(&events),
            ["reported true true", "next"],
            "{events:?}"
        );
    });
}

#[test]
fn parser_edits_reach_subtree_observers_as_the_document_grows() {
    big_stack(|| {
        let html = r#"<body><script>
            new MutationObserver(rs=>{
                for(const r of rs) if(r.addedNodes[0]?.id==='late') console.log('seen',r.target===document.body);
            }).observe(document.body,{childList:true});
            </script><p id=late>ready</p>"#;
        let (mut view, mut events) = load(true, html);
        view.pump(Instant::now());
        events.extend(view.drain_events());
        assert_eq!(messages(&events), ["seen true"], "{events:?}");
    });
}

#[test]
fn document_transitions_and_title_follow_the_page_lifecycle() {
    big_stack(|| {
        let html = r#"<!doctype html><title>Before</title><body><script>
            function report(e){console.log(e.type,document.readyState,e.target===document)}
            document.onreadystatechange=report;
            document.addEventListener('DOMContentLoaded',report);
            window.addEventListener('load',report);
            console.log(document.readyState,document.title,document.characterSet,document.compatMode,document.URL);
            document.title='After';
            setTimeout(()=>document.title='From timer',0);
        </script>"#;
        let (mut view, events) = load(true, html);
        assert_eq!(
            messages(&events),
            [
                "loading Before UTF-8 CSS1Compat https://a.test/",
                "readystatechange interactive true",
                "DOMContentLoaded interactive true",
                "readystatechange complete true",
                "load complete false"
            ],
            "{events:?}"
        );
        assert_eq!(view.title().as_deref(), Some("After"));
        view.pump(Instant::now());
        assert_eq!(view.title().as_deref(), Some("From timer"));
    });
}

#[test]
fn fragment_clone_and_variadic_replacement_restyle_together() {
    big_stack(|| {
        let (mut view, events) = load(
            true,
            r#"<style>body{margin:0}div{height:60px;background:red}div.new{background:blue}</style><div></div>
        <template><div class=new></div></template><script>
        const c=document.querySelector('template').content.cloneNode(true);
        setTimeout(()=>document.body.replaceChildren(c),0)
        </script>"#,
        );
        assert!(errors(&events).is_empty());
        assert!(is(&view.render(), 10, 10, RED));
        view.pump(Instant::now());
        assert!(is(&view.render(), 10, 10, BLUE));
    });
}

#[test]
fn inline_style_uses_the_cascade_and_live_computed_values() {
    big_stack(|| {
        let html = r#"<style>body{margin:0}p{margin:0;height:50px;background-color:red!important}</style>
        <p></p><script>const p=document.querySelector('p'),s=p.style,c=getComputedStyle(p);
        s.backgroundColor='green';
        setTimeout(()=>{
            s.setProperty('--box','blue');
            s.setProperty('background-color','var(--box)','important');
            console.log(c.backgroundColor);
        },0)</script>"#;
        let (mut v, events) = load(true, html);
        assert!(errors(&events).is_empty());
        assert!(is(&v.render(), 10, 10, RED));
        v.pump(Instant::now());
        let events = v.drain_events();
        assert_eq!(messages(&events), ["rgb(0, 0, 255)"], "{events:?}");
        assert!(is(&v.render(), 10, 10, BLUE));
    });
}

#[test]
fn scripts_past_the_pending_cap_wait_for_a_slot_and_past_the_request_cap_fail() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/page",
            200,
            &[("Content-Type", "text/html")],
            b"<body><script>for (let i = 0; i < 66; i++) {\
                const s = document.createElement('script');\
                s.src = 'https://a.test/s.js?' + i;\
                s.async = i % 2 === 0;\
                s.onerror = () => console.log('error ' + i);\
                document.body.append(s);\
              }</script>",
        );
        for i in 0..66 {
            mock.respond(
                &format!("https://a.test/s.js?{i}"),
                200,
                &[("Content-Type", "text/javascript")],
                format!("console.log('ran {i}')").as_bytes(),
            );
        }
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view_with(
            config(),
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(mock),
                policy: None,
            },
        );
        v.load_url("https://a.test/page");
        let mut events = Vec::new();
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            v.pump(Instant::now());
            events.extend(v.drain_events());
            if messages(&events)
                .iter()
                .filter(|m| m.starts_with("ran "))
                .count()
                == 64
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let messages = messages(&events);
        // Sixteen wait at once and the rest queue behind them: the first 64 all run, and the
        // ones not marked async (odd i) in the order they were inserted.
        for i in 0..64 {
            assert!(messages.contains(&format!("ran {i}")), "{i}: {messages:?}");
        }
        let odd: Vec<_> = messages
            .iter()
            .filter_map(|m| m.strip_prefix("ran ")?.parse::<u32>().ok())
            .filter(|i| i % 2 == 1)
            .collect();
        assert!(odd.is_sorted(), "{odd:?}");
        // The 65th and 66th pass the per-page request cap: they say why and fire `error`.
        assert_eq!(
            messages
                .iter()
                .filter(|m| m.starts_with("error "))
                .collect::<Vec<_>>(),
            ["error 64", "error 65"]
        );
        assert!(
            console(&events).contains(&(
                ConsoleLevel::Warn,
                "script not loaded: a page may fetch at most 64 classic scripts".to_string()
            )),
            "{events:?}"
        );
    });
}

#[test]
fn deferred_and_blocking_scripts_past_the_pending_cap_run_in_order() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let mut html = String::from("<body>");
        // Twenty async scripts hold every slot, then twenty deferred and one blocking script.
        for i in 0..20 {
            html += &format!("<script async src='https://a.test/a{i}.js'></script>");
        }
        for i in 0..20 {
            html += &format!("<script defer src='https://a.test/d{i}.js'></script>");
        }
        html += "<script src='https://a.test/b.js'></script>";
        mock.respond(
            "https://a.test/page",
            200,
            &[("Content-Type", "text/html")],
            html.as_bytes(),
        );
        for (name, count) in [("a", 20), ("d", 20)] {
            for i in 0..count {
                mock.respond(
                    &format!("https://a.test/{name}{i}.js"),
                    200,
                    &[("Content-Type", "text/javascript")],
                    format!("console.log('{name}{i}')").as_bytes(),
                );
            }
        }
        mock.respond(
            "https://a.test/b.js",
            200,
            &[("Content-Type", "text/javascript")],
            b"console.log('blocking')",
        );
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view_with(
            config(),
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(mock),
                policy: None,
            },
        );
        v.load_url("https://a.test/page");
        let mut events = Vec::new();
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end && messages(&events).len() < 41 {
            v.pump(Instant::now());
            events.extend(v.drain_events());
            std::thread::sleep(Duration::from_millis(5));
        }
        let messages = messages(&events);
        assert_eq!(messages.len(), 41, "{messages:?}");
        assert!(messages.contains(&"blocking".to_string()), "{messages:?}");
        let deferred: Vec<_> = messages.iter().filter(|m| m.starts_with('d')).collect();
        let want: Vec<_> = (0..20).map(|i| format!("d{i}")).collect();
        assert_eq!(deferred, want.iter().collect::<Vec<_>>());
        let blocking = messages.iter().position(|m| m == "blocking").unwrap();
        let first_deferred = messages.iter().position(|m| m == "d0").unwrap();
        assert!(blocking < first_deferred, "{messages:?}");
        assert!(errors(&events).is_empty(), "{events:?}");
    });
}

#[test]
fn scripting_query_matches_document_policy_and_survives_environment_updates() {
    big_stack(|| {
        let frame = "<style>body{margin:0;background:red}@media(scripting:none){body{background:blue}}</style><body></body>";
        let html = format!(
            r#"<style>body{{margin:0;background:blue}}iframe{{display:block;border:0;width:150px;height:40px}}
            @media (scripting:enabled){{body{{background:red}}}}</style>
            <iframe sandbox srcdoc='{frame}'></iframe>
            <iframe sandbox="allow-scripts" srcdoc='{frame}'></iframe>
            <script>console.log(...["(scripting)","(scripting:enabled)","(scripting:none)","(scripting:initial-only)"].map(q=>matchMedia(q).matches))</script>"#
        );
        for enabled in [false, true] {
            let (mut v, events) = load(enabled, &html);
            assert!(errors(&events).is_empty(), "{events:?}");
            if enabled {
                assert_eq!(messages(&events), ["true true false false"]);
            }
            let page_color = if enabled { RED } else { BLUE };
            for left in [0., 12.] {
                v.set_safe_area_insets(lodestone::SafeAreaInsets {
                    left,
                    ..Default::default()
                });
                v.pump(Instant::now());
                let f = v.render();
                assert!(is(&f, 10, 10, BLUE));
                assert!(is(&f, 10, 50, page_color));
                assert!(is(&f, 10, 110, page_color));
            }
        }
    });
}

#[test]
fn media_features_gate_links_and_conditions_with_scripting_policy() {
    big_stack(|| {
        const WHITE: [u8; 4] = [255, 255, 255, 255];
        let css = "data:text/css,.a%7Bbackground:red%7D";
        let frame = format!(
            "<link rel=stylesheet media='(scripting: enabled)' href='{css}'>\
             <style>body{{margin:0}}div{{width:10px;height:10px;\
             background:if(media(scripting: enabled): blue; else: green)}}</style>\
             <div class=a></div><div></div>"
        );
        let html = format!(
            r#"<style>body{{margin:0}}.a{{width:10px;height:10px}}
            #b,#c{{height:10px;background:white}}
            @media (update: fast) and (display-mode: browser) and (prefers-reduced-transparency: no-preference) {{ #b {{ background: green }} }}
            @media (update: slow) {{ #c {{ background: blue }} }}
            #d {{ height:10px; background: if(media(scripting: enabled): red; else: blue); }}
            iframe{{display:block;border:0;width:60px;height:20px}}</style>
            <link rel=stylesheet media="(scripting: enabled)" href="{css}">
            <div class=a></div><div id=b></div><div id=c></div><div id=d></div>
            <iframe sandbox srcdoc="{frame}"></iframe>
            <iframe sandbox="allow-scripts" srcdoc="{frame}"></iframe>"#
        );
        for enabled in [false, true] {
            let (mut v, events) = load(enabled, &html);
            assert!(errors(&events).is_empty(), "{events:?}");
            let f = v.render();
            let a = if enabled { RED } else { WHITE };
            assert!(is(&f, 5, 5, a), "link scripting: {enabled}");
            assert!(is(&f, 5, 15, GREEN), "display/update sheet: {enabled}");
            assert!(is(&f, 5, 25, WHITE), "update: slow must not match");
            let d = if enabled { RED } else { BLUE };
            assert!(is(&f, 5, 35, d), "if(media(scripting)): {enabled}");
            // A sandboxed frame without `allow-scripts` has scripting off; with it, the
            // frame follows the page. Its link and `if()` see the frame's own policy.
            assert!(is(&f, 5, 45, GREEN), "sandboxed frame link: {enabled}");
            assert!(is(&f, 5, 55, GREEN), "sandboxed frame if(): {enabled}");
            let (first, second) = if enabled { (RED, BLUE) } else { (GREEN, GREEN) };
            assert!(is(&f, 5, 65, first), "scripted frame link: {enabled}");
            assert!(is(&f, 5, 75, second), "scripted frame if(): {enabled}");
        }
    });
}
