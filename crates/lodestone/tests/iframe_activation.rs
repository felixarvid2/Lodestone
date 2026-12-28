//! Transient user activation across frames (HTML "activation notification" and "consume user
//! activation"): a gesture activates its own window, every ancestor window and the same-origin
//! descendants of its document; using the activation consumes it in every window of the tree.
//! Host grants are asked with the requesting window's own origin, as before.
//!
//! The page has a 40 px block to click, then three 50 px frames: a same-origin `srcdoc` frame
//! (`same`, y 40-90), a cross-origin frame (`cross`, y 90-140) and a `sandbox="allow-scripts"`
//! frame with an opaque origin (`boxed`, y 140-190).

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{
    EmbedderDelegate, Engine, EngineConfig, InputEvent, LoadMode, Modifiers, PermissionDecision,
    PointerButton, View, ViewConfig, ViewEvent, ViewServices, WebDecision, WebRequest,
};

const PAGE: &str = "https://a.test/page";
const OTHER: &str = "https://b.test/frame";
const HTML: (&str, &str) = ("Content-Type", "text/html");

/// A delegate that allows navigations and permission requests; the handler installed in
/// [`load`] still answers each request by origin.
struct Permissions;

impl EmbedderDelegate for Permissions {
    fn permission_request(&self, _origin: &str, _request: &WebRequest) -> PermissionDecision {
        PermissionDecision::Allow
    }
}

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

/// A frame document named `name`: `ask` logs its activation, `write` tries a clipboard write,
/// and a click on it logs its activation and posts its name to the parent.
fn frame(name: &str) -> String {
    format!(
        "<style>html,body{{margin:0;height:50px}}</style><script>\
         const NAME='{name}';\
         const state=()=>NAME+' '+navigator.userActivation.isActive+' '+\
           navigator.userActivation.hasBeenActive;\
         addEventListener('message',e=>{{\
           if(e.data==='ask')console.log(state());\
           if(e.data==='write')navigator.clipboard.writeText(NAME).then(\
             ()=>console.log(NAME+' wrote'),x=>console.log(NAME+' '+x.name));\
         }});\
         document.addEventListener('click',()=>{{console.log('clicked '+state());\
           parent.postMessage(NAME,'*')}});\
         console.log('ready '+NAME);\
         </script>"
    )
}

/// The page: a click on `#hit` logs its activation and posts `on_click` to the frames (cross,
/// boxed, same, in that order); a message from a frame runs `on_message`.
fn page(on_click: &str, on_message: &str) -> String {
    format!(
        "<!DOCTYPE html><style>body{{margin:0}}#hit{{height:40px}}\
         iframe{{display:block;border:0;margin:0;padding:0;width:200px;height:50px}}</style>\
         <div id=hit></div>\
         <iframe srcdoc=\"{same}\"></iframe>\
         <iframe src=\"{OTHER}\"></iframe>\
         <iframe sandbox=allow-scripts srcdoc=\"{boxed}\"></iframe>\
         <script>\
         const win=i=>document.querySelectorAll('iframe')[i].contentWindow;\
         const state=()=>'page '+navigator.userActivation.isActive+' '+\
           navigator.userActivation.hasBeenActive;\
         const all=m=>{{for(const i of [1,2,0])win(i).postMessage(m,'*')}};\
         document.getElementById('hit').addEventListener('click',()=>{{\
           console.log(state());all('{on_click}')}});\
         addEventListener('message',e=>{{{on_message}}});\
         </script>",
        same = srcdoc(&frame("same")),
        boxed = srcdoc(&frame("boxed")),
    )
}

/// A loaded view of `html` whose permission handler grants everything `https://a.test` asks.
fn load(html: &str) -> View {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    mock.respond(OTHER, 200, &[HTML], frame("cross").as_bytes());
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = e.create_view_with(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        ViewServices {
            delegate: Box::new(Permissions),
            fetcher: Some(mock),
            policy: None,
        },
    );
    v.set_permission_handler(|event| match event {
        ViewEvent::WebPermission { origin, .. } if origin == "https://a.test" => WebDecision::Grant,
        _ => WebDecision::Deny,
    });
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    // Load, then wait until every frame ran its scripts.
    let deadline = Instant::now() + Duration::from_secs(8);
    let (mut loaded, mut ready) = (false, Vec::new());
    while !loaded || v.pending_subresources() > 0 || ready.len() < 3 {
        v.pump(Instant::now());
        for e in v.drain_events() {
            match e {
                ViewEvent::LoadFinished { .. } => loaded = true,
                ViewEvent::Console { message, .. } => ready.push(message),
                _ => {}
            }
        }
        assert!(Instant::now() < deadline, "not ready: {ready:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(sorted(ready), ["ready boxed", "ready cross", "ready same"]);
    assert!(pump(&mut v, 0, Duration::ZERO).lines.is_empty());
    v.render();
    v
}

/// What the view reported: console lines and the (origin, text) of clipboard write requests.
#[derive(Default, Debug)]
struct Seen {
    lines: Vec<String>,
    writes: Vec<(String, String)>,
}

/// Pumps until `lines` console lines arrived (or `wait` passed), then a little longer so that a
/// line too many would show.
fn pump(v: &mut View, lines: usize, wait: Duration) -> Seen {
    let deadline = Instant::now() + wait;
    let mut seen = Seen::default();
    let mut extra = 0;
    while extra < 20 {
        v.pump(Instant::now());
        for e in v.drain_events() {
            match e {
                ViewEvent::Console { message, .. } => seen.lines.push(message),
                ViewEvent::WebPermission {
                    origin,
                    request: WebRequest::WriteClipboard(text),
                } => seen.writes.push((origin, text)),
                _ => {}
            }
        }
        if seen.lines.len() >= lines || Instant::now() >= deadline {
            extra += 1;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    seen
}

fn click(v: &mut View, x: f32, y: f32) {
    for down in [true, false] {
        let (button, modifiers) = (PointerButton::Primary, Modifiers::default());
        v.send_input(if down {
            InputEvent::PointerDown {
                x,
                y,
                button,
                modifiers,
            }
        } else {
            InputEvent::PointerUp {
                x,
                y,
                button,
                modifiers,
            }
        });
    }
}

fn sorted(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_unstable();
    lines
}

#[test]
fn a_page_gesture_activates_its_same_origin_frame_only() {
    big_stack(|| {
        let mut v = load(&page("ask", ""));
        click(&mut v, 10.0, 10.0);
        let seen = pump(&mut v, 4, Duration::from_secs(3));
        assert_eq!(
            sorted(seen.lines),
            [
                "boxed false false",
                "cross false false",
                "page true true",
                "same true true"
            ]
        );
    });
}

#[test]
fn a_gesture_in_a_cross_origin_frame_activates_its_ancestors_and_not_its_siblings() {
    big_stack(|| {
        let mut v = load(&page("", "console.log(state());all('ask')"));
        click(&mut v, 10.0, 115.0);
        let seen = pump(&mut v, 5, Duration::from_secs(3));
        assert_eq!(
            sorted(seen.lines),
            [
                "boxed false false",
                "clicked cross true true",
                "cross true true",
                "page true true",
                "same false false",
            ]
        );
    });
}

#[test]
fn consuming_in_the_page_consumes_a_cross_origin_frames_activation() {
    big_stack(|| {
        // The cross-origin frame's click activates the page too; the page's clipboard write
        // uses that activation and so consumes it everywhere, the frame included.
        let mut v = load(&page(
            "",
            "navigator.clipboard.writeText('page').then(()=>console.log('page wrote'),\
             x=>console.log('page '+x.name));console.log(state());all('ask')",
        ));
        click(&mut v, 10.0, 115.0);
        let seen = pump(&mut v, 6, Duration::from_secs(3));
        assert_eq!(
            sorted(seen.lines),
            [
                "boxed false false",
                "clicked cross true true",
                "cross false true",
                "page false true",
                "page wrote",
                "same false false",
            ]
        );
        assert_eq!(seen.writes, [("https://a.test".into(), "page".into())]);
        // Consumed once: another use fails until the next gesture.
        v.evaluate_script(
            "navigator.clipboard.writeText('again').catch(x=>console.log('page '+x.name))",
        );
        let seen = pump(&mut v, 1, Duration::from_secs(1));
        assert_eq!(seen.lines, ["page NotAllowedError"]);
        assert!(seen.writes.is_empty());
    });
}

#[test]
fn a_frames_host_grant_still_needs_its_own_activation_and_origin() {
    big_stack(|| {
        // The page's click activates the same-origin frame, whose write asks the host with its
        // own origin and consumes the page's activation. The cross-origin and opaque frames
        // (asked first, while the page is still active) are refused without asking the host.
        let mut v = load(&page("write", ""));
        click(&mut v, 10.0, 10.0);
        let seen = pump(&mut v, 4, Duration::from_secs(3));
        assert_eq!(
            sorted(seen.lines),
            [
                "boxed NotAllowedError",
                "cross NotAllowedError",
                "page true true",
                "same wrote",
            ]
        );
        assert_eq!(seen.writes, [("https://a.test".into(), "same".into())]);
        v.evaluate_script("console.log(state())");
        assert_eq!(
            pump(&mut v, 1, Duration::from_secs(1)).lines,
            ["page false true"]
        );
    });
}

/// Navigates `v` away and returns whether the host was asked to confirm leaving the page.
fn unload_asked(v: &mut View) -> bool {
    v.evaluate_script("addEventListener('beforeunload',e=>e.preventDefault())");
    v.load_html(
        "<p>next",
        lode_net::Url::parse("https://a.test/next").unwrap(),
    );
    let mut asked = false;
    for _ in 0..50 {
        v.pump(Instant::now());
        asked |= v.drain_events().iter().any(|e| {
            matches!(
                e,
                ViewEvent::WebPermission {
                    request: WebRequest::BeforeUnload,
                    ..
                }
            )
        });
        std::thread::sleep(Duration::from_millis(1));
    }
    asked
}

#[test]
fn a_frame_gesture_does_not_allow_the_pages_beforeunload_prompt() {
    big_stack(|| {
        // The page's unload confirmation still needs a gesture in the page itself, although a
        // gesture in a frame gives the page activation (a stricter rule than the standard's).
        let mut v = load(&page("", "console.log(state())"));
        click(&mut v, 10.0, 115.0);
        let seen = pump(&mut v, 2, Duration::from_secs(3));
        assert!(
            seen.lines.contains(&"page true true".to_owned()),
            "{seen:?}"
        );
        assert!(!unload_asked(&mut v));
        let mut v = load(&page("", ""));
        click(&mut v, 10.0, 10.0);
        pump(&mut v, 1, Duration::from_secs(3));
        assert!(unload_asked(&mut v));
    });
}
