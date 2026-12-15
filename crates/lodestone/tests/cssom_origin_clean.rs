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

/// Pumps until `lines` console lines arrived (or a few seconds passed), then a little longer.
fn wait(v: &mut View, lines: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut out = messages(v);
    while out.len() < lines && Instant::now() < deadline {
        v.pump(Instant::now());
        out.extend(messages(v));
        std::thread::sleep(Duration::from_millis(2));
    }
    for _ in 0..20 {
        v.pump(Instant::now());
        out.extend(messages(v));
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
    for(const op of [()=>s.cssRules.length,()=>s.insertRule("a{}"),()=>s.deleteRule(0)]){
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
    "imp 2 0 undefined",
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
        assert_eq!(messages(&mut v), ["i { color:blue }"]);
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
fn replacement_text_of_removed_links_is_dropped_and_bounded() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond("https://a.test/same.css", 200, &[CSS], b"p{color:red}");
        let mut v = page("<p>page", &mock);
        assert!(v.evaluate_script(BIG_EDIT));
        // Remove and repeat: each removed link's text is dropped, so the loop never runs into
        // the page cap (4 MiB, about 16 such edits).
        // One script per edit: each has its own time budget.
        for _ in 0..40 {
            assert!(v.evaluate_script("edit(true)"));
        }
        let lines = messages(&mut v);
        assert_eq!(lines.len(), 40);
        assert!(lines.iter().all(|l| l == "ok"), "{lines:?}");
        // A removed link's sheet takes no more mutations.
        assert!(v.evaluate_script(
            r#"const gone=edit(true);
            try{gone.insertRule("a{}",0);console.log("ok")}catch(e){console.log(e.name)}"#
        ));
        assert_eq!(messages(&mut v), ["ok", "SecurityError"]);
        // Links that stay connected keep their text, up to the page cap.
        for _ in 0..20 {
            assert!(v.evaluate_script("edit(false)"));
        }
        let lines = messages(&mut v);
        let ok = lines.iter().filter(|l| *l == "ok").count();
        assert!((14..20).contains(&ok), "{lines:?}");
        assert!(
            lines[ok..].iter().all(|l| l == "SecurityError"),
            "{lines:?}"
        );
    })
}
