//! CSSOM access to `<link>` sheets follows the core's origin-clean result of the sheet fetch
//! (final URL after redirects, `no-cors` or a passed CORS check). A sheet that is not clean, or
//! not loaded, throws `SecurityError` on `cssRules`, `insertRule` and `deleteRule`.

use std::sync::Arc;

use lode_net::MockFetcher;
use std::time::{Duration, Instant};

use lodestone::{
    AllowAll, Engine, EngineConfig, LoadMode, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/page";
const CSS: (&str, &str) = ("Content-Type", "text/css");
const ACAO: (&str, &str) = ("Access-Control-Allow-Origin", "https://a.test");

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn messages(v: &mut View) -> Vec<String> {
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
            _ => None,
        })
        .collect()
}

fn page(html: &str, mock: &Arc<MockFetcher>) -> View {
    page_in(html, mock, false)
}

fn page_in(html: &str, mock: &Arc<MockFetcher>, deferred: bool) -> View {
    mock.respond(PAGE, 200, &[("Content-Type", "text/html")], html.as_bytes());
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    if deferred {
        v.set_load_mode(LoadMode::Deferred);
    }
    v.load_url(PAGE);
    messages(&mut v);
    v
}

/// Pumps until `lines` console lines arrived (or a few seconds passed), then until nothing has
/// been loading for a little while: the page itself is not counted before it is there.
fn wait(v: &mut View, lines: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut out = messages(v);
    let mut quiet = 0;
    while quiet < 20 && Instant::now() < deadline {
        v.pump(Instant::now());
        out.extend(messages(v));
        let busy = out.len() < lines || v.pending_subresources() > 0;
        quiet = if busy { 0 } else { quiet + 1 };
        std::thread::sleep(Duration::from_millis(1));
    }
    out
}

fn pixel(v: &mut View, x: usize, y: usize) -> [u8; 4] {
    let f = v.render();
    let i = (y * f.width as usize + x) * 4;
    f.rgba[i..i + 4].try_into().unwrap()
}

const PROBE: &str = r#"for(const id of ["same","cross","corsok","corsbad","redir","redircors","redirbad","imp"]){
    const s=document.getElementById(id).sheet, out=[id];
    // Insert after the import so this tests access independently of rule ordering.
    const index=id==="imp"?1:0;
    for(const op of [()=>s.cssRules.length,()=>s.insertRule("a{}",index),()=>s.deleteRule(index)]){
        try{out.push(String(op()))}catch(e){out.push(e.name)}
    }
    console.log(out.join(" "));
}"#;

const LINKS: &str = r#"<link id=same rel=stylesheet href="/same.css">
<link id=cross rel=stylesheet href="https://b.test/x.css">
<link id=corsok rel=stylesheet crossorigin href="https://b.test/ok.css">
<link id=corsbad rel=stylesheet crossorigin href="https://b.test/bad.css">
<link id=redir rel=stylesheet href="/redir.css">
<link id=redircors rel=stylesheet crossorigin href="/redircors.css">
<link id=redirbad rel=stylesheet crossorigin href="/redirbad.css">
<link id=imp rel=stylesheet href="/imp.css">"#;

fn sheets() -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    let to = |u| [("Location", u)];
    mock.respond(
        "https://a.test/same.css",
        200,
        &[CSS],
        b"p{color:red}i{color:blue}",
    )
    .respond("https://b.test/x.css", 200, &[CSS], b"p{color:red}")
    .respond("https://b.test/ok.css", 200, &[CSS, ACAO], b"p{color:red}")
    .respond("https://b.test/bad.css", 200, &[CSS], b"p{color:red}")
    .respond(
        "https://a.test/redir.css",
        302,
        &to("https://b.test/x.css"),
        b"",
    )
    .respond(
        "https://a.test/redircors.css",
        302,
        &to("https://b.test/ok.css"),
        b"",
    )
    .respond(
        "https://a.test/redirbad.css",
        302,
        &to("https://b.test/bad.css"),
        b"",
    )
    .respond(
        "https://a.test/imp.css",
        200,
        &[CSS],
        br#"@import url("https://b.test/x.css"); b{color:red}"#,
    );
    mock
}

const EXPECTED: [&str; 8] = [
    // Same-origin: readable and writable.
    "same 2 0 undefined",
    // Cross-origin in `no-cors` mode: opaque.
    "cross SecurityError SecurityError SecurityError",
    // `crossorigin` and a passed CORS check: clean.
    "corsok 1 0 undefined",
    // A failed CORS check fails the sheet: nothing to read.
    "corsbad SecurityError SecurityError SecurityError",
    // A same-origin URL redirected to another origin (no-cors): opaque.
    "redir SecurityError SecurityError SecurityError",
    // The same redirect in `cors` mode with a passed check: clean.
    "redircors 1 0 undefined",
    // A `cors`-mode redirect to a response without CORS headers: failed.
    "redirbad SecurityError SecurityError SecurityError",
    // A clean sheet importing a cross-origin sheet stays readable; the import's own sheet is
    // never exposed.
    "imp 2 1 undefined",
];

#[test]
fn link_sheets_are_readable_only_when_origin_clean() {
    big_stack(|| {
        let mut v = page(LINKS, &sheets());
        assert!(v.evaluate_script(PROBE));
        assert_eq!(messages(&mut v), EXPECTED);
        assert!(v.evaluate_script(
            r#"const r=document.getElementById("imp").sheet.cssRules[0];
            console.log(r.type, r.styleSheet, r.href)"#
        ));
        assert_eq!(messages(&mut v), ["3 null https://b.test/x.css"]);
        // The rules a clean sheet exposes are those of the fetched text.
        assert!(v.evaluate_script(
            r#"console.log(document.getElementById("same").sheet.cssRules[1].cssText)"#
        ));
        assert_eq!(messages(&mut v), ["i { color: blue; }"]);
    })
}

#[test]
fn sheets_on_the_worker_pool_are_opaque_until_they_arrive() {
    big_stack(|| {
        let mock = sheets();
        mock.respond("https://a.test/late.css", 200, &[CSS], b"p{color:red}");
        let mut v = page_in(LINKS, &mock, true);
        wait(&mut v, 0);
        assert!(v.evaluate_script(PROBE));
        assert_eq!(messages(&mut v), EXPECTED);
        // A link inserted now is fetched on the pool: no result to attest to until it arrives.
        let read = r#"try{console.log(late.sheet.cssRules.length)}catch(e){console.log(e.name)}"#;
        assert!(v.evaluate_script(&format!(
            r#"const late=document.createElement("link");
            late.setAttribute("rel","stylesheet");
            late.setAttribute("href","/late.css");
            document.head.append(late);
            {read}"#
        )));
        assert_eq!(messages(&mut v), ["SecurityError"]);
        wait(&mut v, 0);
        assert!(v.evaluate_script(read));
        assert_eq!(messages(&mut v), ["1"]);
    })
}

#[test]
fn mutations_of_a_clean_link_sheet_restyle_the_page() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/same.css",
            200,
            &[CSS],
            b"body{margin:0}div{width:50px;height:50px;background:red}",
        );
        let mut v = page(
            r#"<link id=l rel=stylesheet href="/same.css"><div></div>"#,
            &mock,
        );
        assert_eq!(pixel(&mut v, 10, 10), [255, 0, 0, 255]);
        assert!(v.evaluate_script(
            r#"const s=document.getElementById("l").sheet;
            s.insertRule("div{background:blue}",2);
            console.log(s.cssRules.length, getComputedStyle(document.querySelector("div")).backgroundColor)"#
        ));
        assert_eq!(messages(&mut v), ["3 rgb(0, 0, 255)"]);
        assert_eq!(pixel(&mut v, 10, 10), [0, 0, 255, 255]);
        // The rules stay the same objects, and the core has the text of all of them.
        assert!(v.evaluate_script(
            r#"{const first=s.cssRules[0];
            for(let i=0;i<20;i++)s.insertRule("p{top:"+i+"px}",3+i);
            for(let i=0;i<20;i++)s.deleteRule(3);
            console.log(first===s.cssRules[0], s.cssRules.length, s.cssRules[2].cssText)}"#
        ));
        assert_eq!(messages(&mut v), ["true 3 div { background: blue; }"]);
        assert!(v.evaluate_script(r#"s.cssRules[2].style.backgroundColor="lime""#));
        assert_eq!(pixel(&mut v, 10, 10), [0, 255, 0, 255]);
        assert!(v.evaluate_script(r#"s.deleteRule(2);console.log(s.cssRules.length)"#));
        assert_eq!(messages(&mut v), ["2"]);
        assert_eq!(pixel(&mut v, 10, 10), [255, 0, 0, 255]);
    })
}

#[test]
fn a_sandboxed_frame_reads_no_link_sheet() {
    big_stack(|| {
        let mock = sheets();
        let mut v = page_in(
            r#"<iframe sandbox="allow-scripts" srcdoc="<link id=l rel=stylesheet href='https://a.test/same.css'><script>
                onload=()=>{try{document.getElementById('l').sheet.cssRules;console.log('read')}
                catch(e){console.log('frame', e.name)}};
            </script>"></iframe>"#,
            &mock,
            true,
        );
        assert_eq!(wait(&mut v, 1), ["frame SecurityError"]);
    })
}

#[test]
fn a_link_changed_to_a_foreign_sheet_stops_being_readable() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond("https://a.test/same.css", 200, &[CSS], b"p{color:red}")
            .respond("https://b.test/x.css", 200, &[CSS], b"p{color:red}");
        let mut v = page(r#"<link id=l rel=stylesheet href="/same.css">"#, &mock);
        assert!(v.evaluate_script(
            r#"const l=document.getElementById("l"), s=l.sheet, rule=s.cssRules[0];
            console.log(s.cssRules.length);
            l.href="https://b.test/x.css";
            for(const op of [()=>s.cssRules,()=>{rule.selectorText="b"}]){
                try{op();console.log("ok")}catch(e){console.log(e.name)}
            }"#
        ));
        assert_eq!(messages(&mut v), ["1", "SecurityError", "SecurityError"]);
    })
}

/// Inserts a link to the clean `/same.css`, gives its sheet ~250 KB of replacement text and
/// optionally removes the link again; logs `ok` or the error name.
const BIG_EDIT: &str = r#"function edit(remove){
    const l=document.createElement("link");
    l.setAttribute("rel","stylesheet");
    l.setAttribute("href","/same.css");
    document.head.append(l);
    const s=l.sheet;
    try{s.insertRule("p{--x:'"+"a".repeat(250000)+"'}",0);console.log("ok")}
    catch(e){console.log(e.name)}
    if(remove)l.remove();
    return s;
}"#;

#[test]
fn replacement_text_of_removed_links_is_dropped() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond("https://a.test/same.css", 200, &[CSS], b"p{color:red}");
        let mut v = page("<p>page", &mock);
        assert!(v.evaluate_script(BIG_EDIT));
        // Remove and repeat: each removed link's text is dropped, so the loop never runs into
        // the page cap (4 MiB, 16 such edits; the cap itself is tested in `stylesheets`). One
        // script per edit: each has its own time budget.
        for _ in 0..20 {
            assert!(v.evaluate_script("edit(true)"));
        }
        let lines = messages(&mut v);
        assert_eq!(lines.len(), 20);
        assert!(lines.iter().all(|l| l == "ok"), "{lines:?}");
        // A removed link's sheet takes no more mutations.
        assert!(v.evaluate_script(
            r#"const gone=edit(true);
            try{gone.insertRule("a{}",0);console.log("ok")}catch(e){console.log(e.name)}"#
        ));
        assert_eq!(messages(&mut v), ["ok", "SecurityError"]);
    })
}

const HTML: (&str, &str) = ("Content-Type", "text/html");

/// Logs `<tag> <id> <cssRules.length or error name>` for each id.
const FRAME_PROBE: &str = r#"function probe(tag, ids){
    for(const id of ids){
        try{console.log(tag, id, document.getElementById(id).sheet.cssRules.length)}
        catch(e){console.log(tag, id, e.name)}
    }
}
/// Every handle a frame or the page might use to reach another document's sheets, `gets`.
function reach(tag, gets){
    for(const get of gets){
        try{console.log(tag, "leak", get())}catch(e){console.log(tag, "blocked")}
    }
}"#;

fn frame_sheets() -> Arc<MockFetcher> {
    let mock = sheets();
    mock.respond(
        "https://a.test/frame.css",
        200,
        &[CSS],
        b"body{margin:0}div{width:50px;height:50px;background:red}",
    )
    .respond("https://b.test/own.css", 200, &[CSS], b"p{color:red}i{}");
    mock
}

#[test]
fn a_same_origin_frame_and_its_page_read_and_edit_their_link_sheets() {
    big_stack(|| {
        let mock = frame_sheets();
        mock.respond(
            "https://a.test/frame",
            200,
            &[HTML],
            format!(
                r#"<link id=l rel=stylesheet href="/frame.css">
                <link id=x rel=stylesheet href="https://b.test/x.css">
                <link id=c rel=stylesheet crossorigin href="https://b.test/ok.css"><div></div>
                <script>{FRAME_PROBE}
                onload=()=>{{
                    probe("frame", ["l","x","c"]);
                    document.getElementById("l").sheet.insertRule("div{{background:blue}}",2);
                    probe("frame", ["l"]);
                    reach("frame", [()=>parent.document.styleSheets.length,
                        ()=>top.document.getElementById("l").sheet.cssRules.length,
                        ()=>frameElement.ownerDocument.styleSheets.length]);
                }};
                </script>"#
            )
            .as_bytes(),
        );
        // The page's link is at the same tree position as the frame's first link, and not clean.
        let mut v = page_in(
            r#"<link id=l rel=stylesheet href="https://b.test/x.css">
            <style>body{margin:0}iframe{border:0;width:100px;height:100px;display:block}</style>
            <iframe src="https://a.test/frame"></iframe>"#,
            &mock,
            true,
        );
        assert_eq!(
            wait(&mut v, 8),
            [
                "frame l 2",
                "frame x SecurityError",
                "frame c 1",
                "frame l 3",
                // The page's, which it may reach, but not what is in the opaque one.
                "frame leak 2",
                "frame blocked",
                "frame leak 2",
            ]
        );
        // The frame's edit applies to the frame's document.
        assert_eq!(pixel(&mut v, 10, 10), [0, 0, 255, 255]);
        // The page reads the frame's sheets, and its own link stays opaque.
        assert!(v.evaluate_script(&format!(
            r#"{FRAME_PROBE}
            probe("page", ["l"]);
            const f=document.querySelector("iframe");
            reach("page", [()=>f.contentDocument.styleSheets.length,
                ()=>f.contentWindow.document.getElementById("l").sheet.cssRules.length,
                ()=>frames[0].document.styleSheets.length]);"#
        )));
        assert_eq!(
            messages(&mut v),
            [
                "page l SecurityError",
                "page leak 3",
                "page leak 3",
                "page leak 3"
            ]
        );
    })
}

#[test]
fn page_and_frame_edits_of_the_same_sheet_stay_apart() {
    big_stack(|| {
        let mock = frame_sheets();
        mock.respond(
            "https://a.test/frame",
            200,
            &[HTML],
            br#"<link id=l rel=stylesheet href="/same.css"><script>
            const s=document.getElementById("l").sheet;
            onmessage=e=>{
                if(e.data==="edit"){s.insertRule("a{}",0);s.insertRule("b{}",0)}
                console.log("frame", s.cssRules.length);
            };
            </script>"#,
        );
        let mut v = page_in(
            r#"<link id=l rel=stylesheet href="/same.css"><iframe src="https://a.test/frame"></iframe>"#,
            &mock,
            true,
        );
        wait(&mut v, 0);
        // The page edits its sheet: the frame's copy of the same URL keeps its two rules.
        assert!(v.evaluate_script(
            r#"const s=document.getElementById("l").sheet, w=document.querySelector("iframe").contentWindow;
            s.insertRule("a{}",0);
            console.log("page", s.cssRules.length);
            w.postMessage("read","*");"#
        ));
        assert_eq!(wait(&mut v, 2), ["page 3", "frame 2"]);
        // The frame edits its sheet: the page's keeps three.
        assert!(v.evaluate_script(r#"w.postMessage("edit","*")"#));
        assert_eq!(wait(&mut v, 1), ["frame 4"]);
        assert!(v.evaluate_script(r#"console.log("page", s.cssRules.length)"#));
        assert_eq!(messages(&mut v), ["page 3"]);
    })
}

#[test]
fn a_cross_origin_frame_reads_only_sheets_clean_for_its_own_origin() {
    big_stack(|| {
        let mock = frame_sheets();
        // The page's clean sheet is cross-origin for the b.test frame, and the reverse.
        mock.respond(
            "https://b.test/frame",
            200,
            &[HTML],
            format!(
                r#"<link id=l rel=stylesheet href="https://a.test/same.css">
                <link id=own rel=stylesheet href="/own.css">
                <script>{FRAME_PROBE}
                onload=()=>{{
                    probe("frame", ["l","own"]);
                    try{{document.getElementById("l").sheet.insertRule("a{{}}",0);console.log("inserted")}}
                    catch(e){{console.log("frame insert", e.name)}}
                    reach("frame", [()=>parent.document.styleSheets.length,
                        ()=>top.document.getElementById("l").sheet.cssRules.length]);
                }};
                </script>"#
            )
            .as_bytes(),
        );
        let mut v = page_in(
            r#"<link id=l rel=stylesheet href="/same.css"><link id=own rel=stylesheet href="https://b.test/own.css">
            <iframe src="https://b.test/frame"></iframe>"#,
            &mock,
            true,
        );
        assert_eq!(
            wait(&mut v, 5),
            [
                "frame l SecurityError",
                "frame own 2",
                "frame insert SecurityError",
                "frame blocked",
                "frame blocked",
            ]
        );
        assert!(v.evaluate_script(&format!(r#"{FRAME_PROBE} probe("page", ["l","own"])"#)));
        assert_eq!(messages(&mut v), ["page l 2", "page own SecurityError"]);
    })
}

#[test]
fn sandboxed_frames_read_link_sheets_only_with_allow_same_origin() {
    big_stack(|| {
        let mock = frame_sheets();
        let frame = |tag: &str| {
            format!(
                r#"<link id=l rel=stylesheet href='https://a.test/same.css'><script>
                onload=()=>{{
                    const s=document.getElementById('l').sheet;
                    for(const op of [()=>s.cssRules.length,()=>s.insertRule('a{{}}',0),()=>s.deleteRule(0)]){{
                        try{{console.log('{tag}', op())}}catch(e){{console.log('{tag}', e.name)}}
                    }}
                }};
                </script>"#
            )
        };
        let mut v = page_in(
            &format!(
                r#"<iframe sandbox="allow-scripts" srcdoc="{}"></iframe>
                <iframe sandbox="allow-scripts allow-same-origin" srcdoc="{}"></iframe>"#,
                frame("opaque"),
                frame("same-origin")
            ),
            &mock,
            true,
        );
        assert_eq!(
            sorted(wait(&mut v, 6)),
            [
                "opaque SecurityError",
                "opaque SecurityError",
                "opaque SecurityError",
                "same-origin 0",
                "same-origin 2",
                "same-origin undefined",
            ]
        );
    })
}

/// A fetcher that holds back the URL `.2` until `open` (`.1`) is set or the request is
/// cancelled (10 s at most), and appends each URL it answered to `.3`, in order.
struct Gated(
    Arc<MockFetcher>,
    Arc<std::sync::atomic::AtomicBool>,
    &'static str,
    Arc<std::sync::Mutex<Vec<String>>>,
);

impl lodestone::Fetcher for Gated {
    fn fetch(
        &self,
        req: &lodestone::FetchRequest,
        cancel: &lodestone::CancelToken,
    ) -> Result<lodestone::FetchResponse, lodestone::FetchError> {
        if req.url.as_str() == self.2 {
            let end = Instant::now() + Duration::from_secs(10);
            while !self.1.load(std::sync::atomic::Ordering::SeqCst)
                && !cancel.is_cancelled()
                && Instant::now() < end
            {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        let response = lodestone::Fetcher::fetch(&*self.0, req, cancel);
        self.3.lock().unwrap().push(req.url.to_string());
        response
    }
}

#[test]
fn a_frames_load_event_waits_for_its_link_sheets() {
    // The race behind a flaky `sandboxed_frames_read_link_sheets_only_with_allow_same_origin`:
    // the frame's `onload` ran while its sheet was still on the worker pool and found it
    // pending. A sheet held back by the server now holds back the frame's `load` event, for
    // the same-origin frame (which then reads it) and the opaque one (which never does).
    big_stack(|| {
        let mock = frame_sheets();
        let frame = |tag: &str| {
            format!(
                r#"<link id=l rel=stylesheet href='https://a.test/same.css'><script>
                onload=()=>{{try{{console.log('{tag}', document.getElementById('l').sheet.cssRules.length)}}
                catch(e){{console.log('{tag}', e.name)}}}};
                </script>"#
            )
        };
        let html = format!(
            r#"<iframe sandbox="allow-scripts allow-same-origin" srcdoc="{}"></iframe>
            <iframe sandbox="allow-scripts" srcdoc="{}"></iframe>"#,
            frame("same-origin"),
            frame("opaque")
        );
        mock.respond(PAGE, 200, &[("Content-Type", "text/html")], html.as_bytes());
        let open = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let engine = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let mut v = engine.create_view_with(
            ViewConfig::default(),
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(Arc::new(Gated(
                    mock.clone(),
                    open.clone(),
                    "https://a.test/same.css",
                    Arc::default(),
                ))),
                policy: None,
            },
        );
        v.set_load_mode(LoadMode::Deferred);
        v.load_url(PAGE);
        // The frames run their scripts while the sheets hang: no `load` yet.
        let held = Instant::now() + Duration::from_millis(300);
        let mut early = messages(&mut v);
        while Instant::now() < held {
            v.pump(Instant::now());
            early.extend(messages(&mut v));
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(early.is_empty(), "{early:?}");
        open.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            sorted(wait(&mut v, 2)),
            ["opaque SecurityError", "same-origin 2"]
        );
    })
}

/// A view in `LoadMode::Deferred` of a page with `html` whose fetcher holds back `held` until
/// the returned flag is set.
fn gated_page(
    html: &str,
    mock: &Arc<MockFetcher>,
    held: &'static str,
) -> (View, Arc<std::sync::atomic::AtomicBool>) {
    let (v, open, _) = gated_page_logged(html, mock, held);
    (v, open)
}

/// [`gated_page`], with the fetcher's log of answered URLs.
#[allow(clippy::type_complexity)]
fn gated_page_logged(
    html: &str,
    mock: &Arc<MockFetcher>,
    held: &'static str,
) -> (
    View,
    Arc<std::sync::atomic::AtomicBool>,
    Arc<std::sync::Mutex<Vec<String>>>,
) {
    mock.respond(PAGE, 200, &[HTML], html.as_bytes());
    let open = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let log = Arc::<std::sync::Mutex<Vec<String>>>::default();
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(Arc::new(Gated(
                mock.clone(),
                open.clone(),
                held,
                log.clone(),
            ))),
            policy: None,
        },
    );
    v.set_load_mode(LoadMode::Deferred);
    v.load_url(PAGE);
    (v, open, log)
}

/// Pumps for `ms` milliseconds: the console lines and whether `LoadFinished` came.
fn pump_for(v: &mut View, ms: u64) -> (Vec<String>, bool) {
    let end = Instant::now() + Duration::from_millis(ms);
    let (mut lines, mut finished) = (Vec::new(), false);
    loop {
        for e in v.drain_events() {
            match e {
                ViewEvent::Console { message, .. } => lines.push(message),
                ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
                ViewEvent::LoadFinished { .. } => finished = true,
                _ => {}
            }
        }
        if Instant::now() >= end {
            return (lines, finished);
        }
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Pumps until `n` console lines arrived (8 s at most), then 300 ms more.
fn pump_until(v: &mut View, n: usize) -> (Vec<String>, bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    let (mut lines, mut finished) = (Vec::new(), false);
    while lines.len() < n && Instant::now() < deadline {
        let (more, done) = pump_for(v, 5);
        lines.extend(more);
        finished |= done;
    }
    let (more, done) = pump_for(v, 300);
    lines.extend(more);
    (lines, finished | done)
}

const LATE: &str = "https://a.test/late.css";

/// A frame document whose script inserts `<link id=l href=late.css>` and logs, at its `load`,
/// what it reads of the sheet; the parent logs its iframe's `load`.
const INSERTING_FRAME: &str = r#"<iframe id=f srcdoc="<script>
    const l=document.createElement('link');
    l.id='l'; l.rel='stylesheet'; l.href='https://a.test/late.css';
    document.head.appendChild(l);
    onload=()=>{try{console.log('frame load', l.sheet.cssRules.length)}
        catch(e){console.log('frame load', e.name)}};
    </script>"></iframe>
    <script>document.getElementById('f').addEventListener('load', ()=>console.log('iframe load'))</script>"#;

/// Exercise both the document's events and the element's event in its parent. The gate
/// also records the actual request so a missing resource cannot make the test pass.
fn check_frame_resource(content: &str, sandbox: &str, url: &'static str) {
    let mock = frame_sheets();
    mock.respond(
        "https://a.test/face.css",
        200,
        &[CSS],
        b"@font-face{font-family:Webby;src:url(/web.ttf)} body{font-family:Webby}",
    )
    .respond(
        "https://a.test/web.ttf",
        200,
        &[("Content-Type", "font/ttf")],
        include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf"),
    )
    .respond("https://a.test/held.png", 404, &[], b"");
    let html = format!(
        r#"<iframe id=f {sandbox} srcdoc="{content}<script>
        onload=()=>console.log('child',document.readyState);
        onpageshow=()=>console.log('shown');
        </script>"></iframe>
        <script>document.getElementById('f').onload=()=>console.log('parent')</script>"#
    );
    let (mut v, open, log) = gated_page_logged(&html, &mock, url);
    let (early, finished) = pump_for(&mut v, 300);
    open.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(
        early.is_empty() && !finished,
        "{content}: {early:?}, finished={finished}"
    );
    let expected = if sandbox.is_empty() {
        &["child complete", "shown", "parent"][..]
    } else {
        &["parent"][..]
    };
    let (lines, finished) = pump_until(&mut v, expected.len());
    assert_eq!(lines, expected, "{content}");
    assert!(finished && log.lock().unwrap().iter().any(|request| request == url));
}

#[test]
fn frame_load_waits_for_images_including_script_insertions_and_failed_loads() {
    big_stack(|| {
        for (html, sandbox) in [
            ("<img src='/held.png'>", ""),
            (
                "<body><script>let img=document.createElement('img');img.src='/held.png';document.body.appendChild(img)</script>",
                "",
            ),
            ("<img src='/held.png'>", "sandbox"),
        ] {
            check_frame_resource(html, sandbox, "https://a.test/held.png");
        }
    })
}

#[test]
fn frame_load_waits_for_fonts_discovered_by_an_arriving_sheet() {
    big_stack(|| {
        check_frame_resource(
            "<link rel=stylesheet href='/face.css'><body>Webby",
            "",
            "https://a.test/web.ttf",
        )
    })
}

#[test]
fn a_frames_load_event_waits_for_a_link_its_script_inserted() {
    // HTML: a script-inserted `<link rel=stylesheet>` delays its document's `load` event. The
    // frame's scripts run in a pump before its sheets are collected again; its `load` must not
    // be decided before the inserted link's fetch has started and settled.
    big_stack(|| {
        let mock = frame_sheets();
        mock.respond(LATE, 200, &[CSS], b"p{color:red}i{}");
        let (mut v, open) = gated_page(INSERTING_FRAME, &mock, LATE);
        let (early, finished) = pump_for(&mut v, 300);
        assert!(early.is_empty(), "{early:?}");
        assert!(
            !finished,
            "the page's LoadFinished waits for its frame's sheet"
        );
        open.store(true, std::sync::atomic::Ordering::SeqCst);
        // The frame's own `load` first, then (once) the iframe's `load` in the parent.
        let (lines, finished) = pump_until(&mut v, 2);
        assert_eq!(lines, ["frame load 2", "iframe load"]);
        assert!(finished);
        let (more, _) = pump_for(&mut v, 100);
        assert!(more.is_empty(), "{more:?}");
    })
}

#[test]
fn a_frames_load_event_waits_for_the_imports_of_its_sheets() {
    // The outer sheet answers at once; what it imports is held back. The import is only known
    // once the outer sheet arrived, and must still hold the frame's `load` event.
    big_stack(|| {
        let mock = frame_sheets();
        mock.respond(
            "https://a.test/outer.css",
            200,
            &[CSS],
            br#"@import url("https://a.test/late.css"); b{color:red}"#,
        )
        .respond(LATE, 200, &[CSS], b"p{color:red}i{}")
        .respond("https://a.test/ping", 200, &[CSS], b"");
        // `onload` asks for `ping`: the fetcher's log then shows whether the import had been
        // answered before the frame's `load` (a CSSImportRule has no `styleSheet` here, and
        // the outer sheet's own rules are the same either way).
        let html = r#"<iframe id=f srcdoc="<link id=l rel=stylesheet href='https://a.test/outer.css'>
            <script>onload=()=>{fetch('https://a.test/ping').then(()=>console.log('pinged'));
                try{console.log('frame load', document.getElementById('l').sheet.cssRules.length)}
                catch(e){console.log('frame load', e.name)}};</script>"></iframe>
            <script>document.getElementById('f').addEventListener('load', ()=>console.log('iframe load'))</script>"#;
        let (mut v, open, log) = gated_page_logged(html, &mock, LATE);
        let (early, finished) = pump_for(&mut v, 300);
        assert!(early.is_empty(), "{early:?}");
        assert!(!finished);
        assert!(!log.lock().unwrap().iter().any(|u| u == LATE));
        open.store(true, std::sync::atomic::Ordering::SeqCst);
        let (lines, finished) = pump_until(&mut v, 3);
        assert_eq!(lines, ["frame load 2", "iframe load", "pinged"]);
        assert!(finished);
        let log = log.lock().unwrap();
        let at = |url: &str| log.iter().position(|u| u == url);
        assert!(
            at(LATE).is_some() && at(LATE) < at("https://a.test/ping"),
            "the import was answered before the frame's load: {log:?}"
        );
    })
}

#[test]
fn a_frames_load_event_comes_when_stop_gives_its_sheets_up() {
    // `View::stop` gives up the pending sheets (they count as failed): the frame's `load` then
    // fires, as for a sheet that failed.
    big_stack(|| {
        let mock = frame_sheets();
        mock.respond(LATE, 200, &[CSS], b"p{color:red}i{}");
        let (mut v, _open) = gated_page(INSERTING_FRAME, &mock, LATE);
        let (early, _) = pump_for(&mut v, 300);
        assert!(early.is_empty(), "{early:?}");
        v.stop();
        let (lines, _) = pump_until(&mut v, 2);
        assert_eq!(lines, ["frame load SecurityError", "iframe load"]);
    })
}

#[test]
fn the_pages_load_event_waits_for_a_link_its_script_inserted() {
    // The page's own `load` (and `LoadFinished`) waits for a link a script inserted while the
    // document was parsed, and for one a `DOMContentLoaded` listener inserted.
    for (tag, insert) in [
        ("parser", "add();"),
        ("ready", "addEventListener('DOMContentLoaded', add);"),
    ] {
        let mock = sheets();
        mock.respond(LATE, 200, &[CSS], b"p{color:red}i{}");
        let html = format!(
            r#"<script>
            function add(){{const l=document.createElement('link');
                l.id='l'; l.rel='stylesheet'; l.href='{LATE}'; document.head.appendChild(l);}}
            {insert}
            onload=()=>{{try{{console.log('{tag}', document.getElementById('l').sheet.cssRules.length)}}
                catch(e){{console.log('{tag}', e.name)}}}};
            </script>"#
        );
        let lines = std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || {
                let (mut v, open) = gated_page(&html, &mock, LATE);
                let (early, finished) = pump_for(&mut v, 300);
                assert!(early.is_empty(), "{early:?}");
                assert!(!finished);
                open.store(true, std::sync::atomic::Ordering::SeqCst);
                let (lines, finished) = pump_until(&mut v, 1);
                assert!(finished);
                lines
            })
            .expect("script thread")
            .join()
            .unwrap_or_else(|e| std::panic::resume_unwind(e));
        assert_eq!(lines, [format!("{tag} 2")]);
    }
}

#[test]
fn the_pages_load_event_waits_for_the_imports_of_its_sheets() {
    big_stack(|| {
        let mock = sheets();
        mock.respond(
            "https://a.test/outer.css",
            200,
            &[CSS],
            br#"@import url("https://a.test/late.css"); b{color:red}"#,
        )
        .respond(LATE, 200, &[CSS], b"p{color:red}i{}");
        let html = r#"<link id=l rel=stylesheet href="/outer.css"><script>
            onload=()=>{try{console.log('page', document.getElementById('l').sheet.cssRules.length)}
                catch(e){console.log('page', e.name)}};</script>"#;
        let (mut v, open) = gated_page(html, &mock, LATE);
        let (early, finished) = pump_for(&mut v, 300);
        assert!(early.is_empty(), "{early:?}");
        assert!(!finished);
        open.store(true, std::sync::atomic::Ordering::SeqCst);
        let (lines, finished) = pump_until(&mut v, 1);
        assert_eq!(lines, ["page 2"]);
        assert!(finished);
    })
}

fn sorted(mut lines: Vec<String>) -> Vec<String> {
    lines.sort_unstable();
    lines
}

#[test]
fn a_frame_link_pointed_elsewhere_loses_its_replacement_text() {
    big_stack(|| {
        let mock = frame_sheets();
        mock.respond(
            "https://a.test/frame",
            200,
            &[HTML],
            br#"<link id=l rel=stylesheet href="/same.css"><script>
            onload=()=>{
                const l=document.getElementById("l"), s=l.sheet;
                const read=()=>{try{console.log(s.cssRules.length)}catch(e){console.log(e.name)}};
                s.insertRule("a{}",0);
                read();
                l.setAttribute("href","https://b.test/x.css");
                read();
                l.setAttribute("href","/same.css");
                read();
            };
            </script>"#,
        );
        let mut v = page_in(
            r#"<iframe src="https://a.test/frame"></iframe>"#,
            &mock,
            true,
        );
        assert_eq!(wait(&mut v, 3), ["3", "SecurityError", "2"]);
    })
}
