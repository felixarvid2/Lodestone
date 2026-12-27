//! Module scripts and import maps through the page, its worker pool and an in-memory transport.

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
    FetchRequest, FetchResponse, Fetcher, LoadMode, RequestMode, ScriptLimits, View, ViewConfig,
    ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/app/page";
const JS: (&str, &str) = ("Content-Type", "text/javascript");
const CORS: (&str, &str) = ("Access-Control-Allow-Origin", "https://a.test");
/// `sha256` of `console.log('ok')`.
const HASH: &str = "sha256-z45zR03J8fjhB+XZI75tfFNuEulXqY6Qn0ZMYwFwVws=";

pub(super) fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

pub(super) fn page(html: &str, csp: &str) -> Arc<MockFetcher> {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(
        PAGE,
        200,
        &[
            ("Content-Type", "text/html"),
            ("Content-Security-Policy", csp),
        ],
        html.as_bytes(),
    );
    mock
}

fn js(mock: &MockFetcher, path: &str, source: &str) {
    mock.respond(
        &format!("https://a.test{path}"),
        200,
        &[JS],
        source.as_bytes(),
    );
}

pub(super) fn run(mock: Arc<MockFetcher>) -> Vec<ViewEvent> {
    let mut v = start(mock);
    settle(&mut v)
}

pub(super) fn start(fetcher: Arc<dyn Fetcher>) -> View {
    start_in(LoadMode::Immediate, fetcher, ScriptLimits::default())
}

pub(super) fn start_in(
    mode: LoadMode,
    fetcher: Arc<dyn Fetcher>,
    script_limits: ScriptLimits,
) -> View {
    let e = Engine::new(EngineConfig {
        scripting: true,
        script_limits,
        ..Default::default()
    });
    let mut v: View = e.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(fetcher),
            policy: None,
        },
    );
    v.set_load_mode(mode);
    v.load_url(PAGE);
    v
}

pub(super) fn settle(v: &mut View) -> Vec<ViewEvent> {
    let deadline = Instant::now() + Duration::from_secs(8);
    while v.pending_subresources() > 0 {
        assert!(Instant::now() < deadline, "module still pending");
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(1));
    }
    v.drain_events()
}

pub(super) fn console(events: &[ViewEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.as_str()),
            _ => None,
        })
        .collect()
}

pub(super) fn errors(events: &[ViewEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ScriptError { message } => Some(message.as_str()),
            _ => None,
        })
        .collect()
}

fn blocked(events: &[ViewEvent]) -> usize {
    events
        .iter()
        .filter(|e| {
            matches!(
                e,
                ViewEvent::ResourceBlocked {
                    destination: Destination::Script,
                    ..
                }
            )
        })
        .count()
}

#[test]
fn modules_are_deferred_in_document_order_and_dependencies_run_first() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module src=main.js onload="console.log('load main')"></script>
            <script defer src=classic.js></script>
            <script type=module>import {b} from './b.js'; console.log('inline', b, document.getElementById('end') !== null)</script>
            <script>console.log('parse'); document.addEventListener('DOMContentLoaded', () => console.log('dcl'))</script>
            <script nomodule>console.log('nomodule')</script>
            <p id=end></p>"#,
            "",
        );
        js(
            &mock,
            "/app/main.js",
            "import {a} from './a.js'; console.log('main', a, document.currentScript)",
        );
        js(
            &mock,
            "/app/a.js",
            "import {b} from '/app/b.js'; console.log('a'); export const a = 'A' + b;",
        );
        js(
            &mock,
            "/app/b.js",
            "console.log('b'); export const b = 'B';",
        );
        js(&mock, "/app/classic.js", "console.log('classic')");
        let events = run(mock.clone());
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            [
                "parse",
                "b",
                "a",
                "main AB null",
                "load main",
                "classic",
                "inline B true",
                "dcl"
            ]
        );
        // Each module is fetched once, as a CORS request with same-origin credentials.
        let calls = mock.calls();
        let b: Vec<_> = calls
            .iter()
            .filter(|c| c.url.path() == "/app/b.js")
            .collect();
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].mode, RequestMode::Cors);
        assert_eq!(b[0].credentials, CredentialsMode::SameOrigin);
        assert_eq!(b[0].destination, Destination::Script);
    });
}

#[test]
fn async_and_inserted_modules_run_when_ready() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module async src=x.js></script>
            <script>
              const s = document.createElement('script');
              s.type = 'module';
              s.src = 'y.js';
              s.onload = () => console.log('y loaded');
              document.head.appendChild(s);
            </script>"#,
            "",
        );
        js(&mock, "/app/x.js", "console.log('x')");
        js(&mock, "/app/y.js", "console.log('y', import.meta.url)");
        let events = run(mock);
        let mut lines = console(&events);
        lines.sort_unstable();
        assert_eq!(lines, ["x", "y https://a.test/app/y.js", "y loaded"]);
    });
}

#[test]
fn cycles_link_and_each_module_runs_once() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module>import './p.js'; import './q.js';</script>"#,
            "",
        );
        // `q` runs first and sees `p`'s hoisted function, not its uninitialized `const`.
        js(
            &mock,
            "/app/p.js",
            "import {q} from './q.js'; export function p() {} export const c = 1; console.log('p', q)",
        );
        js(
            &mock,
            "/app/q.js",
            "import {p, c} from './p.js'; export const q = 2; console.log('q', typeof p); try { c } catch (e) { console.log(e.name) }",
        );
        let events = run(mock);
        assert_eq!(
            console(&events),
            ["q function", "ReferenceError", "p 2"],
            "{events:?}"
        );
    });
}

#[test]
fn a_failed_static_import_fails_the_graph_and_fires_error() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module src=root.js onerror="console.log('error')" onload="console.log('load')"></script>
            <script type=module onerror="console.log('inline error')">import './gone.js'; console.log('never')</script>"#,
            "",
        );
        js(
            &mock,
            "/app/root.js",
            "import './ok.js'; import './gone.js'; console.log('never')",
        );
        js(&mock, "/app/ok.js", "console.log('never either')");
        mock.respond("https://a.test/app/gone.js", 404, &[JS], b"");
        let events = run(mock);
        assert_eq!(console(&events), ["error", "inline error"], "{events:?}");
        assert!(errors(&events).is_empty());
    });
}

#[test]
fn the_error_event_of_a_module_has_what_was_thrown() {
    big_stack(|| {
        let mock = page(
            r#"<script>onerror = (m, u, l, c, e) => { console.log(u.split('/').pop(), e && (e.name || e)); return true }</script>
            <script type=module src=throws.js></script>
            <script type=module src=syntax.js></script>
            <script type=module src=link.js></script>"#,
            "",
        );
        js(&mock, "/app/throws.js", "throw 7");
        js(&mock, "/app/syntax.js", "let a a");
        js(&mock, "/app/link.js", "import {b} from './empty.js'");
        js(&mock, "/app/empty.js", "");
        let events = run(mock);
        let mut told = console(&events);
        told.sort();
        let names = [
            "link.js SyntaxError",
            "syntax.js SyntaxError",
            "throws.js 7",
        ];
        assert_eq!(told, names, "{events:?}");
    });
}

#[test]
fn a_failed_dynamic_import_only_rejects_that_import() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module>
              import('./gone.js').catch(e => console.log('caught', e.name));
              import('./lazy.js').then(m => console.log('lazy', m.v));
              const name = './computed.js';
              import(name).then(m => console.log('computed', m.v));
            </script>"#,
            "",
        );
        mock.respond("https://a.test/app/gone.js", 404, &[JS], b"");
        js(&mock, "/app/lazy.js", "export const v = 7;");
        js(&mock, "/app/computed.js", "export const v = 8;");
        let events = run(mock.clone());
        let mut lines = console(&events);
        lines.sort_unstable();
        assert_eq!(lines, ["caught TypeError", "computed 8", "lazy 7"]);
        assert!(
            mock.calls()
                .iter()
                .any(|c| c.url.path() == "/app/computed.js" && c.mode == RequestMode::Cors)
        );
    });
}

#[test]
fn syntax_errors_and_throws_are_script_errors_and_external_load_still_fires() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module src=bad.js onload="console.log('load')" onerror="console.log('error')"></script>
            <script type=module>throw new Error('thrown at top level')</script>
            <script type=module>console.log('next')</script>"#,
            "",
        );
        js(&mock, "/app/bad.js", "import './dep.js';");
        js(&mock, "/app/dep.js", "export const = ;");
        let events = run(mock);
        assert_eq!(console(&events), ["load", "next"], "{events:?}");
        let errors = errors(&events);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].contains("SyntaxError"), "{errors:?}");
        assert!(errors[1].contains("thrown at top level"), "{errors:?}");
    });
}

#[test]
fn modules_need_cors_and_a_javascript_mime_type() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module src="https://b.test/nocors.js" onerror="console.log('nocors')"></script>
            <script type=module src="https://b.test/cors.js" crossorigin=use-credentials></script>
            <script type=module src=notype.js onerror="console.log('notype')"></script>
            <script type=module src=plain.js onerror="console.log('plain')"></script>"#,
            "",
        );
        mock.respond(
            "https://b.test/nocors.js",
            200,
            &[JS],
            b"console.log('leak')",
        );
        mock.respond(
            "https://b.test/cors.js",
            200,
            &[JS, CORS, ("Access-Control-Allow-Credentials", "true")],
            b"console.log('cors')",
        );
        mock.respond(
            "https://a.test/app/notype.js",
            200,
            &[],
            b"console.log('notype ran')",
        );
        mock.respond(
            "https://a.test/app/plain.js",
            200,
            &[("Content-Type", "text/plain")],
            b"console.log('plain ran')",
        );
        let events = run(mock.clone());
        assert_eq!(
            console(&events),
            ["nocors", "cors", "notype", "plain"],
            "{events:?}"
        );
        let cors = mock
            .calls()
            .into_iter()
            .find(|c| c.url.as_str() == "https://b.test/cors.js")
            .unwrap();
        assert_eq!(cors.credentials, CredentialsMode::Include);
    });
}

#[test]
fn csp_covers_inline_modules_and_every_module_of_the_graph() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module>import './ok.js'; import 'https://b.test/evil.js';</script>
            <script type=module>import './ok2.js'</script>"#,
            "script-src 'self' 'unsafe-inline'",
        );
        js(&mock, "/app/ok.js", "console.log('never')");
        js(&mock, "/app/ok2.js", "console.log('ok2')");
        mock.respond(
            "https://b.test/evil.js",
            200,
            &[JS, CORS],
            b"console.log('evil')",
        );
        let events = run(mock.clone());
        assert_eq!(console(&events), ["ok2"], "{events:?}");
        assert_eq!(blocked(&events), 1, "{events:?}");
        assert!(
            mock.calls()
                .iter()
                .all(|c| c.url.host_str() != Some("b.test"))
        );
    });
}

#[test]
fn a_nonce_authorizes_the_inline_module_and_passes_to_its_imports() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module nonce=n1>import 'https://b.test/lib.js';</script>
            <script type=module>console.log('no nonce')</script>
            <script type=module nonce=N1>console.log('nonce is case-sensitive')</script>"#,
            "script-src 'nonce-n1'",
        );
        mock.respond(
            "https://b.test/lib.js",
            200,
            &[JS, CORS],
            b"console.log('lib')",
        );
        let events = run(mock);
        assert_eq!(console(&events), ["lib"], "{events:?}");
        assert_eq!(blocked(&events), 1, "reported once per page: {events:?}");
    });
}

#[test]
fn integrity_applies_to_the_root() {
    big_stack(|| {
        let mock = page(
            &format!(
                r#"<script type=module src=good.js integrity="{HASH}"></script>
                <script type=module src=bad.js integrity="{HASH}" onerror="console.log('sri')"></script>"#
            ),
            "",
        );
        js(&mock, "/app/good.js", "console.log('ok')");
        js(&mock, "/app/bad.js", "console.log('tampered')");
        let events = run(mock);
        assert_eq!(console(&events), ["ok", "sri"], "{events:?}");
    });
}

#[test]
fn import_maps_keep_earlier_rules_and_scoped_overrides() {
    big_stack(|| {
        let mock = page(
            r#"<script type=importmap>{"imports": {"lib": "/lib/index.js", "lib/": "/lib/", "blocked": null},
               "scopes": {"/app/": {"lib/util.js": "/app/local-util.js"}}}</script>
            <script type=module>
              import {v} from 'lib';
              import {u} from 'lib/util.js';
              console.log(v, u, import.meta.resolve('lib/x.js'));
              import('blocked').catch(e => console.log('blocked', e.name));
              import('unmapped').catch(e => console.log('unmapped', e.name));
            </script>
            <script type=importmap onerror="console.log('late map')">{"imports": {"lib": "/other.js"}}</script>
            <script type=importmap src=map.json onerror="console.log('external map')"></script>"#,
            "",
        );
        js(&mock, "/lib/index.js", "export const v = 'lib';");
        js(&mock, "/app/local-util.js", "export const u = 'scoped';");
        let events = run(mock);
        assert!(errors(&events).is_empty(), "{events:?}");
        let lines = console(&events);
        assert!(!lines.contains(&"late map"), "{lines:?}");
        assert!(lines.contains(&"external map"), "{lines:?}");
        assert!(
            lines.contains(&"lib scoped https://a.test/lib/x.js"),
            "{lines:?}"
        );
        assert!(lines.contains(&"blocked TypeError"), "{lines:?}");
        assert!(lines.contains(&"unmapped TypeError"), "{lines:?}");
    });
}

#[test]
fn an_invalid_import_map_is_a_script_error() {
    big_stack(|| {
        let mock = page(
            r#"<script type=importmap>{"imports": </script>
            <script type=module>import('x').catch(e => console.log(e.name))</script>"#,
            "",
        );
        let events = run(mock);
        assert_eq!(errors(&events).len(), 1, "{events:?}");
        assert_eq!(console(&events), ["TypeError"]);
    });
}

#[test]
fn classic_scripts_can_import_modules_a_graph_fetched() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module>import './shared.js';</script>
            <script>
              document.addEventListener('DOMContentLoaded', () =>
                import('./shared.js').then(m => console.log('classic got', m.n)));
            </script>"#,
            "",
        );
        js(&mock, "/app/shared.js", "export const n = 3;");
        let events = run(mock);
        assert_eq!(console(&events), ["classic got 3"], "{events:?}");
    });
}

#[test]
fn modules_never_fetch_non_http_urls() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module>
              import('file:///etc/passwd').catch(e => console.log('file', e.name));
              import('data:text/javascript,import "file:///etc/passwd"').catch(e => console.log('inner', e.name));
            </script>"#,
            "",
        );
        let events = run(mock.clone());
        let mut lines = console(&events);
        lines.sort_unstable();
        assert_eq!(lines, ["file TypeError", "inner TypeError"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn a_data_module_runs_where_the_policy_names_data() {
    const HTML: &str = r#"
        <script type=module src="data:text/javascript,console.log('root')"></script>
        <script type=module>
          const from = (name, url) => import(url).then(
            m => console.log(name, JSON.stringify(m.default)), e => console.log(name, e.name));
          await from('text', 'data:text/javascript,export default "%C3%A5"');
          await from('base64', 'data:application/javascript;base64,ZXhwb3J0IGRlZmF1bHQgNw==');
          await from('no type', 'data:,export default 1');
          await from('html', 'data:text/html,export default 1');
          await from('relative', 'data:text/javascript,import "./a.js"');
          await from('absolute', 'data:text/javascript,export {default} from "https://a.test/a.js"');
          await import('data:application/json,[1]', {with: {type: 'json'}})
            .then(m => console.log('json', m.default[0]));
          await from('long', 'data:text/javascript,//' + 'x'.repeat(1 << 20));
        </script>"#;
    big_stack(|| {
        let run = |csp| {
            let mock = page(HTML, csp);
            js(&mock, "/a.js", "export default 'a'");
            let events = run(mock.clone());
            let lines: Vec<String> = console(&events).iter().map(|l| l.to_string()).collect();
            (lines, mock.calls().len())
        };
        for csp in ["", "script-src 'self' 'unsafe-inline' data:"] {
            let (lines, calls) = run(csp);
            assert_eq!(
                lines,
                [
                    "root",
                    "text \"å\"",
                    "base64 7",
                    "no type TypeError",
                    "html TypeError",
                    "relative TypeError",
                    "absolute \"a\"",
                    "json 1",
                    "long TypeError"
                ],
                "{csp}"
            );
            assert_eq!(calls, 2);
        }
        for csp in [
            "script-src 'unsafe-inline' *",
            "script-src 'self' 'unsafe-inline' https:",
        ] {
            let (lines, calls) = run(csp);
            assert!(
                lines.iter().all(|l| l.ends_with("TypeError")) && calls == 1,
                "{csp}: {lines:?}"
            );
        }
    });
}

#[test]
fn a_redirected_module_resolves_its_imports_against_the_response_url() {
    big_stack(|| {
        let mock = page(r#"<script type=module src=r.js></script>"#, "");
        mock.respond(
            "https://a.test/app/r.js",
            302,
            &[("Location", "/lib/v2/r.js")],
            b"",
        );
        js(
            &mock,
            "/lib/v2/r.js",
            "import {d} from './dep.js'; console.log(d, import.meta.url)",
        );
        js(&mock, "/lib/v2/dep.js", "export const d = 'v2';");
        js(&mock, "/app/dep.js", "export const d = 'wrong';");
        let events = run(mock);
        assert_eq!(
            console(&events),
            ["v2 https://a.test/lib/v2/r.js"],
            "{events:?}"
        );
    });
}

#[test]
fn csp_checks_every_redirect_hop_of_a_module() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module onerror="console.log('error')">import './jump.js'; console.log('never')</script>"#,
            "script-src 'self' 'unsafe-inline'",
        );
        mock.respond(
            "https://a.test/app/jump.js",
            302,
            &[("Location", "https://b.test/x.js")],
            b"",
        );
        mock.respond(
            "https://b.test/x.js",
            200,
            &[JS, CORS],
            b"console.log('evil')",
        );
        let events = run(mock.clone());
        assert_eq!(console(&events), ["error"], "{events:?}");
        assert_eq!(blocked(&events), 1, "{events:?}");
        assert!(
            mock.calls()
                .iter()
                .all(|c| c.url.host_str() != Some("b.test"))
        );
    });
}

#[test]
fn a_runaway_module_ends_scripting_and_the_load_finishes() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module>for (;;) {}</script>
            <script type=module src=later.js></script>"#,
            "",
        );
        js(&mock, "/app/later.js", "console.log('later')");
        let events = run(mock);
        assert!(console(&events).is_empty(), "{events:?}");
        let errors = errors(&events);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("scripting is disabled"), "{errors:?}");
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFinished { .. }))
        );
    });
}

#[test]
fn the_module_count_and_byte_budget_are_capped_per_page() {
    big_stack(|| {
        let imports = |prefix: &str, n: usize| -> String {
            (0..n)
                .map(|i| format!("import './{prefix}{i}.js';"))
                .collect()
        };
        let html = format!(
            r#"<script type=module>{} console.log('first')</script>
            <script type=module onerror="console.log('over the count');
                import('./big.js').catch(()=>console.log('and the next'))">{} console.log('never')</script>"#,
            imports("m", 200),
            imports("group", 4),
        );
        let mock = page(&html, "");
        for i in 0..200 {
            js(&mock, &format!("/app/m{i}.js"), "");
        }
        for g in 0..4 {
            js(
                &mock,
                &format!("/app/group{g}.js"),
                &imports(&format!("n{g}-"), 1000),
            );
            for i in 0..1000 {
                js(&mock, &format!("/app/n{g}-{i}.js"), "");
            }
        }
        // Page modules are capped before the byte budget is reached.
        js(&mock, "/app/big.js", "");
        let events = run(mock.clone());
        let mut lines = console(&events);
        lines.sort_unstable();
        assert_eq!(
            lines,
            ["and the next", "first", "over the count"],
            "{events:?}"
        );
        assert!(mock.calls().len() <= 1 + 4096);

        // Five sources of 900 KB go over the page's 4 MiB of script.
        let pad = format!("/*{}*/", "x".repeat(900_000));
        let mock = page(
            r#"<script type=module onerror="console.log('over the bytes')">
              import './b0.js'; import './b1.js'; import './b2.js'; import './b3.js'; import './b4.js';
              console.log('never')
            </script>"#,
            "",
        );
        for i in 0..5 {
            js(&mock, &format!("/app/b{i}.js"), &pad);
        }
        let events = run(mock);
        assert_eq!(console(&events), ["over the bytes"], "{events:?}");
    });
}

/// Holds the response for `/app/slow.js` until it is cancelled.
struct Hang {
    mock: Arc<MockFetcher>,
    entered: AtomicBool,
    cancelled: AtomicBool,
}

impl Fetcher for Hang {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.url.path() == "/app/slow.js" {
            self.entered.store(true, Ordering::SeqCst);
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(8) {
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
fn stop_cancels_a_pending_graph_and_a_new_graph_still_settles() {
    big_stack(|| {
        let mock = page(r#"<script type=module async src=slow.js></script>"#, "");
        js(&mock, "/app/slow.js", "console.log('slow')");
        js(&mock, "/app/other.js", "console.log('other')");
        let hang = Arc::new(Hang {
            mock,
            entered: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
        });
        let mut v = start(hang.clone());
        until(&hang.entered);
        assert_eq!(v.pending_subresources(), 1);
        v.stop();
        until(&hang.cancelled);
        assert_eq!(v.pending_subresources(), 0);
        v.pump(Instant::now());
        // A graph started after the stop that imports the cancelled module fails at once.
        assert!(v.evaluate_script(
            "const s = document.createElement('script'); s.type = 'module';\
             s.textContent = \"import './slow.js'\";\
             s.onerror = () => console.log('failed');\
             document.body.appendChild(s);\
             import('./other.js').catch(e => console.log(e.name));"
        ));
        let events = settle(&mut v);
        let mut lines = console(&events);
        lines.sort_unstable();
        assert_eq!(lines, ["TypeError", "failed"], "{events:?}");
        assert_eq!(v.pending_subresources(), 0);
    });
}

#[test]
fn modulepreload_warms_only_the_root_and_leaves_templates_inert() {
    big_stack(|| {
        let mock = page(
            r#"
            <base href="/assets/">
            <link rel="alternate MoDuLePrElOaD" href="main.js" as=script onload="console.log('load one')">
            <link rel=modulepreload href="main.js#fragment" onload="console.log('load two')">
            <template><link rel=modulepreload href="hidden.js"></template>
            <link rel=modulepreload href="other.js" media="not all">
            <link rel=modulepreload href="other.css" type="text/css">
            <link rel=modulepreload href="file:///tmp/no.js" onerror="console.log('scheme')">
            "#,
            "",
        );
        js(
            &mock,
            "/assets/main.js",
            "import './dep.js'; console.log('never')",
        );
        let events = run(mock.clone());
        let mut lines = console(&events);
        lines.sort_unstable();
        assert_eq!(lines, ["load one", "load two", "scheme"], "{events:?}");
        assert!(errors(&events).is_empty());
        assert_eq!(mock.calls().len(), 2);
        let req = &mock.calls()[1];
        assert_eq!(req.url.as_str(), "https://a.test/assets/main.js");
        assert_eq!(req.mode, RequestMode::Cors);
        assert_eq!(req.destination, Destination::Script);
    });
}

#[test]
fn modulepreload_shares_roots_and_dependencies_with_a_later_import_map() {
    big_stack(|| {
        let mock = page(
            r#"
            <link rel=modulepreload href="main.js">
            <link rel=modulepreload href="/lib.js">
            <script type=importmap>{"imports":{"pkg":"/lib.js"}}</script>
            <script type=module src="main.js#fragment"></script>
            <script type=module>import './main.js';</script>"#,
            "",
        );
        js(
            &mock,
            "/app/main.js",
            "import {x} from 'pkg'; console.log(x,import.meta.url)",
        );
        js(&mock, "/lib.js", "export const x = 42;");
        let events = run(mock.clone());
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(
            console(&events),
            ["42 https://a.test/app/main.js"],
            "{events:?}"
        );
        assert_eq!(mock.calls().len(), 3);
    });
}

#[test]
fn modulepreload_cannot_weaken_integrity_or_credentialed_cors() {
    big_stack(|| {
        let mock = page(
            &format!(
                r#"
            <link rel=modulepreload href="bad.js">
            <link rel=modulepreload href="https://b.test/cross.js">
            <script type=module src="bad.js" integrity="{HASH}" onerror="console.log('sri')"></script>
            <script type=module src="https://b.test/cross.js" crossorigin=use-credentials onerror="console.log('cors')"></script>"#
            ),
            "",
        );
        js(&mock, "/app/bad.js", "console.log('tampered')");
        mock.respond(
            "https://b.test/cross.js",
            200,
            &[JS, CORS],
            b"console.log('private')",
        );
        let events = run(mock.clone());
        assert_eq!(console(&events), ["sri", "cors"], "{events:?}");
        assert_eq!(mock.calls().len(), 5);
    });
}

#[test]
fn modulepreload_obeys_script_policy_and_rechecks_later_restrictions() {
    big_stack(|| {
        let mock = page(
            r#"
            <link rel=modulepreload href="https://b.test/blocked.js">
            <link rel=modulepreload href="allowed.js">
            <meta http-equiv=Content-Security-Policy content="script-src 'none'">
            <script type=module src="allowed.js"></script>"#,
            "script-src 'self'",
        );
        js(&mock, "/app/allowed.js", "console.log('never')");
        let events = run(mock.clone());
        assert!(console(&events).is_empty(), "{events:?}");
        assert_eq!(blocked(&events), 2, "{events:?}");
        assert_eq!(mock.calls().len(), 2);
        assert_eq!(mock.calls()[1].url.path(), "/app/allowed.js");
    });
}

#[test]
fn modulepreload_failure_is_shared_only_by_a_matching_consumer() {
    big_stack(|| {
        let mock = page(
            &format!(
                r#"
            <link rel=modulepreload href="bad.js" integrity="{HASH}" onerror="console.log('hint')">
            <script type=module src="bad.js" integrity="{HASH}" onerror="console.log('module')"></script>"#
            ),
            "",
        );
        js(&mock, "/app/bad.js", "console.log('tampered')");
        let events = run(mock.clone());
        let mut lines = console(&events);
        lines.sort_unstable();
        assert_eq!(lines, ["hint", "module"], "{events:?}");
        assert_eq!(mock.calls().len(), 2);
    });
}

#[test]
fn connected_modulepreload_links_use_the_same_security_and_cache_as_parsed_links() {
    big_stack(|| {
        let mock = page(
            r#"<body><script>
            const l=document.createElement('link');
            l.rel='modulepreload'; l.as='script'; l.type='text/javascript';
            document.head.append(l);
            l.href='./late.js';
            l.onload=()=>console.log(l instanceof HTMLLinkElement,l.href,l.crossOrigin);
            const detached=document.createElement('link');
            detached.href='removed.js'; detached.rel='modulepreload';
            document.head.append(detached); detached.remove();
            const div=document.createElement('div');
            div.innerHTML='<link rel=modulepreload href="fragment.js">';
            document.body.append(div);
            const b=document.createElement('link');
            b.rel='modulepreload'; b.href='https://b.test/blocked.js';
            b.onerror=()=>console.log('blocked');
            document.head.append(b);
        </script><script type=module src="late.js"></script>"#,
            "script-src 'self' 'unsafe-inline'",
        );
        js(&mock, "/app/late.js", "console.log('module')");
        let events = run(mock.clone());
        let mut lines = console(&events);
        lines.sort_unstable();
        assert_eq!(
            lines,
            ["blocked", "module", "true https://a.test/app/late.js null"],
            "{events:?}"
        );
        assert_eq!(blocked(&events), 1);
        assert!(errors(&events).is_empty(), "{events:?}");
        assert_eq!(mock.calls().len(), 2);
    });
}

#[test]
fn part_32_against_chromium() {
    big_stack(|| {
        let mock = page(include_str!("../../../tests/compat/modules/page.html"), "");
        macro_rules! serve {
            ($file:literal,$ty:literal) => {
                mock.respond(
                    concat!("https://a.test/app/", $file),
                    200,
                    &[("Content-Type", $ty)],
                    include_bytes!(concat!("../../../tests/compat/modules/", $file)),
                );
            };
        }
        serve!("one.js", "text/javascript");
        serve!("two.js", "text/javascript");
        serve!("lazy.js", "text/javascript");
        serve!("item.json", "application/json");
        serve!("theme.css", "text/css");
        let events = run(mock.clone());
        assert!(errors(&events).is_empty(), "{events:?}");
        let result = console(&events)
            .into_iter()
            .filter(|x| x.starts_with("pass ") || x.starts_with("fail "))
            .collect::<Vec<_>>();
        assert_eq!(
            result,
            [
                "pass maps",
                "pass computed",
                "pass json",
                "pass css",
                "pass types"
            ],
            "{events:?}"
        );
        let calls = mock.calls();
        assert_eq!(
            calls
                .iter()
                .filter(|r| r.url.path() == "/app/lazy.js")
                .count(),
            1
        );
        assert!(calls.iter().all(|r| !r.url.path().ends_with("wrong.js")));
    });
}

#[test]
fn dynamic_import_runs_only_on_demand_and_follows_the_referrer_after_redirect() {
    big_stack(|| {
        let mock = page(r#"<script type=module src="root.js"></script>"#, "");
        mock.respond(
            "https://a.test/app/root.js",
            302,
            &[("Location", "/m/start.js")],
            b"",
        );
        js(
            &mock,
            "/m/start.js",
            r#"
            if(false)import("./never.js");
            const name="./next.js";
            import(name).then(m=>console.log(m.x, m.url));
            console.log("sync");
        "#,
        );
        js(
            &mock,
            "/m/next.js",
            "export {x} from './sub.js';export const url=import.meta.url;",
        );
        js(&mock, "/m/sub.js", "export const x=42");
        let events = run(mock.clone());
        assert_eq!(
            console(&events),
            ["sync", "42 https://a.test/m/next.js"],
            "{events:?}"
        );
        assert!(
            mock.calls()
                .iter()
                .all(|c| !c.url.path().ends_with("never.js"))
        );
    });
}

#[test]
fn typed_modules_keep_network_policies_and_private_factories() {
    big_stack(|| {
        let mock = page(
            r#"<script>
            const Original=CSSStyleSheet;
            CSSStyleSheet.prototype.replaceSync=()=>console.log("trap");
            globalThis.CSSStyleSheet=function(){console.log("trap")};
            JSON.parse=()=>console.log("trap");
            (async()=>{
                const css=await import("./ok.css",{with:{type:"css"}});
                console.log(css.default instanceof Original,css.default.cssRules.length);
                for(const [url,type] of [["https://b.test/x","css"],["https://b.test/y","json"],["./bad.json","json"],["./wrong","css"],["./missing","json"]]){
                    try{await import(url,{with:{type}});console.log("leaked")}
                    catch(e){console.log(e.name)}
                }
            })();
        </script>"#,
            "script-src 'unsafe-inline' 'self' https://b.test",
        );
        mock.respond(
            "https://a.test/app/ok.css",
            200,
            &[("Content-Type", "text/css")],
            b"@import 'skip.css'; p {color:red}",
        )
        .respond(
            "https://b.test/x",
            200,
            &[("Content-Type", "text/css")],
            b"p{}",
        )
        .respond(
            "https://b.test/y",
            200,
            &[("Content-Type", "text/json")],
            b"{}",
        )
        .respond(
            "https://a.test/app/bad.json",
            200,
            &[("Content-Type", "application/problem+json")],
            b"[",
        )
        .respond(
            "https://a.test/app/wrong",
            200,
            &[JS],
            b"console.log('trap')",
        )
        .respond("https://a.test/app/missing", 200, &[], b"{}");
        let events = run(mock.clone());
        assert_eq!(
            console(&events),
            [
                "true 1",
                "TypeError",
                "TypeError",
                "SyntaxError",
                "TypeError",
                "TypeError"
            ],
            "{events:?}"
        );
        assert!(
            mock.calls()[1..]
                .iter()
                .all(|c| c.mode == RequestMode::Cors && !c.url.path().ends_with("skip.css"))
        );
    });
}

#[test]
fn a_new_map_adds_rules_without_overriding_resolved_urls() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module>import './one.js'</script>
            <script type=importmap>{"imports":{"./one.js":"./wrong.js","two":"./two.js"}}</script>
            <script type=module>import {x} from './one.js';import {y} from 'two';console.log(x,y)</script>"#,
            "",
        );
        js(&mock, "/app/one.js", "export const x=1");
        js(&mock, "/app/two.js", "export const y=2");
        let events = run(mock.clone());
        assert!(console(&events).contains(&"1 2"), "{events:?}");
        assert_eq!(mock.calls().len(), 3);
    });
}

#[test]
fn pending_imports_yield_to_other_scripts_and_reject_after_stop() {
    big_stack(|| {
        let mock = page(
            r#"<script>
            let slow="./slow.js";
            import(slow).then(()=>console.log("unexpected"),e=>console.log(e.name));
            console.log("started")
        </script>"#,
            "",
        );
        let hang = Arc::new(Hang {
            mock,
            entered: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
        });
        let mut v = start(hang.clone());
        v.pump(Instant::now());
        until(&hang.entered);
        assert!(v.evaluate_script("console.log('other')"));
        assert_eq!(console(&v.drain_events()), ["started", "other"]);
        v.stop();
        until(&hang.cancelled);
        v.pump(Instant::now());
        assert_eq!(console(&v.drain_events()), ["TypeError"]);
        assert_eq!(v.pending_subresources(), 0);
    });
}

#[test]
fn dynamic_graph_keeps_csp_across_redirects_and_typed_reexports() {
    big_stack(|| {
        let mock = page(
            r#"<script type=module>
            const path="./index.js";
            import(path).then(async m=>{
                console.log(m.data.ok);
                try{await import("./redirect",{with:{type:"css"}})}catch(e){console.log(e.name)}
            })
        </script>"#,
            "script-src 'self' 'unsafe-inline'",
        );
        js(
            &mock,
            "/app/index.js",
            "export { default as data } from './a.json' with { type: 'json' };",
        );
        mock.respond(
            "https://a.test/app/a.json",
            200,
            &[("Content-Type", "application/test+json")],
            br#"{"ok":true}"#,
        )
        .respond(
            "https://a.test/app/redirect",
            302,
            &[("Location", "https://b.test/blocked")],
            b"",
        );
        let events = run(mock.clone());
        assert_eq!(console(&events), ["true", "TypeError"], "{events:?}");
        assert_eq!(blocked(&events), 1);
        assert!(
            mock.calls()
                .iter()
                .all(|r| r.url.host_str() == Some("a.test"))
        );
    });
}

#[test]
fn module_graph_limits_and_rejected_attributes_fail_before_fetch() {
    big_stack(|| {
        let imports = (0..4097)
            .map(|i| format!("import './{i}';"))
            .collect::<String>();
        let mock = page(
            &format!(
                r#"
            <script type=module onerror="console.log('cap')">{imports}</script>
            <script type=module onerror="console.log('type')">
                import data from './item' with {{mode:'cors'}};
            </script>"#
            ),
            "",
        );
        let events = run(mock.clone());
        assert_eq!(console(&events), ["cap", "type"], "{events:?}");
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn external_classic_imports_resolve_relative_to_the_script() {
    big_stack(|| {
        let mock = page(r#"<script src="/other/start.js"></script>"#, "");
        js(
            &mock,
            "/other/start.js",
            "const id='./chunk.js';import(id).then(m=>console.log(m.x))",
        );
        js(&mock, "/other/chunk.js", "export const x='ok'");
        let events = run(mock);
        assert_eq!(console(&events), ["ok"], "{events:?}");
    });
}

/// Holds every image until `open`, so that image loads fill the engine's worker pool.
struct Gate {
    mock: Arc<MockFetcher>,
    open: AtomicBool,
}

impl Fetcher for Gate {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        while req.destination == Destination::Image && !self.open.load(Ordering::SeqCst) {
            if cancel.is_cancelled() {
                return Err(FetchError::Cancelled);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.mock.fetch(req, cancel)
    }
}

#[test]
fn modules_and_fetches_wait_for_a_busy_worker_pool() {
    big_stack(|| {
        let mock = page("<!doctype html>", "");
        let images: String = (0..6).map(|i| format!("<img src=/i{i}.png>")).collect();
        mock.respond(
            "https://a.test/images",
            200,
            &[("Content-Type", "text/html")],
            images.as_bytes(),
        );
        js(
            &mock,
            "/app/m.js",
            "import './n.js'; export const m = 'module'",
        );
        js(&mock, "/app/n.js", "");
        mock.respond("https://a.test/data", 200, &[], b"data");
        let gate = Arc::new(Gate {
            mock: mock.clone(),
            open: AtomicBool::new(false),
        });
        let e = Engine::new(EngineConfig {
            scripting: true,
            ..Default::default()
        });
        let view = |url| {
            let mut v = e.create_view_with(
                ViewConfig::default(),
                ViewServices {
                    delegate: Box::new(AllowAll),
                    fetcher: Some(gate.clone()),
                    policy: None,
                },
            );
            v.load_url(url);
            v.pump(Instant::now());
            v
        };
        let mut v = view(PAGE);
        // Six images of each of fourteen pages: sixteen workers and 64 places in the queue.
        let mut others: Vec<View> = (0..14).map(|_| view("https://a.test/images")).collect();
        v.drain_events();
        assert!(v.evaluate_script(
            "import('./m.js').then(m=>console.log(m.m),e=>console.log('no module '+e));
             fetch('/data').then(r=>r.text()).then(t=>console.log(t),e=>console.log('no data '+e));"
        ));
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(250) {
            v.pump(Instant::now());
            std::thread::sleep(Duration::from_millis(5));
        }
        let events = v.drain_events();
        assert!(console(&events).is_empty(), "{:?}", console(&events));
        // The page itself asks for the pump that tries again.
        assert!(v.pump(Instant::now()).next_wakeup.is_some());
        gate.open.store(true, Ordering::SeqCst);
        let mut lines = Vec::new();
        while lines.len() < 2 {
            assert!(start.elapsed() < Duration::from_secs(20), "{lines:?}");
            for view in others.iter_mut() {
                view.pump(Instant::now());
            }
            v.pump(Instant::now());
            lines.extend(console(&v.drain_events()).into_iter().map(str::to_owned));
            std::thread::sleep(Duration::from_millis(2));
        }
        lines.sort();
        assert_eq!(lines, ["data", "module"]);
    });
}

/// The workers compile what they fetch, and the page evaluates that: it has nothing left over
/// that it was given for nothing.
#[test]
fn the_page_evaluates_what_the_workers_compiled() {
    big_stack(|| {
        let mock = page(
            "<link rel=modulepreload href=/hinted.js><script src=/classic.js></script>\
             <script src=https://cdn.test/muted.js></script><script src=/broken.js></script>\
             <script type=module src=/main.js></script>",
            "",
        );
        js(
            &mock,
            "/classic.js",
            "function f() { return 'classic' } console.log(f())",
        );
        js(&mock, "/broken.js", "console.log('no'); var var");
        js(
            &mock,
            "/main.js",
            "import { a } from './part.js'; import './hinted.js'; console.log(a()); export { a }",
        );
        js(&mock, "/part.js", "export const a = () => 'part'");
        js(&mock, "/hinted.js", "console.log('hinted')");
        let muted = "console.log('muted')";
        mock.respond("https://cdn.test/muted.js", 200, &[JS], muted.as_bytes());
        let before = lode_js::prepare::PreparedScript::counts();
        assert_eq!(console(&run(mock)), ["classic", "muted", "hinted", "part"]);
        let after = lode_js::prepare::PreparedScript::counts();
        assert_eq!((after.0 - before.0, after.1 - before.1), (5, 5));
    });
}
