//! Scripts in `<iframe>` documents: one context per frame, the frame's origin and sandbox.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, CancelToken, Destination, Engine, EngineConfig, FetchError, FetchRequest,
    FetchResponse, Fetcher, FindOptions, LoadMode, Url, View, ViewConfig, ViewEvent, ViewServices,
};

pub(crate) const PAGE: &str = "https://a.test/page";
pub(crate) const HTML: (&str, &str) = ("Content-Type", "text/html");
const JS: (&str, &str) = ("Content-Type", "text/javascript");
const TEXT: (&str, &str) = ("Content-Type", "text/plain");

pub(crate) fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

pub(crate) fn page(html: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes()).respond(
        "https://a.test/data.txt",
        200,
        &[TEXT],
        b"same origin data",
    );
    mock
}

fn view(fetcher: Arc<dyn Fetcher>, mode: LoadMode) -> View {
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
    v.set_load_mode(mode);
    v.load_url(PAGE);
    v
}

pub(crate) fn settle(v: &mut View) -> Vec<ViewEvent> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut events = Vec::new();
    loop {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        if v.pending_subresources() == 0
            && events
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        {
            // One more pump for what the last one queued (timers due now).
            v.pump(Instant::now());
            events.extend(v.drain_events());
            return events;
        }
        assert!(Instant::now() < deadline, "still pending: {events:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Pumps until there are `lines` console lines, or for a few seconds.
fn wait_for(v: &mut View, events: &mut Vec<ViewEvent>, lines: usize) {
    let start = Instant::now();
    while console(events).len() < lines && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
        v.pump(Instant::now());
        events.extend(v.drain_events());
    }
}

pub(crate) fn run(mock: Arc<MockFetcher>) -> (View, Vec<ViewEvent>) {
    let mut v = view(mock, LoadMode::Deferred);
    let events = settle(&mut v);
    (v, events)
}

pub(crate) fn console(events: &[ViewEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.as_str()),
            _ => None,
        })
        .collect()
}

pub(crate) fn errors(events: &[ViewEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ScriptError { message } => Some(message.as_str()),
            _ => None,
        })
        .collect()
}

fn sorted(events: &[ViewEvent]) -> Vec<&str> {
    let mut lines = console(events);
    lines.sort_unstable();
    lines
}

pub(crate) fn srcdoc(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;")
}

fn found(v: &mut View, text: &str) -> usize {
    v.find(text, FindOptions::default()).matches
}

#[test]
fn a_frame_runs_in_its_own_context_and_sees_only_its_own_document() {
    big_stack(|| {
        let frame = r#"<p id=inner>frame</p><script>
            globalThis.mine = 'frame';
            const of = f => { try { return f() } catch (e) { return e.name } };
            console.log('frame', document.getElementById('inner') !== null,
                document.getElementById('outer') === null, typeof secret,
                parent === window, of(() => parent.document), of(() => parent.secret), of(() => parent.eval));
        </script>"#;
        // Without `allow-same-origin` its origin is no other's.
        let mock = page(&format!(
            r#"<p id=outer>page</p><script>globalThis.secret = 1</script>
            <iframe sandbox=allow-scripts srcdoc="{}"></iframe>
            <script>
              const of = f => {{ try {{ return f() }} catch (e) {{ return e.name }} }};
              setTimeout(() => console.log('page', typeof mine,
                of(() => document.querySelector('iframe').contentWindow.mine),
                of(() => document.querySelector('iframe').contentWindow.document),
                document.querySelector('iframe').contentDocument), 50);
            </script>"#,
            srcdoc(frame)
        ));
        let (mut v, mut events) = run(mock);
        let start = Instant::now();
        while console(&events).len() < 2 && start.elapsed() < Duration::from_secs(2) {
            v.pump(Instant::now());
            events.extend(v.drain_events());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            sorted(&events),
            [
                // The other window is a stub: nothing of its document or globals.
                "frame true true undefined false SecurityError SecurityError SecurityError",
                "page undefined SecurityError SecurityError null"
            ]
        );
    });
}

/// Runs `mock`'s page until `count` lines are in the console, and a little longer.
pub(crate) fn run_lines(mock: Arc<MockFetcher>, count: usize) -> (View, Vec<ViewEvent>) {
    let (mut v, mut events) = run(mock);
    let end = Instant::now() + Duration::from_secs(8);
    while console(&events).len() < count && Instant::now() < end {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        std::thread::sleep(Duration::from_millis(1));
    }
    for _ in 0..20 {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        std::thread::sleep(Duration::from_millis(1));
    }
    (v, events)
}

fn answers(mock: &MockFetcher, scripts: &[(&str, &str)]) {
    for (url, script) in scripts {
        let html = format!("<a id=a href='/linked'>a</a><script>{script}</script>");
        mock.respond(url, 200, &[("Content-Type", "text/html")], html.as_bytes());
    }
}

#[test]
fn a_frame_s_script_navigates_its_own_frame() {
    big_stack(|| {
        let mock = page(
            "<iframe src='https://a.test/href'></iframe><iframe src='https://a.test/click'></iframe>
             <iframe src='https://a.test/twice'></iframe>
             <iframe sandbox=allow-scripts src='https://a.test/boxed'></iframe>
             <iframe srcdoc='<script>location=\"https://b.test/doc\"</script>'></iframe>",
        );
        let say = "console.log(location.pathname, document.referrer)";
        answers(
            &mock,
            &[
                ("https://a.test/href", "location.href='/one'"),
                (
                    "https://a.test/click",
                    "document.getElementById('a').click()",
                ),
                (
                    "https://a.test/twice",
                    "location='/lost';location.replace('/last')",
                ),
                (
                    "https://a.test/boxed",
                    "location.assign('https://b.test/box')",
                ),
                ("https://a.test/one", say),
                ("https://a.test/linked", say),
                ("https://a.test/last", say),
                ("https://b.test/box", say),
                ("https://b.test/doc", say),
            ],
        );
        let (v, events) = run_lines(mock.clone(), 5);
        assert_eq!(errors(&events), [""; 0]);
        assert_eq!(
            sorted(&events),
            [
                "/box https://a.test/",
                "/doc https://a.test/",
                "/last https://a.test/twice",
                "/linked https://a.test/click",
                "/one https://a.test/href",
            ]
        );
        assert_eq!(v.url().unwrap().as_str(), PAGE);
        assert!(mock.calls().iter().all(|c| c.url.path() != "/lost"));
    });
}

/// A script in a frame is no click: it opens no view, and moves the page only from a frame of the
/// page's own origin.
#[test]
fn a_frame_s_script_leaves_the_page_where_it_is() {
    big_stack(|| {
        let mock = page(
            "<iframe src='https://b.test/top'></iframe><iframe src='https://b.test/open'></iframe>
             <iframe src='https://b.test/name'></iframe>
             <iframe sandbox=allow-scripts src='https://a.test/boxed'></iframe>",
        );
        let go = |target: &str| {
            format!("a.target='{target}';a.href='https://b.test/taken';a.click();console.log(1)")
        };
        answers(
            &mock,
            &[
                ("https://b.test/top", &go("_top")),
                ("https://b.test/open", &go("_blank")),
                (
                    "https://b.test/name",
                    "open('https://b.test/taken','new');console.log(1)",
                ),
                ("https://a.test/boxed", &go("_parent")),
            ],
        );
        let (v, events) = run_lines(mock.clone(), 4);
        assert_eq!(console(&events).len(), 4);
        assert_eq!(v.url().unwrap().as_str(), PAGE);
        assert!(mock.calls().iter().all(|c| c.url.path() != "/taken"));
        assert!(!(events.iter()).any(|e| matches!(e, ViewEvent::OpenInNewViewRequested { .. })));

        let mock = page("<iframe src='https://a.test/own'></iframe>");
        answers(
            &mock,
            &[
                ("https://a.test/own", "a.target='_top';a.click()"),
                ("https://a.test/linked", "console.log(top===window)"),
            ],
        );
        let (v, events) = run_lines(mock, 1);
        assert_eq!(console(&events), ["true"]);
        assert_eq!(v.url().unwrap().as_str(), "https://a.test/linked");
    });
}

#[test]
fn a_fragment_and_a_reload_in_a_frame() {
    big_stack(|| {
        let mock = page("<iframe src='https://a.test/spa'></iframe>");
        let script = "onhashchange=e=>{console.log(e.oldURL,e.newURL,location.hash);
               if(location.hash==='#1')location.hash='2';else location.reload()};
             console.log('run',location.pathname+location.hash);
             if(!sessionStorage.n){sessionStorage.n=1;
               history.pushState(0,'','/deep');location.hash='1'}";
        answers(
            &mock,
            &[
                ("https://a.test/spa", script),
                ("https://a.test/deep", script),
            ],
        );
        let (_v, events) = run_lines(mock.clone(), 4);
        assert_eq!(errors(&events), [""; 0]);
        assert_eq!(
            console(&events),
            [
                "run /spa",
                "https://a.test/deep https://a.test/deep#1 #1",
                "https://a.test/deep#1 https://a.test/deep#2 #2",
                "run /deep",
            ]
        );
        assert_eq!(mock.calls().len(), 3);
    });
}

/// The `name` of an iframe is its window's, until a script there sets another. That one stays through
/// a navigation within the origin and is not given to another.
#[test]
fn a_frame_s_window_has_the_name_of_its_iframe() {
    big_stack(|| {
        let mock = page(
            "<iframe name='a \"b\"' srcdoc='<script>console.log(1,name)</script>'></iframe>
             <iframe srcdoc='<script>console.log(2,name)</script>'></iframe>
             <iframe name=first src='https://a.test/own'></iframe>
             <iframe name=other src='https://a.test/leaves'></iframe>
             <script>onmessage=e=>{const [frame,url]=e.data.split(' ');
               document.querySelector(`[name=${frame}]`).src=url}</script>",
        );
        for (url, body) in [
            (
                "https://a.test/own",
                "console.log(3,name);name='mine';parent.postMessage('first /next','*')",
            ),
            ("https://a.test/next", "console.log(4,name)"),
            (
                "https://a.test/leaves",
                "name='secret';parent.postMessage('other https://b.test/x','*')",
            ),
            ("https://b.test/x", "console.log(5,name)"),
        ] {
            let html = format!("<script>{body}</script>");
            mock.respond(url, 200, &[("Content-Type", "text/html")], html.as_bytes());
        }
        let (mut v, mut events) = run(mock);
        let end = Instant::now() + Duration::from_secs(8);
        while console(&events).len() < 5 && Instant::now() < end {
            v.pump(Instant::now());
            events.extend(v.drain_events());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(errors(&events), [""; 0]);
        assert_eq!(
            sorted(&events),
            ["1 a \"b\"", "2 ", "3 first", "4 mine", "5 other"]
        );
    });
}

#[test]
fn a_frame_s_referrer_is_what_its_request_said() {
    big_stack(|| {
        let mock = page(
            "<iframe src='https://a.test/own'></iframe>
             <iframe src='https://b.test/other'></iframe>
             <iframe src='https://b.test/quiet' referrerpolicy=no-referrer></iframe>",
        );
        for url in [
            "https://a.test/own",
            "https://b.test/other",
            "https://b.test/quiet",
        ] {
            mock.respond(
                url,
                200,
                &[("Content-Type", "text/html")],
                b"<script>console.log(location.pathname, document.referrer)</script>",
            );
        }
        let (_v, events) = run(mock);
        assert_eq!(errors(&events), [""; 0]);
        assert_eq!(
            sorted(&events),
            ["/other https://a.test/", &format!("/own {PAGE}"), "/quiet ",]
        );
    });
}

#[test]
fn a_document_in_a_frame_refreshes_itself() {
    let tell = "<script>console.log(location.pathname, document.referrer)</script>";
    big_stack(|| {
        let mock = page(
            "<iframe src='https://a.test/meta'></iframe>
             <iframe src='https://a.test/header'></iframe>
             <iframe src='https://a.test/script'></iframe>
             <iframe src='https://a.test/bad'></iframe>
             <iframe src='https://a.test/meta?2' sandbox></iframe>",
        );
        let html = ("Content-Type", "text/html");
        let meta = |to: &str| format!("<meta http-equiv=refresh content='0;url={to}'>");
        let policy = "<meta name=referrer content=origin>";
        for url in ["https://a.test/meta", "https://a.test/meta?2"] {
            mock.respond(
                url,
                200,
                &[html],
                (policy.to_string() + &meta("/to/1")).as_bytes(),
            );
        }
        mock.respond(
            "https://a.test/header",
            200,
            &[html, ("Refresh", "0; url=to/2")],
            b"",
        );
        let later = "<script>onload = () => {
            let m = document.createElement('meta');
            m.httpEquiv = 'refresh'; m.content = '0; url=to/3';
            document.head.append(m) }</script>";
        mock.respond("https://a.test/script", 200, &[html], later.as_bytes());
        let bad = meta("javascript:console.log(`no`)");
        mock.respond("https://a.test/bad", 200, &[html], bad.as_bytes());
        for i in 1..4 {
            mock.respond(
                &format!("https://a.test/to/{i}"),
                200,
                &[html],
                tell.as_bytes(),
            );
        }
        let (mut v, mut events) = run(mock.clone());
        wait_for(&mut v, &mut events, 3);
        for _ in 0..5 {
            v.pump(Instant::now());
            events.extend(v.drain_events());
        }
        assert_eq!(errors(&events), [""; 0]);
        assert_eq!(
            sorted(&events),
            [
                "/to/1 https://a.test/",
                "/to/2 https://a.test/header",
                "/to/3 https://a.test/script",
            ]
        );
        let first = |c: &&lode_net::FetchRequest| c.url.path() == "/to/1";
        assert_eq!(mock.calls().iter().filter(first).count(), 1);
    });
}

#[test]
fn a_frame_that_refreshes_at_once_for_ever_is_stopped() {
    big_stack(|| {
        let mock = page("<iframe src='https://a.test/again'></iframe>");
        let html = ("Content-Type", "text/html");
        mock.respond("https://a.test/again", 200, &[html, ("Refresh", "0")], b"");
        let (mut v, _) = run(mock.clone());
        let mut quiet = 0;
        while quiet < 20 {
            std::thread::sleep(Duration::from_millis(1));
            let idle = v.pump(Instant::now()).next_wakeup.is_none();
            quiet = if idle && v.pending_subresources() == 0 {
                quiet + 1
            } else {
                0
            };
        }
        let loads = mock
            .calls()
            .iter()
            .filter(|c| c.url.path() == "/again")
            .count();
        assert_eq!(loads, 21);
    });
}

#[test]
fn a_frame_script_change_is_rendered_and_noscript_is_not() {
    big_stack(|| {
        let frame = r#"<noscript>hidden fallback</noscript><div id=d></div><script>
            document.getElementById('d').textContent = 'written by the frame';
            document.addEventListener('DOMContentLoaded', () => console.log('dcl'));
            window.addEventListener('load', () => console.log('load'));
        </script>"#;
        let mock = page(&format!(r#"<iframe srcdoc="{}"></iframe>"#, srcdoc(frame)));
        let (mut v, events) = run(mock);
        assert_eq!(console(&events), ["dcl", "load"], "{events:?}");
        assert_eq!(found(&mut v, "written by the frame"), 1);
        assert_eq!(found(&mut v, "hidden fallback"), 0);
    });
}

#[test]
fn timers_in_a_frame_run_and_change_its_rendering() {
    big_stack(|| {
        let frame = r#"<div id=d>before</div><script>
            setTimeout(() => { document.getElementById('d').textContent = 'after timer'; console.log('timer') }, 20);
        </script>"#;
        let mock = page(&format!(r#"<iframe srcdoc="{}"></iframe>"#, srcdoc(frame)));
        let (mut v, mut events) = run(mock);
        let start = Instant::now();
        while !console(&events).contains(&"timer") && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(5));
            v.pump(Instant::now());
            events.extend(v.drain_events());
        }
        assert_eq!(console(&events), ["timer"]);
        assert_eq!(found(&mut v, "after timer"), 1);
    });
}

#[test]
fn data_frame_fragments_are_document_targets_and_never_part_of_the_payload() {
    big_stack(|| {
        for style in ["", "<style>:target {color:green}</style>"] {
            let mock = page(&format!(
                r#"<iframe src="data:text/html,{style}<script>
                    addEventListener('load', () => {{
                        const el=document.getElementById('foo');
                        console.log(location.hash,el.matches(':target'),
                            document.querySelector(':target')===el,document.body.innerHTML);
                    }});
                </script><p id=foo>text</p>#f%6Fo"></iframe>
                <script>onload=()=>console.log(document.querySelector('iframe').contentDocument===null)</script>"#
            ));
            let (mut v, mut events) = run(mock.clone());
            wait_for(&mut v, &mut events, 2);
            assert_eq!(
                sorted(&events),
                ["#f%6Fo true true <p id=\"foo\">text</p>", "true"],
                "{style}"
            );
            assert_eq!(mock.calls().len(), 1);
        }
    });
}

#[test]
fn a_sandbox_without_allow_scripts_runs_nothing_and_renders_noscript() {
    big_stack(|| {
        let frame = r#"<noscript>fallback shown</noscript><script>console.log('ran')</script>
            <iframe srcdoc="<script>console.log('nested ran')</script>" sandbox="allow-scripts"></iframe>"#;
        let mock = page(&format!(
            r#"<iframe sandbox srcdoc="{0}"></iframe>
            <iframe sandbox="allow-same-origin allow-forms" srcdoc="{0}"></iframe>"#,
            srcdoc(frame)
        ));
        let (mut v, events) = run(mock);
        assert!(console(&events).is_empty(), "{events:?}");
        assert_eq!(found(&mut v, "fallback shown"), 2);
    });
}

#[test]
fn origins_follow_the_source_and_the_sandbox() {
    big_stack(|| {
        let probe = |name: &str| {
            srcdoc(&format!(
                r#"<script>fetch('/data.txt').then(r => r.text()).then(
                    t => console.log('{name}', t), e => console.log('{name}', e.name))</script>"#
            ))
        };
        let data = "data:text/html,<script>fetch('https://a.test/data.txt').then(()=>console.log('data ok'),e=>console.log('data',e.name))</script>";
        let mock = page(&format!(
            r#"<iframe srcdoc="{same}"></iframe>
            <iframe sandbox="allow-scripts" srcdoc="{opaque}"></iframe>
            <iframe sandbox="allow-scripts allow-same-origin" srcdoc="{kept}"></iframe>
            <iframe sandbox="allow-scripts" srcdoc="{nested}"></iframe>
            <iframe src="{data}"></iframe>"#,
            same = probe("same"),
            opaque = probe("opaque"),
            kept = probe("kept"),
            nested = srcdoc(&format!(
                r#"<iframe srcdoc="{}"></iframe>"#,
                probe("nested")
            )),
        ));
        let (mut v, mut events) = run(mock);
        let start = Instant::now();
        while console(&events).len() < 5 && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(5));
            v.pump(Instant::now());
            events.extend(v.drain_events());
        }
        assert_eq!(
            sorted(&events),
            [
                "data TypeError",
                "kept same origin data",
                "nested TypeError",
                "opaque TypeError",
                "same same origin data"
            ],
            "{events:?}"
        );
    });
}

/// A document in a sandbox without `allow-same-origin` loads scripts and fetches, as a stranger with
/// `Origin: null` to every server, its own included.
#[test]
fn a_sandboxed_document_loads_scripts_as_a_stranger() {
    big_stack(|| {
        let mock = page("<iframe sandbox=allow-scripts src='https://w.test/widget'></iframe>");
        let any = ("Access-Control-Allow-Origin", "*");
        let null = ("Access-Control-Allow-Origin", "null");
        let named = ("Access-Control-Allow-Origin", "https://w.test");
        mock.respond(
            "https://w.test/widget",
            200,
            &[HTML],
            br#"<script src=own.js></script><script src='https://c.test/other.js'></script>
            <script type=module src=closed.js></script>
            <script type=module>
              import v from 'https://w.test/open.js';
              const get = u => fetch(u).then(r => r.text(), e => e.name);
              console.log([v, await get('closed'), await get('open'), await get('named'),
                await fetch('open', { mode: 'same-origin' }).catch(e => e.name)].join());
              try { new Worker('own.js').onerror = () => console.log('no worker') }
              catch (e) { console.log('no worker') }
            </script>"#,
        )
        .respond("https://w.test/own.js", 200, &[JS], b"console.log('own')")
        .respond(
            "https://c.test/other.js",
            200,
            &[JS],
            b"console.log('other')",
        )
        .respond(
            "https://w.test/closed.js",
            200,
            &[JS],
            b"console.log('closed')",
        )
        .respond(
            "https://w.test/open.js",
            200,
            &[JS, any],
            b"export default 'module'",
        )
        .respond("https://w.test/closed", 200, &[TEXT], b"closed")
        .respond("https://w.test/open", 200, &[TEXT, null], b"open")
        .respond("https://w.test/named", 200, &[TEXT, named], b"named");
        let (mut v, mut events) = run(mock.clone());
        wait_for(&mut v, &mut events, 4);
        assert_eq!(
            console(&events),
            [
                "own",
                "other",
                "module,TypeError,open,TypeError,TypeError",
                "no worker"
            ]
        );
        for call in mock.calls() {
            let opaque = (call.initiator.as_ref()).is_some_and(lode_net::Origin::is_opaque);
            let inner = !matches!(call.url.path(), "/page" | "/widget");
            assert_eq!(opaque, inner, "{}", call.url);
        }
    });
}

#[test]
fn srcdoc_frames_of_an_opaque_page_stay_opaque() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond("https://a.test/data.txt", 200, &[TEXT], b"leak");
        let mut v = view(mock.clone(), LoadMode::Deferred);
        let frame = srcdoc(
            "<script>fetch('https://a.test/data.txt').then(()=>console.log('fetched'),e=>console.log(e.name))</script>",
        );
        v.load_html(
            &format!(r#"<iframe srcdoc="{frame}"></iframe>"#),
            Url::parse("https://a.test/").unwrap(),
        );
        let mut events = settle(&mut v);
        wait_for(&mut v, &mut events, 1);
        assert_eq!(console(&events), ["TypeError"], "{events:?}");
        assert!(mock.calls().iter().all(|c| c.url.path() != "/data.txt"));
    });
}

#[test]
fn a_cross_origin_frame_runs_under_its_own_csp_and_loads_its_own_scripts() {
    big_stack(|| {
        let mock = page(
            r#"<iframe src="https://b.test/frame"></iframe>
               <iframe src="https://b.test/locked"></iframe>"#,
        );
        mock.respond(
            "https://b.test/frame",
            200,
            &[HTML],
            b"<script src=lib.js></script><script>console.log('frame', libValue, location === undefined)</script>",
        )
        .respond("https://b.test/lib.js", 200, &[JS], b"var libValue = 'lib';")
        .respond(
            "https://b.test/locked",
            200,
            &[HTML, ("Content-Security-Policy", "script-src 'none'")],
            b"<script>console.log('never')</script>",
        );
        let (_v, events) = run(mock.clone());
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["frame lib false"], "{events:?}");
        assert!(events.iter().any(|e| matches!(
            e,
            ViewEvent::ResourceBlocked { url, destination: Destination::Script, .. }
                if url.as_str() == "https://b.test/locked"
        )));
        let lib = mock
            .calls()
            .into_iter()
            .find(|c| c.url.as_str() == "https://b.test/lib.js")
            .unwrap();
        assert_eq!(
            lib.initiator.map(|o| o.ascii_serialization()),
            Some("https://b.test".into())
        );
    });
}

#[test]
fn a_cross_site_frame_is_never_the_top_level_site_of_its_requests() {
    // Cookies go only with requests same-site with the top-level page: a frame's own requests
    // (scripts, modules, `fetch()`, sheets) carry the page's URL, so a frame of b.test in a page
    // of a.test is third-party even to b.test.
    big_stack(|| {
        let mock = page(r#"<iframe src="https://b.test/frame"></iframe>"#);
        mock.respond(
            "https://b.test/frame",
            200,
            &[HTML],
            br#"<link rel=stylesheet href=s.css>
                <link rel=modulepreload href=m.js>
                <script src=lib.js></script>
                <script type=module src=m.js></script>
                <script>fetch('/api', {credentials: 'include'})
                    .then(r => r.text()).then(t => console.log('fetched', t), e => console.log(e.name))</script>"#,
        )
        .respond("https://b.test/s.css", 200, &[("Content-Type", "text/css")], b"")
        .respond("https://b.test/lib.js", 200, &[JS], b"")
        .respond("https://b.test/m.js", 200, &[JS], b"console.log('module')")
        .respond(
            "https://b.test/api",
            200,
            &[TEXT, ("Access-Control-Allow-Origin", "https://b.test")],
            b"ok",
        );
        let (mut v, mut events) = run(mock.clone());
        // A `fetch()` in flight does not hold the load: wait for its answer.
        let start = Instant::now();
        while console(&events).len() < 2 && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(5));
            v.pump(Instant::now());
            events.extend(v.drain_events());
        }
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(sorted(&events), ["fetched ok", "module"], "{events:?}");
        let calls: Vec<_> = mock
            .calls()
            .into_iter()
            .filter(|c| c.url.host_str() == Some("b.test"))
            .collect();
        assert_eq!(calls.len(), 5, "{calls:?}");
        for call in calls {
            assert_eq!(
                call.top_level_url.as_ref().map(Url::as_str),
                Some(PAGE),
                "{}",
                call.url
            );
            assert_eq!(
                lode_net::cookies::site_context(&call),
                lode_net::SiteContext::CrossSite,
                "{}",
                call.url
            );
        }
    });
}

#[test]
fn x_frame_options_blocked_frames_never_get_a_context() {
    big_stack(|| {
        let mock = page(r#"<iframe src="https://b.test/deny"></iframe>"#);
        mock.respond(
            "https://b.test/deny",
            200,
            &[HTML, ("X-Frame-Options", "DENY")],
            b"<script>console.log('never')</script>",
        );
        let (_v, events) = run(mock);
        assert!(console(&events).is_empty(), "{events:?}");
    });
}

#[test]
fn a_runaway_frame_ends_only_its_own_scripting() {
    big_stack(|| {
        let mock = page(&format!(
            r#"<iframe srcdoc="{}"></iframe>
            <script>setTimeout(() => console.log('page still runs'), 30)</script>"#,
            srcdoc(
                "<script>setTimeout(() => console.log('frame timer'), 10); for (;;) {}</script>"
            )
        ));
        let (mut v, mut events) = run(mock);
        let start = Instant::now();
        while !console(&events).contains(&"page still runs")
            && start.elapsed() < Duration::from_secs(3)
        {
            std::thread::sleep(Duration::from_millis(5));
            v.pump(Instant::now());
            events.extend(v.drain_events());
        }
        assert_eq!(console(&events), ["page still runs"], "{events:?}");
        let errors = errors(&events);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("scripting is disabled"), "{errors:?}");
    });
}

#[test]
fn at_most_sixteen_frames_of_a_page_run_scripts() {
    big_stack(|| {
        let frames: String = (0..18)
            .map(|i| {
                format!(
                    r#"<iframe srcdoc="{}"></iframe>"#,
                    srcdoc(&format!("<script>console.log('f{i}')</script>"))
                )
            })
            .collect();
        let (_v, events) = run(page(&frames));
        assert_eq!(
            console(&events).len(),
            lodestone::MAX_SCRIPTED_FRAMES,
            "{events:?}"
        );
    });
}

#[test]
fn javascript_urls_never_run_in_frames() {
    big_stack(|| {
        let frame = srcdoc(
            r#"<a id=a href="javascript:console.log('link')">x</a>
            <iframe src="javascript:console.log('nested src')"></iframe>
            <script>try { location.href = 'javascript:console.log(1)' } catch (e) { console.log(e.name) }</script>"#,
        );
        let mock = page(&format!(
            r#"<iframe src="javascript:console.log('src')"></iframe><iframe srcdoc="{frame}"></iframe>"#
        ));
        let (_v, events) = run(mock);
        assert_eq!(console(&events), ["SecurityError"], "{events:?}");
    });
}

/// Holds `/slow.js` until it is cancelled.
struct Hang {
    mock: Arc<MockFetcher>,
    entered: AtomicBool,
    cancelled: AtomicBool,
}

impl Fetcher for Hang {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.url.path() == "/slow.js" {
            self.entered.store(true, Ordering::SeqCst);
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(8) {
                if cancel.is_cancelled() {
                    self.cancelled.store(true, Ordering::SeqCst);
                    return Err(FetchError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.mock.fetch(req, cancel)
    }
}

#[test]
fn a_frame_removed_or_retargeted_in_the_page_turn_skips_its_due_timers() {
    big_stack(|| {
        let child = "<script>onmessage=()=>console.log('old message');setTimeout(()=>console.log('old'),10000)</script>";
        let subtree = format!(r#"{child}<iframe srcdoc="{child}"></iframe>"#);
        for action in ["f.remove()", "f.setAttribute('srcdoc', '<p>new</p>')"] {
            let mock = page(&format!(
                r#"<iframe id=f srcdoc="{}"></iframe>
                <iframe srcdoc="<script>setTimeout(()=>console.log('live'),10000)</script>"></iframe>
                <script>let f=document.getElementById('f');
                    setTimeout(()=>{{ f.contentWindow.postMessage('queued','*');
                        {action}; console.log('changed') }},10000)</script>"#,
                srcdoc(&subtree)
            ));
            let (mut v, mut events) = run(mock);
            assert!(console(&events).is_empty());
            // The page and all three frame timers are due on the very same pump.
            let now = Instant::now() + Duration::from_secs(12);
            for _ in 0..5 {
                v.pump(now);
                events.extend(v.drain_events());
            }
            assert!(errors(&events).is_empty(), "{:?}", errors(&events));
            assert_eq!(console(&events), ["changed", "live"], "{action}");
        }
    });
}

#[test]
fn removing_a_frame_cancels_its_script_loads() {
    big_stack(|| {
        let mock = page(&format!(
            r#"<iframe srcdoc="{}"></iframe>"#,
            srcdoc("<script async src=/slow.js></script>")
        ));
        let hang = Arc::new(Hang {
            mock,
            entered: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
        });
        let mut v = view(hang.clone(), LoadMode::Deferred);
        let start = Instant::now();
        while !hang.entered.load(Ordering::SeqCst) {
            assert!(start.elapsed() < Duration::from_secs(5));
            v.pump(Instant::now());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(v.pending_subresources() > 0);
        assert!(v.evaluate_script("document.querySelector('iframe').remove()"));
        v.pump(Instant::now());
        let start = Instant::now();
        while !hang.cancelled.load(Ordering::SeqCst) {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "the fetch was not cancelled"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(v.pending_subresources(), 0);
    });
}

#[test]
fn modal_permission_is_inherited_and_budget_is_page_wide() {
    big_stack(|| {
        let nested = srcdoc(
            r#"<script>alert('blocked')</script><iframe sandbox="allow-scripts allow-modals" srcdoc="<script>print()</script>"></iframe>"#,
        );
        let mock = page(&format!(
            r#"
        <script>console.log(alert("a"),confirm("c"),prompt("p","init"),print())</script>
        <iframe sandbox="allow-scripts" srcdoc="{nested}"></iframe>
        <iframe sandbox="allow-scripts allow-modals" srcdoc="<script>for(let i=0;i<20;i++)alert('allowed')</script>"></iframe>"#
        ));
        let (_, events) = run(mock);
        assert_eq!(console(&events), ["undefined false null undefined"]);
        let dialogs: Vec<_> = events
            .iter()
            .filter_map(|e| {
                if let ViewEvent::SimpleDialog {
                    kind,
                    message,
                    default_value,
                } = e
                {
                    Some((*kind, message.as_str(), default_value.as_deref()))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(dialogs.len(), 8, "{dialogs:?}");
        assert_eq!(dialogs[2], ("prompt", "p", Some("init")));
        assert!(dialogs[4..].iter().all(|e| e.1 == "allowed"));
    });
}

#[test]
fn permission_fullscreen_requires_delegation_on_each_iframe() {
    big_stack(|| {
        let mock = page(
            r#"<iframe srcdoc="<script>console.log('no',document.fullscreenEnabled)</script>"></iframe>
        <iframe allowfullscreen srcdoc="<script>console.log('yes',document.fullscreenEnabled)</script>"></iframe>
        <iframe sandbox="allow-scripts" allowfullscreen srcdoc="<script>console.log('opaque',document.fullscreenEnabled)</script>"></iframe>"#,
        );
        let mut v = view(mock, LoadMode::Deferred);
        v.set_permission_handler(|_| lodestone::WebDecision::Grant);
        let events = settle(&mut v);
        let logs = console(&events);
        for s in ["no false", "yes true", "opaque false"] {
            assert!(logs.contains(&s), "{events:?}")
        }
    });
}

/// Pumps `v` until its console has a line starting with `last` (or 3 s pass), then a little
/// longer for anything that would come after it.
fn pump_until(v: &mut View, events: &mut Vec<ViewEvent>, last: &str) {
    let start = Instant::now();
    while !console(events).iter().any(|l| l.starts_with(last))
        && start.elapsed() < Duration::from_secs(3)
    {
        std::thread::sleep(Duration::from_millis(5));
        v.pump(Instant::now());
        events.extend(v.drain_events());
    }
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(5));
        v.pump(Instant::now());
        events.extend(v.drain_events());
    }
}

/// The console of a page that frames `https://b.test/frame` (`frame`, under `csp` if any), with
/// `https://b.test/ins.js` and `https://b.test/mod.js` there to insert; pumped until a line
/// starts with `last`.
fn inserted_in_frame(frame: &str, csp: Option<&str>, last: &str) -> Vec<String> {
    let mock = page(r#"<iframe src="https://b.test/frame"></iframe>"#);
    let mut headers = vec![HTML];
    if let Some(csp) = csp {
        headers.push(("Content-Security-Policy", csp));
    }
    mock.respond("https://b.test/frame", 200, &headers, frame.as_bytes())
        .respond(
            "https://b.test/ins.js",
            200,
            &[JS],
            b"console.log('external ran', typeof frameValue)",
        )
        .respond(
            "https://b.test/mod.js",
            200,
            &[JS],
            b"console.log('module ran', typeof frameValue, import.meta.url)",
        );
    let (mut v, mut events) = run(mock);
    pump_until(&mut v, &mut events, last);
    assert!(errors(&events).is_empty(), "{events:?}");
    console(&events).into_iter().map(String::from).collect()
}

#[test]
fn a_frame_timer_can_insert_an_external_classic_script() {
    big_stack(|| {
        let logs = inserted_in_frame(
            r#"<script>var frameValue = 1; setTimeout(() => {
                const s = document.createElement('script');
                s.src = 'ins.js';
                s.onload = () => console.log('onload');
                document.body.append(s);
            }, 10)</script>"#,
            None,
            "onload",
        );
        assert_eq!(logs, ["external ran number", "onload"]);
    });
}

#[test]
fn a_frame_timer_can_insert_an_inline_classic_script() {
    big_stack(|| {
        let logs = inserted_in_frame(
            r#"<script>var frameValue = 1; setTimeout(() => {
                const s = document.createElement('script');
                s.textContent = "console.log('inline ran', typeof frameValue)";
                document.body.append(s);
                console.log('after append');
            }, 10)</script>"#,
            None,
            "after append",
        );
        assert_eq!(logs, ["inline ran number", "after append"]);
    });
}

#[test]
fn a_frame_timer_can_insert_a_module_script() {
    big_stack(|| {
        let logs = inserted_in_frame(
            r#"<script>var frameValue = 1; setTimeout(() => {
                const s = document.createElement('script');
                s.type = 'module';
                s.src = 'mod.js';
                document.body.append(s);
            }, 10)</script>"#,
            None,
            "module ran",
        );
        assert_eq!(logs, ["module ran number https://b.test/mod.js"]);
    });
}

#[test]
fn a_frame_timer_can_insert_a_blob_script_its_policy_allows() {
    big_stack(|| {
        let frame = r#"<script>var frameValue = 1; setTimeout(() => {
                const url = URL.createObjectURL(new Blob(
                    ["console.log('blob ran', typeof frameValue)"], {type: 'text/javascript'}));
                const s = document.createElement('script');
                s.src = url;
                s.onerror = () => console.log('blob error');
                document.body.append(s);
            }, 10)</script>"#;
        let logs = inserted_in_frame(frame, Some("script-src 'unsafe-inline' blob:"), "blob");
        assert_eq!(logs, ["blob ran number"]);
        // Without `blob:` in the frame's policy the same script is blocked.
        let logs = inserted_in_frame(frame, Some("script-src 'unsafe-inline'"), "blob");
        assert_eq!(logs, ["blob error"]);
    });
}

#[test]
fn a_script_a_frame_inserts_without_its_policys_nonce_stays_blocked() {
    big_stack(|| {
        let logs = inserted_in_frame(
            r#"<script nonce=n>setTimeout(() => {
                for (const nonce of ['', 'n']) {
                    const s = document.createElement('script');
                    if (nonce) s.nonce = nonce;
                    s.textContent = `console.log('ran with nonce ${nonce || 'none'}')`;
                    document.body.append(s);
                }
                console.log('done');
            }, 10)</script>"#,
            Some("script-src 'nonce-n'"),
            "done",
        );
        assert_eq!(logs, ["ran with nonce n", "done"]);
    });
}

#[test]
fn a_meta_policy_a_frame_adds_later_applies_to_its_inserted_scripts() {
    big_stack(|| {
        let logs = inserted_in_frame(
            r#"<script>
            function insert(text) {
                const s = document.createElement('script');
                s.textContent = text;
                document.body.append(s);
            }
            // The second step is a task the first inserted script queues.
            function late() {
                const meta = document.createElement('meta');
                meta.setAttribute('http-equiv', 'Content-Security-Policy');
                meta.setAttribute('content', "script-src 'none'");
                document.head.append(meta);
                insert("console.log('after ran')");
                console.log('done');
            }
            setTimeout(() => insert("console.log('before ran'); setTimeout(late, 0)"), 10);
            </script>"#,
            None,
            "done",
        );
        assert_eq!(logs, ["before ran", "done"]);
    });
}

#[test]
fn a_srcdoc_frame_inserts_scripts_under_the_policy_it_inherits() {
    big_stack(|| {
        let frame = srcdoc(
            r#"<script nonce=n>setTimeout(() => {
                for (const nonce of ['', 'n']) {
                    const s = document.createElement('script');
                    if (nonce) s.nonce = nonce;
                    s.textContent = `console.log('ran with nonce ${nonce || 'none'}')`;
                    document.body.append(s);
                }
                console.log('done');
            }, 10)</script>"#,
        );
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[HTML, ("Content-Security-Policy", "script-src 'nonce-n'")],
            format!(r#"<iframe srcdoc="{frame}"></iframe>"#).as_bytes(),
        );
        let (mut v, mut events) = run(mock);
        pump_until(&mut v, &mut events, "done");
        assert_eq!(console(&events), ["ran with nonce n", "done"], "{events:?}");
    });
}

#[test]
fn a_sandboxed_frame_without_allow_scripts_still_inserts_nothing() {
    big_stack(|| {
        let frame = srcdoc(
            r#"<script>setTimeout(() => {
                const s = document.createElement('script');
                s.textContent = "console.log('inserted ran')";
                document.body.append(s);
            }, 10)</script>"#,
        );
        let mock = page(&format!(
            r#"<iframe sandbox srcdoc="{frame}"></iframe>
            <iframe sandbox="allow-same-origin" srcdoc="{frame}"></iframe>
            <script>setTimeout(() => console.log('page done'), 100)</script>"#
        ));
        let (mut v, mut events) = run(mock);
        pump_until(&mut v, &mut events, "page done");
        assert_eq!(console(&events), ["page done"], "{events:?}");
    });
}

#[test]
fn a_script_a_frame_inserts_cannot_reach_the_page_globals() {
    globals_stay_apart("sandbox=allow-scripts", "SecurityError");
}

#[test]
fn a_script_a_frame_of_the_same_origin_inserts_has_its_own_globals() {
    globals_stay_apart("", "page");
}

/// The page and a frame with these `attributes` do not find each other's variables among their
/// own; through `parent` the frame sees `through`.
fn globals_stay_apart(attributes: &'static str, through: &'static str) {
    big_stack(move || {
        let frame = srcdoc(
            r#"<script>setTimeout(() => {
                const s = document.createElement('script');
                s.textContent = "globalThis.fromFrame = 1; let seen; try { seen = parent.secret } catch (e) { seen = e.name } console.log('frame sees', typeof secret, seen)";
                document.body.append(s);
            }, 10)</script>"#,
        );
        let mock = page(&format!(
            r#"<script>globalThis.secret = 'page'</script>
            <iframe {attributes} srcdoc="{frame}"></iframe>
            <script>
              let n = 0;
              const t = setInterval(() => {{
                console.log('page sees', typeof fromFrame);
                if (++n >= 200) clearInterval(t);
              }}, 20);
            </script>"#
        ));
        let (mut v, mut events) = run(mock);
        // The page looks on an interval, so it looks again after the frame's script ran however
        // late the frame's timer fires on a busy machine.
        pump_until(&mut v, &mut events, "frame sees");
        let frame_at = console(&events).len();
        let start = Instant::now();
        while console(&events).len() == frame_at && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(5));
            v.pump(Instant::now());
            events.extend(v.drain_events());
        }
        let lines = console(&events);
        let frame: Vec<_> = lines
            .iter()
            .copied()
            .filter(|l| l.starts_with("frame sees"))
            .collect();
        assert_eq!(
            frame,
            [format!("frame sees undefined {through}")],
            "{events:?}"
        );
        let last_frame = lines
            .iter()
            .rposition(|l| l.starts_with("frame sees"))
            .unwrap();
        assert!(
            lines[last_frame + 1..]
                .iter()
                .any(|l| l.starts_with("page sees")),
            "{events:?}"
        );
        assert!(
            lines
                .iter()
                .filter(|l| l.starts_with("page sees"))
                .all(|l| *l == "page sees undefined"),
            "{events:?}"
        );
    });
}

#[test]
fn a_frame_s_inline_scripts_count_positions_from_its_own_source() {
    big_stack(|| {
        // Lines and columns of the frame document's source, not of the page's.
        let frame = "<p>frame</p>\n\n<b>x</b><script>console.log(new Error().stack.split(':').slice(-2).join(':'))</script>";
        let mock = page(&format!(
            "<p>page</p>\n<iframe srcdoc=\"{}\"></iframe>",
            srcdoc(frame)
        ));
        let (_v, events) = run(mock);
        assert!(errors(&events).is_empty(), "{events:?}");
        // Line 3, where the code starts at column 17 (`new` at 29, its `(` at 38).
        assert_eq!(
            console(&events)
                .iter()
                .map(|l| l.trim_end())
                .collect::<Vec<_>>(),
            ["3:38)"],
            "{events:?}"
        );
    });
}

#[test]
fn a_frame_s_inline_modules_count_positions_from_its_own_source() {
    big_stack(|| {
        // Like its classic scripts: lines and columns of the frame document's source.
        let frame = "<p>frame</p>\n\n<b>x</b><script type=module>console.log(new Error().stack.split('\\n')[1].split(':').slice(-2).join(':'))</script>";
        // A frame loaded from its own URL.
        let mock = page("<p>page</p>\n<iframe src=\"https://a.test/frame.html\"></iframe>");
        mock.respond("https://a.test/frame.html", 200, &[HTML], frame.as_bytes());
        let (_v, events) = run(mock);
        assert!(errors(&events).is_empty(), "{events:?}");
        // Line 3, where the code starts at column 29 (`new` at 41, its `(` at 50).
        assert_eq!(
            console(&events)
                .iter()
                .map(|l| l.trim_end())
                .collect::<Vec<_>>(),
            ["3:50)"],
            "{events:?}"
        );
    });
}

#[test]
fn a_srcdoc_frame_s_inline_modules_count_positions_from_its_own_source() {
    big_stack(|| {
        let frame = "<p>frame</p>\n\n<b>x</b><script type=module>console.log(new Error().stack.split('\\n')[1].split(':').slice(-2).join(':'))</script>";
        let mock = page(&format!(
            "<p>page</p>\n<iframe srcdoc=\"{}\"></iframe>",
            srcdoc(frame)
        ));
        let (_v, events) = run(mock);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events)
                .iter()
                .map(|l| l.trim_end())
                .collect::<Vec<_>>(),
            ["3:50)"],
            "{events:?}"
        );
    });
}

#[test]
fn a_detached_image_a_frame_script_creates_is_fetched() {
    // The script's only change is the `src` of an image outside the tree: the frame restyles
    // nothing, but its images are synchronised and the request starts.
    big_stack(|| {
        let frame =
            r#"<script>window.img = new Image(); img.src = 'https://a.test/pic.png';</script>"#;
        let mock = page(&format!(r#"<iframe srcdoc="{}"></iframe>"#, srcdoc(frame)));
        let (mut v, _) = run(mock.clone());
        for _ in 0..5 {
            v.pump(Instant::now());
        }
        let calls = mock.calls();
        assert!(
            calls
                .iter()
                .any(|c| c.url.as_str() == "https://a.test/pic.png"
                    && c.destination == Destination::Image),
            "{:?}",
            calls.iter().map(|c| c.url.as_str()).collect::<Vec<_>>()
        );
    });
}

#[test]
fn a_sandboxed_frames_fetch_and_xhr_read_only_what_a_server_gives_to_all() {
    // The frame's URL stands for `https://a.test/page`, its origin is opaque. `/data.txt` of the same
    // server does not say that anyone may read it, `/open.txt` does (with `*`).
    big_stack(|| {
        let probe = srcdoc(
            r#"<script>
            fetch('/open.txt').then(() => console.log('fetch read'), e => console.log('fetch', e.name));
            const x = new XMLHttpRequest();
            x.open('GET', '/data.txt');
            x.onload = () => console.log('xhr leak');
            x.onerror = () => console.log('xhr error');
            x.send();
            </script>"#,
        );
        let mock = page(&format!(
            r#"<iframe sandbox="allow-scripts" srcdoc="{probe}"></iframe>"#
        ));
        mock.respond(
            "https://a.test/open.txt",
            200,
            &[TEXT, ("Access-Control-Allow-Origin", "*")],
            b"open",
        );
        let (mut v, mut events) = run(mock.clone());
        wait_for(&mut v, &mut events, 2);
        assert_eq!(sorted(&events), ["fetch read", "xhr error"], "{events:?}");
        let calls = mock.calls();
        let texts = || (calls.iter()).filter(|c| c.url.path().ends_with(".txt"));
        assert_eq!(texts().count(), 2);
        assert!(texts().all(|c| {
            c.initiator
                .as_ref()
                .is_some_and(lode_net::Origin::is_opaque)
        }));
    });
}

#[test]
fn a_handler_attribute_in_a_srcdoc_frame_counts_positions_from_the_frame_source() {
    big_stack(|| {
        let frame = "<!doctype html>\n\
            <button id=b onclick=\"console.log(new Error().stack.split('\\n')[1])\">b</button>\n\
            <script>document.getElementById('b').click();\n\
            console.log(new Error().stack.split('\\n')[1])</script>";
        let mock = page(&format!(
            "<!doctype html>\n<iframe srcdoc=\"{}\"></iframe>",
            srcdoc(frame)
        ));
        let (mut v, mut events) = run(mock);
        let start = Instant::now();
        while console(&events).len() < 2 && start.elapsed() < Duration::from_secs(2) {
            v.pump(Instant::now());
            events.extend(v.drain_events());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(errors(&events).is_empty(), "{events:?}");
        // Under the URL a `srcdoc` frame's scripts report (its parent's), with the frame
        // document's own lines and columns.
        assert_eq!(
            console(&events),
            [
                "    at anonymous (https://a.test/page:2:44)",
                "    at <eval> (https://a.test/page:4:22)"
            ]
        );
    });
}

#[test]
fn a_frame_reports_its_own_encoding_and_its_scripts_fall_back_to_it() {
    big_stack(|| {
        let mock = page(r#"<iframe src="https://a.test/frame"></iframe>"#);
        mock.respond(
            "https://a.test/frame",
            200,
            &[("Content-Type", "text/html; charset=windows-1252")],
            b"<script src=lib.js></script>\
              <script>console.log(document.characterSet, word)</script>",
        )
        .respond(
            "https://a.test/lib.js",
            200,
            &[JS],
            b"var word = 'caf\xE9';",
        );
        let (_v, events) = run(mock);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["windows-1252 café"], "{events:?}");
    });
}

/// Storage and cookies are the page's for a frame that is same-origin with everything above it.
/// Any other has storage of its own and no cookies, unless all above it are of its site.
#[test]
fn a_frame_has_the_pages_storage_only_when_all_above_it_have_its_origin() {
    const LOOK: &str = r#"
        const look = f => { try { return String(f()) } catch (e) { return e.name } };
        const seen = [look(() => localStorage.getItem('a')), look(() => sessionStorage.getItem('b')),
            look(() => document.cookie), look(() => navigator.cookieEnabled),
            look(() => typeof indexedDB.open('x'))];
        console.log(name_, seen.join('|'));
        look(() => localStorage.setItem('from ' + name_, 1));
        look(() => { document.cookie = 'from_' + name_ + '=1' });
        (async () => {
            const has = await document.hasStorageAccess();
            const asked = await document.requestStorageAccess().then(() => 'given', e => e.name);
            console.log('access of', name_, has, asked, await document.hasStorageAccess());
        })();"#;
    big_stack(|| {
        let frame = |name: &str, more: &str| {
            format!("<script>const name_ = '{name}';{LOOK}</script>{more}")
        };
        let mock = page(&format!(
            r#"<script>localStorage.setItem('a',1);sessionStorage.setItem('b',2);
                 document.cookie='c=3';
               </script>
               <iframe src=/frame></iframe>
               <iframe srcdoc="{0}"></iframe>
               <iframe sandbox="allow-scripts allow-same-origin" src=/kept></iframe>
               <iframe sandbox=allow-scripts src=/opaque></iframe>
               <iframe src="data:text/html,{1}"></iframe>
               <iframe src=https://b.test/frame></iframe>
               <iframe src=https://api.a.test/near></iframe>"#,
            srcdoc(&frame("srcdoc", "")),
            srcdoc(&frame("data", "").replace('\n', " ")),
        ));
        let inner = "<iframe src=/inner></iframe>";
        let back = "<iframe src=https://a.test/back></iframe>";
        for (url, html) in [
            ("https://a.test/frame", frame("own", inner)),
            ("https://a.test/inner", frame("inner", "")),
            ("https://a.test/kept", frame("kept", "")),
            ("https://a.test/opaque", frame("opaque", "")),
            ("https://a.test/back", frame("back", "")),
            ("https://b.test/frame", frame("other", back)),
            ("https://api.a.test/near", frame("near", "")),
        ] {
            mock.respond(url, 200, &[HTML], html.as_bytes());
        }
        let jar = lode_net::CookieJar::new();
        let near = Url::parse("https://api.a.test/").unwrap();
        jar.store_response(&near, &["n=4"]);
        let mut v = view(Arc::new(WithJar(mock, jar.clone())), LoadMode::Immediate);
        let mut events = settle(&mut v);
        let own = ["own", "inner", "srcdoc", "kept"];
        let others = ["opaque", "data", "other", "back", "near"];
        let start = Instant::now();
        while console(&events).len() < 2 * (own.len() + others.len())
            && start.elapsed() < Duration::from_secs(20)
        {
            v.pump(Instant::now());
            events.extend(v.drain_events());
            std::thread::sleep(Duration::from_millis(5));
        }
        // What a frame writes after its line, it writes in the same script.
        let page = v
            .evaluate_script_string("Object.keys(localStorage).sort() + ' ' + document.cookie")
            .unwrap();
        let lines = sorted(&events);
        let has = |name: &str, seen: &str| {
            assert!(
                lines
                    .iter()
                    .any(|l| l.starts_with(&format!("{name} {seen}"))),
                "{name} {seen}: {lines:#?}"
            );
        };
        for own in own {
            has(own, "1|2|c=3");
        }
        for opaque in ["opaque", "data"] {
            has(opaque, "SecurityError|SecurityError|SecurityError|");
        }
        has("other", "null|null||false|object");
        has("back", "null|null||false|object");
        has("near", "null|null|n=4|true|object");
        // A frame without its cookies is told so, and asking for them does not give them.
        for name in own.iter().chain(&["near"]) {
            has("access of", &format!("{name} true given true"));
        }
        for name in ["opaque", "data", "other", "back"] {
            has("access of", &format!("{name} false NotAllowedError false"));
        }
        for own in own {
            assert!(page.contains(&format!("from {own}")) && page.contains(&format!("from_{own}")));
        }
        for other in others {
            assert!(!page.contains(&format!("from {other}")), "{page}");
        }
        assert_eq!(jar.len(), 7);
    });
}

/// A transport whose cookies scripts may read.
struct WithJar(Arc<MockFetcher>, lode_net::CookieJar);
impl Fetcher for WithJar {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        self.0.fetch(req, cancel)
    }
    fn document_cookies(&self) -> Option<Arc<dyn lode_net::cookies::DocumentCookies>> {
        Some(Arc::new(self.1.clone()))
    }
}

/// The page with a frame of `frame` and the files `extra`; what its console gets.
fn frame_log(mode: LoadMode, frame: &str, extra: &[(&str, &str)]) -> (View, Vec<String>) {
    let mock = page("<iframe src=/f></iframe>");
    mock.respond("https://a.test/f", 200, &[HTML], frame.as_bytes());
    for (path, text) in extra {
        let url = format!("https://a.test{path}");
        mock.respond(&url, 200, &[JS], text.as_bytes());
    }
    let mut v = view(mock, mode);
    let log = settle(&mut v)
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            ViewEvent::ScriptError { message } => Some(format!("error: {message}")),
            _ => None,
        })
        .collect();
    (v, log)
}

#[test]
fn what_a_frames_script_writes_is_parsed_next() {
    big_stack(|| {
        for mode in [LoadMode::Immediate, LoadMode::Deferred] {
            let (_, log) = frame_log(
                mode,
                "<p>a</p><script>document.write('<b id=w>b</b><script src=/s.js><\\/script>');\
                 console.log(!!w && !document.querySelector('i'))</script><i>c</i>\
                 <script>console.log(document.body.children.length, !!window.w);\
                 onload = () => console.log('load', document.querySelectorAll('u, i').length)\
                 </script>",
                &[(
                    "/s.js",
                    "document.write('<u>s</u>'); console.log(!!w, document.querySelector('i'))",
                )],
            );
            assert_eq!(log, ["true", "true null", "7 true", "load 2"], "{mode:?}");
        }
    });
}

#[test]
fn a_frames_script_sees_the_document_so_far() {
    big_stack(|| {
        for mode in [LoadMode::Immediate, LoadMode::Deferred] {
            let (_, log) = frame_log(
                mode,
                "<p id=a></p><script>console.log(!!a, document.getElementById('b'), \
                 document.readyState)</script><script defer src=/d.js></script>\
                 <script src=/s.js></script><p id=b></p>",
                &[
                    ("/d.js", "console.log('d', !!b, document.readyState)"),
                    ("/s.js", "console.log('s', document.getElementById('b'))"),
                ],
            );
            assert_eq!(
                log,
                ["true null loading", "s null", "d true interactive"],
                "{mode:?}"
            );
        }
    });
}

/// Runs `script` in a page with nothing else, and pumps until there are `lines` lines.
fn with_page_script(script: &str, lines: usize) -> (View, Vec<ViewEvent>) {
    let mock = page(&format!("<!doctype html><body><script>{script}</script>"));
    let (mut v, mut events) = run(mock);
    wait_for(&mut v, &mut events, lines);
    (v, events)
}

#[test]
fn the_document_of_a_blank_frame_is_there_at_once() {
    big_stack(|| {
        // The hidden box airbnb.se measures the font size with: a frame in a closed shadow
        // root, filled in the task that made it.
        let (_, events) = with_page_script(
            r#"
            const host = document.createElement('div');
            const root = host.attachShadow({ mode: 'closed' });
            const f = document.createElement('iframe');
            f.src = 'about:blank';
            console.log(f.contentDocument, f.contentWindow);
            document.body.append(host);
            root.append(f);
            const w = f.contentWindow, d = w.document;
            const style = document.createElement('style');
            d.head.appendChild(style);
            const box = document.createElement('div');
            d.body.appendChild(box);
            console.log(d === f.contentDocument, d === w.document, d !== document);
            console.log(box.ownerDocument === d, d.defaultView === w, d.URL);
            console.log(d.body.outerHTML, typeof box.offsetWidth);
            new ResizeObserver(() => {}).observe(box);
            f.remove();
            console.log(f.contentDocument, f.contentWindow, d.body.children.length);
            setTimeout(() => {
                root.append(f);
                console.log(f.contentDocument !== d, f.contentDocument.body.children.length);
            }, 40);
            "#,
            6,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            [
                "null null",
                "true true true",
                "true true about:blank",
                "<body><div></div></body> number",
                "null null 1",
                "true 0",
            ]
        );
    });
}

#[test]
fn a_blank_frame_shows_what_the_page_puts_in_it() {
    big_stack(|| {
        let (mut v, mut events) = with_page_script(
            r#"
            const f = document.createElement('iframe');
            f.onload = () => console.log('load');
            document.body.append(f);
            const p = f.contentDocument.createElement('p');
            p.textContent = 'filled by the page';
            f.contentDocument.body.append(p);
            setTimeout(() => { p.textContent = 'and changed later'; console.log('later') }, 60);
            "#,
            2,
        );
        assert_eq!(console(&events), ["load", "later"]);
        settle_more(&mut v, &mut events);
        assert_eq!(found(&mut v, "filled by the page"), 0);
        assert_eq!(found(&mut v, "and changed later"), 1);
        // No second `load`: nothing was navigated or opened.
        assert_eq!(console(&events), ["load", "later"]);
        assert!(errors(&events).is_empty(), "{events:?}");
    });
}

fn settle_more(v: &mut View, events: &mut Vec<ViewEvent>) {
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(5));
        v.pump(Instant::now());
        events.extend(v.drain_events());
    }
}

#[test]
fn a_document_written_into_a_blank_frame_runs_its_scripts_once() {
    big_stack(|| {
        let (mut v, mut events) = with_page_script(
            r#"
            addEventListener('message', e => {
                console.log('page got', e.data, e.source === f.contentWindow);
                // Beside the script: nothing runs again.
                f.contentDocument.body.style.margin = '0';
            });
            const f = document.createElement('iframe');
            document.body.append(f);
            const d = f.contentWindow.document;
            console.log(d.open() === d);
            d.write('<!doctype html><title>t</title><p id=a>one');
            d.write(' two</p><script>parent.postMessage(' +
                'document.compatMode + " " + document.getElementById("a").textContent, "*")<\/script>');
            d.close();
            console.log(d.title, d.getElementById('a').textContent);
            "#,
            3,
        );
        settle_more(&mut v, &mut events);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            ["true", "t one two", "page got CSS1Compat one two true"]
        );
        assert_eq!(found(&mut v, "one two"), 1);
        assert!(errors(&events).is_empty(), "{events:?}");
        // Written afresh, it is another document.
        assert!(v.evaluate_script(
            "d.open(); d.write('<script>parent.postMessage(\"again\", \"*\")<\\/script>'); d.close()"
        ));
        wait_for(&mut v, &mut events, 4);
        assert_eq!(console(&events)[3], "page got again true");
    });
}

#[test]
fn a_frame_of_the_pages_origin_has_a_document_once_it_is_there() {
    big_stack(|| {
        let mock = page(
            r#"<!doctype html><iframe id=a sandbox="allow-scripts"></iframe>
            <iframe id=b srcdoc="x"></iframe><iframe id=c src="data.txt"></iframe>
            <iframe id=d sandbox="allow-same-origin"></iframe><iframe id=e src=" About:Blank "></iframe>
            <script>
              const shown = w => { try { return w.document ? 1 : 0 } catch (e) { return e.name[0] } };
              const all = () => console.log([...document.querySelectorAll('iframe')].map(f =>
                f.id + (f.contentDocument ? 1 : 0) + shown(f.contentWindow)).join());
              all();
              onload = all;
            </script>"#,
        );
        let (mut v, mut events) = run(mock);
        wait_for(&mut v, &mut events, 2);
        assert_eq!(
            console(&events),
            ["a00,b00,c00,d11,e11", "a0S,b11,c11,d11,e11"]
        );
        assert!(errors(&events).is_empty(), "{events:?}");
    });
}

#[test]
fn what_a_page_writes_into_a_frame_is_under_the_pages_policy() {
    big_stack(|| {
        let mock = page(
            r#"<!doctype html><meta http-equiv="Content-Security-Policy"
              content="script-src 'nonce-ok'"><body><script nonce=ok>
            addEventListener('message', e => console.log(e.data));
            const f = document.createElement('iframe');
            document.body.append(f);
            f.contentDocument.write('<p>text</p><script>parent.postMessage("no nonce","*")<\/script>' +
                '<script nonce=ok>parent.postMessage("nonce","*")<\/script>');
            f.contentDocument.close();
            </script>"#,
        );
        let (mut v, mut events) = run(mock);
        wait_for(&mut v, &mut events, 1);
        settle_more(&mut v, &mut events);
        assert_eq!(console(&events), ["nonce"]);
    });
}

#[test]
fn documents_that_share_storage_hear_of_each_others_changes() {
    big_stack(|| {
        let tell = |name: &str| {
            format!(
                "addEventListener('storage', e => console.log('{name}', e.key, e.oldValue, e.newValue, \
                 e.url, e.storageArea === localStorage, e instanceof StorageEvent, e.isTrusted));"
            )
        };
        let frame = format!(
            "<script>{} onmessage = () => {{ localStorage.b = 'x'; localStorage.b = 'x' }}</script>",
            tell("frame")
        );
        let mock = page(&format!(
            r#"<!doctype html><script>{}</script>
            <iframe srcdoc="{f}"></iframe>
            <iframe sandbox="allow-scripts" srcdoc="{f}"></iframe>
            <script>
              onload = () => {{
                localStorage.a = 1;
                localStorage.a = 1;
                localStorage.a = 2;
                sessionStorage.s = 'q';
                delete localStorage.none;
                delete localStorage.a;
                localStorage.clear();
                frames[0].postMessage(0, '*');
              }};
            </script>"#,
            tell("page"),
            f = srcdoc(&frame)
        ));
        let (mut v, mut events) = run(mock);
        wait_for(&mut v, &mut events, 5);
        settle_more(&mut v, &mut events);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            [
                "frame a null 1 https://a.test/page true true true",
                "frame a 1 2 https://a.test/page true true true",
                "frame s null q https://a.test/page false true true",
                "frame a 2 null https://a.test/page true true true",
                "page b null x about:srcdoc true true true",
            ]
        );
    });
}

#[test]
fn a_frame_has_its_load_event_after_the_frames_in_it() {
    big_stack(|| {
        let told =
            |what: &str| format!("<script>onload = () => top.postMessage('{what}', '*')</script>");
        let mock = page(
            "<script>onmessage = e => console.log(e.data); onload = () => console.log('page')</script>
             <iframe src='https://a.test/outer' onload=\"console.log('outer element')\"></iframe>
             <iframe src='https://b.test/plain' onload=\"console.log('plain element')\"></iframe>",
        );
        let within = "<iframe src=inner onload=\"top.postMessage('inner element', '*')\"></iframe>";
        let outer = told("outer") + within;
        mock.respond("https://a.test/outer", 200, &[HTML], outer.as_bytes());
        mock.respond(
            "https://a.test/inner",
            200,
            &[HTML],
            told("inner").as_bytes(),
        );
        // One that runs no scripts waits too.
        let plain = b"<iframe src='https://a.test/last'></iframe>";
        mock.respond(
            "https://b.test/plain",
            200,
            &[HTML, ("content-security-policy", "script-src 'none'")],
            plain,
        );
        mock.respond("https://a.test/last", 200, &[HTML], told("last").as_bytes());
        let (mut v, mut events) = run(mock);
        wait_for(&mut v, &mut events, 7);
        let lines = console(&events);
        let at = |what: &str| lines.iter().position(|l| *l == what).expect(what);
        assert!(at("inner element") < at("outer"), "{lines:?}");
        assert!(
            at("inner") < at("outer") && at("outer element") < at("page"),
            "{lines:?}"
        );
        assert!(at("plain element") < at("page"), "{lines:?}");
        assert!(errors(&events).is_empty(), "{events:?}");
    });
}
