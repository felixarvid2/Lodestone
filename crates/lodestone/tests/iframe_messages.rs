//! Windows across frames: `parent`, `top`, `contentWindow`, `postMessage` and the iframe `load`
//! event. Every window keeps its own context; messages are plain data, delivered at a pump.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, LoadMode, Modifiers, PointerButton, View,
    ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/page";
const HTML: (&str, &str) = ("Content-Type", "text/html");

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn page(html: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    mock
}

fn view(mock: Arc<MockFetcher>) -> View {
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = e.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    v
}

fn console(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn errors(events: &[ViewEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ScriptError { message } => Some(message.as_str()),
            _ => None,
        })
        .collect()
}

/// Pumps until the page has loaded and `lines` console lines arrived (or a few seconds passed),
/// then a little longer, so that a line too many would show.
fn run_until(v: &mut View, lines: usize) -> Vec<ViewEvent> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut events = Vec::new();
    loop {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        let loaded = events
            .iter()
            .any(|e| matches!(e, ViewEvent::LoadFinished { .. }));
        if (loaded && console(&events).len() >= lines) || Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..20 {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        std::thread::sleep(Duration::from_millis(1));
    }
    events
}

fn run(html: &str, lines: usize) -> (View, Vec<ViewEvent>) {
    let mut v = view(page(html));
    let events = run_until(&mut v, lines);
    (v, events)
}

fn srcdoc(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;")
}

fn sorted(lines: Vec<String>) -> Vec<String> {
    let mut lines = lines;
    lines.sort_unstable();
    lines
}

#[test]
fn a_page_and_its_frame_talk_through_post_message() {
    big_stack(|| {
        let frame = srcdoc(
            r#"<script>
                addEventListener('message', e => console.log('frame got', e.data,
                    e.origin, e.source === parent, e.source === top, e instanceof Event));
                parent.postMessage({hi: 'there', list: [1, 2, {deep: true}]}, '*');
            </script>"#,
        );
        let (_v, events) = run(
            &format!(
                r#"<iframe srcdoc="{frame}"></iframe>
                <script>
                const f = document.querySelector('iframe');
                onmessage = e => {{
                    console.log('page got', JSON.stringify(e.data), e.origin,
                        e.source === f.contentWindow, e.lastEventId === '', e.ports.length);
                    e.source.postMessage('pong', '*');
                }};
                </script>"#
            ),
            2,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            [
                r#"page got {"hi":"there","list":[1,2,{"deep":true}]} https://a.test true true 0"#,
                "frame got pong https://a.test true true true",
            ],
            "{events:?}"
        );
    });
}

#[test]
fn window_references_are_stubs_with_a_stable_identity() {
    big_stack(|| {
        let inner = srcdoc(
            r#"<script>console.log('inner', parent !== top, top.length, parent.length,
                parent.parent === top, top.top === top, length)</script>"#,
        );
        let frame = srcdoc(&format!(
            r#"<iframe srcdoc="{inner}"></iframe>
            <script>
            const p = parent, address = w => {{ try {{ return w.location + "" }} catch (e) {{ return e.name }} }};
            console.log('frame', p === parent, p === top, p !== window, Object.isFrozen(p),
                Object.getPrototypeOf(p), typeof p.then, address(p), p.self === p,
                p.frames === p, p.closed, typeof p.postMessage);
            </script>"#
        ));
        let (_v, events) = run(
            &format!(
                r#"<iframe sandbox=allow-scripts srcdoc="{frame}"></iframe><iframe></iframe>
                <script>
                console.log('page', parent === window, top === window, frames === window,
                    window.length, document.createElement('iframe').contentWindow);
                </script>"#
            ),
            3,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            sorted(console(&events)),
            [
                "frame true true true false null undefined SecurityError true true false function",
                "inner true 2 1 true true 0",
                "page true true true 2 null",
            ],
            "{events:?}"
        );
    });
}

#[test]
fn iframe_load_fires_in_the_parent_and_content_window_is_then_ready() {
    big_stack(|| {
        let mock = page(
            r#"<iframe id=b src="https://b.test/frame"></iframe>
            <iframe id=s sandbox srcdoc="<p>no scripts"></iframe>
            <script>
            for (const f of document.querySelectorAll('iframe')) {
                f.onload = () => {
                    const id = f.getAttribute('id');
                    console.log('load', id, f.contentWindow !== null);
                    if (id === 'b') {
                        // Only the matching origin is delivered.
                        f.contentWindow.postMessage('wrong', 'https://c.test');
                        f.contentWindow.postMessage('own', '/');
                        f.contentWindow.postMessage('right', 'https://b.test/any/path');
                    }
                };
            }
            onmessage = e => console.log('page got', e.data, e.origin);
            </script>"#,
        );
        mock.respond(
            "https://b.test/frame",
            200,
            &[HTML],
            br#"<script>onmessage = e => {
                console.log('b got', e.data, e.origin);
                e.source.postMessage('to a', 'https://a.test');
                e.source.postMessage('to b', 'https://b.test');
            }</script>"#,
        );
        let mut v = view(mock);
        let events = run_until(&mut v, 4);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            sorted(console(&events)),
            [
                "b got right https://a.test",
                "load b true",
                "load s true",
                "page got to a https://b.test",
            ],
            "{events:?}"
        );
    });
}

#[test]
fn opaque_origins_send_null_and_match_only_a_star() {
    big_stack(|| {
        let frame = srcdoc(
            r#"<script>
            onmessage = e => console.log('sandboxed got', e.data, e.origin);
            parent.postMessage('hello', 'https://a.test');
            </script>"#,
        );
        let (_v, events) = run(
            &format!(
                r#"<iframe sandbox="allow-scripts" srcdoc="{frame}"></iframe>
                <script>
                onmessage = e => {{
                    console.log('page got', e.data, e.origin);
                    // An opaque window matches no origin, not even the page's own.
                    e.source.postMessage('to page origin', 'https://a.test');
                    e.source.postMessage('own', '/');
                    e.source.postMessage('any', '*');
                }};
                </script>"#
            ),
            2,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            ["page got hello null", "sandboxed got any https://a.test"],
            "{events:?}"
        );
    });
}

#[test]
fn messages_to_a_removed_frame_are_dropped() {
    big_stack(|| {
        let frame = srcdoc(
            r#"<script>
            onmessage = e => console.log('frame got', e.data);
            parent.postMessage('ready', '*');
            </script>"#,
        );
        let (_v, events) = run(
            &format!(
                r#"<iframe srcdoc="{frame}"></iframe>
                <script>
                onmessage = e => {{
                    const w = e.source;
                    document.querySelector('iframe').remove();
                    w.postMessage('late', '*');
                    setTimeout(() => console.log('closed', w.closed, w.length, w.top), 50);
                }};
                </script>"#
            ),
            1,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["closed true 0 null"], "{events:?}");
    });
}

#[test]
fn post_message_copies_plain_data_and_checks_its_arguments() {
    big_stack(|| {
        let (_v, events) = run(
            r#"<script>
            const name = f => { try { f(); return 'ok'; } catch (e) { return e.name; } };
            console.log(
                name(() => postMessage(() => 1, '*')),
                name(() => postMessage({el: document.documentElement}, '*')),
                name(() => postMessage({get x() { return 1; }}, '*')),
                name(() => postMessage('x', 'not a url')),
                name(() => postMessage('x', {targetOrigin: 'https://a.test'})),
            );
            const data = {n: 1};
            onmessage = e => console.log('self got', JSON.stringify(e.data), e.data !== data,
                e.source === window);
            postMessage(data);
            data.n = 2;
            </script>"#,
            2,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            [
                // A copy reads accessors (HTML 2.7.3, StructuredSerializeInternal).
                "DataCloneError DataCloneError ok SyntaxError ok",
                r#"self got {"x":1} true true"#,
                // The second message (the options form) is a string.
                "self got \"x\" true true",
                r#"self got {"n":1} true true"#,
            ],
            "{events:?}"
        );
    });
}

#[test]
fn a_flood_of_messages_is_capped() {
    big_stack(|| {
        let frame = srcdoc(
            r#"<script>for (let i = 0; i < 5000; i++) parent.postMessage(i, '*');
            parent.postMessage('done', '*')</script>"#,
        );
        let mut v = view(page(&format!(
            r#"<iframe srcdoc="{frame}"></iframe>
            <script>
            let n = 0, last = -1;
            onmessage = () => n++;
            // Report once delivery has stopped (no new message for one interval).
            const t = setInterval(() => {{
                if (n > 0 && n === last) {{
                    console.log('received', n);
                    clearInterval(t);
                }}
                last = n;
            }}, 100);
            </script>"#
        )));
        let events = run_until(&mut v, 1);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["received 4096"], "{events:?}");
    });
}

#[test]
fn messages_to_a_frame_without_scripts_are_dropped() {
    big_stack(|| {
        let (_v, events) = run(
            r#"<iframe sandbox srcdoc="<p>inert"></iframe>
            <script>
            const f = document.querySelector('iframe');
            f.onload = () => {
                f.contentWindow.postMessage('x', '*');
                setTimeout(() => console.log('still fine', f.contentWindow.closed), 20);
            };
            </script>"#,
            1,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["still fine false"], "{events:?}");
    });
}

#[test]
fn a_busy_page_does_not_starve_its_frames() {
    big_stack(|| {
        // The page uses its whole budget every pump; every frame must still start, and messages
        // must still arrive.
        let frame = |name: &str| {
            srcdoc(&format!(
                "<script>parent.postMessage('{name}', '*')</script>"
            ))
        };
        let (_v, events) = run(
            &format!(
                r#"<iframe srcdoc="{a}"></iframe><iframe srcdoc="{b}"></iframe>
                <iframe srcdoc="{c}"></iframe>
                <script>
                setInterval(() => {{ let x = 0; for (let i = 0; i < 50000; i++) x += i; }}, 0);
                onmessage = e => console.log('got', e.data);
                </script>"#,
                a = frame("a"),
                b = frame("b"),
                c = frame("c"),
            ),
            3,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            sorted(console(&events)),
            ["got a", "got b", "got c"],
            "{events:?}"
        );
    });
}

#[test]
fn a_frame_has_its_window_as_soon_as_it_is_in_the_document() {
    big_stack(|| {
        let (_v, events) = run(
            r#"<body><script>
            const f = document.createElement('iframe');
            console.log(f.contentWindow, length, window[0]);
            document.body.append(f);
            const w = f.contentWindow;
            console.log(w === f.contentWindow, length, window[0] === w, frames[1], w.closed,
                w.parent === window, w.length, w.location.href);
            f.srcdoc = "<script>parent.postMessage('hi', '*')<\/script>";
            onmessage = e => {
                console.log(e.source === w, w.closed);
                f.remove();
                console.log(f.contentWindow, w.closed, length);
            };
            </script>"#,
            4,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            [
                "null 0 undefined",
                "true 1 true undefined false true 0 about:blank",
                "true false",
                "null true 0",
            ],
            "{events:?}"
        );
    });
}

#[test]
fn a_frame_keeps_its_window_for_a_new_document() {
    big_stack(|| {
        let (_v, events) = run(
            r#"<iframe srcdoc="<script>parent.postMessage('one', '*')</script>"></iframe>
            <script>
            const f = document.querySelector('iframe');
            let first;
            onmessage = e => {
                if (e.data === 'one') {
                    first = e.source;
                    f.setAttribute('srcdoc', "<script>parent.postMessage('two', '*')<\/script>");
                    return;
                }
                console.log(e.data, first.closed, e.source === first,
                    e.source === f.contentWindow);
            };
            </script>"#,
            1,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["two false true true"], "{events:?}");
    });
}

#[test]
fn page_globals_named_like_window_members_still_work() {
    big_stack(|| {
        let (_v, events) = run(
            r#"<script>
            var frames = 0; frames++;
            var length = 'x';
            var parent = {name: 'mine'};
            top = 1;
            console.log(frames, length, parent.name, top === window);
            </script>"#,
            1,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(console(&events), ["1 x mine true"], "{events:?}");
    });
}

#[test]
fn builtin_graphs_cross_history_and_message_boundaries() {
    big_stack(|| {
        let (_, events) = run(
            r#"<script>
            let value=new Map();value.set(value,new File(['ab'],'n',{lastModified:5}));
            history.pushState(value,"");
            const m=history.state;
            addEventListener("message",e=>console.log(e.data.get(e.data).name,e.data.get(e.data).size));
            postMessage(m,"*");value.clear();
        </script>"#,
            1,
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e,ViewEvent::Console{message,..} if message=="n 2")),
            "{events:?}"
        );
    });
}

#[test]
fn ports_cross_frames_with_the_graph_and_wait_for_start() {
    big_stack(|| {
        let frame = srcdoc(
            r#"<script>
        onmessage=e=>{
            const p=e.ports[0];
            console.log('frame',p===e.data.get('port'),p instanceof MessagePort,e.ports.length);
            p.onmessage=ev=>{console.log('received',ev.data);p.postMessage(new Set([123]))};
        }
        </script>"#,
        );
        let (_, events) = run(
            &format!(
                r#"<iframe srcdoc="{frame}"></iframe><script>
        const c=new MessageChannel(),p=c.port2;
        c.port1.addEventListener('message',e=>console.log('reply',e.data.has(123),e.target===c.port1));
        c.port1.start();
        c.port1.postMessage('queued');
        document.querySelector('iframe').onload=function(){{
            this.contentWindow.postMessage(new Map([['port',p]]),'*',[p]);
            p.postMessage('detached');
            try{{postMessage('repeat','*',[p])}}catch(e){{console.log(e.name)}}
        }};
        </script>"#
            ),
            4,
        );
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            [
                "DataCloneError",
                "frame true true 1",
                "received queued",
                "reply true true"
            ],
            "{events:?}"
        );
    })
}
#[test]
fn a_port_can_transfer_a_second_channel_and_reject_duplicate_lists() {
    big_stack(|| {
        let (_, events) = run(
            r#"<script>
        const a=new MessageChannel(),b=new MessageChannel();
        a.port1.onmessage=e=>{
            console.log('same',e.ports[0]===e.data.port&&e.ports.length===1,e.origin==='',e.data.bytes.length);
            e.data.port.postMessage(88);
        };
        b.port1.onmessage=e=>{console.log(e.data);b.port1.close()};
        try{a.port2.postMessage(null,[b.port2,b.port2])}catch(e){console.log(e.name)}
        try{a.port2.postMessage(null,[a.port2])}catch(e){console.log(e.name)}
        try{a.port2.postMessage(b.port2)}catch(e){console.log(e.name)}
        const bytes=new Uint8Array(3);
        try{a.port2.postMessage(null,[bytes.buffer,b.port2,b.port2])}catch(e){console.log(e.name,bytes.length)}
        a.port2.postMessage({port:b.port2,bytes},{transfer:[bytes.buffer,b.port2]});
        console.log(bytes.length);
        </script>"#,
            5,
        );
        assert_eq!(
            console(&events),
            [
                "DataCloneError",
                "DataCloneError",
                "DataCloneError",
                "DataCloneError 3",
                "0",
                "same true true 3",
                "88"
            ],
            "{events:?}"
        );
    })
}
#[test]
fn broadcast_is_confined_to_one_nonopaque_origin() {
    big_stack(|| {
        let same = srcdoc(
            r#"<script>
            new BroadcastChannel('chan').onmessage=e=>console.log('same',e.data,e.origin);
            new BroadcastChannel('other').onmessage=e=>console.log('wrong');
        </script>"#,
        );
        let opaque = srcdoc(
            r#"<script>new BroadcastChannel('chan').onmessage=()=>console.log('opaque')</script>"#,
        );
        let m = page(&format!(
            r#"<script>
        let count=0;const channel=new BroadcastChannel('chan');
        channel.onmessage=()=>console.log('self');
        function ready(){{if(++count===3){{channel.postMessage('ok');channel.close();
        try{{channel.postMessage('closed')}}catch(e){{console.log(e.name)}}}}}}
        </script><iframe srcdoc="{same}" onload="ready()"></iframe>
        <iframe sandbox=allow-scripts srcdoc="{opaque}" onload="ready()"></iframe>
        <iframe src="https://b.test/frame" onload="ready()"></iframe>"#
        ));
        m.respond(
            "https://b.test/frame",
            200,
            &[HTML],
            b"<script>new BroadcastChannel('chan').onmessage=()=>console.log('cross')</script>",
        );
        let events = run_until(&mut view(m), 2);
        assert_eq!(
            console(&events),
            ["InvalidStateError", "same ok https://a.test"],
            "{events:?}"
        );
    })
}

#[test]
fn iframe_src_completes_once_even_on_denial_or_unsupported_content() {
    big_stack(|| {
        let mock = page(
            r#"<body><script>
            for (const path of ['denied', 'unknown']) {
                const f = document.createElement('iframe');
                f.src = path;
                f.onload = () => {
                    let read = "read";
                    try { f.contentWindow.location.href } catch (e) { read = e.name }
                    console.log(f.src, read, f.contentWindow.closed);
                };
                f.onerror = () => console.log('unexpected error');
                document.body.appendChild(f);
            }
            </script>"#,
        );
        mock.respond(
            "https://a.test/denied",
            200,
            &[HTML, ("X-Frame-Options", "DENY")],
            b"<script>console.log('denied')</script>",
        );
        mock.respond(
            "https://a.test/unknown",
            200,
            &[("Content-Type", "application/octet-stream")],
            b"\0\x01\x02",
        );
        let mut v = view(mock);
        let events = run_until(&mut v, 2);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            sorted(console(&events)),
            [
                "https://a.test/denied SecurityError false",
                "https://a.test/unknown SecurityError false"
            ]
        );
    });
}

#[test]
fn a_frame_takes_the_page_along_from_its_own_origin_or_after_a_click() {
    big_stack(|| {
        let run = |html: &str| {
            let mock = page(html);
            let body = b"<script>console.log('ready'); top.location = 'https://b.test/top';\
                onclick = () => parent.location.href = 'https://b.test/parent'</script>";
            for url in ["https://a.test/own", "https://b.test/other"] {
                mock.respond(url, 200, &[HTML], body);
            }
            for url in ["https://b.test/top", "https://b.test/parent"] {
                mock.respond(url, 200, &[HTML], b"there");
            }
            let mut v = view(mock);
            let _ = run_until(&mut v, 1);
            let before = v.url().unwrap().to_string();
            let _ = v.render();
            let (x, y) = (30.0, 30.0);
            let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
            v.send_input(InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers,
            });
            v.send_input(InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers,
            });
            let _ = run_until(&mut v, 0);
            [before, v.url().unwrap().to_string()]
        };
        let to = |path: &str| format!("https://b.test/{path}");
        let own = "<body style='margin:0'><iframe src=own></iframe>";
        let other = own.replace("own", "https://b.test/other");
        assert_eq!(run(own), [to("top"), to("top")]);
        assert_eq!(run(&other), [PAGE.to_string(), to("parent")]);
        // A sandbox needs the flag for it; a script needs the plain one.
        let boxed = |flag: &str| {
            let sandbox = format!("<iframe sandbox='allow-scripts {flag}'");
            run(&other.replace("<iframe", &sandbox))
        };
        let stays = [PAGE; 2];
        assert_eq!(boxed(""), stays);
        assert_eq!(boxed("allow-top-navigation-by-user-activation"), stays);
        assert_eq!(boxed("allow-top-navigation"), [to("top"), to("top")]);
    });
}

#[test]
fn a_page_navigates_its_frames_through_their_location() {
    big_stack(|| {
        let mock = page(
            "<iframe src='https://b.test/one'></iframe><iframe></iframe><iframe src=three></iframe>\
             <script>const w = i => frames_()[i].contentWindow, frames_ = () => document.querySelectorAll('iframe');\
             const thrown = f => { try { f(); return 'none' } catch (e) { return e.name } };\
             onload = () => {\
               console.log(thrown(() => w(0).location.href), thrown(() => w(0).location.reload), w(0).location === w(0).location,\
                 thrown(() => w(0).location.replace('javascript:1')), thrown(() => w(0).location.replace('http://')));\
               w(0).location.replace('https://b.test/lost'); w(0).location.replace('https://b.test/two');\
               w(1).location.href = 'https://b.test/two?1';\
               w(2).location = '#there';\
               console.log(frames_()[0].src);\
             }</script>",
        );
        // Not the one of the page's own origin, which may.
        let body: &[u8] = b"<script>console.log(location.href);\
            if (location.host !== 'a.test') parent.location.href = top.location = 'https://b.test/taken'</script>";
        for url in [
            "https://b.test/one",
            "https://b.test/two",
            "https://b.test/two?1",
            "https://b.test/lost",
            "https://b.test/taken",
        ] {
            mock.respond(url, 200, &[HTML], body);
        }
        // A frame of the page's own origin could take it along.
        let own = b"<script>console.log(location.href)</script>";
        mock.respond("https://a.test/three", 200, &[HTML], own);
        let mut v = view(mock.clone());
        let events = run_until(&mut v, 6);
        assert_eq!(errors(&events), [""; 0]);
        let mut log = console(&events);
        log.sort();
        assert_eq!(
            log,
            [
                "SecurityError SecurityError true SecurityError SyntaxError",
                "https://a.test/three",
                "https://b.test/one",
                "https://b.test/one",
                "https://b.test/two",
                "https://b.test/two?1",
            ]
        );
        let urls: Vec<_> = mock.calls().iter().map(|r| r.url.to_string()).collect();
        assert!(
            !urls
                .iter()
                .any(|u| u.contains("lost") || u.contains("taken")),
            "{urls:?}"
        );
    });
}

#[test]
fn the_location_of_a_window_can_be_read_by_its_own_origin_only() {
    big_stack(|| {
        let mock = page(
            "<iframe src='/f?q=1#h'></iframe><iframe src='https://b.test/f'></iframe>\
             <iframe sandbox=allow-scripts src='/f?s'></iframe><iframe></iframe>\
             <iframe sandbox srcdoc=x></iframe>\
             <script>const l = i => document.querySelectorAll('iframe')[i].contentWindow.location;\
             const thrown = f => { try { return f() } catch (e) { return e.name } };\
             onload = () => {\
               const o = l(0);\
               console.log([o.protocol, o.host, o.hostname, o.port, o.pathname, o.search, o.hash, o.origin,\
                 new URL(o).href, o + ''].join());\
               console.log([1, 2, 4].map(i => ['href', 'origin', 'search', 'hash'].map(k => thrown(() => l(i)[k]))\
                 .concat(thrown(() => l(i) + ''), thrown(() => l(i).toString()))).join());\
               console.log(l(3) == 'about:blank', l(3).origin, l(3).search === '');\
               l(0).replace('/f?q=1#other');\
               setTimeout(() => console.log(l(0).hash), 100);\
             }</script>",
        );
        let body: &[u8] =
            b"<script>let r; try { r = parent.location.href } catch (e) { r = e.name }\
            console.log('frame ' + location.href + ' ' + r)</script>";
        for url in [
            "https://a.test/f?q=1",
            "https://a.test/f?s",
            "https://b.test/f",
        ] {
            mock.respond(url, 200, &[HTML], body);
        }
        let mut v = view(mock);
        let events = run_until(&mut v, 7);
        assert_eq!(errors(&events), [""; 0]);
        let mut log = console(&events);
        log.sort();
        assert_eq!(
            log,
            [
                "#other".to_owned(),
                ["SecurityError"; 18].join(","),
                "frame https://a.test/f?q=1 https://a.test/page".to_owned(),
                "frame https://a.test/f?s SecurityError".to_owned(),
                "frame https://b.test/f SecurityError".to_owned(),
                "https:,a.test,a.test,,/f,?q=1,,https://a.test,https://a.test/f?q=1,https://a.test/f?q=1"
                    .to_owned(),
                "true null true".to_owned(),
            ]
        );
    });
}

#[test]
fn every_form_keeps_its_own_planned_submission() {
    big_stack(|| {
        let mock = page(
            "<iframe name=a></iframe><iframe name=b></iframe>\
             <form id=f target=a action=/f><input name=q value=1></form>\
             <form id=g target=b action=/f><input name=q value=2></form>\
             <script>onload = () => {\
               const [f, g] = document.forms; f.submit(); f.elements.q.value = 3; f.submit(); g.submit();\
               history.go(5);\
             }</script>",
        );
        for url in [
            "https://a.test/f?q=1",
            "https://a.test/f?q=2",
            "https://a.test/f?q=3",
        ] {
            mock.respond(
                url,
                200,
                &[HTML],
                b"<script>console.log(location.search)</script>",
            );
        }
        let mut v = view(mock);
        let events = run_until(&mut v, 2);
        assert_eq!(errors(&events), [""; 0]);
        let mut log = console(&events);
        log.sort();
        assert_eq!(log, ["?q=2", "?q=3"]);
    });
}

/// An iframe without a box has a document in a viewport of 0 x 0. One with `loading=lazy` waits
/// for its box, and the contents of a `<template>` are no part of the page.
#[test]
fn frames_without_a_box_load_and_run_scripts() {
    big_stack(|| {
        let mock = page(
            r#"<script>
                onmessage = e => console.log(e.data);
                function add(name, parent) {
                    const f = document.createElement('iframe');
                    f.style.display = 'none';
                    f.onload = () => console.log('load ' + name);
                    f.src = 'frame?' + name;
                    parent.append(f);
                }
                addEventListener('load', () => setTimeout(() => add('late', document.body), 20));
            </script>
            <body><iframe src="frame?none" style="display:none"></iframe>
            <div hidden><iframe src="frame?inside" onload="console.log('load inside')"></iframe></div>
            <iframe src="frame?shown" width=200 height=100></iframe>
            <iframe src="frame?lazy" loading=LAZY style="display:none"></iframe>
            <template><iframe src="frame?template"></iframe></template>
            <div id=host hidden></div>
            <script>add('shadow', host.attachShadow({mode: 'open'}));</script>"#,
        );
        let frame = "<script>parent.postMessage(location.search + ' ' + innerWidth, '*')</script>";
        for name in [
            "none", "inside", "shown", "late", "shadow", "lazy", "template",
        ] {
            let url = format!("https://a.test/frame?{name}");
            mock.respond(&url, 200, &[HTML], frame.as_bytes());
        }
        let mut v = view(mock);
        let events = run_until(&mut v, 8);
        assert_eq!(errors(&events), Vec::<&str>::new());
        assert_eq!(
            sorted(console(&events)),
            [
                "?inside 0",
                "?late 0",
                "?none 0",
                "?shadow 0",
                "?shown 200",
                "load inside",
                "load late",
                "load shadow"
            ]
        );
    });
}

/// Hiding an iframe and showing it again changes the size of its viewport, not its document.
#[test]
fn a_frame_keeps_its_document_while_it_is_hidden() {
    big_stack(|| {
        let frame = srcdoc(
            "<script>let asked = 0; onmessage = () => \
             parent.postMessage(++asked + ' ' + innerWidth, '*')</script>",
        );
        let (_v, events) = run(
            &format!(
                r#"<iframe id=f width=120 srcdoc="{frame}"></iframe>
                <script>
                const f = document.getElementById('f');
                const ask = () => f.contentWindow.postMessage('', '*');
                let loads = 0;
                f.onload = () => {{ console.log('loads', ++loads); ask(); }};
                onmessage = e => {{
                    console.log(e.data);
                    if (e.data[0] === '3') return;
                    f.style.display = e.data[0] === '1' ? 'none' : '';
                    setTimeout(ask, 30);
                }};
                </script>"#
            ),
            4,
        );
        assert_eq!(errors(&events), Vec::<&str>::new());
        assert_eq!(console(&events), ["loads 1", "1 120", "2 0", "3 120"]);
    });
}

#[test]
fn channel_methods_check_receiver_and_message_before_transfer_options() {
    big_stack(|| {
        let (_, events) = run(
            r#"<script>
            const c=new MessageChannel(), b=new BroadcastChannel("x");
            let reads=0,errors=0;
            // What scripts take from the prototypes answers for the object.
            const own=(o,k)=>Object.getOwnPropertyDescriptor(Object.getPrototypeOf(o),k).get.call(o);
            if(own(c,"port1")!==c.port1||own(c,"port2")===c.port1||own(b,"name")!=="x")errors=-1;
            const options={get transfer(){++reads;return []}};
            for(const f of [()=>new BroadcastChannel(),()=>b.postMessage(),()=>c.port1.postMessage(),
                ()=>c.port1.postMessage.call(b,1,options),()=>b.close.call(c.port2)]){
                try{f()}catch(e){if(e instanceof TypeError)++errors}
            }
            c.port2.onmessage=e=>console.log(errors,reads,e.data);
            c.port1.postMessage("delivered");
        </script>"#,
            1,
        );
        assert!(errors(&events).is_empty());
        assert_eq!(console(&events), ["5 0 delivered"]);
    });
}
