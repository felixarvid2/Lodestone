//! Input inside `<iframe>` documents: pointer and key events go to the frame's own script
//! context with coordinates in the frame's viewport, and the page sees nothing of them.
//!
//! Every page here puts its first `<iframe>` at the top-left with a 5 px border and 3 px of
//! padding, so the frame's viewport starts at the page point (8, 8).

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, LoadMode, Modifiers, PointerButton, View,
    ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/page";
const OTHER: &str = "https://b.test/frame";
const HTML: (&str, &str) = ("Content-Type", "text/html");

/// The frame's content box starts here in the page's viewport.
const INSET: f32 = 8.0;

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

/// The page's listeners: every event type the tests send, logged as `page <type>`.
const PAGE_LISTENERS: &str = "<script>for (const t of ['mousemove','mousedown','mouseup',\
    'click','keydown','keyup']) document.addEventListener(t, e => console.log('page ' + e.type + \
    ' ' + (e.target.getAttribute('id') || e.target.nodeName)));\
    for (const t of ['focus','blur']) document.addEventListener(t, e => console.log('page ' + \
    e.type + ' ' + e.target.getAttribute('id')), true);</script>";

/// A frame document's listeners: `frame <type> <target id> <clientX>,<clientY>`.
const FRAME_LISTENERS: &str = "<script>for (const t of ['mousemove','mousedown','mouseup',\
    'click']) document.addEventListener(t, e => console.log('frame ' + e.type + ' ' + \
    e.target.getAttribute('id') + ' ' + e.clientX + ',' + e.clientY + ' ' + e.screenX + ',' + \
    e.screenY));\
    for (const t of ['keydown','keyup']) document.addEventListener(t, e => console.log('frame ' + \
    e.type + ' ' + e.target.getAttribute('id') + ' ' + e.key));\
    for (const t of ['focus','blur']) document.addEventListener(t, e => console.log('frame ' + \
    e.type + ' ' + e.target.getAttribute('id')), true);</script>";

const FRAME_STYLE: &str = "<style>body{margin:0}div,input{display:block;height:50px;margin:0;\
    padding:0;border:0;box-sizing:border-box}</style>";

/// A page whose first iframe has `attrs` (a `srcdoc` or `src`), at the top-left.
fn page_html(attrs: &str, after: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}iframe{{display:block;border:5px solid black;\
         padding:3px;width:200px;height:100px}}#p{{display:block;height:40px}}</style>\
         <iframe id=fr {attrs}></iframe><input id=p>{after}{PAGE_LISTENERS}"
    )
}

fn view(mock: Arc<MockFetcher>, scripting: bool) -> View {
    let e = Engine::new(EngineConfig {
        scripting,
        ..Default::default()
    });
    let mut v = e.create_view_with(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    settle(&mut v);
    v
}

fn settle(v: &mut View) -> Vec<ViewEvent> {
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
            v.pump(Instant::now());
            v.render();
            events.extend(v.drain_events());
            return events;
        }
        assert!(Instant::now() < deadline, "still pending: {events:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn load(html: &str) -> View {
    load_with(html, &[], true)
}

fn load_with(html: &str, extra: &[(&str, &str)], scripting: bool) -> View {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    for (url, body) in extra {
        mock.respond(url, 200, &[HTML], body.as_bytes());
    }
    view(mock, scripting)
}

/// The console lines the input queued so far.
fn lines(v: &mut View) -> Vec<String> {
    v.pump(Instant::now());
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

fn down(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

fn up(v: &mut View, x: f32, y: f32) {
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    });
}

fn click(v: &mut View, x: f32, y: f32) {
    down(v, x, y);
    up(v, x, y);
}

fn key(v: &mut View, k: Key) {
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers: Modifiers::default(),
            pressed,
        });
    }
}

fn px(f: &lodestone::Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

fn frame_doc(body: &str) -> String {
    format!("{FRAME_STYLE}{body}{FRAME_LISTENERS}")
}

#[test]
fn a_click_in_a_same_origin_frame_reaches_only_the_frames_listeners() {
    big_stack(|| {
        let doc = frame_doc("<div id=a></div><div id=b></div>");
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        lines(&mut v);
        click(&mut v, INSET + 10.0, INSET + 70.0);
        assert_eq!(
            lines(&mut v),
            [
                "frame mousedown b 10,70 10,70",
                "frame mouseup b 10,70 10,70",
                "frame click b 10,70 10,70",
            ]
        );
    });
}

#[test]
fn a_click_in_a_cross_origin_frame_reaches_only_the_frames_listeners() {
    big_stack(|| {
        let doc = frame_doc("<div id=a></div><div id=b></div>");
        let mut v = load_with(
            &page_html(&format!("src=\"{OTHER}\""), ""),
            &[(OTHER, &doc)],
            true,
        );
        lines(&mut v);
        click(&mut v, INSET + 4.0, INSET + 20.0);
        assert_eq!(
            lines(&mut v),
            [
                "frame mousedown a 4,20 4,20",
                "frame mouseup a 4,20 4,20",
                "frame click a 4,20 4,20",
            ]
        );
    });
}

#[test]
fn a_click_on_the_iframe_border_belongs_to_the_page() {
    big_stack(|| {
        let doc = frame_doc("<div id=a></div>");
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        lines(&mut v);
        click(&mut v, 2.0, 2.0);
        assert_eq!(
            lines(&mut v),
            ["page mousedown fr", "page mouseup fr", "page click fr"]
        );
    });
}

#[test]
fn the_page_and_its_frames_get_their_own_mousemoves() {
    big_stack(|| {
        let doc = frame_doc(
            "<style>#a{background:rgb(0,0,255)}#a:hover{background:rgb(255,0,0)}</style>\
             <div id=a></div>",
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        lines(&mut v);
        assert_eq!(px(&v.render(), 40, 15), [0, 0, 255, 255]);
        v.send_input(InputEvent::PointerMove {
            x: INSET + 30.0,
            y: INSET + 5.0,
        });
        // `:hover` applies in the scripted frame's document.
        assert_eq!(px(&v.render(), 40, 15), [255, 0, 0, 255]);
        // Below the frame: the page's input.
        v.send_input(InputEvent::PointerMove { x: 10.0, y: 130.0 });
        assert_eq!(
            lines(&mut v),
            ["frame mousemove a 30,5 30,5", "page mousemove p"]
        );
    });
}

#[test]
fn pointer_wheel_and_focus_stay_in_the_frame() {
    big_stack(|| {
        let doc = format!(
            r#"{FRAME_STYLE}<div style="height:100px"></div><div tabindex=0 style="height:1000px"></div>
            <script>
            document.onwheel=e=>console.log('wheel '+e.clientY);
            document.onpointerdown=e=>console.log([e.type,e.clientY,e.pageY,e.offsetY].join('/'));
            document.onfocusin=e=>console.log('related '+e.relatedTarget);
            </script>"#
        );
        let mut v = load(&page_html(
            &format!("srcdoc=\"{}\"", srcdoc(&doc)),
            "<script>document.onwheel=document.onpointerdown=document.onfocusin=()=>console.log('outer')</script>",
        ));
        v.send_input(InputEvent::WheelAt {
            x: INSET + 10.,
            y: INSET + 10.,
            delta_x: 0.,
            delta_y: 100.,
        });
        v.render();
        click(&mut v, INSET + 10., INSET + 20.);
        assert_eq!(
            lines(&mut v),
            ["wheel 10", "pointerdown/20/120/20", "related null"]
        );
    });
}

#[test]
fn a_scrolled_frame_reports_viewport_coordinates_and_hits_the_scrolled_content() {
    big_stack(|| {
        let doc = frame_doc(
            "<div id=a style=\"height:100px\"></div><div id=b style=\"height:1000px\"></div>",
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        v.send_input(InputEvent::WheelAt {
            x: INSET + 10.0,
            y: INSET + 10.0,
            delta_x: 0.0,
            delta_y: 100.0,
        });
        v.render();
        lines(&mut v);
        // Frame document y = 100 + 20: inside `#b`; clientY stays viewport-relative.
        click(&mut v, INSET + 10.0, INSET + 20.0);
        assert_eq!(
            lines(&mut v),
            [
                "frame mousedown b 10,20 10,20",
                "frame mouseup b 10,20 10,20",
                "frame click b 10,20 10,20",
            ]
        );
    });
}

#[test]
fn a_nested_frame_gets_coordinates_in_its_own_viewport() {
    big_stack(|| {
        let inner = format!(
            "{FRAME_STYLE}<div id=deep></div><script>document.addEventListener('click', e => \
             console.log('inner click ' + e.target.getAttribute('id') + ' ' + e.clientX + ',' + \
             e.clientY))\
             </script>"
        );
        let outer = frame_doc(&format!(
            "<div id=top style=\"height:30px\"></div><iframe id=in style=\"display:block;\
             border:0;padding:0;width:100px;height:50px\" srcdoc=\"{}\"></iframe>",
            srcdoc(&inner)
        ));
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&outer)), ""));
        lines(&mut v);
        click(&mut v, INSET + 5.0, INSET + 37.0);
        assert_eq!(lines(&mut v), ["inner click deep 5,7"]);
    });
}

#[test]
fn a_sandboxed_frame_without_allow_scripts_runs_no_listener() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}<div id=a onclick=\"console.log('sandboxed click')\"></div>\
             {FRAME_LISTENERS}"
        );
        let mut v = load(&page_html(
            &format!("sandbox srcdoc=\"{}\"", srcdoc(&doc)),
            "",
        ));
        lines(&mut v);
        click(&mut v, INSET + 10.0, INSET + 10.0);
        key(&mut v, Key::Char('x'));
        assert_eq!(lines(&mut v), Vec::<String>::new());
    });
}

#[test]
fn a_click_moves_focus_into_the_frame_and_keys_follow_it() {
    big_stack(|| {
        let doc = frame_doc("<input id=f>");
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        lines(&mut v);
        // Focus the page's input first.
        click(&mut v, 10.0, 130.0);
        key(&mut v, Key::Char('a'));
        assert_eq!(
            lines(&mut v),
            [
                "page mousedown p",
                "page focus p",
                "page mouseup p",
                "page click p",
                "page keydown p",
                "page keyup p",
            ]
        );
        click(&mut v, INSET + 10.0, INSET + 10.0);
        key(&mut v, Key::Char('b'));
        assert_eq!(
            lines(&mut v),
            [
                "frame mousedown f 10,10 10,10",
                "page blur p",
                "frame focus f",
                "frame mouseup f 10,10 10,10",
                "frame click f 10,10 10,10",
                "frame keydown f b",
                "frame keyup f b",
            ]
        );
        // And back to the page.
        click(&mut v, 10.0, 130.0);
        assert_eq!(
            lines(&mut v),
            [
                "page mousedown p",
                "frame blur f",
                "page focus p",
                "page mouseup p",
                "page click p",
            ]
        );
    });
}

#[test]
fn a_canceled_click_in_a_frame_keeps_its_link_from_navigating() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}<a id=l href=\"https://a.test/next\" style=\"display:block;\
             height:50px\">go</a><script>document.addEventListener('click', e => \
             e.preventDefault())</script>"
        );
        let next = frame_doc("<div id=next></div>");
        let mut v = load_with(
            &page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""),
            &[("https://a.test/next", &next)],
            true,
        );
        lines(&mut v);
        let tag = |v: &View| {
            v.hit_test(INSET + 5.0, INSET + 10.0)
                .and_then(|h| h.frame)
                .map(|f| f.url.to_string())
        };
        assert_eq!(tag(&v).as_deref(), Some("about:srcdoc"));
        click(&mut v, INSET + 5.0, INSET + 10.0);
        for _ in 0..20 {
            v.pump(Instant::now());
            v.render();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(tag(&v).as_deref(), Some("about:srcdoc"));
    });
}

#[test]
fn a_scripted_frame_of_a_page_without_scripts_gets_its_input() {
    big_stack(|| {
        let doc = frame_doc("<div id=a></div>");
        let html = format!(
            "<!DOCTYPE html><style>body{{margin:0}}iframe{{display:block;border:5px solid;\
             padding:3px;width:200px;height:100px}}</style><iframe srcdoc=\"{}\"></iframe>",
            srcdoc(&doc)
        );
        let mut v = load(&html);
        lines(&mut v);
        click(&mut v, INSET + 1.0, INSET + 2.0);
        assert_eq!(
            lines(&mut v),
            [
                "frame mousedown a 1,2 1,2",
                "frame mouseup a 1,2 1,2",
                "frame click a 1,2 1,2",
            ]
        );
    });
}

#[test]
fn keys_go_to_the_body_of_a_frame_pressed_outside_any_focusable() {
    big_stack(|| {
        let doc = frame_doc("<div id=a></div>");
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        lines(&mut v);
        click(&mut v, INSET + 10.0, INSET + 10.0);
        lines(&mut v);
        key(&mut v, Key::Char('x'));
        assert_eq!(
            lines(&mut v),
            ["frame keydown null x", "frame keyup null x"]
        );
        // A press on the page takes the keys back.
        click(&mut v, 10.0, 130.0);
        lines(&mut v);
        key(&mut v, Key::Char('y'));
        assert_eq!(lines(&mut v), ["page keydown p", "page keyup p"]);
    });
}

#[test]
fn a_canceled_keydown_in_a_frame_keeps_the_frame_from_scrolling() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}<input id=f><div style=\"height:1000px\"></div><script>\
             document.addEventListener('keydown', e => e.preventDefault())</script>"
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        click(&mut v, INSET + 10.0, INSET + 10.0);
        key(&mut v, Key::PageDown);
        v.render();
        let scroll = v
            .hit_test(INSET + 10.0, INSET + 10.0)
            .and_then(|h| h.frame)
            .map(|f| f.scroll_y);
        assert_eq!(scroll, Some(0.0));
    });
}

#[test]
fn keys_in_a_cross_origin_frame_reach_only_its_listeners() {
    big_stack(|| {
        let doc = frame_doc("<input id=k>");
        let mut v = load_with(
            &page_html(&format!("src=\"{OTHER}\""), ""),
            &[(OTHER, &doc)],
            true,
        );
        click(&mut v, INSET + 10.0, INSET + 10.0);
        lines(&mut v);
        key(&mut v, Key::Char('q'));
        assert_eq!(lines(&mut v), ["frame keydown k q", "frame keyup k q"]);
    });
}

#[test]
fn a_canceled_mousedown_in_a_frame_leaves_the_focus_alone() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}<input id=f>{FRAME_LISTENERS}<script>\
             document.addEventListener('mousedown', e => e.preventDefault())</script>"
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        click(&mut v, 10.0, 130.0);
        lines(&mut v);
        click(&mut v, INSET + 10.0, INSET + 10.0);
        key(&mut v, Key::Char('z'));
        assert_eq!(
            lines(&mut v),
            [
                "frame mousedown f 10,10 10,10",
                "frame mouseup f 10,10 10,10",
                "frame click f 10,10 10,10",
                "page keydown p",
                "page keyup p",
            ]
        );
    });
}

#[test]
fn enter_on_a_focused_frame_link_is_a_cancelable_click_there() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}<a id=l href=\"https://a.test/next\" style=\"display:block;\
             height:50px\">go</a><script>document.addEventListener('click', e => {{ \
             console.log('frame click ' + e.target.getAttribute('id')); e.preventDefault(); }})\
             </script>"
        );
        let next = frame_doc("<div id=next></div>");
        let mut v = load_with(
            &page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""),
            &[("https://a.test/next", &next)],
            true,
        );
        click(&mut v, INSET + 5.0, INSET + 10.0);
        assert_eq!(lines(&mut v), ["frame click l"]);
        key(&mut v, Key::Enter);
        assert_eq!(lines(&mut v), ["frame click l"]);
        for _ in 0..20 {
            v.pump(Instant::now());
            v.render();
            std::thread::sleep(Duration::from_millis(5));
        }
        let url = v
            .hit_test(INSET + 5.0, INSET + 10.0)
            .and_then(|h| h.frame)
            .map(|f| f.url.to_string());
        assert_eq!(url.as_deref(), Some("about:srcdoc"));
    });
}

#[test]
fn a_press_tells_no_other_document_of_itself() {
    big_stack(|| {
        let doc = frame_doc("<div id=a></div>");
        let mut v = load_with(
            &page_html(&format!("src=\"{OTHER}\""), ""),
            &[(OTHER, &doc)],
            true,
        );
        lines(&mut v);
        // Pressed in the frame, dragged and released over the page.
        down(&mut v, INSET + 10.0, INSET + 10.0);
        v.send_input(InputEvent::PointerMove { x: 10.0, y: 130.0 });
        up(&mut v, 10.0, 130.0);
        assert_eq!(lines(&mut v), ["frame mousedown a 10,10 10,10"]);
        // Pressed on the page, dragged and released over the frame.
        down(&mut v, 10.0, 130.0);
        v.send_input(InputEvent::PointerMove {
            x: INSET + 10.0,
            y: INSET + 10.0,
        });
        up(&mut v, INSET + 10.0, INSET + 10.0);
        assert_eq!(lines(&mut v), ["page mousedown p", "page focus p"]);
        // Afterwards each gets its own moves again.
        v.send_input(InputEvent::PointerMove {
            x: INSET + 11.0,
            y: INSET + 10.0,
        });
        assert_eq!(lines(&mut v), ["frame mousemove a 11,10 11,10"]);
    });
}
