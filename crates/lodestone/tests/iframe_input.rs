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

fn shift_click(v: &mut View, x: f32, y: f32) {
    let modifiers = Modifiers {
        shift: true,
        ..Default::default()
    };
    for down in [true, false] {
        v.send_input(if down {
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
                modifiers,
            }
        } else {
            InputEvent::PointerUp {
                x,
                y,
                button: PointerButton::Primary,
                modifiers,
            }
        });
    }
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

fn ctrl_key(v: &mut View, k: Key, shift: bool) {
    let modifiers = Modifiers {
        ctrl: true,
        shift,
        ..Modifiers::default()
    };
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers,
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

#[test]
fn frame_background_scrolls_its_own_viewport_without_a_focused_element() {
    big_stack(|| {
        let doc = format!("{FRAME_STYLE}<div style='height:1000px;width:500px'></div>");
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        click(&mut v, INSET + 10., INSET + 10.);
        for (k, y) in [(Key::PageDown, 90.), (Key::End, 900.), (Key::Home, 0.)] {
            key(&mut v, k);
            v.render();
            let hit = v.hit_test(INSET + 10., INSET + 10.).unwrap().frame.unwrap();
            assert_eq!(hit.scroll_y, y);
        }
        key(&mut v, Key::ArrowRight);
        v.render();
        assert!(
            v.hit_test(INSET + 10., INSET + 10.)
                .unwrap()
                .frame
                .unwrap()
                .scroll_x
                > 0.
        );
    });
}

#[test]
fn frame_edits_respect_cancelation_limits_and_commit_on_blur() {
    big_stack(|| {
        let doc = format!(
            r#"{FRAME_STYLE}<input id=f maxlength=3><input readonly>
          <script>
          document.addEventListener('keydown', e => {{if(e.key==='x')e.preventDefault()}});
          document.addEventListener('beforeinput',e=>{{if(e.data==='y')e.preventDefault()}});
          document.addEventListener('input',e=>console.log(e.inputType+' '+e.target.value));
          document.addEventListener('change',e=>console.log('change '+e.target.value));
          </script>"#
        );
        let mut v = load_with(
            &page_html(
                &format!("src=\"{OTHER}\""),
                "<script>document.oninput=()=>console.log('leak')</script>",
            ),
            &[(OTHER, &doc)],
            true,
        );
        click(&mut v, INSET + 10., INSET + 10.);
        lines(&mut v);
        for pressed in [true, false] {
            v.send_input(InputEvent::Key {
                key: Key::Char('x'),
                modifiers: Modifiers::default(),
                pressed,
            });
            if pressed {
                v.send_input(InputEvent::Text { text: "x".into() });
            }
        }
        for text in ["y", "abcde"] {
            v.send_input(InputEvent::Text { text: text.into() });
        }
        key(&mut v, Key::ArrowLeft);
        key(&mut v, Key::Backspace);
        click(&mut v, INSET + 10., INSET + 60.);
        v.send_input(InputEvent::Text {
            text: "readonly".into(),
        });
        assert_eq!(
            lines(&mut v),
            ["insertText abc", "deleteContentBackward ac", "change ac"]
        );
    });
}

#[test]
fn frame_checkbox_click_and_space_are_cancelable() {
    big_stack(|| {
        let doc = format!(
            r#"{FRAME_STYLE}<input type=checkbox style='width:50px'>
          <script>let n=0;
          document.addEventListener('click',e=>{{if(++n===2)e.preventDefault()}});
          for(const t of ['input','change']) document.addEventListener(t,e=>console.log(t+' '+e.target.checked));
          </script>"#
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        for _ in 0..2 {
            click(&mut v, INSET + 10., INSET + 10.);
        }
        key(&mut v, Key::Space);
        assert_eq!(
            lines(&mut v),
            ["input true", "change true", "input false", "change false"]
        );
    });
}

#[test]
fn frame_listener_can_make_a_field_readonly_before_default_edit() {
    big_stack(|| {
        let doc = format!(
            r#"{FRAME_STYLE}<input id=f value=safe>
            <script>
            let field=document.getElementById('f');
            field.addEventListener('keydown',e=>{{if(e.key==='x')e.preventDefault()}});
            field.addEventListener('beforeinput',e=>{{console.log(e.data);field.setAttribute('readonly','')}});
            field.addEventListener('input',()=>console.log('unexpected'));
            field.addEventListener('blur',()=>console.log(field.value));
            </script>"#
        );
        let mut v = load(&format!(
            "<body style='margin:0'><iframe style='display:block;border:0;height:100px' srcdoc=\"{}\"></iframe><input>",
            srcdoc(&doc)
        ));
        click(&mut v, 10., 10.);
        for pressed in [true, false] {
            v.send_input(InputEvent::Key {
                key: Key::Char('x'),
                modifiers: Modifiers::default(),
                pressed,
            });
            if pressed {
                v.send_input(InputEvent::Text { text: "x".into() });
            }
        }
        v.send_input(InputEvent::Text { text: "z".into() });
        click(&mut v, 10., 110.);
        assert_eq!(lines(&mut v), ["z", "safe"]);
    });
}

#[test]
fn a_frame_label_toggles_its_radio_group_and_reset_can_be_canceled() {
    big_stack(|| {
        let doc = format!(
            r#"{FRAME_STYLE}<form>
            <label style="display:block;height:40px" for=b>check</label>
            <button type=reset style="width:100px;height:40px">reset</button>
            <input id=a name=g type=radio checked><input id=b name=g type=radio></form>
            <script>
            let first=true;
            let state=()=>console.log(document.getElementById('a').checked+' '+document.getElementById('b').checked);
            document.addEventListener('change',state);
            document.addEventListener('reset',e=>{{state();if(first)e.preventDefault();first=false}});
            document.addEventListener('keydown',state);
            </script>"#
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        click(&mut v, INSET + 10., INSET + 10.);
        for _ in 0..2 {
            click(&mut v, INSET + 10., INSET + 60.);
        }
        key(&mut v, Key::Char('x'));
        assert_eq!(
            lines(&mut v),
            ["false true", "false true", "false true", "true false"]
        );
    })
}

#[test]
fn frame_list_and_slider_use_the_child_viewport_and_handle_keys() {
    big_stack(|| {
        let doc = r#"<style>body{margin:0}select,input{display:block;width:120px;height:40px;
            padding:0;border:0;margin:0;font:16px/20px sans-serif}</style>
            <select size=2><option value=a>A<option value=b>B</select>
            <input type=range min=0 max=10 value=5>
            <script>document.addEventListener('change',e=>console.log('value '+e.target.value))</script>"#;
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(doc)), ""));
        click(&mut v, INSET + 10., INSET + 10.);
        key(&mut v, Key::ArrowDown);
        click(&mut v, INSET + 110., INSET + 60.);
        key(&mut v, Key::ArrowLeft);
        assert_eq!(lines(&mut v), ["value a", "value b", "value 10", "value 9"]);
    });
}

#[test]
fn shift_click_in_a_frame_field_extends_its_selection() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}<style>input{{font:20px monospace}}</style>\
            <input id=a value=abcdef style='width:200px'>\
            <script>const a=document.getElementById('a');\
            document.addEventListener('mouseup',()=>console.log(a.selectionStart+','+a.selectionEnd));\
            document.addEventListener('input',()=>console.log(a.value))</script>"
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        click(&mut v, INSET + 2., INSET + 10.);
        assert_eq!(lines(&mut v), ["0,0"]);
        shift_click(&mut v, INSET + 190., INSET + 10.);
        assert_eq!(lines(&mut v), ["0,6"]);
        v.send_input(InputEvent::Text { text: "x".into() });
        assert_eq!(lines(&mut v), ["x"]);
    });
}

#[test]
fn frame_selection_is_painted_and_replaced_without_parent_paste() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}<style>input::selection{{background-color:#00ff00}}</style>\
            <input value=testing><script>document.addEventListener('input',\
            e=>console.log(e.inputType+' '+e.target.value))</script>"
        );
        let mut v = load_with(
            &page_html(
                &format!("src=\"{OTHER}\""),
                "<script>document.addEventListener('paste',()=>console.log('leak'))</script>",
            ),
            &[(OTHER, &doc)],
            true,
        );
        click(&mut v, INSET + 5., INSET + 10.);
        for pressed in [true, false] {
            v.send_input(InputEvent::Key {
                key: Key::Char('a'),
                modifiers: Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
                pressed,
            });
        }
        let selected = |v: &mut View| {
            v.render()
                .rgba
                .chunks_exact(4)
                .any(|p| p == [0, 255, 0, 255])
        };
        assert!(selected(&mut v));
        v.debug_check_frames().unwrap();
        v.send_input(InputEvent::Paste {
            text: "next".into(),
        });
        assert!(!selected(&mut v));
        v.debug_check_frames().unwrap();
        assert_eq!(lines(&mut v), ["insertFromPaste next"]);
    });
}

#[test]
fn an_image_map_dispatches_to_the_area_in_its_frame_before_navigation() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}<img style='display:block;width:60px;height:40px' usemap='#hot'>\
            <map name=hot><area id=spot shape=circle coords='10,10,8' href='https://a.test/next'></map>\
            <script>document.addEventListener('click',e=>{{console.log(e.target.id);e.preventDefault()}})</script>"
        );
        let next = frame_doc("<div id=next></div>");
        let mut v = load_with(
            &page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""),
            &[("https://a.test/next", &next)],
            true,
        );
        lines(&mut v);
        click(&mut v, INSET + 5., INSET + 10.);
        assert_eq!(lines(&mut v), ["spot"]);
        assert_eq!(
            v.hit_test(INSET + 5., INSET + 10.)
                .unwrap()
                .frame
                .unwrap()
                .url
                .as_str(),
            "about:srcdoc"
        );
    });
}

#[test]
fn a_zoomed_vertical_range_uses_frame_coordinates_and_the_rendered_size() {
    big_stack(|| {
        let doc = format!(
            r#"{FRAME_STYLE}<input id=r type=range min=0 max=10 value=0 style="width:10px;height:46px;writing-mode:vertical-rl;zoom:2"><script>
        document.addEventListener('change',e=>{{const r=e.target;console.log([r.value,r.currentCSSZoom,r.getBoundingClientRect().height].join('/'))}})</script>"#
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        click(&mut v, INSET + 10., INSET + 46.);
        click(&mut v, INSET + 10., INSET + 88.);
        key(&mut v, Key::ArrowUp);
        assert_eq!(lines(&mut v), ["5/2/92", "10/2/92", "9/2/92"]);
    });
}

#[test]
fn a_frame_field_undoes_and_redoes_its_edits() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}<style>input{{font:20px monospace}}</style>\
             <input id=a value=ab style='width:200px'>\
             <script>const a=document.getElementById('a');\
             document.addEventListener('input',e=>console.log(e.inputType+' '+a.value));\
             let n=0;a.addEventListener('beforeinput',e=>{{if(e.inputType==='historyUndo'&&++n===1)e.preventDefault()}});\
             </script>"
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        click(&mut v, INSET + 150., INSET + 15.);
        v.send_input(InputEvent::Text { text: "c".into() });
        ctrl_key(&mut v, Key::Char('z'), false);
        ctrl_key(&mut v, Key::Char('z'), false);
        ctrl_key(&mut v, Key::Char('y'), false);
        ctrl_key(&mut v, Key::Char('z'), false);
        ctrl_key(&mut v, Key::Char('z'), true);
        assert_eq!(
            lines(&mut v),
            [
                "insertText abc",
                "historyUndo ab",
                "historyRedo abc",
                "historyUndo ab",
                "historyRedo abc",
            ]
        );
    });
}

fn shift_key(v: &mut View, k: Key) {
    let modifiers = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    for pressed in [true, false] {
        v.send_input(InputEvent::Key {
            key: k,
            modifiers,
            pressed,
        });
    }
}

const FRAME_TEXTAREA_STYLE: &str = "<style>textarea{font:20px monospace;line-height:24px;\
    margin:0;display:block;width:200px;height:100px}</style>";
const FRAME_TEXTAREA_SCRIPT: &str = "<script>const t=document.getElementById('t');\
    document.addEventListener('input',()=>console.log('value '+t.value));\
    t.addEventListener('selectionchange',()=>console.log('sel '+t.selectionStart+','+t.selectionEnd));\
    </script>";

fn frame_value_lines(v: &mut View) -> Vec<String> {
    lines(v)
        .into_iter()
        .filter(|l| l.starts_with("value "))
        .collect()
}

#[test]
fn frame_textarea_arrows_follow_visual_lines() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}{FRAME_TEXTAREA_STYLE}\
             <textarea id=t>abcdefghijklmnopqrstuvwxyz</textarea>{FRAME_TEXTAREA_SCRIPT}"
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        // Focus on the first visual line after `abcd`.
        click(&mut v, INSET + 4.0 + 12.04 * 4.0, INSET + 16.0);
        key(&mut v, Key::ArrowDown);
        v.send_input(InputEvent::Text { text: "X".into() });
        assert_eq!(
            frame_value_lines(&mut v),
            ["value abcdefghijklmnopqrstXuvwxyz"]
        );

        // Typing and then ArrowUp uses the layout of the new value, not a stale one.
        let doc = format!(
            "{FRAME_STYLE}{FRAME_TEXTAREA_STYLE}\
             <textarea id=t></textarea>{FRAME_TEXTAREA_SCRIPT}"
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        click(&mut v, INSET + 10.0, INSET + 16.0);
        v.send_input(InputEvent::Text {
            text: "abcdefghijklmnopqrstuvwxyz".into(),
        });
        key(&mut v, Key::ArrowUp);
        v.send_input(InputEvent::Text { text: "X".into() });
        assert_eq!(
            frame_value_lines(&mut v),
            [
                "value abcdefghijklmnopqrstuvwxyz",
                "value abcdefghijXklmnopqrstuvwxyz",
            ]
        );
    });
}

#[test]
fn frame_textarea_shift_arrows_select_across_wrapped_lines() {
    big_stack(|| {
        let doc = format!(
            "{FRAME_STYLE}{FRAME_TEXTAREA_STYLE}\
             <textarea id=t>abcdefghijklmnopqrstuvwxyz</textarea>{FRAME_TEXTAREA_SCRIPT}"
        );
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
        click(&mut v, INSET + 4.0 + 12.04 * 4.0, INSET + 16.0);
        shift_key(&mut v, Key::ArrowDown);
        assert!(
            lines(&mut v).iter().any(|l| l == "sel 4,20"),
            "the visual selection spans the wrap"
        );
        v.send_input(InputEvent::Text { text: "Z".into() });
        assert_eq!(frame_value_lines(&mut v), ["value abcdZuvwxyz"]);
    });
}

/// The `selectionStart,selectionEnd` the last `sel` console line of a frame reported.
fn frame_sel(v: &mut View) -> (usize, usize) {
    let all = lines(v);
    let line = all
        .iter()
        .rev()
        .find(|l| l.starts_with("sel "))
        .unwrap_or_else(|| panic!("no selection line: {all:?}"));
    let (a, b) = line[4..].split_once(',').expect("selection pair");
    (a.parse().unwrap(), b.parse().unwrap())
}

#[test]
fn dragging_inside_a_frame_field_selects() {
    big_stack(|| {
        let doc = "<style>body{margin:0}input{display:block;font:20px monospace;\
            line-height:30px;border:0;padding:0;margin:0;width:100px;height:30px;\
            box-sizing:border-box}</style><input id=a value=abcdefgh>\
            <script>const a=document.getElementById('a');\
            document.addEventListener('mouseup',()=>\
            console.log('sel '+a.selectionStart+','+a.selectionEnd));</script>";
        let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(doc)), ""));
        down(&mut v, INSET + 10.0, INSET + 15.0);
        v.send_input(InputEvent::PointerMove {
            x: INSET + 58.0,
            y: INSET + 15.0,
        });
        up(&mut v, INSET + 58.0, INSET + 15.0);
        let (s, e) = frame_sel(&mut v);
        assert_eq!(s, 1);
        assert!((3..=5).contains(&e), "selected to the pointer: {s},{e}");
        v.debug_check_frames().unwrap();
    });
}

#[test]
fn dragging_a_frame_field_outside_its_box_auto_scrolls_horizontally() {
    big_stack(|| {
        let value = "0123456789".repeat(5);
        let doc = format!(
            "<style>body{{margin:0}}input{{display:block;font:20px monospace;\
             line-height:30px;border:0;padding:0;margin:0;width:100px;height:30px;\
             box-sizing:border-box}}</style><input id=a value={value}>\
             <script>const a=document.getElementById('a');\
             document.addEventListener('mouseup',()=>\
             console.log('sel '+a.selectionStart+','+a.selectionEnd));</script>"
        );
        let mut ends = Vec::new();
        for steps in 1..=2 {
            let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
            let now = Instant::now();
            down(&mut v, INSET + 10.0, INSET + 15.0);
            // Many moves far outside still arm one bounded step per frame.
            for x in [INSET + 180.0, INSET + 190.0, INSET + 300.0] {
                v.send_input(InputEvent::PointerMove { x, y: INSET + 15.0 });
            }
            let due = v.pump(now).next_wakeup.unwrap();
            assert!(due > now);
            v.pump(due);
            if steps == 2 {
                v.pump(due + Duration::from_secs(60));
            }
            // Releasing inside the frame delivers its mouseup listener (release does not move
            // the drag caret).
            up(&mut v, INSET + 90.0, INSET + 15.0);
            let (s, e) = frame_sel(&mut v);
            assert_eq!(s, 1);
            assert!(e < value.chars().count(), "not jumped to the end: {e}");
            ends.push(e);
            v.debug_check_frames().unwrap();
        }
        // The first step reaches just past the initially visible ~8 chars; each frame adds a
        // bounded amount, never the rest of the value.
        assert!(ends[0] > 8 && ends[0] <= 12, "one step: {ends:?}");
        assert!(ends[1] > ends[0] && ends[1] - ends[0] <= 3, "{ends:?}");
    });
}

#[test]
fn dragging_a_frame_textarea_below_its_box_auto_scrolls_vertically() {
    big_stack(|| {
        let value: Vec<String> = (0..10).map(|i| format!("line{i}")).collect();
        let value = value.join("\n");
        let doc = format!(
            "<style>body{{margin:0}}textarea{{display:block;font:20px monospace;\
             line-height:24px;border:0;padding:0;margin:0;width:200px;height:72px;\
             box-sizing:border-box}}</style><textarea id=t>{value}</textarea>\
             <script>const t=document.getElementById('t');\
             document.addEventListener('mouseup',()=>\
             console.log('sel '+t.selectionStart+','+t.selectionEnd));</script>"
        );
        let mut ends = Vec::new();
        for steps in 1..=2 {
            let mut v = load(&page_html(&format!("srcdoc=\"{}\"", srcdoc(&doc)), ""));
            let now = Instant::now();
            down(&mut v, INSET + 10.0, INSET + 10.0);
            // The pointer is below the frame itself: its coordinates still map back to the
            // frame field through the fixed frame origin.
            v.send_input(InputEvent::PointerMove { x: 250.0, y: 250.0 });
            let due = v.pump(now).next_wakeup.unwrap();
            v.pump(due);
            if steps == 2 {
                v.pump(due + Duration::from_secs(60));
            }
            up(&mut v, INSET + 10.0, INSET + 10.0);
            let (s, e) = frame_sel(&mut v);
            assert!(s <= 1);
            assert!(e < value.chars().count(), "not jumped to the end: {e}");
            ends.push(e);
            v.debug_check_frames().unwrap();
        }
        assert!(
            ends[0] > 13,
            "one step passes the first visible lines: {ends:?}"
        );
        assert!(ends[1] > ends[0] && ends[1] - ends[0] <= 7, "{ends:?}");
    });
}
