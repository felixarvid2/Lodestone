//! Classic script loading through the page, its real worker pool and an
//! in-memory transport. Control responses explicitly instead of assuming
//! that a parser task finishes before or after a network task.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{
    AllowAll, CancelToken, CredentialsMode, Destination, Engine, EngineConfig, FetchError,
    FetchRequest, FetchResponse, Fetcher, RequestMode, ResourceDecision, ResourcePolicy,
    ResourceRequest, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/dir/page";
const SOURCE: &str = "https://a.test/dir/code";
const CDN: &str = "https://b.test/cdn";
const JS: (&str, &str) = ("Content-Type", "text/javascript; charset=utf-8");
const CORS: (&str, &str) = ("Access-Control-Allow-Origin", "https://a.test");
const HASH: &str = "sha256-z45zR03J8fjhB+XZI75tfFNuEulXqY6Qn0ZMYwFwVws=";
const HASH384: &str = "sha384-us70yumzLF2TpSodT8MxNxbLn5LCPNNUhaDDHTqXZZcBW+y9KnFu0zoe9CWl0mvS";
const HASH512: &str = "sha512-L0f2kfE/U38inYgrrMqCfObR7DjTWHnnjQImXpfCC/D+Y+M7PRr/Gyb4i6XbttDPi0G1Es1FDvk8+qSZ3n/2Mg==";

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn view(fetcher: Arc<dyn Fetcher>, policy: Option<Arc<dyn ResourcePolicy>>) -> View {
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = e.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher),
            policy,
        },
    );
    v.load_url(PAGE);
    v
}

fn setup(html: &str, csp: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        PAGE,
        200,
        &[
            ("Content-Type", "text/html"),
            ("Content-Security-Policy", csp),
        ],
        html.as_bytes(),
    )
    .respond(SOURCE, 200, &[JS], b"console.log('ok')")
    .respond(CDN, 200, &[JS], b"console.log('cdn')");
    mock
}

fn settle(v: &mut View) -> Vec<ViewEvent> {
    let deadline = Instant::now() + Duration::from_secs(8);
    while v.pending_subresources() > 0 {
        assert!(Instant::now() < deadline, "script still pending");
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(1));
    }
    v.drain_events()
}

fn lines(events: &[ViewEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.as_str()),
            ViewEvent::ScriptError { message } => panic!("unexpected script error: {message}"),
            ViewEvent::LoadFailed { error, .. } => panic!("unexpected load error: {error:?}"),
            _ => None,
        })
        .collect()
}

fn check(mock: Arc<MockFetcher>, expected: &[&str]) {
    let mut v = view(mock, None);
    let events = settle(&mut v);
    assert_eq!(lines(&events), expected, "{events:?}");
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, ViewEvent::LoadFinished { .. }))
            .count(),
        1
    );
}

#[test]
fn blocking_script_sees_the_partial_tree_and_runs_before_the_next_script() {
    big_stack(|| {
        let mock = setup(
            r#"<base href="/scripts/"><script src="first#x" onload="console.log('loaded')">console.log('wrong')</script>
        <p id=later></p><script>console.log(flag,!!document.getElementById("later"))</script>"#,
            "",
        );
        mock.respond(
            "https://a.test/scripts/first",
            200,
            &[JS],
            b"var flag='ok'; console.log(document.getElementById('later')===null)",
        );
        check(mock.clone(), &["true", "loaded", "ok true"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].destination, Destination::Script);
        assert_eq!(calls[1].mode, RequestMode::NoCors);
        assert_eq!(calls[1].credentials, CredentialsMode::Include);
        assert_eq!(calls[1].url.as_str(), "https://a.test/scripts/first");
    });
}

#[test]
fn defer_runs_in_order_after_parse_before_dom_content_loaded_and_load() {
    big_stack(|| {
        let mock = setup(
            r#"<script defer src=code></script><script defer src=second></script>
        <script defer>console.log('inline');document.addEventListener('DOMContentLoaded',()=>console.log('dom'));
        window.addEventListener('load',()=>console.log('load'))</script><div id=later></div>"#,
            "",
        );
        mock.respond(
            SOURCE,
            200,
            &[JS],
            b"console.log(!!document.getElementById('later'));var flag='first'",
        )
        .respond(
            "https://a.test/dir/second",
            200,
            &[JS],
            b"console.log(flag,'second')",
        );
        check(mock, &["inline", "true", "first second", "dom", "load"]);
    });
}

struct Slow {
    mock: Arc<MockFetcher>,
    release: AtomicBool,
    entered: AtomicBool,
    cancelled: AtomicBool,
}
impl Slow {
    fn new(html: &str) -> Arc<Self> {
        Arc::new(Self {
            mock: setup(html, ""),
            release: AtomicBool::new(false),
            entered: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
        })
    }
}
impl Fetcher for Slow {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.url.as_str() == SOURCE {
            self.entered.store(true, Ordering::SeqCst);
            let start = Instant::now();
            while !self.release.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(8) {
                if cancel.is_cancelled() {
                    self.cancelled.store(true, Ordering::SeqCst);
                    return Err(FetchError::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.mock.fetch(req, cancel)
    }
}
fn until(flag: &AtomicBool) {
    let start = Instant::now();
    while !flag.load(Ordering::SeqCst) {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn slow_async_wins_over_defer_and_holds_only_load() {
    big_stack(|| {
        let slow = Slow::new(
            r#"<script async defer src=code onload="console.log('element')"></script>
        <script>console.log('inline');document.addEventListener('DOMContentLoaded',()=>console.log('dom'));
        window.addEventListener('load',()=>console.log('window'))</script>"#,
        );
        let mut v = view(slow.clone(), None);
        until(&slow.entered);
        assert_eq!(v.pending_subresources(), 1);
        let early = v.drain_events();
        assert_eq!(lines(&early), ["inline", "dom"]);
        assert!(
            !early
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        );
        slow.release.store(true, Ordering::SeqCst);
        let later = settle(&mut v);
        assert_eq!(lines(&later), ["ok", "element", "window"]);
        assert_eq!(
            later
                .iter()
                .filter(|e| matches!(e, ViewEvent::LoadFinished { .. }))
                .count(),
            1
        );
        v.pump(Instant::now());
        assert!(lines(&v.drain_events()).is_empty());
    });
}

#[test]
fn stop_unpins_and_cancels_an_async_only_document() {
    big_stack(|| {
        let slow = Slow::new("<script async src=code></script>");
        let mut v = view(slow.clone(), None);
        until(&slow.entered);
        v.stop();
        until(&slow.cancelled);
        assert_eq!(v.pending_subresources(), 0);
        v.pump(Instant::now());
        let events = v.drain_events();
        assert!(lines(&events).is_empty());
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        );
    });
}

#[test]
fn async_only_document_gets_a_realm_when_the_response_arrives() {
    big_stack(|| {
        let slow = Slow::new("<script async src=code></script>");
        let mut v = view(slow.clone(), None);
        until(&slow.entered);
        assert_eq!(v.pending_subresources(), 1);
        slow.release.store(true, Ordering::SeqCst);
        assert_eq!(lines(&settle(&mut v)), ["ok"]);
    });
}

#[test]
fn dynamic_scripts_are_one_shot_and_fragments_stay_inert() {
    big_stack(|| {
        let mock = setup(
            r#"<body><div id=x></div><script>
            let s=document.createElement("SCRIPT");
            s.src="code";console.log(s instanceof HTMLScriptElement,s.async,s.src);
            s.onload=()=>console.log("done");
            document.body.appendChild(s); document.getElementById("x").appendChild(s);
            let i=document.createElement("script"); i.text="console.log('inline')";
            document.body.appendChild(i);
            let div=document.createElement('div');
            div.innerHTML="<script src=code><\/script>";
            document.body.appendChild(div);
            let parsed=new DOMParser().parseFromString("<script src=code><\/script>","text/html");
            console.log("end");
        </script>"#,
            "",
        );
        check(
            mock.clone(),
            &[
                "true true https://a.test/dir/code",
                "inline",
                "end",
                "ok",
                "done",
            ],
        );
        assert_eq!(mock.calls().len(), 2);
    });
}

#[test]
fn dynamic_async_false_keeps_insertion_order() {
    big_stack(|| {
        let slow = Slow::new(
            r#"<body><script>
          for (let src of ['code','https://b.test/cdn']) {
            let s=document.createElement("script"); s.async=false; s.src=src; document.body.appendChild(s);
          }
        </script>"#,
        );
        let mut v = view(slow.clone(), None);
        until(&slow.entered);
        v.pump(Instant::now());
        assert_eq!(v.pending_subresources(), 2);
        slow.release.store(true, Ordering::SeqCst);
        assert_eq!(lines(&settle(&mut v)), ["ok", "cdn"]);
    });
}

#[test]
fn csp_checks_self_hosts_fallback_and_each_redirect_before_fetching() {
    big_stack(|| {
        for (csp, expected) in [
            ("default-src 'none'; script-src 'self'", vec!["ok"]),
            ("script-src https://b.test", vec!["cdn"]),
            ("script-src 'none'; script-src-elem 'self'", vec!["ok"]),
            ("default-src 'none'", vec![]),
            ("script-src 'self' https://b.test", vec!["ok", "cdn", "cdn"]),
            ("script-src 'self', script-src https://b.test", vec![]),
        ] {
            let mock = setup(
                "<script src=code></script><script src='https://b.test/cdn'></script><script src=jump></script>",
                csp,
            );
            mock.respond("https://a.test/dir/jump", 302, &[("Location", CDN)], b"");
            let mut v = view(mock.clone(), None);
            let e = settle(&mut v);
            assert_eq!(lines(&e), expected, "{csp}");
            assert_eq!(
                mock.calls()
                    .iter()
                    .filter(|r| r.url.as_str() == CDN)
                    .count(),
                expected.iter().filter(|s| **s == "cdn").count()
            );
            assert_eq!(
                e.iter()
                    .filter(|e| matches!(
                        e,
                        ViewEvent::ResourceBlocked {
                            destination: Destination::Script,
                            ..
                        }
                    ))
                    .count(),
                3 - expected.len(),
                "{csp}"
            );
        }
    });
}

struct NoRedirect;
impl ResourcePolicy for NoRedirect {
    fn resource_request(&self, req: &ResourceRequest) -> ResourceDecision {
        if req.destination == Destination::Script && req.redirected {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

#[test]
fn embedder_can_deny_scripts_on_redirect() {
    big_stack(|| {
        let mock = setup(
            r#"<script src=code onerror="console.log('blocked')"></script>"#,
            "",
        );
        mock.respond(SOURCE, 302, &[("Location", CDN)], b"");
        let mut v = view(mock.clone(), Some(Arc::new(NoRedirect)));
        let events = settle(&mut v);
        assert!(events.iter().any(|e| matches!(e, ViewEvent::ResourceBlocked{url, destination:Destination::Script,..} if url.as_str()==CDN)));
        assert_eq!(lines(&events), ["blocked"]);
        assert_eq!(mock.calls().len(), 2);
    });
}

#[test]
fn nonce_is_case_sensitive_for_both_inline_and_external_sources() {
    big_stack(|| {
        let mock = setup(
            r#"<script nonce="ABC123">console.log("wrong")</script>
        <script nonce="abc123">console.log("right")</script><script>console.log("wrong")</script>
        <script nonce=ABC123 src=code></script><script nonce=abc123 src=code></script>"#,
            "script-src 'unsafe-inline' 'nonce-abc123'",
        );
        check(mock.clone(), &["right", "ok"]);
        assert_eq!(mock.calls().len(), 2);
    });
}

#[test]
fn hash_grant_requires_exact_inline_bytes_and_all_external_hashes() {
    big_stack(|| {
        for hash in [HASH, HASH384, HASH512] {
            let other = if hash == HASH { HASH384 } else { HASH };
            let mock = setup(
                &format!(
                    r#"<script>console.log('ok')</script>
                <script> console.log('ok')</script>
                <script src=code></script><script src=code integrity="{hash}"></script>
                <script src=code integrity="{hash} {other}"></script>"#
                ),
                &format!("script-src '{hash}' 'unsafe-inline'"),
            );
            check(mock.clone(), &["ok", "ok"]);
            assert_eq!(mock.calls().len(), 2);
        }
    });
}

#[test]
fn sri_uses_the_strongest_supported_algorithm_and_verifies_before_decoding() {
    big_stack(|| {
        let wrong512 = HASH512.replacen("L0", "A0", 1);
        let bom_hash = "sha256-N6/I+xRphpeILZ3tEoCfW1oIXIdW9PhZsF7W89vXxy0=";
        let mock = setup(
            &format!(
                r#"
            <script src=code integrity="{HASH} {wrong512}" onerror="console.log('strong')"></script>
            <script src=code integrity="{wrong512} {HASH512}"></script>
            <script src=bom integrity="{HASH}" onerror="console.log('bytes')"></script>
            <script src=bom integrity="{bom_hash}"></script>
            <script src=code integrity="sha256-invalid" onerror="console.log('invalid')"></script>"#
            ),
            "",
        );
        mock.respond(
            "https://a.test/dir/bom",
            200,
            &[JS],
            b"\xef\xbb\xbfconsole.log('ok')",
        );
        check(mock, &["strong", "ok", "bytes", "ok", "invalid"]);
    });
}

#[test]
fn cors_filters_errors_and_opaque_sri_never_executes() {
    big_stack(|| {
        let mock = setup(
            &format!(
                r#"<script src="{CDN}"></script>
            <script src="{CDN}" crossorigin=anonymous></script>
            <script src="{CDN}" crossorigin=use-credentials onerror="console.log('credential check')"></script>
            <script src="{CDN}" integrity="{HASH}" onerror="console.log('opaque')"></script>"#
            ),
            "",
        );
        mock.respond(CDN, 200, &[JS, CORS], b"throw new Error('test detail')");
        let mut v = view(mock.clone(), None);
        let events = settle(&mut v);
        let errors: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                ViewEvent::ScriptError { message } => Some(message.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(errors.len(), 2, "{events:?}");
        assert_eq!(errors[0], "Script error.");
        assert!(errors[1].contains("test detail"));
        assert!(
            events
                .iter()
                .any(|e| matches!(e,ViewEvent::Console{message,..} if message=="credential check"))
        );
        // The scripts are requested together, so in no particular order.
        let calls = mock.calls();
        let count = |mode, credentials| {
            let same = |c: &&FetchRequest| {
                c.url.as_str() == CDN && c.mode == mode && c.credentials == credentials
            };
            calls.iter().filter(same).count()
        };
        assert_eq!(calls.len(), 5);
        assert_eq!(count(RequestMode::NoCors, CredentialsMode::Include), 2);
        assert_eq!(count(RequestMode::Cors, CredentialsMode::SameOrigin), 1);
        assert_eq!(count(RequestMode::Cors, CredentialsMode::Include), 1);
        mock.respond(CDN, 200, &[JS, CORS], b"console.log('ok')");
        mock.respond(
            PAGE,
            200,
            &[("Content-Type", "text/html")],
            format!(
                r#"
            <script src="{CDN}" integrity="{HASH}" onerror="console.log('opaque')"></script>
            <script src="{CDN}" crossorigin integrity="{HASH}"></script>"#
            )
            .as_bytes(),
        );
        check(mock, &["opaque", "ok"]);
    });
}

#[test]
fn dynamic_scripts_from_timers_use_the_same_csp_and_sri() {
    big_stack(|| {
        let mock = setup(
            &format!(
                r#"<body><script nonce=abc>
        setTimeout(()=>{{
          for (let [src,integrity] of [['{CDN}', ''],['code','{HASH384}'],['bad','{HASH}']]) {{
              let s=document.createElement('script'); s.async=false;
              s.integrity=integrity; s.src=src; s.onerror=()=>console.log('blocked',src);
              document.body.appendChild(s);
          }}
        }},0);
        </script>"#
            ),
            "script-src 'nonce-abc' 'self'",
        );
        mock.respond("https://a.test/dir/bad", 200, &[JS], b"console.log('bad')");
        let mut v = view(mock.clone(), None);
        v.pump(Instant::now());
        let events = settle(&mut v);
        assert_eq!(
            lines(&events),
            ["blocked https://b.test/cdn", "ok", "blocked bad"]
        );
        assert!(!mock.calls().iter().any(|r| r.url.as_str() == CDN));
    });
}

/// What a script with the nonce brings in, and what the parser and the page's markup do, under
/// `csp`: the names of what ran, and `no` before what was refused.
fn brought_in(csp: &str) -> String {
    let mock = setup(
        r##"<!DOCTYPE html><html><body><script nonce=n>
var ran = [];
function log(name) { ran.push(name); }
function add(name, src, text) {
    var s = document.createElement("script");
    s.onerror = function () { log("no " + name); };
    if (src) s.src = src; else s.textContent = text;
    document.body.append(s);
}
add("inserted", "inserted.js");
add("data", "data:text/javascript,log('data')");
add("text", null, "log('text')");
document.write('<script src=written.js></' + 'script><script>log("written text")</' + 'script>');
document.body.insertAdjacentHTML("beforeend", "<b onclick=\"log('handler')\">x</b>");
document.querySelector("b").click();
addEventListener("load", function () { console.log(ran.sort().join()); });
</script><script src=parsed.js></script><script>log("parsed text")</script></body></html>"##,
        csp,
    );
    for name in ["inserted", "written", "parsed"] {
        let url = format!("https://a.test/dir/{name}.js");
        mock.respond(&url, 200, &[JS], format!("log('{name}')").as_bytes());
    }
    let events = settle(&mut view(mock, None));
    lines(&events).last().copied().unwrap_or("").to_owned()
}

#[test]
fn strict_dynamic_trusts_what_a_script_inserts_and_nothing_the_parser_finds() {
    big_stack(|| {
        for csp in [
            "script-src 'nonce-n' 'strict-dynamic'",
            // The other sources have no say then.
            "script-src 'nonce-n' 'strict-dynamic' 'self' 'unsafe-inline' https:",
            "default-src 'nonce-n' 'strict-dynamic'",
        ] {
            assert_eq!(brought_in(csp), "data,inserted,text", "{csp}");
        }
        assert_eq!(brought_in("script-src 'nonce-n'"), "no data,no inserted");
        // Every policy has to allow it.
        assert_eq!(
            brought_in("script-src 'nonce-n' 'strict-dynamic', script-src 'nonce-n' 'self'"),
            "inserted,no data"
        );
    });
}

#[test]
fn eval_and_function_follow_script_src_independently_of_element_and_handler_policy() {
    big_stack(|| {
        let html = r#"<body onload="console.log('handler')"><script>
            try { console.log(eval("6*7")) } catch (e) { console.log(e.name) }
            try { console.log(Function("return 99")()) } catch(e) {console.log(e.name)}
            try { console.log((0,eval)("7+7")) } catch(e) { console.log(e.name) }
            </script>"#;
        check(
            setup(html, "script-src 'unsafe-inline'"),
            &["EvalError", "EvalError", "EvalError", "handler"],
        );
        check(
            setup(html, "default-src 'none'; script-src-elem 'unsafe-inline'"),
            &["EvalError", "EvalError", "EvalError"],
        );
        check(
            setup(
                html,
                "script-src 'unsafe-eval' 'unsafe-inline'; script-src-attr 'none'",
            ),
            &["42", "99", "14"],
        );
    });
}

#[test]
fn lazily_installed_bindings_work_under_a_policy_without_unsafe_eval() {
    big_stack(|| {
        // Canvas and style sheets are installed on first use (lode_js::dom::lazy), by the host and
        // not through eval: a policy that blocks eval does not block them.
        // Give each first-use install its own ordinary script deadline on
        // the same page. Check that the policy is still active in each script.
        let html = r#"<style>p { color: red }</style><canvas width=2 height=2></canvas><script>
            try { eval("1") } catch (e) { console.log(e.name) }
            const g = document.querySelector('canvas').getContext('2d');
            g.fillRect(0, 0, 1, 1);
            const pixel = g.getImageData(0, 0, 1, 1).data[3], imageType = typeof ImageData;
            </script><script>
            try { eval("1") } catch (e) { console.log(e.name) }
            console.log(pixel, imageType, document.styleSheets.length,
                document.styleSheets[0].cssRules[0].selectorText);
            </script>"#;
        check(
            setup(html, "script-src 'unsafe-inline'"),
            &["EvalError", "EvalError", "255 function 1 p"],
        );
    });
}

#[test]
fn a_classic_script_is_read_from_a_data_url() {
    let long = "/".repeat(40_000);
    let html = format!(
        r#"<script id=a src="data:text/javascript;base64,Y29uc29sZS5sb2coImJhc2U2NCIp"></script>
        <script id=b src="DATA:text/javascript,console.log(document.currentScript.id)" onload="console.log('load')"></script>
        <script src="data:,console.log('no type')"></script>
        <script src="data:text/html,console.log('wrong')" onerror="console.log('html')"></script>
        <script src="data:text/javascript;charset=utf-8,console.log('%C3%A5'.length)"></script>
        <script src="data:text/javascript,console.log('wrong')" integrity="sha256-AAAA" onerror="console.log('integrity')"></script>
        <script src="data:text/javascript,/*{long}*/console.log(new Error().stack.length < 1000)"></script>
        <script defer src="data:text/javascript,console.log('deferred', document.readyState)"></script>
        <script>console.log('inline')</script>"#
    );
    big_stack(move || {
        check(
            setup(&html, ""),
            &[
                "base64",
                "b",
                "load",
                "no type",
                "html",
                "1",
                "integrity",
                "true",
                "inline",
                "deferred interactive",
            ],
        );
        let html = "<script src=\"data:text/javascript,console.log('data')\" \
            onerror=\"console.log('blocked')\"></script>";
        check(
            setup(html, "script-src 'self' 'unsafe-inline' *"),
            &["blocked"],
        );
        check(setup(html, "script-src 'unsafe-inline' data:"), &["data"]);
    });
}

#[test]
fn rejects_bad_status_mime_nosniff_oversize_and_non_network_sources() {
    big_stack(|| {
        let mock = setup(
            r#"<script src=missing onerror="console.log('missing')"></script>
            <script src=nosniff onerror="console.log('nosniff')"></script>
            <script src=html onerror="console.log('html')"></script>
            <script src=big onerror="console.log('big')"></script>
            <script src="ftp://a.test/x" onerror="console.log('ftp')"></script>
            <script src=code></script>"#,
            "",
        );
        mock.respond(
            "https://a.test/dir/missing",
            404,
            &[JS],
            b"console.log('wrong')",
        )
        .respond(
            "https://a.test/dir/nosniff",
            200,
            &[("X-Content-Type-Options", "nosniff")],
            b"console.log('wrong')",
        )
        .respond(
            "https://a.test/dir/html",
            200,
            &[("Content-Type", "text/html")],
            b"console.log('wrong')",
        )
        .respond(
            "https://a.test/dir/big",
            200,
            &[JS],
            &vec![b' '; (1 << 20) + 1],
        );
        check(
            mock.clone(),
            &[
                "missing",
                "nosniff",
                "html",
                // An oversize body says why in the console.
                "script not loaded: https://a.test/dir/big is over 1048576 bytes",
                "big",
                "ftp",
                "ok",
            ],
        );
        assert_eq!(mock.calls().len(), 6);
    });
}

/// The checkpoint that ends a script is part of its run (HTML "execute the script element").
#[test]
fn current_script_is_the_element_until_its_checkpoint_is_done() {
    big_stack(|| {
        let mock = setup(
            r#"<script>
          const show = name => console.log(name, document.currentScript && document.currentScript.id);
          const all = name => {
            show(name);
            queueMicrotask(() => { show(name + " job"); Promise.resolve().then(() => show(name + " next")) });
            setTimeout(() => show(name + " timer"));
          };
        </script>
        <script id=first>all("inline")</script>
        <script id=broken>queueMicrotask(() => show("syntax"));null.x</script>
        <script src=code defer id=ext onload="show('load')"></script>
        <script type=module>all("module")</script>
        <script id=outer>
          addEventListener("load", () => {
            const s = document.createElement("script");
            s.id = "inner"; s.textContent = "all('inner')";
            document.body.append(s);
            show("after inner");
          });
        </script>"#,
            "",
        );
        mock.respond(
            SOURCE,
            200,
            &[JS],
            br#"
            let cur=document.currentScript;
            console.log(cur.src,cur.noModule,cur.defer,cur.async);
            cur.remove();
            console.log(cur===document.currentScript);all("ext")"#,
        );
        let mut v = view(mock, None);
        let mut events = settle(&mut v);
        v.pump(Instant::now() + Duration::from_secs(1));
        events.extend(v.drain_events());
        events.retain(|e| !matches!(e, ViewEvent::ScriptError { .. }));
        // Timers run between the scripts, in an order the clock decides.
        let (mut timers, rest): (Vec<_>, Vec<_>) = lines(&events)
            .into_iter()
            .partition(|l| l.contains("timer"));
        timers.sort_unstable();
        assert_eq!(
            timers,
            [
                "ext timer null",
                "inline timer null",
                "inner timer null",
                "module timer null"
            ]
        );
        assert_eq!(
            rest,
            [
                "inline first",
                "inline job first",
                "inline next first",
                "syntax broken",
                "https://a.test/dir/code false true false",
                "true",
                "ext ext",
                "ext job ext",
                "ext next ext",
                "load null",
                "module null",
                "module job null",
                "module next null",
                "inner inner",
                "after inner null",
                "inner job null",
                "inner next null",
            ]
        );
    });
}

#[test]
fn script_start_is_one_shot_even_if_no_network_is_allowed() {
    big_stack(|| {
        let mock = setup(
            r#"<body><script nonce=abc>
            let s=document.createElement("script"); s.src="code";
            s.onerror=()=>console.log("error",s.async);
            document.body.appendChild(s);
            setTimeout(()=>{s.nonce='abc';document.body.appendChild(s)},0)
        </script>"#,
            "script-src 'nonce-abc'",
        );
        let mut v = view(mock.clone(), None);
        let first = settle(&mut v);
        assert_eq!(lines(&first), ["error true"]);
        v.pump(Instant::now());
        assert!(lines(&settle(&mut v)).is_empty());
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn a_nonce_does_not_authorize_string_compilation_or_handlers() {
    big_stack(|| {
        let mock = setup(
            r#"<head>
          <meta id=c http-equiv="Content-Security-Policy" content="script-src 'nonce-abc'">
          <script nonce=abc>document.getElementById('c').remove()</script>
          <script nonce=abc>try {Function('return 1')} catch(e) {console.log(e.name)}</script>
          <script src=code></script>
          </head><body onload="console.log('unsafe')">"#,
            "",
        );
        check(mock.clone(), &["EvalError"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn classic_imports_share_the_module_graph_and_enforce_cors() {
    big_stack(|| {
        let mock = setup(
            r#"
            <script type=module src=code></script>
            <script>
                import("./code").catch(e=>console.log(e.name));
                import("https://b.test/cdn").catch(e=>console.log(e.name));
                console.log("sync");
            </script>
            <script src=code></script>"#,
            "",
        );
        let events = settle(&mut view(mock.clone(), None));
        let mut output = lines(&events);
        assert_eq!(output.first(), Some(&"sync"));
        output.sort_unstable();
        assert_eq!(output, ["TypeError", "ok", "ok", "sync"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 4);
        assert!(
            calls
                .iter()
                .any(|c| c.url.as_str() == CDN && c.mode == RequestMode::Cors)
        );
        let modes: Vec<_> = calls[1..].iter().map(|c| c.mode).collect();
        assert!(modes.contains(&RequestMode::Cors) && modes.contains(&RequestMode::NoCors));
    });
}

#[test]
fn window_error_preserves_the_throw_and_honors_muted_scripts() {
    big_stack(|| {
        let mock = setup(
            &format!(
                r#"
            <script>
                var original = new Error('detail');
                window.addEventListener('error', e=>console.log(e instanceof ErrorEvent,e.isTrusted,e.cancelable,e.error===original));
                window.onerror=function(m,f,l,c,e) {{
                    if (e===null) console.log(m,f==='',l,c);
                    else console.log(m.includes('detail'),f,l>0,c>0,e===original);
                    return true;
                }};
            </script>
            <script src=code onload="console.log('load')"></script>
            <script src="{CDN}"></script>
        "#
            ),
            "",
        );
        mock.respond(SOURCE, 200, &[JS], b"throw original;");
        mock.respond(CDN, 200, &[JS], b"throw new Error('cross-origin details');");
        check(
            mock,
            &[
                "true true true true",
                "true https://a.test/dir/code true true true",
                "load",
                "true true true false",
                "Script error. true 0 0",
            ],
        );
    });
}

#[test]
fn synthetic_errors_and_script_reflection_use_the_correct_receiver() {
    big_stack(|| {
        let mock = setup(
            r#"<script>
            const s=document.createElement('script');
            console.log(s.async,s.crossOrigin);
            s.setAttribute('async',''); s.removeAttribute('async');
            s.crossOrigin='WRONG'; s.referrerPolicy='NO-REFERRER'; s.defer=true; s.noModule=true;
            s.text='text'; s.integrity='hash';
            console.log(s.async,s.crossOrigin,s.referrerPolicy,s.defer,s.noModule,s.textContent,s.getAttribute('integrity'));
            s.crossOrigin=null;s.referrerPolicy='wrong';
            console.log(s.crossOrigin,s.referrerPolicy==='');
            window.onerror=(m,f,l,c,v)=>{console.log(m,f,l,c,v);return true};
            console.log(dispatchEvent(new ErrorEvent('error',{message:'fake',filename:'file',lineno:2,colno:8,error:42,cancelable:true})));
            s.onerror=e=>console.log(e instanceof Event);
            s.dispatchEvent(new Event('error'));
        </script>"#,
            "",
        );
        check(
            mock,
            &[
                "true null",
                "false anonymous no-referrer true true text hash",
                "null true",
                "fake file 2 8 42",
                "false",
                "true",
            ],
        );
    });
}

#[test]
fn muted_timers_and_animation_frames_keep_the_loader_error_policy() {
    big_stack(|| {
        let mock = setup(
            &format!(
                r#"
            <script>
                window.onerror=(message,file,line,column,error)=>{{
                    console.log(message,file==='',line,column,error===null);
                    return true;
                }}
            </script>
            <script src="{CDN}"></script>"#
            ),
            "",
        );
        mock.respond(
            CDN,
            200,
            &[JS],
            br#"
            setTimeout(()=>{throw new Error('timer detail')},5);
            requestAnimationFrame(()=>{throw new Error('frame detail')});
        "#,
        );
        let mut v = view(mock, None);
        let mut events = settle(&mut v);
        let now = Instant::now();
        for n in 1..=4 {
            v.pump(now + Duration::from_millis(n * 30));
            events.extend(v.drain_events());
        }
        assert_eq!(
            lines(&events),
            ["Script error. true 0 0 true"; 2],
            "{events:?}"
        );
    });
}

#[test]
fn listener_errors_keep_the_muted_flag_of_the_script_that_added_them() {
    big_stack(|| {
        let mock = setup(
            &format!(
                r#"
            <script>
                var thrown = null;
                window.addEventListener('error', e => console.log(
                    'event', e.message.includes('detail') ? 'detail' : e.message, e.filename,
                    e.lineno > 0, e.colno > 0, e.error === null ? 'null' : e.error === thrown));
                window.onerror = function (m, f, l, c, e) {{
                    console.log('onerror', m.includes('detail') ? 'detail' : m, f,
                        e === null ? 'null' : e === thrown);
                    return true;
                }};
            </script>
            <script src="{CDN}"></script>
            <script src=code></script>
            <script>
                console.log('dispatch');
                dispatchEvent(new Event('ping'));
            </script>
        "#
            ),
            "",
        );
        let listener = br#"
            addEventListener('load', function () { thrown = new Error('detail'); throw thrown; });
            addEventListener('ping', function () { thrown = new Error('detail'); throw thrown; });
            addEventListener('load', function () { console.log('next listener'); });
        "#;
        mock.respond(CDN, 200, &[JS], listener);
        mock.respond(SOURCE, 200, &[JS], listener);
        check(
            mock,
            &[
                "dispatch",
                "event Script error.  false false null",
                "onerror Script error.  null",
                "event detail https://a.test/dir/code true true true",
                "onerror detail https://a.test/dir/code true",
                "event Script error.  false false null",
                "onerror Script error.  null",
                "next listener",
                "event detail https://a.test/dir/code true true true",
                "onerror detail https://a.test/dir/code true",
                "next listener",
            ],
        );
    });
}

#[test]
fn a_throwing_error_handler_does_not_recurse_and_dispatch_goes_on() {
    big_stack(|| {
        let mock = setup(
            r#"
            <script>
                var calls = 0;
                window.onerror = function () { calls++; throw new Error('handler'); };
                addEventListener('ping', function () { throw new Error('first'); });
                addEventListener('ping', function () { console.log('second', calls); });
                dispatchEvent(new Event('ping'));
                console.log('calls', calls);
            </script>
        "#,
            "",
        );
        let mut v = view(mock, None);
        let events = settle(&mut v);
        let console: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                ViewEvent::Console { message, .. } => Some(message.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(console, ["second 1", "calls 1"], "{events:?}");
        let errors: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                ViewEvent::ScriptError { message } => Some(message.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(errors.len(), 2, "{events:?}");
        assert!(errors.iter().any(|m| m.contains("handler")), "{errors:?}");
        assert!(errors.iter().any(|m| m.contains("first")), "{errors:?}");
    });
}

#[test]
fn a_cross_origin_reaction_drained_by_a_page_script_registers_a_muted_listener() {
    big_stack(|| {
        let mock = setup(
            &format!(
                r#"
            <script>
                var thrown = null, resolveIt;
                var p = new Promise(function (r) {{ resolveIt = r; }});
                window.onerror = function (m, f, l, c, e) {{
                    console.log('onerror', m.includes('secret') ? 'secret' : m, f, l, c,
                        e === null ? 'null' : 'value');
                    return true;
                }};
            </script>
            <script src="{CDN}"></script>
            <script>
                resolveIt();
            </script>
            <script>
                dispatchEvent(new Event('later'));
            </script>
        "#
            ),
            "",
        );
        mock.respond(
            CDN,
            200,
            &[JS],
            br#"
            p.then(function () {
                addEventListener('later', function () { thrown = new Error('secret'); throw thrown; });
            });
        "#,
        );
        check(mock, &["onerror Script error.  0 0 null"]);
    });
}

#[test]
fn checkpoint_errors_of_cross_origin_callbacks_are_muted_for_the_page() {
    big_stack(|| {
        let mock = setup(
            &format!(
                r#"
            <script>
                window.onerror = function (m, f, l, c, e) {{
                    console.log('onerror', m.includes('SECRET') ? 'secret' : m, f, l, c,
                        e === null ? 'null' : 'value');
                    return true;
                }};
            </script>
            <script src="{CDN}"></script>
            <script>
                dispatchEvent(new Event('q'));
            </script>
        "#
            ),
            "",
        );
        mock.respond(
            CDN,
            200,
            &[JS],
            br#"
            addEventListener('q', function () {
                queueMicrotask(function () { throw new Error('SECRET-MT'); });
            });
        "#,
        );
        check(mock, &["onerror Script error.  0 0 null"]);
    });
}

#[test]
fn custom_element_reactions_of_a_cross_origin_definition_do_not_reach_the_page() {
    // The parser inserts an element a no-CORS script defined; its reactions run before the next
    // page script. What they throw goes to the host only: it is not the page script's own error,
    // the page's `onerror` never sees it, and the page script still runs.
    big_stack(|| {
        let mock = setup(
            &format!(
                r#"
            <script>
                window.onerror = function (m, f, l, c, e) {{
                    console.log('onerror', m.includes('SECRET') ? 'secret' : m, f, l, c,
                        e === null ? 'null' : 'value');
                    return true;
                }};
            </script>
            <script src="{CDN}"></script>
            <x-secret></x-secret>
            <script>
                console.log('page ran');
            </script>
        "#
            ),
            "",
        );
        mock.respond(
            CDN,
            200,
            &[JS],
            br#"
            customElements.define('x-secret', class extends HTMLElement {
                connectedCallback() { throw new Error('SECRET-CE'); }
            });
        "#,
        );
        let events = settle(&mut view(mock, None));
        // The host sees where it was thrown too, but not in which file.
        let [error, ran] = lines(&events)[..] else {
            panic!("{events:?}")
        };
        let thrown = "Error: SECRET-CE\n    at connectedCallback (cross-origin script)\n";
        assert!(error.starts_with(thrown) && !error.contains(CDN), "{error}");
        assert_eq!(ran, "page ran");
    });
}

#[test]
fn performance_handler_replacement_uses_the_assigning_scripts_error_policy() {
    big_stack(|| {
        let mock = setup(
            &format!(
                r#"
            <script>
                window.onerror=(message,file,line,col,error)=>{{
                    console.log(message.includes("detail")?"detail":message,
                        file||"-",error===null);
                    return true;
                }};
                performance.onresourcetimingbufferfull=()=>console.log("first");
                performance.addEventListener("resourcetimingbufferfull",()=>console.log("next"));
            </script>
            <script src="{CDN}"></script>
            <script>performance.dispatchEvent(new Event("resourcetimingbufferfull"))</script>
            <script src=code></script>
            <script>performance.dispatchEvent(new Event("resourcetimingbufferfull"))</script>
        "#
            ),
            "",
        );
        let handler = br#"performance.onresourcetimingbufferfull=()=>{throw Error("detail")}"#;
        mock.respond(CDN, 200, &[JS], handler);
        mock.respond(SOURCE, 200, &[JS], handler);
        check(
            mock,
            &[
                "Script error. - true",
                "next",
                "detail https://a.test/dir/code false",
                "next",
            ],
        );
    });
}

#[test]
fn stacks_show_the_urls_of_page_scripts_and_nothing_of_cross_origin_ones() {
    big_stack(|| {
        // An inline script, a same-origin one, one with CORS, and three muted ones: a
        // cross-origin one, a same-origin URL that redirects cross-origin, and a cross-origin
        // URL that redirects back to the page's origin. The muted ones run the same text.
        let mock = setup(
            &format!(
                r#"<script>window.inline = function () {{ return new Error().stack; }};</script>
            <script src=code></script>
            <script src="{CDN}?cors" crossorigin=anonymous></script>
            <script src="{CDN}"></script>
            <script src=jump></script>
            <script src="https://b.test/back"></script>
            <script>
              console.log(inline());
              console.log(own());
              console.log(shared());
              var muted = [cdn, jumped, back].map(function (f) {{ return f(); }});
              console.log(muted[0]);
              console.log(muted[0] === muted[1] && muted[1] === muted[2]);
            </script>"#
            ),
            "",
        );
        let muted =
            |name: &str| format!("window.{name} = function () {{ return new Error().stack; }};");
        mock.respond(SOURCE, 200, &[JS], muted("own").as_bytes());
        mock.respond(
            &format!("{CDN}?cors"),
            200,
            &[JS, CORS],
            muted("shared").as_bytes(),
        );
        mock.respond(CDN, 200, &[JS], muted("cdn").as_bytes());
        mock.respond(
            "https://a.test/dir/jump",
            302,
            &[("Location", "https://b.test/elsewhere.js")],
            b"",
        );
        mock.respond(
            "https://b.test/elsewhere.js",
            200,
            &[JS],
            muted("jumped").as_bytes(),
        );
        mock.respond(
            "https://b.test/back",
            302,
            &[("Location", "https://a.test/dir/back.js")],
            b"",
        );
        mock.respond(
            "https://a.test/dir/back.js",
            200,
            &[JS],
            muted("back").as_bytes(),
        );
        let mut v = view(mock, None);
        let events = settle(&mut v);
        let got = lines(&events);
        assert_eq!(got.len(), 5, "{got:?}");
        // Inline scripts show the document's URL, with lines and columns in the document.
        assert_eq!(
            got[0],
            format!("Error\n    at <anonymous> ({PAGE}:1:55)\n    at <eval> ({PAGE}:8:33)\n")
        );
        assert_eq!(
            got[1],
            format!("Error\n    at <anonymous> ({SOURCE}:1:44)\n    at <eval> ({PAGE}:9:30)\n")
        );
        assert_eq!(
            got[2],
            format!("Error\n    at <anonymous> ({CDN}?cors:1:47)\n    at <eval> ({PAGE}:10:33)\n")
        );
        // The muted frame shows no URL and no position, and is the same for all three.
        assert_eq!(
            got[3],
            format!(
                "Error\n    at <anonymous> (cross-origin script)\n    \
                 at <anonymous> ({PAGE}:11:74)\n    at map (native)\n    \
                 at <eval> ({PAGE}:11:50)\n"
            )
        );
        assert_eq!(got[4], "true");
        // Neither the URLs the page asked for nor where the redirects went.
        for line in &got {
            for hidden in [
                "b.test/cdn:",
                "b.test/cdn)",
                "jump",
                "elsewhere",
                "back",
                "lodestone:",
            ] {
                assert!(!line.contains(hidden), "{hidden} in {line}");
            }
        }
    });
}

#[test]
fn inline_script_positions_count_from_the_document_source() {
    big_stack(|| {
        // Positions in an inline script are lines and columns of the document (the first line
        // starts after `<script>`): in `stack`, `ErrorEvent` and a policy report. Columns count
        // characters, not bytes. A script another script inserts counts
        // from its own start, as in browsers, and a cross-origin script shows no position at all.
        let mock = setup(
            concat!(
                "<!doctype html>\r\n",
                "<p>\u{e9}</p><script>onerror = function (m, f, l, c) {\n",
                "  console.log('error', m.includes('late'), f, l, c); return true; };\n",
                "document.addEventListener('securitypolicyviolation',\n",
                "  e => console.log('csp', e.lineNumber, e.columnNumber));</script>\n",
                "<b>\u{e9}</b> <script>console.log(new Error().stack)</script>\n",
                "<script>\n",
                "  try { eval('1') } catch (e) { console.log(e.name) }\n",
                "  throw new Error('late');\n",
                "</script>\n",
                "<script>var s = document.createElement('script');\n",
                "  s.textContent = 'var k = new Error().stack.split(`\\\\n`);console.log(k[1], k.at(-2))';\n",
                "  document.body.appendChild(s);</script>\n",
                "<script src=\"https://b.test/cdn\"></script>\n",
            ),
            "script-src 'unsafe-inline' https://b.test",
        );
        mock.respond(
            CDN,
            200,
            &[JS],
            b"\n\n  console.log(new Error().stack); throw 1;",
        );
        let mut v = view(mock, None);
        let mut events = settle(&mut v);
        // Policy reports are delivered in a later task.
        let deadline = Instant::now() + Duration::from_secs(8);
        while !lines(&events).iter().any(|l| l.starts_with("csp")) {
            assert!(Instant::now() < deadline, "no report: {events:?}");
            v.pump(Instant::now());
            events.extend(v.drain_events());
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            lines(&events),
            [
                format!("Error\n    at <eval> ({PAGE}:6:39)\n"),
                "EvalError".to_owned(),
                format!("error true {PAGE} 9 18"),
                // The insertion, too, is on the stack.
                format!("    at <eval> ({PAGE}:1:18)     at <eval> ({PAGE}:13:28)"),
                "Error\n    at <eval> (cross-origin script)\n".to_owned(),
                "error false  0 0".to_owned(),
                "csp 8 13".to_owned(),
            ],
        );
    });
}

#[test]
fn inline_module_positions_count_from_the_document_source() {
    big_stack(|| {
        // An inline module the parser inserts counts lines and columns from the document's
        // source like a classic script, in `stack`, `ErrorEvent` and a policy report; the
        // modules it imports and a module another script inserts count from their own start.
        let mock = setup(
            concat!(
                "<!doctype html>\r\n",
                "<script>onerror = function (m, f, l, c) {\n",
                "  console.log('error', m.includes('late'), f, l, c); return true; };\n",
                "document.addEventListener('securitypolicyviolation',\n",
                "  e => console.log('csp', e.lineNumber, e.columnNumber));</script>\n",
                "<b>\u{e9}</b> <script type=module>console.log(new Error().stack)</script>\n",
                "<script type=module>\n",
                "  import { top } from './dep.js'; console.log(top());\n",
                "  try { eval('1') } catch (e) { console.log(e.name) }\n",
                "  throw new Error('late');\n",
                "</script>\n",
                "<script type=module>var s = document.createElement('script');\n",
                "  s.type = 'module'; s.textContent = 'console.log(new Error().stack)';\n",
                "  document.body.appendChild(s);</script>\n",
            ),
            "script-src 'unsafe-inline' 'self'",
        );
        mock.respond(
            "https://a.test/dir/dep.js",
            200,
            &[JS],
            b"\n  export function top() { return new Error().stack.split('\\n')[1]; }",
        );
        let mut v = view(mock, None);
        let mut events = settle(&mut v);
        // Policy reports are delivered in a later task.
        let deadline = Instant::now() + Duration::from_secs(8);
        while lines(&events).len() < 6 {
            assert!(Instant::now() < deadline, "missing lines: {events:?}");
            v.pump(Instant::now());
            events.extend(v.drain_events());
            std::thread::sleep(Duration::from_millis(2));
        }
        let (reports, rest): (Vec<&str>, Vec<&str>) = lines(&events)
            .into_iter()
            .partition(|l| l.starts_with("csp"));
        assert_eq!(reports, ["csp 9 13"]);
        assert_eq!(
            rest,
            [
                format!("Error\n    at <anonymous> ({PAGE}:6:51)\n"),
                "    at top (https://a.test/dir/dep.js:2:43)".to_owned(),
                "EvalError".to_owned(),
                format!("error true {PAGE} 10 18"),
                format!("Error\n    at <anonymous> ({PAGE}:1:22)\n"),
            ],
        );
    });
}

#[test]
fn inline_modules_under_another_base_url_count_from_their_own_start() {
    big_stack(|| {
        // An inline module's code is reported under the document's base URL: with a `<base>`
        // that is not the document's URL, the document's lines would name the wrong file.
        let mock = setup(
            concat!(
                "<!doctype html>\n",
                "<base href=\"https://a.test/other/\">\n",
                "<script type=module>console.log(new Error().stack)</script>\n",
            ),
            "script-src 'unsafe-inline'",
        );
        let mut v = view(mock, None);
        let events = settle(&mut v);
        assert_eq!(
            lines(&events),
            ["Error\n    at <anonymous> (https://a.test/other/:1:22)\n"]
        );
    });
}

#[test]
fn handler_attributes_count_positions_from_the_document_source() {
    big_stack(|| {
        // A parsed `on*` attribute counts lines and columns from the document's source in
        // `stack`, `ErrorEvent` and a policy report, under the document's URL; markup inserted by
        // script counts from the value's own start, and an attribute a cross-origin script
        // first saw shows nothing.
        let mock = setup(
            concat!(
                "<!doctype html>\r\n",
                "<script>onerror = function (m, f, l, c) {\n",
                "  console.log('error', m.includes('late'), f, l, c); return true; };\n",
                "document.addEventListener('securitypolicyviolation',\n",
                "  e => console.log('csp', e.lineNumber, e.columnNumber));</script>\n",
                "<b>\u{e9}</b> <button id=a onclick=\"console.log(new Error().stack.split('\\n')[1])\"></button>\n",
                "<button id=b onclick=\"\n",
                "  try { eval('1') } catch (e) { console.log(e.name) }\n",
                "  throw new Error('late')\"></button>\n",
                "<button id=c onclick=\"console.log(new Error().stack.split('\\n')[1])\"></button>\n",
                "<script>document.getElementById('a').click(); document.getElementById('b').click();\n",
                "  document.body.insertAdjacentHTML('beforeend',\n",
                "    '<button id=d onclick=\"console.log(new Error().stack.split(&quot;\\\\n&quot;)[1])\"></button>');\n",
                "  document.getElementById('d').click()</script>\n",
                "<script src=\"https://b.test/cdn\"></script>\n",
            ),
            "script-src 'unsafe-inline' https://b.test",
        );
        mock.respond(CDN, 200, &[JS], b"document.getElementById('c').click();");
        let mut v = view(mock, None);
        let mut events = settle(&mut v);
        // Policy reports are delivered in a later task.
        let deadline = Instant::now() + Duration::from_secs(8);
        while !lines(&events).iter().any(|l| l.starts_with("csp")) {
            assert!(Instant::now() < deadline, "no report: {events:?}");
            v.pump(Instant::now());
            events.extend(v.drain_events());
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            lines(&events),
            [
                format!("    at anonymous ({PAGE}:6:53)"),
                "EvalError".to_owned(),
                format!("error true {PAGE} 9 18"),
                // `Function` code: positions inside its own text, the body on its third line.
                "    at anonymous (unknown at :3:22)".to_owned(),
                "    at anonymous (unknown at :3:22)".to_owned(),
                // As for the same text in an inline script.
                "csp 8 13".to_owned(),
            ],
        );
    });
}

/// `mk(text, attributes)` makes a script, `L(…)` logs.
const TOOLS: &str = r#"<body><div id=h></div><script nonce=n id=main>
  const L=(...a)=>console.log(a.join(" "));
  const mk=(t,a={})=>{const s=document.createElement("script");s.text=t;for(const k in a)s.setAttribute(k,a[k]);return s};"#;

#[test]
fn an_inserted_inline_script_runs_inside_the_insertion() {
    // The output is Chromium's.
    big_stack(|| {
        let page = format!(
            r#"{TOOLS}
          h.append(mk('L("one",document.currentScript.id)',{{id:"x"}}));L("after",document.currentScript.id);
          document.head.appendChild(mk("var glob=5")).parentNode.removeChild(document.head.lastChild);L("glob",glob);
          window.onerror=(m,f,l,c,e)=>{{L("onerror",m,l,!!e);return true}};
          h.append(mk('L("before");\nthrow new Error("boom")'));L("after throw");
          h.append(mk('h.append(mk("L(`inner`,document.currentScript.id)",{{id:"in"}}));L("outer",document.currentScript.id)',{{id:"out"}}));
          const f=document.createDocumentFragment();
          f.append(mk('L("f1");document.getElementById("f2").remove()'),mk('L("removed, not run")',{{id:"f2"}}),mk('L("f3")'));h.append(f);
          const e=document.createElement("script");h.append(e);L("empty");e.append('L("text later")');L("done");
          h.append(mk('L("json")',{{type:"application/json"}}));
          Promise.resolve().then(()=>L("microtask"));h.append(mk('L("sync")'));
          h.append(mk('L("clone")').cloneNode(true));
          const o=mk('L("once")');h.append(o);h.append(o);h.append(o.cloneNode(true));
          document.addEventListener("click",()=>{{h.append(mk('L("in listener")'));L("listener ends")}});h.click();
          L("end");</script>"#
        );
        check(
            setup(&page, ""),
            &[
                "one x",
                "after main",
                "glob 5",
                "before",
                "onerror Error: boom 2 true",
                "after throw",
                "inner in",
                "outer out",
                "f1",
                "f3",
                "empty",
                "text later",
                "done",
                "sync",
                "clone",
                "once",
                "in listener",
                "listener ends",
                "end",
                "microtask",
            ],
        );
    });
}

/// The scripts to fetch keep their order around the inline ones, which run at once.
#[test]
fn inserted_scripts_to_fetch_stay_in_order_around_inline_ones() {
    big_stack(|| {
        let page = format!(
            r#"{TOOLS}
          const at=n=>{{const s=document.createElement("script");s.async=false;s.src="data:text/javascript,console.log("+n+")";return s}};
          window.at=at;window.mk=mk;window.h=h;
          h.append(at(1));h.append(mk('L("a")',{{type:"text/plain"}}));h.append(at(2));
          h.append(mk('h.append(at(3));h.append(mk("console.log(`in`)"));h.append(at(4));console.log("out")'));
          const f=document.createDocumentFragment();f.append(at(5),mk('h.append(at(6))'),at(7));h.append(f);
          h.append(mk('console.log("last")'));L("end");</script>"#
        );
        check(
            setup(&page, ""),
            &[
                "in", "out", "last", "end", "1", "2", "3", "4", "5", "7", "6",
            ],
        );
    });
}

#[test]
fn an_inserted_inline_script_needs_what_every_script_needs() {
    big_stack(|| {
        let run = |body: &str, csp: &str| {
            let page = format!("{TOOLS}{body}</script>");
            let mut v = view(setup(&page, csp), None);
            let events = settle(&mut v);
            let lines: Vec<_> = lines(&events).iter().map(|s| s.to_string()).collect();
            let blocked = events
                .iter()
                .any(|e| matches!(e, ViewEvent::ResourceBlocked { .. }));
            (lines, blocked)
        };
        let two = r#"h.append(mk('L("without")'));h.append(mk('L("with")',{nonce:"n"}));L("end")"#;
        let (lines, blocked) = run(two, "script-src 'nonce-n'");
        assert_eq!(lines, ["with", "end"]);
        assert!(blocked, "the refusal is reported");
        // A policy that the script itself adds holds for the next one.
        let meta = r#"const m=document.createElement("meta");m.httpEquiv="Content-Security-Policy";
          m.content="script-src 'nonce-n'";h.append(mk('L("before")'));document.head.append(m);
          h.append(mk('L("without")'));h.append(mk('L("with")',{nonce:"n"}));L("end")"#;
        assert_eq!(run(meta, "").0, ["before", "with", "end"]);
        // Trusted Types: text that is no trusted value.
        let typed = r#"const s=document.createElement("script");
          s.append('L("untrusted")');h.append(s);L("end")"#;
        let page = format!(r#"<body><div id=h></div><script>const L=console.log;{typed}</script>"#);
        let mut v = view(setup(&page, "require-trusted-types-for 'script'"), None);
        assert_eq!(lines_of(&mut v), ["end"]);
        // Each script inserts the next: they all run, the deep ones after the turn.
        let deep = r#"window.n=0;window.go=()=>{if(++n<30)h.append(mk("go()"));};go();
          const at=n;addEventListener("load",()=>L(at,n))"#;
        assert_eq!(run(deep, "").0, ["9 30"]);
        // They count as any others.
        let endless = r#"window.go=()=>h.append(mk("go()"));go();"#;
        let mut v = view(setup(&format!("{TOOLS}{endless}</script>"), ""), None);
        let stopped = settle(&mut v).iter().any(|e| {
            matches!(e, ViewEvent::ScriptError { message } if message.contains("at most 1000 scripts"))
        });
        assert!(stopped);
    });
}

fn lines_of(v: &mut View) -> Vec<String> {
    let events = settle(v);
    lines(&events).iter().map(|s| s.to_string()).collect()
}
