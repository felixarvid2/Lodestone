//! Public-API coverage of page navigation with scripting enabled.

use std::{sync::Arc, time::Instant};

use lode_net::{Method, MockFetcher};
use lodestone::{
    AllowAll, EmbedderDelegate, Engine, EngineConfig, LoadMode, NavigationCause,
    NavigationDecision, NavigationRequest, SubmissionBlocked, Url, View, ViewConfig, ViewEvent,
    ViewServices,
};

const PAGE: &str = "https://a.test/dir/page?a=1#start";

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn view(delegate: impl EmbedderDelegate + 'static) -> (View, Arc<MockFetcher>) {
    let mock = Arc::new(MockFetcher::new());
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let v = engine.create_view_with(
        ViewConfig::default(),
        ViewServices {
            delegate: Box::new(delegate),
            fetcher: Some(mock.clone()),
            policy: None,
        },
    );
    (v, mock)
}

fn page(html: &str) -> (View, Arc<MockFetcher>) {
    let (mut v, mock) = view(AllowAll);
    v.load_html(&format!("<!doctype html>{html}"), Url::parse(PAGE).unwrap());
    (v, mock)
}

/// [`page`] after its `load` event: what a script navigates to then gets a history entry.
fn loaded(html: &str) -> (View, Arc<MockFetcher>) {
    let (mut v, mock) = page(html);
    pump(&mut v);
    (v, mock)
}

fn respond(mock: &MockFetcher, url: &str, body: &str) {
    mock.respond(url, 200, &[("Content-Type", "text/html")], body.as_bytes());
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

fn run(v: &mut View, script: &str) {
    assert!(v.evaluate_script(script));
}

fn pump(v: &mut View) {
    v.pump(Instant::now());
}

fn url(v: &View) -> &str {
    v.url().unwrap().as_str()
}

#[test]
fn location_parts_and_history_updates_during_parse_and_load() {
    big_stack(|| {
        let (mut v, mock) = page(
            r#"<base href="/base/"><script>
            console.log(window.location === document.location, String(location), location.protocol,
                location.host, location.hostname, location.port === "", location.origin,
                location.pathname, location.search, location.hash);
            console.log(history.length, history.state, history.scrollRestoration);
            history.replaceState({page:1}, "", "one");
            history.pushState({page:2}, "", "two");
            console.log(location.href, history.length, history.state.page);
            window.onload = () => history.replaceState("loaded", "", "three");
        </script>"#,
        );
        assert_eq!(
            messages(&mut v),
            [
                "true https://a.test/dir/page?a=1#start https: a.test a.test true https://a.test /dir/page ?a=1 #start",
                "1 null auto",
                "https://a.test/base/two 2 2",
            ]
        );
        assert_eq!(url(&v), "https://a.test/base/three");
        run(
            &mut v,
            "console.log(history.state, history.length, location.href)",
        );
        assert_eq!(messages(&mut v), ["loaded 2 https://a.test/base/three"]);
        v.go_back().unwrap();
        assert_eq!(url(&v), "https://a.test/base/one");
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn history_round_trips_cycles_sparse_arrays_and_plain_data_by_value() {
    big_stack(|| {
        let (mut v, _) = page("");
        run(
            &mut v,
            r#"
            const a = {x:[1,,undefined,null,NaN,-0,Infinity], text:"å", flag:true};
            a.self=a; a.alias=a.x;
            Object.defineProperty(a, "__proto__", {enumerable:true, value:5});
            history.pushState(a, "");
            a.x[0]=42;
            const b=history.state;
            history.scrollRestoration="manual";
            console.log(history.state===b, b!==a, b.self===b, b.alias===b.x, b.x.length,
                b.x[0], 1 in b.x, 2 in b.x, b.x[2], b.x[3], b.x[4],
                Object.is(b.x[5],-0), b.x[6], b.text, b.flag, b.__proto__);
            b.x[0] = 9;
            history.pushState("next","");
            window.onpopstate=e=>console.log(e.state===history.state, e.state.x[0], history.scrollRestoration);
            history.back();
        "#,
        );
        assert_eq!(
            messages(&mut v),
            ["true true true true 7 1 false true undefined null NaN true Infinity å true 5"]
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["true 1 manual"]);
    });
}

#[test]
fn rejected_urls_and_data_do_not_change_history_or_start_requests() {
    big_stack(|| {
        let (mut v, mock) = page("");
        run(
            &mut v,
            r#"
            for (const url of ["https://b.test/", "http://a.test/", "https://a.test:8080/",
                    "https://user@a.test/", "javascript:1", "http://["]) {
                try { history.pushState("secret","",url); } catch(e) { console.log(e.name); }
            }
            try { location.href="   JavaScRipt:alert(1)"; } catch(e) { console.log(e.name); }
            for (const data of [()=>{}, document, Symbol(), {get a(){throw 1}}, new Proxy({}, {})]) {
                try { history.replaceState(data,""); } catch(e) { console.log(e.name ?? e); }
            }
            for (const data of ["a".repeat(600000), Array(300000).fill(0), Array(200000).fill(1)]) {
                try { history.pushState(data,""); } catch(e) { console.log(e.name); }
            }
            console.log(history.length, history.state);
            history.replaceState(["a".repeat(400000), Array(9000).fill(1)], "");
            console.log(history.state[0].length, history.state[1].length);
        "#,
        );
        pump(&mut v);
        let mut expected = vec!["SecurityError"; 7];
        expected.extend(["DataCloneError"; 3]);
        // What an accessor throws reaches the caller (HTML 2.7.3).
        expected.extend(["1", "DataCloneError"]);
        expected.extend(["QuotaExceededError"; 3]);
        expected.extend(["1 null", "400000 9000"]);
        assert_eq!(messages(&mut v), expected);
        assert_eq!(url(&v), PAGE);
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn traversal_dispatches_state_before_hash_and_keeps_the_realm() {
    big_stack(|| {
        let (mut v, mock) = page("");
        run(
            &mut v,
            r##"
            window.onpopstate=e=>console.log("pop", e.state, history.state, location.hash, e.isTrusted);
            window.addEventListener("hashchange", e=>console.log("hash",e.oldURL,e.newURL));
            history.replaceState(1, "", "#a");
            history.pushState(2, "", "#b");
            history.pushState(3, "", "#c");
            history.go(-2);
        "##,
        );
        assert!(messages(&mut v).is_empty());
        pump(&mut v);
        assert_eq!(
            messages(&mut v),
            [
                "pop 1 1 #a true",
                "hash https://a.test/dir/page?a=1#c https://a.test/dir/page?a=1#a",
            ]
        );
        run(&mut v, "history.forward()");
        pump(&mut v);
        assert_eq!(messages(&mut v)[0], "pop 2 2 #b true");
        run(&mut v, "history.pushState(4, '', '/new'); history.go(300)");
        pump(&mut v);
        assert_eq!(url(&v), "https://a.test/new");
        assert!(!v.can_go_forward());
        assert!(messages(&mut v).is_empty());
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn hash_updates_replace_or_push_and_removing_a_fragment_does_not_reload() {
    big_stack(|| {
        let (mut v, mock) = loaded("");
        run(
            &mut v,
            "window.onhashchange=()=>console.log(location.href, history.length); location.hash='one two'",
        );
        assert_eq!(url(&v), PAGE);
        pump(&mut v);
        assert_eq!(
            messages(&mut v),
            ["https://a.test/dir/page?a=1#one%20two 2"]
        );
        run(&mut v, "location.replace('#next')");
        pump(&mut v);
        assert_eq!(messages(&mut v), ["https://a.test/dir/page?a=1#next 2"]);
        run(&mut v, "location.hash='#next'");
        pump(&mut v);
        assert!(messages(&mut v).is_empty());
        run(&mut v, "location.hash=''");
        pump(&mut v);
        assert_eq!(messages(&mut v), ["https://a.test/dir/page?a=1# 3"]);
        assert!(mock.calls().is_empty());
    });
}

/// A script that goes to a fragment reads the new address on its next line, and each one is an
/// entry of the history. The page scrolls and hears `hashchange` afterwards.
#[test]
fn going_to_a_fragment_changes_the_address_at_once() {
    big_stack(|| {
        let (mut v, mock) =
            loaded("<div style='height:3000px'></div><p id=a>a</p><div style='height:3000px'>");
        run(
            &mut v,
            "onhashchange=e=>console.log('event',e.oldURL.split('?')[1],e.newURL.split('?')[1]);
             location.hash='a';console.log(location.hash,document.URL===location.href,history.length);
             history.pushState('s','','#b');console.log(location.hash,history.state,history.length);
             location.href='#a';console.log(location.hash,history.state,history.length);
             location.hash='#a';console.log(history.length);
             location.replace('#c');console.log(location.hash,history.length);location.hash='a'",
        );
        assert_eq!(
            messages(&mut v),
            ["#a true 2", "#b s 3", "#a null 4", "4", "#c 4"]
        );
        pump(&mut v);
        assert_eq!(
            messages(&mut v),
            [
                "event a=1#start a=1#a",
                "event a=1#b a=1#a",
                "event a=1#a a=1#c",
                "event a=1#c a=1#a"
            ]
        );
        assert!(v.scroll_y() > 2900., "{}", v.scroll_y());
        assert_eq!(v.history_position(), Some((4, 5)));
        for hash in ["c", "b", "a", "start"] {
            v.go_back().unwrap();
            pump(&mut v);
            assert_eq!(v.url().unwrap().fragment(), Some(hash));
        }
        assert!(mock.calls().is_empty());
    });
}

/// What was asked for before a fragment still happens: only another load replaces a load.
#[test]
fn a_fragment_does_not_stop_a_load() {
    big_stack(|| {
        let (mut v, mock) = loaded("");
        respond(&mock, "https://a.test/go", "gone");
        run(&mut v, "location.href='/go';location.hash='x'");
        pump(&mut v);
        assert_eq!(url(&v), "https://a.test/go");
    });
}

#[test]
fn assignments_resolve_at_call_time_and_only_the_latest_navigation_runs() {
    big_stack(|| {
        for (command, target) in [
            ("location.assign('landing')", "https://a.test/other/landing"),
            ("window.location='/go'", "https://a.test/go"),
            ("document.location='/go'", "https://a.test/go"),
            ("location.href='/go'", "https://a.test/go"),
            ("location.pathname='a b'", "https://a.test/a%20b?a=1#start"),
            (
                "location.search='?a=b c'",
                "https://a.test/dir/page?a=b%20c#start",
            ),
        ] {
            let (mut v, mock) = loaded("<base href='/other/'>");
            respond(
                &mock,
                target,
                "<script>console.log(history.length)</script>",
            );
            run(&mut v, &format!("location.assign('unused'); {command}"));
            assert!(mock.calls().is_empty());
            pump(&mut v);
            assert_eq!(messages(&mut v), ["2"], "{command}");
            assert_eq!(url(&v), target);
            assert_eq!(mock.calls().len(), 1);
            run(&mut v, "location.replace('/third')");
            respond(&mock, "https://a.test/third", "third");
            pump(&mut v);
            assert_eq!(url(&v), "https://a.test/third");
            v.go_back().unwrap();
            assert_eq!(url(&v), PAGE);
        }
    });
}

/// As in browsers: Back does not lead to a page that only passed the user on.
#[test]
fn a_page_that_goes_on_before_it_has_loaded_replaces_its_history_entry() {
    big_stack(|| {
        for (html, back) in [
            ("<script>location.href='/next'</script>", false),
            ("<script>location='/next'</script>", false),
            (
                "<script>onload=()=>location.assign('/next')</script>",
                false,
            ),
            (
                "<script>onload=()=>setTimeout(()=>location.assign('/next'))</script>",
                true,
            ),
        ] {
            let (mut v, mock) = loaded("<p>first</p>");
            respond(&mock, "https://a.test/next", "<p>next</p>");
            respond(&mock, "https://a.test/pass", html);
            run(&mut v, "location.href='/pass'");
            for _ in 0..6 {
                pump(&mut v);
            }
            assert_eq!(url(&v), "https://a.test/next", "{html}");
            v.go_back();
            pump(&mut v);
            // A page that goes on by itself after it has loaded does so again.
            let entry = if back { "/pass" } else { "/dir/page?a=1#start" };
            assert!(url(&v).ends_with(entry), "{html}: {}", url(&v));
        }
    });
}

#[test]
fn same_origin_state_survives_reload_and_cross_origin_redirects_never_see_it() {
    big_stack(|| {
        let (mut v, mock) = view(AllowAll);
        respond(
            &mock,
            PAGE,
            "<script>console.log(history.length, history.state)</script>",
        );
        v.load_url(PAGE);
        assert_eq!(messages(&mut v), ["1 null"]);
        run(
            &mut v,
            "history.replaceState('private',''); location.reload()",
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["1 private"]);
        run(
            &mut v,
            "history.pushState('private','','#two'); history.go(0)",
        );
        mock.respond(PAGE, 302, &[("Location", "https://b.test/")], b"");
        respond(
            &mock,
            "https://b.test/",
            "<script>console.log(history.length, history.state, location.origin)</script>",
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["2 null https://b.test"]);
        respond(
            &mock,
            PAGE,
            "<script>console.log(history.state, location.origin)</script>",
        );
        v.go_back().unwrap();
        assert_eq!(messages(&mut v), ["private https://a.test"]);
        assert_eq!(mock.calls().len(), 5);
    });
}

#[test]
fn a_script_request_can_be_stopped_superseded_or_denied_by_the_embedder() {
    struct Delegate;
    impl EmbedderDelegate for Delegate {
        fn navigation_request(&self, req: &NavigationRequest) -> NavigationDecision {
            if req.cause == NavigationCause::Script {
                NavigationDecision::Deny
            } else {
                NavigationDecision::Allow
            }
        }
    }
    big_stack(|| {
        let (mut v, mock) = view(Delegate);
        v.load_html(
            "<script>location.assign('/blocked')</script>",
            Url::parse(PAGE).unwrap(),
        );
        pump(&mut v);
        assert!(v.drain_events().iter().any(|e| matches!(
            e,
            ViewEvent::LoadFailed {
                error: lodestone::LoadError::Denied,
                ..
            }
        )));
        run(&mut v, "location.hash='blocked'");
        pump(&mut v);
        assert_eq!(url(&v), PAGE);
        v.drain_events();
        run(&mut v, "location.href='/stopped'");
        v.stop();
        pump(&mut v);
        assert!(
            !v.drain_events()
                .iter()
                .any(|e| matches!(e, ViewEvent::LoadFailed { .. }))
        );
        assert!(mock.calls().is_empty());
        run(&mut v, "location.href='/ignored'");
        v.set_load_mode(LoadMode::Deferred);
        v.load_html("replacement", Url::parse("https://a.test/new").unwrap());
        pump(&mut v);
        assert_eq!(url(&v), "https://a.test/new");
    });
}

#[test]
fn script_reload_is_bounded_to_one_per_pump_and_timers_wake_the_view() {
    big_stack(|| {
        let (mut v, mock) = view(AllowAll);
        respond(&mock, PAGE, "<script>location.reload()</script>");
        v.load_url(PAGE);
        assert_eq!(mock.calls().len(), 1);
        for i in 2..5 {
            assert!(v.pump(Instant::now()).next_wakeup.is_some());
            assert_eq!(mock.calls().len(), i);
        }
        v.stop();
        pump(&mut v);
        assert_eq!(mock.calls().len(), 4);
        run(&mut v, "setTimeout(()=>{location.hash='timer'},0)");
        let now = Instant::now() + std::time::Duration::from_secs(1);
        assert!(v.pump(now).next_wakeup.is_some());
        v.pump(now);
        assert_eq!(v.url().unwrap().fragment(), Some("timer"));
    });
}

#[test]
fn manual_scroll_restoration_leaves_the_current_position_alone() {
    big_stack(|| {
        for manual in [false, true] {
            let (mut v, _) = loaded(
                "<div style='height:1400px'></div><div id=end style='height:1100px'>end</div>",
            );
            if manual {
                run(&mut v, "history.scrollRestoration='manual'");
            }
            run(&mut v, "location.hash='end'");
            pump(&mut v);
            let bottom = v.scroll_y();
            assert!(bottom > 1000.);
            v.go_back().unwrap();
            assert_eq!(v.scroll_y(), if manual { bottom } else { 0. });
        }
    });
}

const FORM: &str = "<form id=f method=post action=/send><input id=x name=x value=a>\
        <button id=go name=b value=1 formaction=/override>go</button></form>";
const BIND: &str = "const f=document.querySelector('#f'), go=document.querySelector('#go'), x=document.querySelector('#x');";

#[test]
fn request_submit_dispatches_synchronously_and_snapshots_before_returning() {
    big_stack(|| {
        let (mut v, mock) = page(FORM);
        respond(&mock, "https://a.test/override", "ok");
        run(&mut v, BIND);
        run(
            &mut v,
            r#"
            console.log(f instanceof HTMLFormElement);
            let cancel=true;
            f.onsubmit=e=>{
                console.log(e.submitter===go,e.bubbles,e.cancelable);
                f.requestSubmit();
                if (cancel) e.preventDefault();
                x.value="inside";
            };
            f.requestSubmit(go);
            console.log("after");
        "#,
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["true", "true true true", "after"]);
        assert!(mock.calls().is_empty());
        run(
            &mut v,
            "cancel=false; x.value='before'; f.requestSubmit(go); x.value='after'; go.remove()",
        );
        assert_eq!(messages(&mut v), ["true true true"]);
        assert!(mock.calls().is_empty());
        pump(&mut v);
        let calls = mock.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].method, Method::Post);
        assert_eq!(calls[0].body.as_deref(), Some(&b"x=inside&b=1"[..]));
        assert_eq!(url(&v), "https://a.test/override");
    });
}

#[test]
fn submit_skips_the_event_and_request_submit_checks_ownership() {
    big_stack(|| {
        let (mut v, mock) = page(&format!(
            "{FORM}<form><button id=other>other</button></form>"
        ));
        respond(&mock, "https://a.test/get?x=a", "ok");
        run(&mut v, BIND);
        run(
            &mut v,
            r#"
            for (const b of [x, document.querySelector('#other')]) {
                try { f.requestSubmit(b); } catch(e) { console.log(e.name); }
            }
            f.addEventListener("submit",e=>{console.log(e.submitter===null);e.preventDefault()});
            f.requestSubmit();
            f.setAttribute("action", "/get");
            f.setAttribute("method","get");
            f.submit();
            x.value="new";
        "#,
        );
        assert_eq!(messages(&mut v), ["TypeError", "NotFoundError", "true"]);
        pump(&mut v);
        assert_eq!(url(&v), "https://a.test/get?x=a");
        assert_eq!(mock.calls()[0].method, Method::Get);
    });
}

#[test]
fn detached_and_inert_forms_cannot_submit_or_navigate_the_active_document() {
    big_stack(|| {
        let (mut v, mock) = page(FORM);
        run(&mut v, BIND);
        run(
            &mut v,
            r#"
            f.remove(); f.submit(); f.requestSubmit();
            const doc=new DOMParser().parseFromString("<form action='/leak'></form>", "text/html");
            console.log(doc.location===null);
            doc.querySelector("form").submit();
            doc.querySelector("form").requestSubmit();
            doc.location="/inert";
        "#,
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["true"]);
        assert!(mock.calls().is_empty());
        assert_eq!(url(&v), PAGE);
    });
}

#[test]
fn meta_csp_form_action_applies_to_script_submissions_and_overrides() {
    big_stack(|| {
        let (mut v, mock) = page(&format!(
            "<meta http-equiv=content-security-policy content=\"form-action 'none'\">{FORM}"
        ));
        run(&mut v, BIND);
        for submit in ["f.requestSubmit(go)", "f.submit()"] {
            run(&mut v, submit);
            pump(&mut v);
            assert!(v.drain_events().iter().any(|e| matches!(
                e,
                ViewEvent::FormSubmissionBlocked {
                    reason: SubmissionBlocked::ContentSecurityPolicy,
                    ..
                }
            )));
        }
        assert!(mock.calls().is_empty());
        assert_eq!(url(&v), PAGE);
    });
}

#[test]
fn csp_rechecks_redirects_in_both_load_modes_even_without_a_referrer() {
    big_stack(|| {
        for mode in [LoadMode::Immediate, LoadMode::Deferred] {
            let (mut v, mock) = view(AllowAll);
            mock.respond(
                PAGE,
                200,
                &[
                    ("Content-Type", "text/html"),
                    ("Content-Security-Policy", "form-action 'self'"),
                ],
                b"<form rel=noreferrer method=post action=/send><input name=a value=x></form>",
            );
            v.load_url(PAGE);
            v.drain_events();
            mock.respond(
                "https://a.test/send",
                307,
                &[("Location", "https://b.test/receive")],
                b"",
            );
            respond(&mock, "https://b.test/receive", "must not load");
            v.set_load_mode(mode);
            run(&mut v, "document.querySelector('form').submit()");
            let deadline = Instant::now() + std::time::Duration::from_secs(5);
            loop {
                pump(&mut v);
                if v.drain_events()
                    .iter()
                    .any(|e| matches!(e, ViewEvent::LoadFailed { .. }))
                {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "no blocked navigation for {mode:?}"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let calls = mock.calls();
            assert_eq!(calls.len(), 2);
            assert_eq!(calls[1].url.as_str(), "https://a.test/send");
            assert_eq!(calls[1].method, Method::Post);
        }
    });
}

#[test]
fn quota_failures_are_atomic_and_opaque_urls_cannot_be_rewritten_as_web_urls() {
    big_stack(|| {
        let (mut v, _) = page("");
        run(
            &mut v,
            r#"
          try { for(let i=1;i<=260;i++) history.pushState(i,""); }
          catch (e) { console.log(e.name,history.length,history.state); }
          try { location.href="/"+ "a".repeat(17000); } catch (e) { console.log(e.name); }
        "#,
        );
        assert_eq!(
            messages(&mut v),
            ["QuotaExceededError 256 255", "QuotaExceededError"]
        );
        assert_eq!(url(&v), PAGE);
        let (mut v, _) = view(AllowAll);
        v.load_html("<!doctype html>", Url::parse("about:blank").unwrap());
        run(
            &mut v,
            r##"
          history.replaceState(1, "", "#here");
          for (const url of ["https://a.test/", "about:other", "about:blank?x"]) {
            try { history.replaceState(null,"",url); } catch(e) { console.log(e.name); }
          }
        "##,
        );
        assert_eq!(messages(&mut v), ["SecurityError"; 3]);
        assert_eq!(url(&v), "about:blank#here");
    });
}

#[test]
fn a_web_page_cannot_navigate_to_a_file_using_location_or_a_form() {
    big_stack(|| {
        for script in [
            "location.href='file:///not-read'",
            "document.querySelector('form').submit()",
        ] {
            let (mut v, mock) = page("<form action='file:///not-read'></form>");
            v.drain_events();
            run(&mut v, script);
            pump(&mut v);
            assert!(v.drain_events().iter().any(|e| matches!(
                e,
                ViewEvent::LoadFailed {
                    error: lodestone::LoadError::Blocked(_),
                    ..
                }
            )));
            assert!(mock.calls().is_empty());
        }
    });
}

#[test]
fn lifecycle_order_name_and_modified_header() {
    big_stack(|| {
        let (mut v, mock) = view(AllowAll);
        let a = "https://a.test/p";
        let b = "https://a.test/q";
        let other = "https://b.test/r";
        mock.respond(
            a,
            200,
            &[
                ("Content-Type", "text/html"),
                ("Last-Modified", "Tue, 15 Nov 1994 12:45:26 GMT"),
            ],
            br#"<!doctype html><script>
 const last=document.lastModified;
 console.log(document.readyState,/^\d\d\/\d\d\/1994 \d\d:\d\d:\d\d$/.test(last),new Date(last).toISOString());
 window.name="saved";
 document.onreadystatechange=()=>console.log(document.readyState);
 document.addEventListener("DOMContentLoaded",()=>console.log("dom"));
 window.onload=()=>console.log("loaded");
 window.onpageshow=e=>console.log("shown",e.persisted);
 window.onbeforeunload=e=>{e.preventDefault();console.log("before")};
 window.onpagehide=e=>console.log("hidden",e.persisted);window.onunload=()=>console.log("gone");
 </script>"#,
        );
        respond(&mock, b, "<script>console.log(window.name)</script>");
        respond(
            &mock,
            other,
            "<script>console.log(window.name.length)</script>",
        );
        v.load_url(a);
        assert_eq!(
            messages(&mut v),
            [
                "loading true 1994-11-15T12:45:26.000Z",
                "interactive",
                "dom",
                "complete",
                "loaded",
                "shown false"
            ]
        );
        v.load_url(b);
        assert_eq!(
            messages(&mut v),
            ["before", "hidden false", "gone", "saved"]
        );
        v.load_url(other);
        assert_eq!(messages(&mut v), ["0"]);
    });
}

#[test]
fn navigation_entries_track_history_fragment_and_traversal() {
    big_stack(|| {
        let (mut v, mock) = loaded("");
        run(
            &mut v,
            r#"
 const nav=navigation,first=nav.currentEntry.key;
 history.pushState({value:2},"","?other");
 const second=nav.currentEntry;
 console.log(second.index,nav.canGoBack,nav.canGoForward,second.getState().value);
 const s={value:3};nav.updateCurrentEntry({state:s});s.value=4;
 console.log(second===nav.currentEntry,second.getState().value);
 nav.oncurrententrychange=e=>console.log(e.navigationType,e.from.index);
 const move=nav.navigate('#test',{state:{value:5}});
 move.committed.then(e=>console.log('committed',e.index,e.getState().value));
 move.finished.then(e=>console.log('finished',e.url===location.href));
 "#,
        );
        assert_eq!(messages(&mut v), ["1 true false 2", "true 3"]);
        pump(&mut v);
        assert_eq!(
            messages(&mut v),
            ["push 1", "committed 2 5", "finished true"]
        );
        run(
            &mut v,
            "nav.back().finished.then(e=>console.log(e===second,nav.canGoForward,e.getState().value))",
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["traverse 2", "true true 3"]);
        run(&mut v, "nav.forward();");
        pump(&mut v);
        assert_eq!(messages(&mut v), ["traverse 1"]);
        run(&mut v, "nav.traverseTo(first);");
        pump(&mut v);
        assert_eq!(messages(&mut v), ["traverse 2"]);
        run(&mut v, "location.hash='last'");
        pump(&mut v);
        run(
            &mut v,
            "console.log(nav.entries().length,nav.currentEntry.url===document.URL,second.index)",
        );
        assert_eq!(messages(&mut v), ["push 0", "2 true -1"]);
        assert!(mock.calls().is_empty());
    });
}
#[test]
fn navigation_interception_waits_and_propagates_errors() {
    big_stack(|| {
        let (mut v, mock) = page("");
        run(
            &mut v,
            r#"
 const n=navigation;
 n.onnavigate=e=>{console.log(e.navigationType,e.canIntercept);
    if(e.canIntercept)e.intercept({scroll:"manual",focusReset:"manual",handler:async()=>{
     await Promise.resolve();
     if(e.info==="bad")throw Error("rejected");
     console.log("handled",location.pathname);
    }});
 };
 n.onnavigatesuccess=()=>console.log("success");
 n.onnavigateerror=e=>console.log("error",e.error.name);
 const result=n.navigate('/route',{state:42});
 result.committed.then(e=>console.log("commit",e.getState()));
 result.finished.then(e=>console.log("finish",e===n.currentEntry));
 "#,
        );
        assert_eq!(
            messages(&mut v),
            [
                "push true",
                "commit 42",
                "handled /route",
                "success",
                "finish true"
            ]
        );
        run(
            &mut v,
            r#"n.navigate('/reject',{info:'bad'}).finished.catch(e=>console.log(e.message))"#,
        );
        assert_eq!(messages(&mut v), ["push true", "error Error", "rejected"]);
        run(
            &mut v,
            r#"n.navigate("javascript:void(0)").finished.catch(e=>console.log(e.name))"#,
        );
        assert_eq!(messages(&mut v), ["error SecurityError", "SecurityError"]);
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn navigation_cannot_intercept_a_cross_origin_load_or_bypass_the_delegate() {
    big_stack(|| {
        struct DenyExternal;
        impl EmbedderDelegate for DenyExternal {
            fn navigation_request(&self, req: &NavigationRequest) -> NavigationDecision {
                if req.url.host_str() == Some("a.test") {
                    NavigationDecision::Allow
                } else {
                    NavigationDecision::Deny
                }
            }
        }
        let (mut v, net) = view(DenyExternal);
        respond(&net, PAGE, "<body>");
        v.load_url(PAGE);
        messages(&mut v);
        run(
            &mut v,
            r#"
 navigation.onnavigate=e=>{try{e.intercept()}catch(err){console.log(e.canIntercept,err.name)}};
 navigation.navigate("https://b.test/").finished.catch(e=>console.log(e.name));
 "#,
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["false SecurityError", "SecurityError"]);
        assert_eq!(url(&v), PAGE);
        assert_eq!(net.calls().len(), 1);
    });
}

#[test]
fn submitter_formdata_edits_go_through_navigation_and_reset_is_cancelable() {
    big_stack(|| {
        let (mut v, mock) = page(FORM);
        respond(&mock, "https://a.test/override", "ok");
        run(&mut v, BIND);
        run(
            &mut v,
            r#"
 const reset=document.createElement('button');reset.type="reset";f.append(reset);x.value="edit";reset.click();
 go.formTarget="_self";go.formMethod="post";go.formEnctype="application/x-www-form-urlencoded";
 console.log(x.value,new FormData(f,go).get('b'),go.getAttribute("formtarget"));
 f.onsubmit=e=>console.log(e instanceof SubmitEvent,e.submitter===go);
 f.onformdata=e=>{console.log(e instanceof FormDataEvent,e.formData.get("x"));e.formData.set("x","new");e.formData.append("ok","1")};
 f.requestSubmit(go);
 "#,
        );
        assert_eq!(messages(&mut v), ["a 1 _self", "true true", "true a"]);
        pump(&mut v);
        let calls = mock.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].body.as_deref(), Some(&b"x=new&b=1&ok=1"[..]));
    });
}

#[test]
fn formdata_and_scripted_submissions_carry_dirname_entries() {
    big_stack(|| {
        let (mut v, mock) = page(
            r#"<form method=post action=/result>
             <div dir=rtl><input name=x value=1 dirname=x.dir><textarea name=t dirname=t.dir>y</textarea></div>
             <button name=go value=1>go</button></form>"#,
        );
        respond(&mock, "https://a.test/result", "ok");
        run(
            &mut v,
            r#"
 const f=document.forms[0];
 console.log(new FormData(f).get("x.dir"), new FormData(f).get("t.dir"));
 f.requestSubmit(f.querySelector("button"));
 "#,
        );
        assert_eq!(messages(&mut v), ["rtl rtl"]);
        pump(&mut v);
        let calls = mock.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            calls[0].body.as_deref(),
            Some(&b"x=1&x.dir=rtl&t=y&t.dir=rtl&go=1"[..])
        );
    });
}

#[test]
fn same_document_history_restores_custom_control_state() {
    big_stack(|| {
        let (mut v, _) = page("<form><x-amount name=amt></x-amount></form>");
        run(
            &mut v,
            r#"
 class Amount extends HTMLElement {
 static formAssociated=true;
 constructor(){super();this.i=this.attachInternals();this.i.setFormValue("12","twelve")}
 formStateRestoreCallback(state,mode){console.log(state,mode)}
 }
 customElements.define("x-amount",Amount);
 history.pushState({},'','#B');
 document.querySelector("x-amount").i.setFormValue("17","seventeen");
 history.back();
 "#,
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["twelve restore"]);
    });
}

#[test]
fn document_metadata_uses_final_request_referrer_and_never_relaxes_domain() {
    big_stack(|| {
        let (mut v, mock) = view(AllowAll);
        v.set_load_mode(LoadMode::Immediate);
        respond(
            &mock,
            PAGE,
            "<!doctype html><meta name=referrer content=origin><a href='test'>next</a>",
        );
        respond(
            &mock,
            "https://a.test/dest",
            "<!doctype html><script>document.dir='rtl';console.log(document.referrer,document.characterSet===document.inputEncoding,document.charset===document.inputEncoding,document.contentType,document.domain,document.dir,document.documentURI===document.URL,document.currentScript.localName);try{document.domain='test'}catch(e){console.log(e.name)}</script>",
        );
        v.load_url(PAGE);
        pump(&mut v);
        messages(&mut v);
        run(
            &mut v,
            "console.log(document.querySelector('a').href,document.referrer==='');location.href='/dest'",
        );
        assert_eq!(messages(&mut v), ["https://a.test/dir/test true"]);
        pump(&mut v);
        assert_eq!(
            messages(&mut v),
            [
                "https://a.test/ true true text/html a.test rtl true script",
                "SecurityError"
            ]
        );
    });
}

/// What an embedder needs to continue a navigation in another view: the request tells it whether the
/// page may be named, and the other view names no more than the origin.
#[test]
fn a_page_opened_for_another_view_knows_the_origin_that_led_to_it() {
    #[derive(Clone, Default)]
    struct Stay(Arc<std::sync::Mutex<Vec<Option<String>>>>);
    impl EmbedderDelegate for Stay {
        fn navigation_request(&self, r: &NavigationRequest) -> NavigationDecision {
            if r.url.as_str().starts_with("https://a.test") {
                return NavigationDecision::Allow;
            }
            let referrer = r.referrer.as_ref().map(ToString::to_string);
            self.0.lock().unwrap().push(referrer);
            NavigationDecision::Deny
        }
    }
    big_stack(|| {
        let stay = Stay::default();
        let (mut v, mock) = view(stay.clone());
        for (url, policy) in [(PAGE, "origin"), ("https://a.test/quiet", "no-referrer")] {
            respond(
                &mock,
                url,
                &format!("<meta name=referrer content={policy}>"),
            );
            v.load_url(url);
            pump(&mut v);
            run(&mut v, "location.href='https://b.test/'");
            pump(&mut v);
        }
        let seen = stay.0.lock().unwrap().clone();
        assert_eq!(seen, [Some("https://a.test/".to_owned()), None]);

        let (mut v, mock) = view(AllowAll);
        v.set_load_mode(LoadMode::Immediate);
        let say = "<script>console.log(document.referrer)</script>";
        respond(&mock, "https://b.test/x", say);
        let target = Url::parse("https://b.test/x").unwrap();
        v.load_url_from(
            target,
            Url::parse("https://a.test/dir/page?a=1#start").unwrap(),
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["https://a.test/"]);
        // Nobody leads to a reload.
        v.reload().unwrap();
        pump(&mut v);
        assert_eq!(messages(&mut v), [""]);
        let sent: Vec<_> = (mock.calls().iter())
            .map(|c| c.referrer.as_ref().map(ToString::to_string))
            .collect();
        assert_eq!(sent, [Some("https://a.test/".to_owned()), None]);
    });
}

#[test]
fn first_submission_fires_formdata_after_the_page_removes_fetch_globals() {
    big_stack(|| {
        let (mut v, mock) = page(FORM);
        respond(&mock, "https://a.test/override", "ok");
        run(&mut v, BIND);
        run(
            &mut v,
            r#"
            for(const k of ["FormData","FormDataEvent","Request","Response","Headers","fetch"])delete globalThis[k];
            f.onformdata=e=>{
                console.log(e.type,e.bubbles,e.formData.get("b"),typeof FormData);
                e.formData.set("x","changed");
            };
            f.requestSubmit(go);
        "#,
        );
        assert_eq!(messages(&mut v), ["formdata true 1 undefined"]);
        pump(&mut v);
        let calls = mock.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].body.as_deref(), Some(&b"x=changed&b=1"[..]));
    });
}

#[test]
fn same_document_history_restores_private_form_entries_without_page_iterators() {
    big_stack(|| {
        let (mut v, _) = page("<form><x-amount name=amt></x-amount></form>");
        run(
            &mut v,
            r##"
            const Original=FormData;
            const append=Original.prototype.append;
            const data=new Original();
            data.append("k","saved");data.append("k","again");
            data.append("f",new File(["abc"],"a.txt"));
            class Field extends HTMLElement {
                static formAssociated=true;
                constructor(){super();this.i=this.attachInternals()}
                formStateRestoreCallback(state,mode){
                    append.call(state,"k","local");
                    console.log(mode,state instanceof Original,state.getAll("k").join(),state.get("f").name);
                }
            }
            customElements.define("x-amount",Field);
            const el=document.querySelector("x-amount");
            const trap=()=>{throw Error("replaced operation")};
            Original.prototype[Symbol.iterator]=trap;
            el.i.setFormValue(data,data);
            data.append("k","later");
            data.set("k","mutated");
            console.log(new Original(document.forms[0]).getAll("k").join());
            history.pushState({},"","#B");
            el.i.setFormValue("next");
            Object.defineProperty(el,"isConnected",{get:trap});
            Original.prototype.append=trap;
            window.FormData=trap;
            history.back();
        "##,
        );
        pump(&mut v);
        assert_eq!(
            messages(&mut v),
            ["saved,again", "restore true saved,again,local a.txt"]
        );
    });
}

#[test]
fn navigation_uses_the_original_target_event_signal_and_history_operations() {
    big_stack(|| {
        let (mut v, mock) = page("");
        run(
            &mut v,
            r#"
            let hits=0;
            const trap=()=>{++hits;throw Error("unexpected navigation hook")};
            const Base=NavigationHistoryEntry, EventClass=NavigateEvent;
            Object.setPrototypeOf(Base,class extends EventTarget{constructor(){super();trap()}});
            Object.setPrototypeOf(EventClass,class extends Event{constructor(){super('wrong');trap()}});
            const n=navigation;
            const orig=Object.getOwnPropertyDescriptor(AbortController.prototype,"signal");
            Object.defineProperty(AbortController.prototype,"signal",{get:trap});
            History.prototype.pushState=trap;
            String.prototype.indexOf=trap;
            String.prototype.slice=trap;
            n.onnavigate=e=>{
                console.log(e instanceof EventClass,e.signal instanceof AbortSignal,e.navigationType);
                e.intercept({handler(){console.log("handled")}});
            };
            const move=n.navigate('/new#field',{state:{ok:true}});
            move.finished.then(e=>console.log(e instanceof Base,e.getState().ok,hits),e=>console.log("failed",e.name));
            Object.defineProperty(AbortController.prototype,"signal",orig);
        "#,
        );
        assert_eq!(
            messages(&mut v),
            ["true true push", "handled", "true true 0"]
        );
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn navigation_rechecks_interception_after_reading_script_options() {
    big_stack(|| {
        let (mut v, mock) = page("");
        run(
            &mut v,
            r#"
            const n=navigation;
            n.onnavigate=e=>{
                let calls=0;
                try{e.intercept({get handler(){
                    for(let i=0;i<32;i++)e.intercept({handler(){calls++}});
                    return ()=>{calls++};
                }})}catch(err){console.log(err.name)}
                n.onnavigatesuccess=()=>console.log("count",calls);
            };
            n.navigate('/next');
        "#,
        );
        assert_eq!(messages(&mut v), ["QuotaExceededError", "count 32"]);
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn entry_creation_ignores_reparented_classes_and_brands_are_distinct() {
    big_stack(|| {
        let (mut v, mock) = page("");
        run(
            &mut v,
            r#"
            const H=NavigationHistoryEntry;
            Object.setPrototypeOf(H,class extends EventTarget{constructor(){super();throw Error("unexpected constructor")}});
            history.pushState({msg:"saved"},"","?two");
            const n=navigation;
            console.log(n.entries().length,n.currentEntry instanceof H,n.currentEntry.getState().msg);
            n.onnavigate=e=>{
                try{H.prototype.getState.call(e)}catch(err){console.log(err.name)}
                try{e.intercept.call(n.currentEntry)}catch(err){console.log(err.name)}
                e.intercept();
            };
            n.navigate('/last');
        "#,
        );
        assert_eq!(messages(&mut v), ["2 true saved", "TypeError", "TypeError"]);
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn inert_document_addresses_give_no_fetch_or_navigation_host() {
    big_stack(|| {
        let (mut v, mock) = page("<base href='/active/'><body>");
        run(
            &mut v,
            r#"
            const p=new DOMParser();
            const doc=p.parseFromString('<base href="other/"><img src="pic"><a href="link">x</a><form action="post"></form>',"text/html");
            for(const d of [doc,doc.cloneNode(true)]){
                console.log(d.location,d.defaultView,d.baseURI,d.querySelector("a").href);
                d.location="/forbidden";
                d.querySelector("a").click();
                d.querySelector("form").submit();
                d.querySelector("img").src="new-pic";
                d.querySelector("base").href="javascript:alert(1)";
                console.log(d.baseURI);
            }
        "#,
        );
        pump(&mut v);
        let resolved = "null null https://a.test/dir/other/ https://a.test/dir/other/link";
        assert_eq!(messages(&mut v), [resolved, PAGE, resolved, PAGE]);
        assert_eq!(url(&v), PAGE);
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn inert_images_do_not_resolve_against_the_active_pages_base() {
    big_stack(|| {
        let (mut v, mock) = page("<base href='/active/'><body>");
        run(
            &mut v,
            r#"
            const parsed=Document.parseHTMLUnsafe('<img src="inert.png">');
            const img=parsed.querySelector("img");
            console.log(img.baseURI,img.src,img.complete,img.currentSrc==="");
            document.querySelector("base").setAttribute("href","/changed/");
            console.log(img.src);
        "#,
        );
        pump(&mut v);
        assert_eq!(
            messages(&mut v),
            ["about:blank inert.png false true", "inert.png"]
        );
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn request_submit_guards_only_the_form_already_dispatching() {
    big_stack(|| {
        let (mut v, mock) = page("<form id=a><input></form><form id=b><button>go</button></form>");
        run(
            &mut v,
            r#"
            const [a,b]=document.forms, events=[];
            a.firstChild.oninvalid=()=>events.push("invalid");
            a.onsubmit=e=>{
                e.preventDefault();
                events.push("outer");
                a.firstChild.required=true;
                a.requestSubmit();
                b.requestSubmit(b.firstChild);
                events.push("end");
            };
            b.onsubmit=e=>{e.preventDefault();events.push(e.submitter===b.firstChild?"inner":"unexpected")};
            a.requestSubmit();
            console.log(events.join(),a.requestSubmit.length);
        "#,
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["outer,inner,end 0"]);
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn request_submit_recovers_when_a_listener_adopts_the_submitting_form() {
    big_stack(|| {
        let (mut v, mock) = page("<form id=a></form><form id=b></form>");
        run(
            &mut v,
            r#"
            const [a,b]=document.forms, events=[];
            const inert=new DOMParser().parseFromString("<p></p>","text/html");
            a.addEventListener("submit",e=>{
                e.preventDefault();
                events.push("move");
                inert.adoptNode(a);
            },{once:true});
            b.onsubmit=e=>{e.preventDefault();events.push("next")};
            try{a.requestSubmit()}catch(e){events.push(e.name)}
            b.requestSubmit();
            document.body.appendChild(document.adoptNode(a));
            a.onsubmit=e=>{e.preventDefault();events.push("back")};
            a.requestSubmit();
            console.log(events.join());
        "#,
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["move,next,back"]);
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn request_submit_checks_submitters_but_does_not_validate_inactive_forms() {
    big_stack(|| {
        let (mut v, mock) = page("<form><input required></form>");
        run(
            &mut v,
            r#"
            const f=document.forms[0], events=[];
            const inert=new DOMParser().parseFromString("<form><input required></form>","text/html");
            f.remove();
            f.firstChild.addEventListener("invalid",()=>events.push("invalid"));
            f.addEventListener("submit",()=>events.push("submit"));
            for(const form of [f,inert.querySelector("form")]){
                try{form.requestSubmit(form.firstChild)}catch(e){events.push(e.name)}
                try{form.requestSubmit()}catch(e){events.push(e.name)}
            }
            events.push("check");
            f.checkValidity();
            console.log(events.join());
        "#,
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["TypeError,TypeError,check,invalid"]);
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn a_formnovalidate_submitter_skips_validation_for_request_submit_and_click() {
    big_stack(|| {
        let (mut v, mock) = page(
            "<form method=post action=/send><input required name=x>\
             <button id=plain>plain</button><button id=skip name=b value=1>skip</button></form>",
        );
        respond(&mock, "https://a.test/send", "ok");
        run(
            &mut v,
            r#"
            const f=document.forms[0], plain=document.querySelector('#plain'),
                skip=document.querySelector('#skip');
            f.querySelector('input').oninvalid=()=>console.log("invalid");
            f.onsubmit=e=>console.log("submit",e.submitter.id);
            skip.formNoValidate=true;
            console.log(skip.getAttribute("formnovalidate"),plain.formNoValidate);
            f.requestSubmit(plain);
            plain.click();
        "#,
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), [" false", "invalid", "invalid"]);
        assert!(mock.calls().is_empty());
        run(&mut v, "f.requestSubmit(skip)");
        pump(&mut v);
        assert_eq!(messages(&mut v), ["submit skip"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].body.as_deref(), Some(&b"x=&b=1"[..]));
        // The same through the activation behaviour of the button.
        let (mut v, mock) = page(
            "<form method=post action=/send><input required name=x>\
             <button formnovalidate>skip</button></form>",
        );
        respond(&mock, "https://a.test/send", "ok");
        run(&mut v, "document.querySelector('button').click()");
        pump(&mut v);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn request_submit_during_invalid_cannot_reenter_after_turning_off_validation() {
    big_stack(|| {
        let (mut v, mock) = page("<form><input required></form>");
        run(
            &mut v,
            r#"
            const f=document.forms[0], events=[];
            f.onsubmit=e=>{e.preventDefault();events.push("submit")};
            f.firstChild.oninvalid=e=>{
                events.push("invalid");
                f.noValidate=true;
                f.requestSubmit();
            };
            f.requestSubmit();
            events.push("retry");
            f.requestSubmit();
            console.log(events.join());
        "#,
        );
        pump(&mut v);
        assert_eq!(messages(&mut v), ["invalid,retry,submit"]);
        assert!(mock.calls().is_empty());
    });
}

#[test]
fn nested_request_submit_with_formdata_edits_still_obeys_form_action() {
    big_stack(|| {
        let (mut v, mock) = page(
            r#"<meta http-equiv=content-security-policy content="form-action 'self'">
            <form id=a></form><form id=b><button formaction="https://other.test/submit">go</button></form>"#,
        );
        run(
            &mut v,
            r#"
            const [a,b]=document.forms;
            a.onsubmit=e=>{e.preventDefault();b.requestSubmit(b.firstChild)};
            b.onformdata=e=>{e.formData.append("key","value");console.log("edited")};
            a.requestSubmit();
        "#,
        );
        pump(&mut v);
        let events = v.drain_events();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ViewEvent::Console{message,..} if message=="edited"))
        );
        assert!(events.iter().any(|e| matches!(
            e,
            ViewEvent::FormSubmissionBlocked {
                reason: SubmissionBlocked::ContentSecurityPolicy,
                ..
            }
        )));
        assert!(mock.calls().is_empty());
        assert_eq!(url(&v), PAGE);
    });
}

#[test]
fn adopted_custom_field_submits_its_saved_value_and_keeps_its_form_owner() {
    big_stack(|| {
        let (mut v, mock) =
            page("<form method=post action='/post'><x-score name=score></x-score></form>");
        respond(&mock, "https://a.test/post", "ok");
        run(
            &mut v,
            r#"
            class Field extends HTMLElement {
                static formAssociated=true;
                constructor(){super();this.i=this.attachInternals()}
            }
            customElements.define("x-score",Field);
            const form=document.forms[0],field=form.firstChild;
            field.i.setFormValue("42");
            const other=new DOMParser().parseFromString("<p></p>","text/html");
            other.adoptNode(form);
            document.body.append(document.adoptNode(form));
            console.log(field.i.form===form, new FormData(form).get("score"));
            form.requestSubmit();
        "#,
        );
        assert_eq!(messages(&mut v), ["true 42"]);
        pump(&mut v);
        let requests = mock.calls();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].body.as_deref(), Some(&b"score=42"[..]));
    });
}

#[test]
fn last_scanned_option_is_the_same_for_script_validation_and_native_submission() {
    big_stack(|| {
        let (mut v, mock) = page(
            "<form method=post action='/post'><select required name=color><optgroup><option value=''></option></optgroup></select></form>",
        );
        respond(&mock, "https://a.test/post", "ok");
        run(
            &mut v,
            r#"
            const form=document.forms[0], s=form.firstChild, l=s.options;
            l[16382]=new Option("Red","red");
            s.selectedIndex=16382;
            let blocked=0;
            for (const change of [()=>s.length=16384,()=>l[16383]=new Option("Blue","blue"),
                                   ()=>s.add(new Option("Green","green"),0)]){
                try{change()}catch(e){if(e.name==="QuotaExceededError")blocked++}
            }
            console.log(blocked,s.length,s.selectedIndex,l[16382].selected,s.value,
                s.checkValidity(),new FormData(form).get("color"));
            form.requestSubmit();
            "#,
        );
        assert_eq!(messages(&mut v), ["3 16383 16382 true red true red"]);
        pump(&mut v);
        let requests = mock.calls();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].body.as_deref(), Some(&b"color=red"[..]));
    });
}
