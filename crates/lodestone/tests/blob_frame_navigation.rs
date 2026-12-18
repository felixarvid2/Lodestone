//! A link or form that navigates a frame to a `blob:` URL: the URL resolves in the store of the
//! document that started the navigation (the page, or the frame document whose link or form
//! it is), under that document's `frame-src` (`blob:` only by an explicit source) and the
//! embedding document's. The frame document takes the creator's origin (opaque under a sandbox
//! without `allow-same-origin`). A foreign, revoked or forged URL empties the frame like a
//! network error; the view itself never goes to `blob:`.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::{Destination, MockFetcher};
use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, LoadMode, Modifiers, PointerButton,
    SubmissionBlocked, Url, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/page";
const HTML: (&str, &str) = ("Content-Type", "text/html");
const BLUE: [u8; 4] = [0, 0, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn view(html: &str) -> View {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    view_of(mock)
}

fn view_of(mock: Arc<MockFetcher>) -> View {
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..EngineConfig::default()
    });
    let mut v = e.create_view_with(
        ViewConfig {
            width: 400,
            height: 200,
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
    v
}

/// What the view reported: console lines, blocked frame URLs and blocked form submissions.
#[derive(Default)]
struct Seen {
    lines: Vec<String>,
    blocked: Vec<Url>,
    forms: Vec<SubmissionBlocked>,
}

impl Seen {
    fn take(&mut self, events: Vec<ViewEvent>) {
        for e in events {
            match e {
                ViewEvent::Console { message, .. } => self.lines.push(message),
                ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
                ViewEvent::ResourceBlocked {
                    url,
                    destination: Destination::Frame,
                    ..
                } => self.blocked.push(url),
                ViewEvent::FormSubmissionBlocked { reason, .. } => self.forms.push(reason),
                _ => {}
            }
        }
    }

    fn sorted(mut self) -> Vec<String> {
        self.lines.sort_unstable();
        self.lines
    }
}

/// Pumps until `lines` console lines arrived (or a few seconds passed), then a little longer.
fn wait(v: &mut View, lines: usize) -> Seen {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut seen = Seen::default();
    seen.take(v.drain_events());
    while seen.lines.len() < lines && Instant::now() < deadline {
        v.pump(Instant::now());
        v.render();
        seen.take(v.drain_events());
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..20 {
        v.pump(Instant::now());
        v.render();
        seen.take(v.drain_events());
        std::thread::sleep(Duration::from_millis(1));
    }
    seen
}

fn pixel(v: &mut View, x: usize, y: usize) -> [u8; 4] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    f.rgba[i..i + 4].try_into().unwrap()
}

/// The pixels at the centres of the first `n` frames.
fn frames(v: &mut View, n: usize) -> Vec<[u8; 4]> {
    (0..n).map(|i| pixel(v, i * 50 + 25, 25)).collect()
}

fn click(v: &mut View, x: f32, y: f32) {
    v.render();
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
}

/// Page markup: no margins, 50 x 50 borderless frames in a row (left to right in insertion
/// order), links and forms placed absolutely, and helpers: `doc(html)` makes a `blob:` URL of
/// an HTML document, `red(tag)` one of a red document that posts `tag` to its parent (which
/// logs it with the sender's origin), `frame(attrs)` appends a frame, `link(href, target, top)`
/// a 50 x 20 link at `top`. `BLUE_DOC` paints blue. `END` closes a script inside a string.
const SETUP: &str = r#"<style>body{margin:0}iframe{border:0;width:50px;height:50px;float:left}
a,form{position:absolute;left:0;width:50px;height:20px;display:block}
button{display:block;width:50px;height:20px;margin:0;padding:0;border:0}</style>
<body><script>
const END="<"+"/script>";
const BLUE_DOC="<style>html,body{margin:0;background:blue}</style>";
const RED_DOC="<style>html,body{margin:0;background:red}</style>";
const doc=html=>URL.createObjectURL(new Blob([html],{type:"text/html"}));
const red=tag=>doc(RED_DOC+"<script>parent.postMessage('"+tag+"','*')"+END);
const frame=attrs=>{
    const f=document.createElement("iframe");
    for(const k in attrs)f.setAttribute(k,attrs[k]);
    document.body.append(f);
    return f;
};
const link=(href,target,top)=>{
    const a=document.createElement("a");
    a.setAttribute("href",href);
    if(target)a.setAttribute("target",target);
    a.setAttribute("style","top:"+top+"px");
    a.textContent="go";
    document.body.append(a);
    return a;
};
onmessage=e=>console.log("from",e.data,e.origin);
let loads=0;
const loaded=f=>{f.onload=()=>{f.onload=null;if(++loads===document.querySelectorAll("iframe").length)console.log("loaded")}};
</script>"#;

fn page(csp: &str, body: &str) -> String {
    let meta = if csp.is_empty() {
        String::new()
    } else {
        format!(r#"<meta http-equiv="Content-Security-Policy" content="{csp}">"#)
    };
    format!("{meta}{SETUP}<script>{body}</script>")
}

#[test]
fn a_link_of_the_page_navigates_a_named_frame_to_the_pages_blob() {
    big_stack(|| {
        let html = page(
            "",
            r#"loaded(frame({name:"t",srcdoc:BLUE_DOC}));
            link(red("owner"),"t",60);"#,
        );
        let mut v = view(&html);
        assert_eq!(wait(&mut v, 1).lines, ["loaded"]);
        assert_eq!(frames(&mut v, 1), [BLUE]);
        click(&mut v, 10.0, 65.0);
        assert_eq!(wait(&mut v, 1).lines, ["from owner https://a.test"]);
        assert_eq!(frames(&mut v, 1), [RED]);
        assert_eq!(v.url().map(Url::as_str), Some(PAGE));
    })
}

/// A `srcdoc` frame document whose script covers it with a blue link to `href` (a JS
/// expression evaluated in the frame), or, with `href` empty, to the URL the page sends it.
fn linking_frame(href: &str, meta: &str) -> String {
    let script = if href.is_empty() {
        r#"onmessage=e=>{a.setAttribute("href",e.data);console.log("got it")};"#.to_owned()
    } else {
        format!(r#"a.setAttribute("href",{href});"#)
    };
    format!(
        r#""{meta}<style>body{{margin:0}}a{{display:block;width:50px;height:50px;background:blue}}</style>"+
        "<body><a>x</a><script>const a=document.querySelector('a');const END='<'+'/script>';"+
        {script:?}+END"#
    )
}

#[test]
fn a_link_in_a_frame_navigates_it_to_its_own_blob_but_not_to_the_pages() {
    big_stack(|| {
        // Frame 1 links to a red document of its own store; frame 2 to the page's URL, which
        // its document's store does not hold (same origin, another document): it empties.
        let own = r#"URL.createObjectURL(new Blob(["<style>html,body{margin:0;background:red}</style><script>parent.postMessage('own','*')"+END],{type:"text/html"}))"#;
        let html = page(
            "",
            &format!(
                r#"loaded(frame({{srcdoc:{}}}));
                const second=frame({{srcdoc:{}}});loaded(second);
                const mine=red("page");
                second.addEventListener("load",()=>second.contentWindow.postMessage(mine,"*"));"#,
                linking_frame(own, ""),
                linking_frame("", ""),
            ),
        );
        let mut v = view(&html);
        assert_eq!(wait(&mut v, 2).sorted(), ["got it", "loaded"]);
        assert_eq!(frames(&mut v, 2), [BLUE, BLUE]);
        click(&mut v, 25.0, 25.0);
        click(&mut v, 75.0, 25.0);
        assert_eq!(wait(&mut v, 1).lines, ["from own https://a.test"]);
        assert_eq!(
            frames(&mut v, 2),
            [RED, WHITE],
            "its own URL, the page's URL"
        );
    })
}

#[test]
fn a_form_of_the_page_navigates_a_named_frame_to_the_pages_blob() {
    big_stack(|| {
        // A `GET` into the frame loads the blob (the action URL as it is: no query is added);
        // a `POST` into it and a `GET` of the view are refused.
        let html = page(
            "",
            r#"loaded(frame({name:"t",srcdoc:BLUE_DOC}));
            const form=(action,target,method,top)=>{
                const f=document.createElement("form");
                f.setAttribute("action",action);
                if(target)f.setAttribute("target",target);
                f.setAttribute("method",method);
                f.setAttribute("style","top:"+top+"px");
                f.innerHTML="<input type=hidden name=q value=1><button>go</button>";
                document.body.append(f);
            };
            const url=red("form");
            form(url,"t","post",60);
            form(url,"","get",90);
            form(url,"t","get",120);"#,
        );
        let mut v = view(&html);
        assert_eq!(wait(&mut v, 1).lines, ["loaded"]);
        click(&mut v, 10.0, 65.0);
        click(&mut v, 10.0, 95.0);
        let seen = wait(&mut v, 0);
        assert!(seen.lines.is_empty(), "{:?}", seen.lines);
        assert_eq!(
            seen.forms,
            [
                SubmissionBlocked::PostScheme("blob".into()),
                SubmissionBlocked::UnsupportedScheme("blob".into()),
            ]
        );
        assert_eq!(frames(&mut v, 1), [BLUE]);
        click(&mut v, 10.0, 125.0);
        assert_eq!(wait(&mut v, 1).lines, ["from form https://a.test"]);
        assert_eq!(frames(&mut v, 1), [RED]);
        assert_eq!(v.url().map(Url::as_str), Some(PAGE));
    })
}

#[test]
fn a_revoked_or_forged_blob_url_empties_the_frame() {
    big_stack(|| {
        // The third link's URL is revoked by its own click listener, after the navigation
        // started: the navigation took the blob when it started, so it still loads.
        let html = page(
            "",
            r#"for(const name of ["a","b","c"])loaded(frame({name,srcdoc:BLUE_DOC}));
            const gone=red("revoked");URL.revokeObjectURL(gone);
            link(gone,"a",60);
            link("blob:https://a.test/00000000-0000-4000-8000-000000000000","b",90);
            const late=red("late");
            link(late,"c",120).addEventListener("click",()=>setTimeout(()=>URL.revokeObjectURL(late)));"#,
        );
        let mut v = view(&html);
        assert_eq!(wait(&mut v, 1).lines, ["loaded"]);
        assert_eq!(frames(&mut v, 3), [BLUE, BLUE, BLUE]);
        for y in [65.0, 95.0, 125.0] {
            click(&mut v, 10.0, y);
        }
        let seen = wait(&mut v, 1);
        assert_eq!(seen.lines, ["from late https://a.test"]);
        assert!(seen.blocked.is_empty(), "a failure, not a block");
        assert_eq!(frames(&mut v, 3), [WHITE, WHITE, RED]);
    })
}

/// A page under `csp` whose link navigates a named frame to the page's red blob, and a frame
/// whose document (with the `<meta>` `frame_meta`, if any) links to a red blob of its own.
/// Returns the two frames' pixels and the number of blocked frame URLs.
fn navigated_under(csp: &str, frame_meta: &str) -> (Vec<[u8; 4]>, usize) {
    let own = r#"URL.createObjectURL(new Blob(["<style>html,body{margin:0;background:red}</style>"],{type:"text/html"}))"#;
    let meta = if frame_meta.is_empty() {
        String::new()
    } else {
        format!(r#"<meta http-equiv=Content-Security-Policy content=\"{frame_meta}\">"#)
    };
    let html = page(
        csp,
        &format!(
            r#"loaded(frame({{name:"t",srcdoc:BLUE_DOC}}));
            loaded(frame({{srcdoc:{}}}));
            link(red("page"),"t",60);"#,
            linking_frame(own, &meta)
        ),
    );
    let mut v = view(&html);
    assert_eq!(wait(&mut v, 1).lines, ["loaded"], "{csp:?} {frame_meta:?}");
    assert_eq!(frames(&mut v, 2), [BLUE, BLUE], "{csp:?} {frame_meta:?}");
    click(&mut v, 10.0, 65.0);
    click(&mut v, 75.0, 25.0);
    let seen = wait(&mut v, 0);
    assert!(seen.blocked.iter().all(|u| u.scheme() == "blob"));
    (frames(&mut v, 2), seen.blocked.len())
}

#[test]
fn the_initiators_frame_src_must_list_blob_explicitly() {
    big_stack(|| {
        for csp in [
            "",
            "frame-src blob:",
            "default-src 'self' blob: 'unsafe-inline'",
        ] {
            assert_eq!(
                navigated_under(csp, ""),
                (vec![RED, RED], 0),
                "{csp:?} allows it"
            );
        }
        for csp in ["frame-src 'self' *", "child-src 'self'"] {
            assert_eq!(
                navigated_under(csp, ""),
                (vec![WHITE, WHITE], 2),
                "{csp:?} refuses it"
            );
        }
        // The frame's own policy refuses its own link; the page's link is not affected.
        assert_eq!(
            navigated_under("", "frame-src 'none'"),
            (vec![RED, WHITE], 1)
        );
    })
}

#[test]
fn a_sandboxed_frame_navigated_to_a_blob_has_an_opaque_origin() {
    big_stack(|| {
        let html = page(
            "",
            r#"loaded(frame({name:"a",sandbox:"allow-scripts",srcdoc:BLUE_DOC}));
            loaded(frame({name:"b",sandbox:"allow-scripts allow-same-origin",srcdoc:BLUE_DOC}));
            link(red("opaque"),"a",60);
            link(red("same"),"b",90);"#,
        );
        let mut v = view(&html);
        assert_eq!(wait(&mut v, 1).lines, ["loaded"]);
        click(&mut v, 10.0, 65.0);
        click(&mut v, 10.0, 95.0);
        assert_eq!(
            wait(&mut v, 2).sorted(),
            ["from opaque null", "from same https://a.test"]
        );
        assert_eq!(frames(&mut v, 2), [RED, RED]);
    })
}

#[test]
fn a_cross_origin_frames_own_blob_takes_that_frames_origin() {
    big_stack(|| {
        // The frame at b.test links to a blob of its own store: the new document is the
        // frame's creation, so it has b.test's origin, not the page's.
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[HTML],
            page("", r#"frame({src:"https://b.test/child"});"#).as_bytes(),
        );
        mock.respond(
            "https://b.test/child",
            200,
            &[HTML],
            br#"<style>body{margin:0}a{display:block;width:50px;height:50px;background:blue}</style>
            <body><a>x</a><script>
            document.querySelector("a").setAttribute("href",URL.createObjectURL(new Blob(
                ["<style>html,body{margin:0;background:red}</style><script>parent.postMessage('own','*')<\/script>"],
                {type:"text/html"})));
            console.log("child ready");
            </script>"#,
        );
        let mut v = view_of(mock);
        assert_eq!(wait(&mut v, 1).lines, ["child ready"]);
        assert_eq!(frames(&mut v, 1), [BLUE]);
        click(&mut v, 25.0, 25.0);
        assert_eq!(wait(&mut v, 1).lines, ["from own https://b.test"]);
        assert_eq!(frames(&mut v, 1), [RED]);
    })
}
