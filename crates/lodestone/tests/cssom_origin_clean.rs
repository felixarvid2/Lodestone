//! CSSOM access to `<link>` sheets follows the core's origin-clean result of the sheet fetch
//! (final URL after redirects, `no-cors` or a passed CORS check). A sheet that is not clean, or
//! not loaded, throws `SecurityError` on `cssRules`, `insertRule` and `deleteRule`.

use std::sync::Arc;

use lode_net::MockFetcher;
use lodestone::{AllowAll, Engine, EngineConfig, View, ViewConfig, ViewEvent, ViewServices};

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
    v.load_url(PAGE);
    messages(&mut v);
    v
}

const PROBE: &str = r#"for(const id of ["same","cross","corsok","corsbad","redir","redircors","imp"]){
    const s=document.getElementById(id).sheet, out=[id];
    for(const op of [()=>s.cssRules.length,()=>s.insertRule("a{}"),()=>s.deleteRule(0)]){
        try{out.push(op())}catch(e){out.push(e.name)}
    }
    console.log(out.join(" "));
}"#;

#[test]
fn link_sheets_are_readable_only_when_origin_clean() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond("https://a.test/same.css", 200, &[CSS], b"p{color:red}i{color:blue}")
            .respond("https://b.test/x.css", 200, &[CSS], b"p{color:red}")
            .respond("https://b.test/ok.css", 200, &[CSS, ACAO], b"p{color:red}")
            .respond("https://b.test/bad.css", 200, &[CSS], b"p{color:red}")
            .respond(
                "https://a.test/redir.css",
                302,
                &[("Location", "https://b.test/x.css")],
                b"",
            )
            .respond(
                "https://a.test/redircors.css",
                302,
                &[("Location", "https://b.test/ok.css")],
                b"",
            )
            .respond(
                "https://a.test/imp.css",
                200,
                &[CSS],
                br#"@import url("https://b.test/x.css"); b{color:red}"#,
            );
        let mut v = page(
            r#"<link id=same rel=stylesheet href="/same.css">
            <link id=cross rel=stylesheet href="https://b.test/x.css">
            <link id=corsok rel=stylesheet crossorigin href="https://b.test/ok.css">
            <link id=corsbad rel=stylesheet crossorigin href="https://b.test/bad.css">
            <link id=redir rel=stylesheet href="/redir.css">
            <link id=redircors rel=stylesheet crossorigin href="/redircors.css">
            <link id=imp rel=stylesheet href="/imp.css">"#,
            &mock,
        );
        assert!(v.evaluate_script(PROBE));
        assert_eq!(
            messages(&mut v),
            [
                // Same-origin: readable; clean link sheets are read-only for now.
                "same 2 NotSupportedError NotSupportedError",
                // Cross-origin in `no-cors` mode: opaque.
                "cross SecurityError SecurityError SecurityError",
                // `crossorigin` and a passed CORS check: clean.
                "corsok 1 NotSupportedError NotSupportedError",
                // A failed CORS check fails the sheet: nothing to read.
                "corsbad SecurityError SecurityError SecurityError",
                // A same-origin URL redirected to another origin (no-cors): opaque.
                "redir SecurityError SecurityError SecurityError",
                // The same redirect in `cors` mode with a passed check: clean.
                "redircors 1 NotSupportedError NotSupportedError",
                // A clean sheet importing a cross-origin sheet stays readable; the import's
                // own sheet is never exposed.
                "imp 2 NotSupportedError NotSupportedError",
            ]
        );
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
