//! `<iframe src=blob:>`: the owner document's own `blob:` URLs as frame documents. The frame
//! takes the creator's origin, CSP (as in force when the frame is created) and policy URL, and
//! sends no `Referer`; `frame-src` (with its fallbacks) must list
//! `blob:` explicitly; foreign, forged and revoked URLs leave the frame empty;
//! `sandbox` still forces an opaque origin.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::{Destination, MockFetcher};
use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, LoadMode, Modifiers, PointerButton,
    ResourceDecision, ResourcePolicy, ResourceRequest, Url, View, ViewConfig, ViewEvent,
    ViewServices,
};

const PAGE: &str = "https://a.test/page";
const HTML: (&str, &str) = ("Content-Type", "text/html");
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn view_with(
    mock: Arc<MockFetcher>,
    config: EngineConfig,
    policy: Option<Arc<dyn ResourcePolicy>>,
) -> View {
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..config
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
            policy,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    v
}

fn view(mock: Arc<MockFetcher>) -> View {
    view_with(mock, EngineConfig::default(), None)
}

fn page(html: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    mock
}

/// What the view reported: console lines and the URLs of blocked frames.
#[derive(Default)]
struct Seen {
    lines: Vec<String>,
    blocked: Vec<Url>,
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
    // The lines, then the subresources in flight (a frame's image can arrive after its scripts
    // ran, later on a loaded machine).
    while (seen.lines.len() < lines || v.pending_subresources() > 0) && Instant::now() < deadline {
        v.pump(Instant::now());
        seen.take(v.drain_events());
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..20 {
        v.pump(Instant::now());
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

/// Page markup: no margins, 50 x 50 borderless frames in a row (left to right in insertion
/// order), a `frame(html, attrs)` helper that appends one showing a `blob:` document of
/// `html` (type `text/html`) and returns it, and `BLUE_DOC`, a document that paints blue.
const SETUP: &str = r#"<style>body{margin:0}iframe{border:0;width:50px;height:50px;float:left}</style>
<body><script>
const BLUE_DOC="<style>html,body{margin:0;background:blue}</style>";
const doc=(html,type="text/html")=>URL.createObjectURL(new Blob([html],{type}));
const frame=(src,attrs={})=>{
    const f=document.createElement("iframe");
    for(const k in attrs)f.setAttribute(k,attrs[k]);
    f.setAttribute("src",src);
    document.body.append(f);
    return f;
};
</script>"#;

fn with_csp(csp: &str, body: &str) -> String {
    let meta = if csp.is_empty() {
        String::new()
    } else {
        format!(r#"<meta http-equiv="Content-Security-Policy" content="{csp}">"#)
    };
    format!("{meta}{SETUP}<script>{body}</script>")
}

/// The pixels at the centres of the first `n` frames.
fn frames(v: &mut View, n: usize) -> Vec<[u8; 4]> {
    (0..n).map(|i| pixel(v, i * 50 + 25, 25)).collect()
}

#[test]
fn a_blob_frame_takes_the_creators_origin() {
    big_stack(|| {
        let html = with_csp(
            "",
            r#"const inner=`${BLUE_DOC}<script>
                const own=URL.createObjectURL(new Blob(["x"]));
                console.log("frame store", own.slice(0,20));
                onmessage=e=>console.log("frame got", e.data, e.origin);
                parent.postMessage("hello","*");
            <\/script>`;
            onmessage=e=>console.log("page got", e.data, e.origin);
            const f=frame(doc(inner));
            // Delivered only to a window of exactly this origin.
            f.onload=()=>f.contentWindow.postMessage("for https://a.test","https://a.test");"#,
        );
        let mut v = view(page(&html));
        assert_eq!(
            wait(&mut v, 3).sorted(),
            [
                "frame got for https://a.test https://a.test",
                "frame store blob:https://a.test/",
                "page got hello https://a.test",
            ]
        );
        assert_eq!(frames(&mut v, 1), [BLUE]);
    })
}

#[test]
fn a_blob_frame_runs_under_the_creators_csp() {
    big_stack(|| {
        // The creator allows only scripts with its nonce: the blob document's inline script
        // without it does not run, the one with it does.
        let html = with_csp(
            "script-src 'nonce-n'; frame-src blob:",
            r#"frame(doc(`${BLUE_DOC}<script type=module>console.log("inline ran")<\/script>
                <script nonce=n>console.log("nonce ran")<\/script>`));"#,
        )
        .replace("<script>", "<script nonce=n>");
        let mut v = view(page(&html));
        assert_eq!(wait(&mut v, 1).sorted(), ["nonce ran"]);
        assert_eq!(frames(&mut v, 1), [BLUE]);
    })
}

/// Frames a blue `blob:` document under `csp` (with inline scripts and styles allowed: the
/// document inherits the policy, so its `<style>` needs them too); returns the
/// frame's pixel and the blocked frame URLs.
fn framed_under(csp: &str) -> ([u8; 4], usize) {
    let html = with_csp(
        &format!("script-src 'unsafe-inline'; style-src 'unsafe-inline'; {csp}"),
        r#"frame(doc(BLUE_DOC));"#,
    );
    let mut v = view(page(&html));
    let seen = wait(&mut v, 0);
    assert!(seen.blocked.iter().all(|u| u.scheme() == "blob"));
    (pixel(&mut v, 25, 25), seen.blocked.len())
}

#[test]
fn frame_src_must_list_blob_explicitly() {
    big_stack(|| {
        for csp in [
            "",
            "frame-src blob:",
            "child-src blob:",
            "default-src blob:",
            "default-src 'none'; frame-src blob:",
            "frame-src 'self' blob:; child-src 'none'",
        ] {
            assert_eq!(framed_under(csp), (BLUE, 0), "{csp:?} allows it");
        }
        for csp in [
            "frame-src 'self' *",
            "child-src 'self' * https://a.test",
            "default-src 'self' *",
            "frame-src data: https:; child-src blob:",
            "child-src blob:; frame-src 'none'",
        ] {
            assert_eq!(framed_under(csp), (WHITE, 1), "{csp:?} refuses it");
        }
    })
}

struct NoBlobFrames;

impl ResourcePolicy for NoBlobFrames {
    fn resource_request(&self, r: &ResourceRequest) -> ResourceDecision {
        if r.destination == Destination::Frame && r.url.scheme() == "blob" {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

#[test]
fn the_embedders_policy_and_the_document_cap_apply() {
    big_stack(|| {
        let html = with_csp("", r#"frame(doc(BLUE_DOC));"#);
        let mut v = view_with(
            page(&html),
            EngineConfig::default(),
            Some(Arc::new(NoBlobFrames)),
        );
        let seen = wait(&mut v, 0);
        assert_eq!(seen.blocked.len(), 1);
        assert_eq!(
            pixel(&mut v, 25, 25),
            WHITE,
            "the embedder vetoes blob: frames"
        );
        // A blob over the document byte cap fails like a network error (no block event).
        let html = with_csp(
            "",
            r#"frame(doc(BLUE_DOC+"<!--"+"x".repeat(4000)+"-->"));frame(doc(BLUE_DOC));"#,
        );
        let mut v = view_with(
            page(&html),
            EngineConfig {
                max_document_bytes: 2000,
                ..Default::default()
            },
            None,
        );
        let seen = wait(&mut v, 0);
        assert!(seen.blocked.is_empty());
        assert_eq!(frames(&mut v, 2), [WHITE, BLUE], "over the cap, under it");
    })
}

#[test]
fn the_blob_type_decides_how_the_document_is_read() {
    big_stack(|| {
        // HTML, untyped HTML (sniffed), an image type, a script type, plain text (a `<pre>`
        // document: its markup is text, so it paints white, not blue).
        let html = with_csp(
            "",
            r#"for(const type of ["text/html","","image/png","text/javascript","text/plain"])
                frame(doc(BLUE_DOC+"<p>x",type)).onload=()=>console.log("loaded "+type);"#,
        );
        let mut v = view(page(&html));
        assert_eq!(
            wait(&mut v, 3).sorted(),
            ["loaded ", "loaded text/html", "loaded text/plain"]
        );
        assert_eq!(frames(&mut v, 5), [BLUE, BLUE, WHITE, WHITE, WHITE]);
    })
}

#[test]
fn only_the_owners_own_store_resolves() {
    big_stack(|| {
        // A same-origin child at /child frames its own URL (blue) and the one its parent
        // sent (empty); the page frames the child's URL (empty), a forged URL of its own
        // origin (empty) and its own URL (blue).
        let mock = page(&with_csp(
            "",
            r#"const mine=doc(BLUE_DOC);
            const child=frame("/child");
            child.onload=()=>child.contentWindow.postMessage(mine,"*");
            onmessage=e=>{
                frame(e.data);
                frame("blob:https://a.test/00000000-0000-4000-8000-000000000000");
                frame(mine);
                console.log("page framed");
            };"#,
        ));
        mock.respond(
            "https://a.test/child",
            200,
            &[HTML],
            with_csp(
                "",
                r#"onmessage=e=>{
                    frame(e.data);
                    frame(doc(BLUE_DOC));
                    parent.postMessage(doc(BLUE_DOC),"*");
                    console.log("child framed", e.data.startsWith("blob:https://a.test/"));
                };"#,
            )
            .replace("width:50px;height:50px", "width:25px;height:50px")
            .as_bytes(),
        );
        let mut v = view(mock);
        assert_eq!(
            wait(&mut v, 2).sorted(),
            ["child framed true", "page framed"]
        );
        // The child (50 px) holds its two 25 px frames.
        assert_eq!(
            pixel(&mut v, 12, 25),
            WHITE,
            "the parent's URL in the child"
        );
        assert_eq!(pixel(&mut v, 37, 25), BLUE, "the child's own URL");
        assert_eq!(
            frames(&mut v, 4)[1..],
            [WHITE, WHITE, BLUE],
            "the child's URL, a forged one, the page's own"
        );
    })
}

#[test]
fn a_blob_url_resolves_when_the_frame_loads_and_a_loaded_frame_keeps_its_document() {
    big_stack(|| {
        let html = with_csp(
            "",
            r#"const before=doc(BLUE_DOC);URL.revokeObjectURL(before);
            frame(before);
            // Revoked in the same task, before the frames were synchronised: nothing loads.
            const same=doc(BLUE_DOC);frame(same);URL.revokeObjectURL(same);
            const kept=doc(BLUE_DOC);
            const f=frame(kept);
            f.onload=()=>{
                URL.revokeObjectURL(kept);
                // The loaded frame keeps its document, also when its `src` is set again to
                // the same value; a new frame of the revoked URL stays empty.
                f.setAttribute("src",kept);
                frame(kept);
                console.log("revoked");
            };"#,
        );
        let mut v = view(page(&html));
        assert_eq!(wait(&mut v, 1).lines, ["revoked"]);
        assert_eq!(frames(&mut v, 4), [WHITE, WHITE, BLUE, WHITE]);
    })
}

#[test]
fn sandbox_flags_still_apply_to_blob_frames() {
    big_stack(|| {
        // Each frame logs its tag, whether it could make a `blob:` URL and the origin of its
        // message to the page.
        let html = with_csp(
            "",
            r#"const probe=tag=>doc(`${BLUE_DOC}<script>
                let made;try{made=URL.createObjectURL(new Blob(["x"])).slice(0,20)}catch(e){made=e.name}
                console.log("${tag}", made);parent.postMessage("${tag}","*");
            <\/script>`);
            onmessage=e=>console.log("from", e.data, e.origin);
            frame(probe("scripts"),{sandbox:"allow-scripts"});
            frame(probe("same-origin"),{sandbox:"allow-scripts allow-same-origin"});
            frame(probe("none"),{sandbox:""});"#,
        );
        let mut v = view(page(&html));
        assert_eq!(
            wait(&mut v, 4).sorted(),
            [
                "from same-origin https://a.test",
                "from scripts null",
                "same-origin blob:https://a.test/",
                "scripts SecurityError",
            ]
        );
        // All three render; the one without `allow-scripts` ran nothing.
        assert_eq!(frames(&mut v, 3), [BLUE, BLUE, BLUE]);
    })
}

#[test]
fn a_sandboxed_document_cannot_frame_blob_urls() {
    big_stack(|| {
        // A sandboxed (opaque) srcdoc frame gets the page's URL and frames it: its own store
        // can hold nothing and the page's is not its own, so the frame stays empty, while the
        // page frames the same URL.
        let html = with_csp(
            "",
            r#"const mine=doc(BLUE_DOC);
            const s=document.createElement("iframe");
            s.setAttribute("sandbox","allow-scripts");
            s.setAttribute("srcdoc",`<style>body{margin:0}iframe{border:0;width:50px;height:50px}</style>
                <body><script>onmessage=e=>{const f=document.createElement("iframe");
                f.setAttribute("src",e.data);document.body.append(f);console.log("sandbox framed")}<\/script>`);
            document.body.append(s);
            s.onload=()=>s.contentWindow.postMessage(mine,"*");
            frame(mine);"#,
        );
        let mut v = view(page(&html));
        assert_eq!(wait(&mut v, 1).lines, ["sandbox framed"]);
        assert_eq!(frames(&mut v, 2), [WHITE, BLUE]);
    })
}

#[test]
fn a_link_navigates_a_frame_to_a_blob_url_but_never_the_view() {
    big_stack(|| {
        // Two links of the page to its own live URL: one without a `target` (the view: links
        // do not take the view to `blob:`, nothing happens), then one that targets the blob
        // frame (it navigates the frame). See `blob_frame_navigation.rs` for the rest.
        let html = with_csp(
            "",
            r#"const red=doc("<style>html,body{margin:0;background:red}</style>");
            const f=frame(doc(BLUE_DOC),{name:"t"});
            for(const [target,top] of [["",60],["t",120]]){
                const a=document.createElement("a");
                a.setAttribute("href",red);
                if(target)a.setAttribute("target",target);
                a.setAttribute("style",`position:absolute;left:0;top:${top}px;width:50px;height:20px`);
                a.textContent="go";
                document.body.append(a);
            }
            f.onload=()=>console.log("loaded");"#,
        );
        let mut v = view(page(&html));
        assert_eq!(wait(&mut v, 1).lines, ["loaded"]);
        let modifiers = Modifiers::default();
        let button = PointerButton::Primary;
        for (y, want) in [(65.0, BLUE), (125.0, [255, 0, 0, 255])] {
            v.render();
            v.send_input(InputEvent::PointerDown {
                x: 10.0,
                y,
                button,
                modifiers,
            });
            v.send_input(InputEvent::PointerUp {
                x: 10.0,
                y,
                button,
                modifiers,
            });
            wait(&mut v, 0);
            assert_eq!(pixel(&mut v, 25, 25), want, "after the link at {y}");
            assert_eq!(v.url().map(Url::as_str), Some(PAGE));
        }
    })
}

/// Frames a `blob:` document that shows a `blob:` image of its own store under the creator's
/// `img_src`; returns the image's pixel.
fn own_image_in_blob_frame(img_src: &str) -> [u8; 4] {
    let html = with_csp(
        &format!("script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src {img_src}"),
        r#"frame(doc(`<style>body{margin:0}img{display:block;width:50px;height:50px}</style><body><script>
            const svg='<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="blue"/></svg>';
            const i=document.createElement("img");
            i.setAttribute("src",URL.createObjectURL(new Blob([svg],{type:"image/svg+xml"})));
            document.body.append(i);console.log("shown");
        <\/script>`));"#,
    );
    let mut v = view(page(&html));
    assert_eq!(wait(&mut v, 1).lines, ["shown"]);
    pixel(&mut v, 25, 25)
}

#[test]
fn the_blob_url_never_stands_for_the_document_in_policy_checks() {
    big_stack(|| {
        // The frame's policy URL is its creator's, so `*` (which matches the document's own
        // scheme) and `'self'` do not admit `blob:` inside it either.
        assert_eq!(own_image_in_blob_frame("*"), WHITE);
        assert_eq!(own_image_in_blob_frame("'self'"), WHITE);
        assert_eq!(own_image_in_blob_frame("blob:"), BLUE, "the control");
    })
}

#[test]
fn a_blob_frame_resolves_relative_urls_as_its_creator() {
    big_stack(|| {
        // Like `srcdoc`: the base URL is the creator's (a relative script and image load from the
        // creator's directory); `location` and a hit test report the `blob:` URL.
        let mock = page(&with_csp(
            "",
            r#"frame(doc(`<style>body{margin:0}img{display:block;width:50px;height:50px}</style>
                <img src="i.svg"><script src="r.js"><\/script>
                <script>console.log("location", location.protocol, location.origin,
                    document.baseURI===location.href,document.cloneNode(true).baseURI===location.href)<\/script>`));"#,
        ));
        mock.respond(
            "https://a.test/i.svg",
            200,
            &[("Content-Type", "image/svg+xml")],
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4" fill="blue"/></svg>"#,
        )
        .respond(
            "https://a.test/r.js",
            200,
            &[("Content-Type", "text/javascript")],
            b"console.log('relative script')",
        );
        let mut v = view(mock);
        assert_eq!(
            wait(&mut v, 2).sorted(),
            ["location blob: https://a.test true true", "relative script"]
        );
        assert_eq!(pixel(&mut v, 25, 25), BLUE);
        let hit = v
            .hit_test(25.0, 25.0)
            .and_then(|h| h.frame)
            .expect("a frame hit");
        assert_eq!(hit.url.scheme(), "blob");
        assert!(hit.url.as_str().starts_with("blob:https://a.test/"));
    })
}

#[test]
fn a_fragment_link_in_a_blob_frame_scrolls_it() {
    big_stack(|| {
        // The link resolves against the creator's base (`PAGE#x`), but in a `blob:` document
        // a `#fragment` link only scrolls, as in `srcdoc`: no navigation, nothing blocked.
        let html = with_csp(
            "",
            r##"frame(doc(`<style>body{margin:0}a{display:block;height:20px}</style>
                <a href="#x">go</a><div style="height:500px"></div>
                <div id=x style="height:100px;background:blue"></div>`)).onload=()=>console.log("loaded");"##,
        );
        let mut v = view(page(&html));
        assert_eq!(wait(&mut v, 1).lines, ["loaded"]);
        assert_eq!(pixel(&mut v, 25, 25), WHITE);
        let (x, y, button) = (10.0, 10.0, PointerButton::Primary);
        let modifiers = Modifiers::default();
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
        let seen = wait(&mut v, 0);
        assert!(seen.blocked.is_empty(), "{:?}", seen.blocked);
        assert_eq!(pixel(&mut v, 25, 25), BLUE, "scrolled to #x");
    })
}

#[test]
fn a_blob_frames_sandbox_is_inherited_by_its_frames() {
    big_stack(|| {
        // A `srcdoc` frame inside a blob frame runs its script only when no sandbox on the
        // way forbids it.
        let html = with_csp(
            "",
            r#"const inner=tag=>doc(`<iframe srcdoc="<script>console.log('${tag} nested ran')<\/script>"></iframe>`);
            frame(inner("sandboxed"),{sandbox:"allow-same-origin"});
            frame(inner("open"));"#,
        );
        let mut v = view(page(&html));
        assert_eq!(wait(&mut v, 2).sorted(), ["open nested ran"]);
    })
}

/// A document under `<meta name=referrer content=unsafe-url>` that makes requests below
/// `/{dir}/`: an image (one more with `referrerpolicy=unsafe-url`), a stylesheet, a classic
/// script, a nested frame and a script `fetch()`; it logs when its fetch answered, then
/// submits a form that navigates the frame itself.
fn referring_doc(dir: &str) -> String {
    format!(
        r#"<meta name=referrer content=unsafe-url><link rel=stylesheet href="/{dir}/s.css">
        <img src="/{dir}/i.svg"><img referrerpolicy=unsafe-url src="/{dir}/j.svg">
        <iframe src="/{dir}/nested"></iframe><script src="/{dir}/s.js"></script>
        <form action="/{dir}/form"></form>
        <script>const done=()=>{{console.log("{dir} fetched");document.forms[0].submit()}};
        fetch("/{dir}/data").then(done,done)</script>"#
    )
}

#[test]
fn a_blob_document_sends_no_referrer() {
    big_stack(|| {
        // The blob frame's requests and its form navigation (under `/b/`) carry no
        // `Referer`, whatever its policy says; the control, a `srcdoc` frame with the same markup (under `/c/`), sends the
        // page's full URL as its `unsafe-url` policy asks.
        let js = |dir: &str| referring_doc(dir).replace("</script>", "<\\/script>");
        let html = with_csp(
            "",
            &format!(
                r#"frame(doc(`{}`));
                const s=document.createElement("iframe");s.setAttribute("srcdoc",`{}`);
                document.body.append(s);"#,
                js("b"),
                js("c")
            ),
        );
        let mock = page(&html);
        let mut v = view(mock.clone());
        assert_eq!(wait(&mut v, 2).sorted(), ["b fetched", "c fetched"]);
        // The submissions navigate the frames once the view takes them in.
        let deadline = Instant::now() + Duration::from_secs(4);
        while mock
            .calls()
            .iter()
            .filter(|r| r.url.path().ends_with("/form"))
            .count()
            < 2
            && Instant::now() < deadline
        {
            wait(&mut v, 0);
        }
        let calls = mock.calls();
        for dir in ["b", "c"] {
            let mut seen: Vec<(String, Option<String>)> = calls
                .iter()
                .filter(|r| r.url.path().starts_with(&format!("/{dir}/")))
                .map(|r| {
                    (
                        r.url.path().to_owned(),
                        r.referrer.as_ref().map(|u| u.to_string()),
                    )
                })
                .collect();
            seen.sort();
            seen.dedup();
            let want = if dir == "b" {
                None
            } else {
                Some(PAGE.to_owned())
            };
            assert_eq!(
                seen,
                ["data", "form", "i.svg", "j.svg", "nested", "s.css", "s.js"]
                    .map(|f| (format!("/{dir}/{f}"), want.clone())),
                "{dir}"
            );
        }
    })
}

/// Run in a document after it was built: inserts a `<meta>` CSP that allows only scripts with
/// the nonce `n` into its head, then (in the same task) appends a `blob:` frame and a `srcdoc`
/// frame, each with an inline script with and one without the nonce. `P` prefixes the lines.
/// `MODE` `"removed"`: a script with the nonce is checked under the policy (the document records
/// it), and in a later task `later()` removes the `<meta>`, inserts an inline script without the
/// nonce and appends the frames. `MODE` `"parsed"`: the `<meta>` is inserted at once; the next
/// parser-inserted script calls `later()`.
const LATE_META: &str = r#"
const END="<"+"/script>";
const pre=self.P||"";
const inner=who=>"<script>console.log('"+pre+who+" inline')"+END
    +"<script nonce=n>console.log('"+pre+who+" nonce')"+END;
const frames=()=>{
    const b=document.createElement("iframe");
    b.setAttribute("src",URL.createObjectURL(new Blob([inner("blob")],{type:"text/html"})));
    document.body.append(b);
    const s=document.createElement("iframe");
    s.setAttribute("srcdoc",inner("srcdoc"));
    document.body.append(s);
};
const script=(text,nonce)=>{
    const s=document.createElement("script");
    if(nonce)s.setAttribute("nonce",nonce);
    s.textContent=text;
    document.head.append(s);
};
const meta=document.createElement("meta");
meta.setAttribute("http-equiv","Content-Security-Policy");
meta.setAttribute("content","script-src 'nonce-n'");
const later=()=>{
    meta.remove();
    // The document keeps the policy too.
    script("console.log('"+pre+"inline after removal')");
    frames();
};
if(self.MODE==="parsed"){
    document.head.append(meta);
}else{
    setTimeout(()=>{
        document.head.append(meta);
        if(self.MODE==="removed")script("setTimeout(later,0)","n");else frames();
    },0);
}"#;

#[test]
fn frames_created_after_a_late_meta_csp_inherit_it() {
    big_stack(|| {
        let html = format!("<head></head><body><script>{LATE_META}</script>");
        let mut v = view(page(&html));
        assert_eq!(wait(&mut v, 2).sorted(), ["blob nonce", "srcdoc nonce"]);
    })
}

#[test]
fn a_late_meta_csp_is_inherited_after_its_removal() {
    big_stack(|| {
        let html = format!("<head></head><body><script>self.MODE='removed';{LATE_META}</script>");
        let mut v = view(page(&html));
        assert_eq!(wait(&mut v, 2).sorted(), ["blob nonce", "srcdoc nonce"]);
    })
}

#[test]
fn a_frames_frames_created_after_its_late_meta_csp_inherit_it() {
    big_stack(|| {
        // The page has no policy; its frame inserts one, then frames two documents: in a later
        // task, or from its next parser-inserted script after the `<meta>` was removed again.
        for mode in ["", "parsed"] {
            let html = format!(
                r#"<body><script type=text/plain id=late>{LATE_META}</script><script>
                const f=document.createElement("iframe");
                const late=document.getElementById("late").textContent;
                const end="<"+"/script>";
                f.setAttribute("srcdoc","<body><script>self.P='nested ';self.MODE='{mode}';"
                    +late+end+"<script nonce=n>if(self.MODE)later()"+end);
                document.body.append(f);
                console.log("page ran");
                </script>"#
            );
            let mut v = view(page(&html));
            assert_eq!(
                wait(&mut v, 3).sorted(),
                ["nested blob nonce", "nested srcdoc nonce", "page ran"],
                "{mode}"
            );
        }
    })
}

#[test]
fn a_removed_trusted_types_only_meta_is_inherited() {
    big_stack(|| {
        // A `<meta>` with only Trusted Types directives keeps a rule but no policy: it must still
        // reach frames created after it was removed, once a script was checked under it.
        let html = r#"<head></head><body><script>
const END="<"+"/script>";
const inner=who=>"<body><script>try{document.body.innerHTML='<b>x</b>';console.log('"+who+" sink ran')}"
    +"catch(e){console.log('"+who+" '+e.name)}"+END;
const meta=document.createElement("meta");
meta.setAttribute("http-equiv","Content-Security-Policy");
meta.setAttribute("content","require-trusted-types-for 'script'");
setTimeout(()=>{
    document.head.append(meta);
    const s=document.createElement("script");
    // Text that is no trusted value: it is checked, and does not run.
    s.append("console.log('page script ran')");
    document.head.append(s);
    setTimeout(()=>{
        meta.remove();
        const b=document.createElement('iframe');
        b.setAttribute('src',URL.createObjectURL(new Blob([inner('blob')],{type:'text/html'})));
        document.body.append(b);
    },0);
},0);
</script>"#;
        let mut v = view(page(html));
        // (The page enforces the rule too, so it cannot set a `srcdoc` string.)
        assert_eq!(wait(&mut v, 1).sorted(), ["blob TypeError"]);
    })
}
