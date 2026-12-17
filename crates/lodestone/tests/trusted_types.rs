//! Trusted Types on a page: the CSP core's `trusted-types` and `require-trusted-types-for`
//! (header, `<meta>`, report-only) enforced at the script sinks, and never overriding the rest
//! of the policy.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use lode_net::MockFetcher;
use lodestone::{AllowAll, Engine, EngineConfig, View, ViewConfig, ViewEvent, ViewServices};

const PAGE: &str = "https://a.test/dir/page";
const SAME: &str = "https://a.test/dir/code.js";
const CDN: &str = "https://b.test/cdn.js";
const JS: (&str, &str) = ("Content-Type", "text/javascript");

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

/// Loads `html` with the given response headers and returns the console lines and the mock.
fn run(html: &str, headers: &[(&str, &str)]) -> (Vec<String>, Arc<MockFetcher>) {
    let mock = Arc::new(MockFetcher::new());
    let mut all = vec![("Content-Type", "text/html")];
    all.extend_from_slice(headers);
    mock.respond(PAGE, 200, &all, html.as_bytes())
        .respond(SAME, 200, &[JS], b"console.log('same ran')")
        .respond(CDN, 200, &[JS], b"console.log('cdn ran')");
    let e = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v: View = e.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(AllowAll),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    v.load_url(PAGE);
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
            // Let timers and the policy report flush run.
            for _ in 0..20 {
                v.pump(Instant::now());
                std::thread::sleep(Duration::from_millis(2));
            }
            events.extend(v.drain_events());
            break;
        }
        assert!(Instant::now() < deadline, "page still loading");
        std::thread::sleep(Duration::from_millis(1));
    }
    let lines = events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            ViewEvent::ScriptError { message } => panic!("unexpected script error: {message}"),
            _ => None,
        })
        .collect();
    (lines, mock)
}

fn requested(mock: &MockFetcher, url: &str) -> bool {
    mock.calls().iter().any(|c| c.url.as_str() == url)
}

const HELPERS: &str = "function err(f) { try { f(); return 'none'; } catch (e) { return e.name; } }
    var p = trustedTypes.createPolicy('p', {createHTML: s => s, createScript: s => s,
        createScriptURL: s => s});";

const SINKS: &str = r#"<div id=d></div><script id=s0></script><script>
    const d = document.getElementById('d'), s0 = document.getElementById('s0');
    console.log([
        err(() => { d.innerHTML = '<b>x</b>' }), err(() => { d.innerHTML = p.createHTML('<b>x</b>') }),
        err(() => d.insertAdjacentHTML('beforeend', '<i>')),
        err(() => d.insertAdjacentHTML('beforeend', p.createHTML('<i>'))),
        err(() => d.setHTMLUnsafe('<u>')), err(() => d.setHTMLUnsafe(p.createHTML('<u>'))),
        err(() => new DOMParser().parseFromString('<p>', 'text/html')),
        err(() => new DOMParser().parseFromString(p.createHTML('<p>'), 'text/html')),
        err(() => Document.parseHTMLUnsafe('<p>')),
        err(() => Document.parseHTMLUnsafe(p.createHTML('<p>'))),
        err(() => { s0.text = 'var a' }), err(() => { s0.text = p.createScript('var a') }),
        err(() => { s0.textContent = 'var b' }),
        err(() => { s0.textContent = p.createScript('var b') }),
        err(() => { s0.src = 'code.js' }), err(() => { s0.src = p.createScriptURL('code.js') }),
        err(() => setTimeout('1')), err(() => setInterval(p.createScript('1'))),
        err(() => { d.outerHTML = '<p>' }), err(() => { d.outerHTML = p.createHTML('<p id=d>') }),
    ].join());
</script>"#;

const REFUSED: &str = "TypeError,none,TypeError,none,TypeError,none,TypeError,none,TypeError,none,\
     TypeError,none,TypeError,none,TypeError,none,TypeError,TypeError,TypeError,none";

fn sinks_page() -> String {
    SINKS.replace("<script>\n", &format!("<script>\n{HELPERS}\n"))
}

#[test]
fn a_header_policy_refuses_strings_at_every_sink_and_accepts_trusted_values() {
    big_stack(|| {
        let (lines, _) = run(
            &sinks_page(),
            &[(
                "Content-Security-Policy",
                "script-src 'self' 'unsafe-inline'; require-trusted-types-for 'script'",
            )],
        );
        assert_eq!(lines, [REFUSED]);
    });
}

#[test]
fn a_meta_policy_requires_trusted_types_too() {
    big_stack(|| {
        let html = format!(
            "<head><meta http-equiv=Content-Security-Policy \
             content=\"require-trusted-types-for 'script'\"></head>{}",
            sinks_page()
        );
        let (lines, _) = run(&html, &[]);
        assert_eq!(lines, [REFUSED]);
    });
}

#[test]
fn without_the_directive_strings_still_work() {
    big_stack(|| {
        let (lines, _) = run(&sinks_page(), &[]);
        // Only string timers are refused: they are never supported.
        assert_eq!(
            lines,
            [
                "none,none,none,none,none,none,none,none,none,none,none,none,none,none,none,none,\
              TypeError,TypeError,none,none"
            ]
        );
    });
}

#[test]
fn a_trusted_script_url_is_still_checked_by_script_src() {
    big_stack(|| {
        let html = format!(
            r#"<body><script>{HELPERS}
            const a = document.createElement('script');
            a.src = p.createScriptURL('{CDN}');
            document.body.append(a);
            const b = document.createElement('script');
            b.src = p.createScriptURL('{SAME}');
            document.body.append(b);
            </script>"#
        );
        let (lines, mock) = run(
            &html,
            &[(
                "Content-Security-Policy",
                "script-src 'self' 'unsafe-inline'; require-trusted-types-for 'script'",
            )],
        );
        assert_eq!(lines, ["same ran"]);
        assert!(
            !requested(&mock, CDN),
            "script-src must still block the trusted URL"
        );
        assert!(requested(&mock, SAME));
    });
}

#[test]
fn a_script_inserted_script_needs_a_trusted_source_whatever_path_set_it() {
    big_stack(|| {
        let html = format!(
            r#"<body><script>{HELPERS}
            const a = document.createElement('script');
            a.setAttribute('src', '{SAME}');
            document.body.append(a);
            const b = document.createElement('script');
            b.append('console.log("text node ran")');
            document.body.append(b);
            const c = document.createElement('script');
            c.text = p.createScript('console.log("trusted text ran")');
            document.body.append(c);
            const e = document.createElement('script');
            e.appendChild(document.createTextNode('console.log("copied trusted text ran")'));
            p.createScript('console.log("copied trusted text ran")');
            document.body.append(e);
            </script>"#
        );
        let headers = [(
            "Content-Security-Policy",
            "script-src 'self' 'unsafe-inline'; require-trusted-types-for 'script'",
        )];
        let (lines, mock) = run(&html, &headers);
        // The policy made exactly that text, so the last script may run as well.
        assert_eq!(lines, ["trusted text ran", "copied trusted text ran"]);
        assert!(!requested(&mock, SAME));
        // Without the requirement both untrusted paths run.
        let (lines, mock) = run(
            &html,
            &[(
                "Content-Security-Policy",
                "script-src 'self' 'unsafe-inline'",
            )],
        );
        assert!(lines.iter().any(|l| l == "text node ran"), "{lines:?}");
        assert!(requested(&mock, SAME));
    });
}

#[test]
fn a_trusted_script_does_not_lift_a_missing_unsafe_eval() {
    big_stack(|| {
        let html = format!(
            r#"<script>{HELPERS}
            console.log(err(() => Function(p.createScript('return 1'))),
                err(() => eval(String(p.createScript('1')))), err(() => Function('return 2')));
            </script>"#
        );
        let (lines, _) = run(
            &html,
            &[(
                "Content-Security-Policy",
                "script-src 'unsafe-inline'; require-trusted-types-for 'script'",
            )],
        );
        assert_eq!(lines, ["EvalError EvalError EvalError"]);
        let (lines, _) = run(
            &html,
            &[(
                "Content-Security-Policy",
                "script-src 'unsafe-inline' 'unsafe-eval'; require-trusted-types-for 'script'",
            )],
        );
        assert_eq!(lines, ["none none EvalError"]);
    });
}

#[test]
fn the_default_policy_applies_at_the_sinks() {
    big_stack(|| {
        let html = r#"<div id=d></div><script>
            trustedTypes.createPolicy('default', {
                createHTML: (s, type, sink) => s.replace('<b>', '<i>'),
                createScriptURL: (s) => s.endsWith('code.js') ? s : null });
            const d = document.getElementById('d');
            d.innerHTML = '<b>x</b>';
            let r = '';
            try { document.createElement('script').src = 'https://b.test/other.js' } catch (e) { r = e.name }
            const s = document.createElement('script');
            s.src = 'code.js';
            document.body.append(s);
            console.log(d.innerHTML, r);
            </script>"#;
        let (lines, mock) = run(
            html,
            &[(
                "Content-Security-Policy",
                "script-src 'self' 'unsafe-inline'; require-trusted-types-for 'script'",
            )],
        );
        assert_eq!(lines, ["<i>x</i> TypeError", "same ran"]);
        assert!(requested(&mock, SAME));
    });
}

#[test]
fn every_policy_must_allow_a_policy_name() {
    big_stack(|| {
        let html = r#"<head><meta http-equiv=Content-Security-Policy content="trusted-types b c"></head>
            <script>
            function make(n) { try { trustedTypes.createPolicy(n, {}); return 'ok' } catch (e) { return e.name } }
            console.log(make('a'), make('b'), make('c'), make('c'), make('x'));
            </script>"#;
        let (lines, _) = run(
            html,
            &[(
                "Content-Security-Policy",
                "trusted-types a c 'allow-duplicates', trusted-types *",
            )],
        );
        // The header allows a and c (with duplicates) and anything; the meta allows b and c
        // without duplicates.
        assert_eq!(lines, ["TypeError TypeError ok TypeError TypeError"]);
    });
}

#[test]
fn report_only_policies_report_and_refuse_nothing() {
    big_stack(|| {
        let html = r#"<div id=d></div><script>
            document.addEventListener('securitypolicyviolation', e =>
                console.log(e.violatedDirective, e.blockedURI, e.disposition, e.sample));
            document.getElementById('d').innerHTML = '<b>x</b>';
            trustedTypes.createPolicy('nope', {});
            console.log(document.getElementById('d').innerHTML);
            </script>"#;
        let (lines, mock) = run(
            html,
            &[(
                "Content-Security-Policy-Report-Only",
                "require-trusted-types-for 'script'; trusted-types a; script-src 'report-sample'; report-uri https://c.test/r",
            )],
        );
        assert_eq!(
            lines,
            [
                "<b>x</b>",
                "require-trusted-types-for trusted-types-sink report Element innerHTML|<b>x</b>",
                "trusted-types trusted-types-policy report nope",
            ]
        );
        // Nothing went over the network.
        assert!(
            mock.calls()
                .iter()
                .all(|c| c.url.host_str() == Some("a.test"))
        );
    });
}
