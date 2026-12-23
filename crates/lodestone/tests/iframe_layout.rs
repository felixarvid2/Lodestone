//! Geometry, computed style, hit testing and scrolling asked by the script of an `<iframe>`
//! document: every answer is about that document, in its own viewport.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, FindOptions, LoadMode, View, ViewConfig, ViewEvent,
    ViewServices,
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

fn settle(v: &mut View, events: &mut Vec<ViewEvent>, done: impl Fn(&[ViewEvent]) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        v.pump(Instant::now());
        events.extend(v.drain_events());
        if done(events) {
            return;
        }
        assert!(Instant::now() < deadline, "still waiting: {events:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Loads `html` and pumps until the frames said `done`.
fn run(html: &str) -> (View, Vec<ViewEvent>) {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    let mut events = Vec::new();
    settle(&mut v, &mut events, |e| console(e).contains(&"done"));
    (v, events)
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

/// The console lines before `done`, with no script error.
fn lines(events: &[ViewEvent]) -> Vec<&str> {
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ViewEvent::ScriptError { .. })),
        "{events:?}"
    );
    let mut lines = console(events);
    lines.retain(|l| *l != "done");
    lines
}

fn quoted(text: &str) -> String {
    text.replace('&', "&amp;").replace('"', "&quot;")
}

/// An `<iframe>` of 200 x 100 without a border that shows `doc`, with `attributes`.
fn iframe(attributes: &str, doc: &str) -> String {
    format!(
        "<iframe {attributes} style='border:0;width:200px;height:100px;display:block' \
         srcdoc=\"{}\"></iframe>",
        quoted(doc)
    )
}

/// A page with that frame at its top left.
fn framed(doc: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>{}",
        iframe("", doc)
    )
}

/// A frame document without margins whose script is `script`, after `body`.
fn doc(body: &str, script: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}</style>{body}<script>\
         const $ = id => document.getElementById(id);\
         const rect = e => {{ const r = e.getBoundingClientRect(); \
         return [r.x, r.y, r.width, r.height].join(); }};{script}</script>"
    )
}

fn pixel(v: &mut View, x: usize, y: usize) -> [u8; 3] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

#[test]
fn geometry_and_computed_style_follow_the_script_s_own_changes() {
    big_stack(|| {
        let body = "<div id=d style='width:40px;height:30px;margin-left:5px;padding:2px;\
                    border:1px solid'></div><p id=t style='margin:0'>some words</p>";
        let script = "
            const d = $('d');
            console.log(rect(d), d.offsetWidth, d.offsetHeight, d.clientWidth, d.clientLeft,
                getComputedStyle(d).width, d.offsetParent.tagName);
            d.style.width = '100px';
            d.style.color = 'rgb(1, 2, 3)';
            console.log(rect(d), d.offsetWidth, getComputedStyle(d).width,
                getComputedStyle(d).color, d.scrollWidth);
            const n = document.createElement('div');
            n.style.height = '500px';
            document.body.append(n);
            console.log(n.offsetHeight, document.documentElement.scrollHeight > 500,
                document.documentElement.clientWidth, document.documentElement.clientHeight,
                n.getClientRects().length, innerWidth, innerHeight);
            const r = document.createRange();
            r.selectNodeContents($('t'));
            console.log(r.getClientRects().length, r.getBoundingClientRect().width > 10,
                $('t').innerText, document.fonts.size);
            console.log('done');";
        let (_, events) = run(&framed(&doc(body, script)));
        assert_eq!(
            lines(&events),
            [
                "5,0,46,36 46 36 44 1 40px BODY",
                "5,0,106,36 106 100px rgb(1, 2, 3) 104",
                "500 true 200 100 1 200 100",
                "1 true some words 0",
            ]
        );
    });
}

#[test]
fn a_frame_scrolls_both_ways_and_answers_relative_to_its_viewport() {
    big_stack(|| {
        let body = "<div id=d style='position:absolute;left:300px;top:200px;width:50px;\
                    height:40px;background:blue'></div>\
                    <div id=f style='position:fixed;left:10px;top:20px;width:5px;height:5px'>\
                    </div><div style='width:1000px;height:800px'></div>";
        let script = "
            console.log(scrollX, scrollY, rect($('d')));
            scrollTo(250, 180);
            console.log(scrollX, scrollY, pageXOffset, rect($('d')), rect($('f')),
                $('d').offsetLeft, $('d').offsetTop, document.documentElement.scrollLeft,
                document.documentElement.scrollTop, document.documentElement.scrollWidth,
                document.documentElement.scrollHeight);
            console.log(document.elementFromPoint(60, 25).id,
                document.elementFromPoint(12, 22).id, document.elementFromPoint(250, 25));
            scrollBy(10, -10);
            console.log(scrollX, scrollY);
            scrollTo(100000, 100000);
            console.log(scrollX, scrollY);
            scrollTo(-5, -5);
            console.log(scrollX, scrollY);
            document.documentElement.scrollTop = 30;
            console.log(scrollX, scrollY);
            scrollTo(250, 180);
            console.log('done');";
        let (mut v, events) = run(&framed(&doc(body, script)));
        assert_eq!(
            lines(&events),
            [
                "0 0 300,200,50,40",
                "250 180 250 50,20,50,40 10,20,5,5 300 200 250 180 1000 800",
                "d f null",
                "260 170",
                "800 700",
                "0 0",
                "0 30",
            ]
        );
        // The page shows the frame where its script left it.
        assert_eq!(pixel(&mut v, 60, 25), [0, 0, 255]);
        let hit = v.hit_test(60.0, 25.0).and_then(|h| h.frame).unwrap();
        assert_eq!((hit.scroll_x, hit.scroll_y), (250.0, 180.0));
    });
}

#[test]
fn a_scroll_container_in_a_frame_scrolls_by_script() {
    big_stack(|| {
        let body = "<div id=s style='overflow:hidden;width:100px;height:50px'>\
                    <div id=c style='width:300px;height:200px'></div></div>";
        let script = "
            const s = $('s'), c = $('c');
            console.log(s.scrollWidth, s.scrollHeight, s.scrollTop, rect(c));
            s.scrollTop = 40;
            s.scrollLeft = 1000;
            console.log(s.scrollLeft, s.scrollTop, rect(c), c.offsetTop, scrollY);
            s.scrollTo(10, 20);
            console.log(s.scrollLeft, s.scrollTop, document.elementFromPoint(5, 5).id);
            c.style.height = '30px';
            console.log(s.scrollTop, s.scrollHeight);
            console.log('done');";
        let (_, events) = run(&framed(&doc(body, script)));
        assert_eq!(
            lines(&events),
            [
                "300 200 0 0,0,300,200",
                "200 40 -200,-40,300,200 0 0",
                "10 20 c",
                "0 50",
            ]
        );
    });
}

#[test]
fn observers_in_a_frame_fire_once_per_change() {
    big_stack(|| {
        let body = "<div id=d style='width:40px;height:10px'></div>\
                    <div style='height:300px'></div><div id=far style='height:10px'></div>";
        // Each step waits long enough for any extra delivery to show up.
        let script = "
            const d = $('d');
            let sizes = 0, seen = 0;
            new ResizeObserver(([e]) => { sizes++;
                console.log('size', e.contentRect.width, sizes); }).observe(d);
            new IntersectionObserver(([e]) => { seen++;
                console.log('seen', e.isIntersecting, e.rootBounds.width,
                    e.rootBounds.height, seen); }).observe($('far'));
            setTimeout(() => { d.style.width = '60px'; }, 40);
            setTimeout(() => { scrollTo(0, 250); }, 80);
            setTimeout(() => { console.log('done'); }, 160);";
        let (mut v, mut events) = run(&framed(&doc(body, script)));
        for _ in 0..5 {
            v.pump(Instant::now());
            events.extend(v.drain_events());
        }
        let got = lines(&events);
        let of = |kind: &str| -> Vec<&str> {
            got.iter()
                .copied()
                .filter(|l| l.starts_with(kind))
                .collect()
        };
        assert_eq!(of("size"), ["size 40 1", "size 60 2"]);
        assert_eq!(of("seen"), ["seen false 200 100 1", "seen true 200 100 2"]);
    });
}

#[test]
fn a_frame_the_page_resizes_tells_its_observers() {
    big_stack(|| {
        let script = "
            new ResizeObserver(([e]) => {
                console.log('width', e.contentRect.width, innerWidth);
                if (e.contentRect.width == 120) console.log('done');
            }).observe(document.documentElement);";
        let html = format!(
            "{}<script>setTimeout(() => {{ \
             document.querySelector('iframe').style.width = '120px'; }}, 40)</script>",
            framed(&doc("", script))
        );
        let (_, events) = run(&html);
        assert_eq!(lines(&events), ["width 200 200", "width 120 120"]);
    });
}

#[test]
fn a_nested_frame_has_its_own_geometry() {
    big_stack(|| {
        let inner = doc(
            "<div id=d style='width:30px;height:10px'></div>",
            "console.log('inner', rect($('d')), document.documentElement.clientWidth);
             console.log('done');",
        );
        let outer = doc(
            "<div style='height:20px'></div>\
             <iframe id=i style='border:0;width:90px;height:40px;display:block'></iframe>",
            &format!(
                "$('i').srcdoc = {};
                 console.log('outer', rect($('i')), $('i').offsetWidth,
                     document.elementFromPoint(5, 25).id);",
                js_string(&inner)
            ),
        );
        let (_, events) = run(&framed(&outer));
        assert_eq!(
            lines(&events),
            ["outer 0,20,90,40 90 i", "inner 0,0,30,10 90"]
        );
    });
}

/// `text` as a JavaScript string literal that is safe inside a `<script>`.
fn js_string(text: &str) -> String {
    let text = text
        .replace('\\', "\\\\")
        .replace('\'', "\\'")
        .replace('<', "\\x3c")
        .replace('\n', " ");
    format!("'{text}'")
}

#[test]
fn the_queries_work_in_every_turn_of_a_frame_and_leave_the_page_alone() {
    big_stack(|| {
        let body = "<div id=d style='width:10px;height:100px;background:red'></div>";
        let script = "
            const d = $('d');
            const say = turn => console.log(turn, d.offsetWidth);
            say('first');
            addEventListener('load', () => { d.style.width = '20px'; say('load');
                postMessage('go', '*'); });
            addEventListener('message', () => { d.style.width = '30px'; say('message');
                setTimeout(() => {
                    d.style.width = '150px';
                    d.style.background = 'rgb(0, 128, 0)';
                    say('timer');
                    console.log('done');
                }, 20); });";
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0}}#p{{width:70px;height:10px}}</style>{}\
             <div id=p></div>\
             <script>
             const p = document.getElementById('p');
             const rect = () => {{ const r = p.getBoundingClientRect();
                 return [r.x, r.y, r.width].join(); }};
             console.log('page', rect());
             addEventListener('load', () => setTimeout(
                 () => console.log('page', rect(), getComputedStyle(p).width), 100));
             </script>",
            iframe("", &doc(body, script))
        );
        let (mut v, mut events) = run(&html);
        settle(&mut v, &mut events, |e| {
            console(e).iter().filter(|l| l.starts_with("page")).count() == 2
        });
        let got = lines(&events);
        for line in ["first 10", "load 20", "message 30", "timer 150"] {
            assert!(got.contains(&line), "{line}: {got:?}");
        }
        let page: Vec<_> = got.iter().filter(|l| l.starts_with("page")).collect();
        assert_eq!(page, [&"page 0,100,70", &"page 0,100,70 70px"]);
        // The change a query had already laid out in the frame is painted.
        assert_eq!(pixel(&mut v, 100, 50), [0, 128, 0]);
    });
}

#[test]
fn a_change_a_query_took_in_is_painted_and_found() {
    big_stack(|| {
        let body = "<div id=d>before</div>";
        let script = "
            setTimeout(() => {
                $('d').textContent = 'after the query';
                $('d').offsetHeight;
                console.log('done');
            }, 20);";
        let (mut v, events) = run(&framed(&doc(body, script)));
        assert!(lines(&events).is_empty());
        v.pump(Instant::now());
        assert_eq!(v.find("after the query", FindOptions::default()).matches, 1);
    });
}

#[test]
fn a_script_out_of_time_leaves_its_frame_whole() {
    big_stack(|| {
        let body = "<div id=d style='width:10px;height:100px;background:red'></div>";
        let script = "
            console.log('done');
            setTimeout(() => {
                $('d').style.width = '200px';
                $('d').offsetWidth;
                for (;;) { $('d').offsetWidth; }
            }, 20);";
        let (mut v, mut events) = run(&framed(&doc(body, script)));
        settle(&mut v, &mut events, |e| {
            e.iter().any(|e| matches!(e, ViewEvent::ScriptError { .. }))
        });
        v.pump(Instant::now());
        assert_eq!(pixel(&mut v, 150, 50), [255, 0, 0]);
        let hit = v.hit_test(150.0, 50.0).and_then(|h| h.frame).unwrap();
        assert_eq!(hit.id.as_deref(), Some("d"));
    });
}

#[test]
fn a_sandboxed_frame_has_its_own_geometry_and_nothing_of_the_page() {
    big_stack(|| {
        let body = "<div id=d style='width:25px;height:10px'></div>";
        let script = "
            console.log(rect($('d')), getComputedStyle($('d')).height, scrollX,
                document.elementFromPoint(1, 1).id);
            let reached = 'nothing';
            try { reached = typeof parent.document + ' ' + typeof frameElement; }
            catch (e) { reached = e.name; }
            console.log(reached);
            console.log('done');";
        let html = format!(
            "<!DOCTYPE html><div id=secret style='width:999px'></div>{}",
            iframe("sandbox=allow-scripts", &doc(body, script))
        );
        let (_, events) = run(&html);
        let got = lines(&events);
        assert_eq!(got[0], "0,0,25,10 10px 0 d");
        assert!(!got[1].starts_with("object"), "{got:?}");
    });
}

#[test]
fn a_frame_draws_its_own_images_and_reads_their_state() {
    big_stack(|| {
        // A 2 x 1 GIF.
        let gif = "data:image/gif;base64,R0lGODdhAgABAIAAAP8AAAAA/ywAAAAAAgABAAACAkQKADs=";
        let body = format!("<img id=i src='{gif}' style='display:block'>");
        let script = "
            addEventListener('load', () => {
                const i = $('i'), c = document.createElement('canvas').getContext('2d');
                c.drawImage(i, 0, 0);
                console.log(i.complete, i.naturalWidth, i.width, rect(i),
                    c.getImageData(0, 0, 1, 1).data.join());
                console.log('done');
            });";
        let (_, events) = run(&framed(&doc(&body, script)));
        assert_eq!(lines(&events), ["true 2 2 0,0,2,1 255,0,0,255"]);
    });
}

#[test]
fn asking_about_an_unchanged_frame_restyles_nothing() {
    big_stack(|| {
        let body = "<div id=d style='width:10px;height:10px'></div>";
        let script = "
            addEventListener('message', () => {
                $('d').style.width = '30px';
                for (let i = 0; i < 200; i++) $('d').offsetWidth;
                console.log($('d').offsetWidth);
                console.log('done');
            });
            addEventListener('load', () => console.log('loaded'));";
        let html = format!(
            "{}<script>const f = document.querySelector('iframe');\
             addEventListener('keydown', () => f.contentWindow.postMessage(1, '*'));</script>",
            framed(&doc(body, script))
        );
        let mock = Arc::new(MockFetcher::new());
        mock.respond(PAGE, 200, &[HTML], html.as_bytes());
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view_with(
            ViewConfig::default(),
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(mock),
                policy: None,
            },
        );
        v.load_url(PAGE);
        let mut events = Vec::new();
        settle(&mut v, &mut events, |e| console(e).contains(&"loaded"));
        v.pump(Instant::now());
        let restyles = |v: &View| {
            let c = v.debug_counters();
            c.frame_restyles + c.frame_incremental_restyles
        };
        let before = restyles(&v);
        v.evaluate_script("dispatchEvent(new Event('keydown'))");
        events.clear();
        settle(&mut v, &mut events, |e| console(e).contains(&"done"));
        v.pump(Instant::now());
        assert_eq!(lines(&events), ["30"]);
        assert_eq!(restyles(&v) - before, 1, "one change, one restyle");
        v.debug_check_frames().unwrap();
    });
}
