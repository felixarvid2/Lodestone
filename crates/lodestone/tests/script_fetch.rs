//! Fetch through a real script realm, the worker pool and the redirect driver.
//! No test in this file needs an external network connection.

use std::{
    io::Cursor,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use lode_net::{Method, MockFetcher};
use lodestone::{
    AllowAll, CancelToken, CredentialsMode, Destination, Engine, EngineConfig, FetchError,
    FetchRequest, FetchResponse, Fetcher, RequestMode, ResourceDecision, ResourcePolicy,
    ResourceRequest, Url, View, ViewConfig, ViewEvent, ViewServices,
};

const PAGE: &str = "https://a.test/dir/page?q=1#fragment";
const API: &str = "https://b.test/api";
const ORIGIN: (&str, &str) = ("Access-Control-Allow-Origin", "https://a.test");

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

fn setup(html: &str) -> (View, Arc<MockFetcher>) {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[("Content-Type", "text/html")], html.as_bytes());
    (view(mock.clone(), None), mock)
}

fn messages(v: &mut View) -> Vec<String> {
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            ViewEvent::ScriptError { message } => panic!("script failed: {message}"),
            ViewEvent::LoadFailed { error, .. } => panic!("page failed: {error:?}"),
            _ => None,
        })
        .collect()
}

fn wait(v: &mut View, count: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut lines = messages(v);
    while lines.len() < count {
        assert!(Instant::now() < deadline, "missing fetch result: {lines:?}");
        v.pump(Instant::now());
        lines.extend(messages(v));
        if lines.len() < count {
            std::thread::sleep(Duration::from_millis(2))
        }
    }
    lines
}

fn run(v: &mut View, script: &str) -> Vec<String> {
    assert!(v.evaluate_script(script));
    wait(v, 1)
}

fn header<'a>(r: &'a FetchRequest, name: &str) -> Option<&'a str> {
    r.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

#[test]
fn fetch_is_async_and_exposes_a_bounded_response_through_the_task_queue() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            "https://a.test/base/status",
            404,
            &[
                ("Content-Type", "text/plain"),
                ("X-Name", "a"),
                ("x-name", "b"),
                ("Set-Cookie", "private=1"),
            ],
            b"\xef\xbb\xbfmissing",
        );
        mock.respond(PAGE,200,&[("Content-Type","text/html")],br#"
            <base href="/base/"><p id=p>loading</p><script>
            const req=new Request("status#x");
            console.log(req instanceof Request,req.method,req.mode,req.credentials,req.url);
            fetch(req).then(async r=>{
                console.log(r instanceof Response,r.status,r.ok,r.type,r.redirected,r.url,
                    r.headers instanceof Headers,r.headers.get("X-NAME"),r.headers.get("set-cookie"));
                const p=document.querySelector('#p');
                p.textContent=await r.text();
                console.log(p.textContent,r.bodyUsed);
                try {await r.text()} catch(e){console.log(e.name)}
            }).catch(e=>console.log("error",e.name));
            console.log("sync");
            </script>"#);
        let mut v = view(mock.clone(), None);
        assert_eq!(
            messages(&mut v),
            [
                "true GET cors same-origin https://a.test/base/status#x",
                "sync"
            ]
        );
        assert_eq!(
            wait(&mut v, 3),
            [
                "true 404 false basic false https://a.test/base/status true a, b null",
                "missing true",
                "TypeError"
            ]
        );
        let calls = mock.calls();
        let r = &calls[1];
        assert_eq!(r.destination, Destination::Connect);
        assert_eq!(r.url.as_str(), "https://a.test/base/status");
        assert_eq!(r.mode, RequestMode::Cors);
        assert!(r.include_credentials());
        assert_eq!(r.origin_header(), None);
        assert_eq!(
            r.referrer.as_ref().unwrap().as_str(),
            "https://a.test/dir/page?q=1"
        );
    });
}

#[test]
fn cors_filters_response_headers_and_opaque_no_cors_reads_nothing() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        mock.respond(
            API,
            200,
            &[
                ORIGIN,
                ("Content-Type", "text/plain"),
                ("Access-Control-Expose-Headers", "X-Public, Set-Cookie"),
                ("x-public", "visible"),
                ("x-secret", "hidden"),
                ("set-cookie", "hidden=1"),
            ],
            b"ok",
        );
        let script = r#"fetch("https://b.test/api").then(async r=>console.log(r.status,r.ok,r.type,r.headers.get('x-public'),r.headers.get('x-secret'),r.headers.get('Set-Cookie'),r.headers.get('content-type'),await r.text())).catch(e=>console.log(e.name))"#;
        assert_eq!(
            run(&mut v, script),
            ["200 true cors visible null null text/plain ok"]
        );
        let req = &mock.calls()[1];
        assert_eq!(req.origin_header().as_deref(), Some("https://a.test"));
        assert!(!req.include_credentials());
        assert_eq!(req.referrer.as_ref().unwrap().as_str(), "https://a.test/");
        mock.respond(API, 200, &[("X-Secret", "secret")], b"secret");
        assert_eq!(run(&mut v, script), ["TypeError"]);
        assert_eq!(
            run(
                &mut v,
                r#"fetch("https://b.test/api",{mode:"no-cors"}).then(async r=>console.log(r.status,r.ok,r.type,r.url==="",r.headers.get("x-secret"),(await r.text())===""))"#
            ),
            ["0 false opaque true null true"]
        );
        let before = mock.calls().len();
        assert_eq!(
            run(
                &mut v,
                "fetch('https://b.test/api',{mode:'same-origin'}).catch(e=>console.log(e.name))"
            ),
            ["TypeError"]
        );
        assert_eq!(mock.calls().len(), before);
    });
}

#[test]
fn credentialed_cors_requires_an_exact_origin_and_explicit_exposure() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        let script = "fetch('https://b.test/api',{credentials:'include'}).then(r=>console.log(r.status,r.headers.get('x-secret'))).catch(e=>console.log(e.name))";
        let credentials = ("Access-Control-Allow-Credentials", "true");
        mock.respond(
            API,
            200,
            &[("Access-Control-Allow-Origin", "*"), credentials],
            b"",
        );
        assert_eq!(run(&mut v, script), ["TypeError"]);
        mock.respond(API, 200, &[ORIGIN], b"");
        assert_eq!(run(&mut v, script), ["TypeError"]);
        mock.respond(
            API,
            200,
            &[
                ORIGIN,
                credentials,
                ("Access-Control-Expose-Headers", "*"),
                ("X-Secret", "private"),
            ],
            b"",
        );
        assert_eq!(run(&mut v, script), ["200 null"]);
        assert!(mock.calls()[3].include_credentials());
    });
}

#[test]
fn request_guards_and_referrer_policy_apply_before_transport() {
    big_stack(|| {
        let (mut v, mock) = setup("<meta name=referrer content=no-referrer>");
        mock.respond("https://a.test/send", 201, &[], b"");
        assert_eq!(
            run(
                &mut v,
                r#"
          const request=new Request("/send",{method:"post",credentials:"omit", body:"a=1",headers:[
            ["Cookie","bad"],["Origin","https://b.test"],["rEfErer","bad"],["host","bad"],
            ["Content-Length","3"],["Proxy-Custom","x"],["SEC-Test","x"],["Access-Control-Request-Method","PUT"],
            ["X-One","a"],["x-one","b"]]});
          fetch(request).then(r=>console.log(request.method,request.headers.get("cookie"),request.headers.get("x-one"),r.status,r.ok))
        "#
            ),
            ["POST null a, b 201 true"]
        );
        let r = &mock.calls()[1];
        assert_eq!(r.headers, [("x-one".to_owned(), "a, b".to_owned())]);
        assert_eq!(r.content_type.as_deref(), Some("text/plain;charset=UTF-8"));
        assert_eq!(r.body.as_deref(), Some(&b"a=1"[..]));
        assert_eq!(r.credentials, CredentialsMode::Omit);
        assert_eq!(r.origin_header().as_deref(), Some("https://a.test"));
        assert!(r.referrer.is_none());
    });
}

#[test]
fn xhr_open_distinguishes_syntax_and_forbidden_methods_without_resetting_state() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        let result = run(
            &mut v,
            r#"
            const x = new XMLHttpRequest(), log = [];
            x.onreadystatechange = () => log.push(x.readyState);
            x.open("GET", "/kept");
            function thrown(run) {
                try { run(); return "accepted" }
                catch(e) { return e instanceof DOMException ? e.name + ":" + e.code : e.name }
            }
            for (const [method, url] of [
                ["GET", "http://["], ["POST", "//host:65536"], ["", "/"],
                ["G ET", "/"], ["GET\n", "/"], ["é", "/"], ["Ā", "/"],
                ["TRaCe", "/"], ["TRACK", "/"], ["Connect", "http://["]
            ]) log.push(thrown(() => x.open(method, url)));
            log.push(thrown(() => x.open("GET", {toString(){throw new RangeError()}})));
            log.push(thrown(() => new Request("http://[", {}, true)));
            log.push(thrown(() => x.open("GET", "file:///local")));
            log.push(thrown(() => x.open("GET", "/sync", false)));
            x.setRequestHeader("X-Kept", "yes");
            console.log(log.join(" "), x.readyState);
            "#,
        );
        assert_eq!(
            result,
            [concat!(
                "1 SyntaxError:12 SyntaxError:12 SyntaxError:12 SyntaxError:12 ",
                "SyntaxError:12 SyntaxError:12 TypeError SecurityError:18 SecurityError:18 ",
                "SecurityError:18 RangeError TypeError TypeError NotSupportedError:9 1"
            )]
        );
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn invalid_options_and_blocked_urls_never_reach_the_fetcher() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        let result = run(
            &mut v,
            r#"
            (async()=>{
              const results=[];
              for (const [url,init] of [
                [new URL("file://host//no")],[new URL("https://xn--/")],
                ["file:///no"],["javascript:1"],["http://a.test/"],["https://a.test:25/"],
                ["https://u:p@a.test/"],["/",{method:"TRACE"}],["/",{method:"bad\nmethod"}],
                ["/",{mode:"navigate"}],["/",{credentials:"invalid"}],["/",{referrerPolicy:"No-Referrer"}],["/",{body:"no"}],
                ["/",{headers:{"X-Invalid":"x\r\nother: a"}}],["/",{headers:{"bad key":"x"}}],
                ["https://b.test/",{mode:"no-cors",headers:{"x-secret":"y"}}],
                ["/",{method:"POST",body:"€".repeat(5600000)}]
              ]) {
                try {await fetch(url,init);results.push("oops")} catch(e){results.push(e.name)}
              }
              console.log(results.length, results.every(x=>x==="TypeError"));
            })()
        "#,
        );
        assert_eq!(result, ["17 true"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn preflight_uses_no_credentials_and_denials_stop_the_actual_request() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        let script = r#"fetch("https://b.test/api",{method:"PUT",body:"{}",headers:{"Content-Type":"application/json","X-Token":"value"}})
            .then(r=>console.log(r.status)).catch(e=>console.log(e.name))"#;
        mock.respond(
            API,
            200,
            &[ORIGIN, ("Access-Control-Allow-Methods", "PUT")],
            b"",
        );
        assert_eq!(run(&mut v, script), ["TypeError"]);
        assert_eq!(mock.calls().len(), 2);
        mock.respond(
            API,
            200,
            &[
                ORIGIN,
                ("Access-Control-Allow-Methods", "GET, PUT"),
                ("Access-Control-Allow-Headers", "X-Token, Content-Type"),
            ],
            b"",
        );
        assert_eq!(run(&mut v, script), ["200"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 4);
        let pre = &calls[2];
        assert_eq!(pre.method, Method::Options);
        assert_eq!(pre.credentials, CredentialsMode::Omit);
        assert!(pre.body.is_none() && pre.content_type.is_none());
        assert_eq!(pre.origin_header().as_deref(), Some("https://a.test"));
        assert_eq!(
            header(pre, "access-control-request-headers"),
            Some("content-type,x-token")
        );
        assert_eq!(header(pre, "access-control-request-method"), Some("PUT"));
        assert_eq!(header(pre, "x-token"), None);
        assert_eq!(calls[3].method, Method::Put);
        assert_eq!(header(&calls[3], "X-Token"), Some("value"));
    });
}

/// The page's own server gets it as it is; another has to name it, and gets none by a redirect.
#[test]
fn authorization_goes_to_another_origin_only_when_it_asks_by_name() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        let ask = |url: &str| {
            format!(
                "fetch('{url}',{{headers:{{Authorization:'Bearer k'}}}})
                   .then(r=>console.log(r.status)).catch(e=>console.log(e.name))"
            )
        };
        let sent = |mock: &MockFetcher| {
            let calls = mock.calls();
            let last = calls.last().unwrap();
            (
                last.method,
                header(last, "authorization").map(str::to_owned),
            )
        };
        let key = Some("Bearer k".to_owned());
        mock.respond("https://a.test/own", 200, &[], b"");
        assert_eq!(run(&mut v, &ask("/own")), ["200"]);
        assert_eq!(sent(&mock), (Method::Get, key.clone()));
        let xhr = "const x=new XMLHttpRequest();x.open('GET','/own');
            x.setRequestHeader('Authorization','Bearer k');
            x.onload=()=>console.log(x.status);x.send()";
        assert_eq!(run(&mut v, xhr), ["200"]);
        assert_eq!(sent(&mock), (Method::Get, key.clone()));

        for (names, result) in [("*", "TypeError"), ("authorization", "200")] {
            let any = ("Access-Control-Allow-Origin", "*");
            let names = ("Access-Control-Allow-Headers", names);
            mock.respond(API, 200, &[any, names], b"");
            assert_eq!(run(&mut v, &ask(API)), [result]);
        }
        assert_eq!(sent(&mock), (Method::Get, key));
        let asked = &mock.calls()[mock.calls().len() - 2];
        assert_eq!(asked.method, Method::Options);
        assert_eq!(header(asked, "authorization"), None);

        // Even a server that would take it does not get it from another's redirect.
        mock.respond("https://a.test/hop", 302, &[("Location", API)], b"");
        let before = mock.calls().len();
        assert_eq!(run(&mut v, &ask("/hop")), ["200"]);
        assert_eq!(mock.calls().len(), before + 2, "no preflight without it");
        assert_eq!(sent(&mock), (Method::Get, None));
    });
}

#[test]
fn connect_src_enforces_headers_meta_and_default_src_on_redirects() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[
                ("Content-Type", "text/html"),
                (
                    "Content-Security-Policy",
                    "default-src 'none'; script-src 'unsafe-inline'",
                ),
            ],
            b"<script>fetch('/no').catch(e=>console.log(e.name))</script>",
        );
        let mut v = view(mock.clone(), None);
        assert_eq!(wait(&mut v, 1), ["TypeError"]);
        assert_eq!(mock.calls().len(), 1);

        let (mut v, mock) =
            setup("<meta http-equiv=content-security-policy content=\"connect-src 'self'\">");
        mock.respond("https://a.test/redirect", 302, &[("Location", API)], b"");
        mock.respond(API, 200, &[ORIGIN], b"blocked");
        let result = run(
            &mut v,
            "document.querySelector('meta').remove(); fetch('/redirect').catch(e=>console.log(e.name))",
        );
        assert_eq!(result, ["TypeError"]);
        assert_eq!(mock.calls().len(), 2);

        let (mut v, mock) = setup(
            "<meta http-equiv=content-security-policy content=\"default-src 'none'; connect-src 'self'\">",
        );
        mock.respond("https://a.test/ok", 200, &[], b"");
        assert_eq!(
            run(&mut v, "fetch('/ok').then(r=>console.log(r.ok))"),
            ["true"]
        );
    });
}

#[derive(Default)]
struct DenyRedirect(Mutex<Vec<ResourceRequest>>);
impl ResourcePolicy for DenyRedirect {
    fn resource_request(&self, req: &ResourceRequest) -> ResourceDecision {
        self.0.lock().unwrap().push(req.clone());
        if req.redirected {
            ResourceDecision::Block
        } else {
            ResourceDecision::Allow
        }
    }
}

#[test]
fn embedder_can_deny_a_redirect_before_the_target_is_contacted() {
    big_stack(|| {
        let policy = Arc::new(DenyRedirect::default());
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[("Content-Type", "text/html")],
            b"<!doctype html>",
        );
        mock.respond("https://a.test/start", 302, &[("Location", API)], b"");
        let mut v = view(mock.clone(), Some(policy.clone()));
        assert_eq!(
            run(&mut v, "fetch('/start').catch(e=>console.log(e.name))"),
            ["TypeError"]
        );
        assert_eq!(mock.calls().len(), 2);
        let all = policy.0.lock().unwrap();
        let calls: Vec<_> = all
            .iter()
            .filter(|r| r.destination == Destination::Connect)
            .collect();
        assert_eq!(calls.len(), 2);
        assert!(!calls[0].redirected);
        assert!(calls[1].redirected);
        assert_eq!(calls[1].url.as_str(), API);
    });
}

#[test]
fn cross_origin_redirects_require_cors_on_every_hop_and_keep_response_taint() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let script = "fetch('https://b.test/api').then(r=>console.log(r.type,r.redirected,r.url,r.headers.get('x-secret'))).catch(e=>console.log(e.name))";
        let target = "https://a.test/final";
        mock.respond(API, 302, &[("Location", target)], b"");
        assert_eq!(run(&mut v, script), ["TypeError"]);
        assert_eq!(mock.calls().len(), 2);
        mock.respond(API, 302, &[ORIGIN, ("Location", target)], b"");
        mock.respond(
            target,
            200,
            &[("x-secret", "x"), ("Access-Control-Allow-Origin", "null")],
            b"",
        );
        assert_eq!(run(&mut v, script), ["cors true https://a.test/final null"]);
        let req = &mock.calls()[3];
        assert_eq!(req.origin_header().as_deref(), Some("null"));
        assert!(!req.include_credentials());
    });
}

#[test]
fn redirects_recheck_preflight_and_drop_body_headers_on_303() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/start", 307, &[("Location", API)], b"");
        mock.respond(API, 200, &[ORIGIN], b"");
        let script = "fetch('/start',{method:'POST',body:'{}',headers:{'Content-Type':'application/json'}}).then(r=>console.log(r.status)).catch(e=>console.log(e.name))";
        assert_eq!(run(&mut v, script), ["TypeError"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[2].method, Method::Options);
        mock.respond("https://a.test/start", 303, &[("Location", API)], b"");
        assert_eq!(run(&mut v, script), ["200"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 5);
        assert_eq!(calls[4].method, Method::Get);
        assert!(calls[4].content_type.is_none() && calls[4].body.is_none());
    });
}

#[test]
fn oversized_responses_reject_without_leaking_bytes_and_empty_statuses_have_no_body() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let script = "fetch('/large').then(r=>r.text()).then(s=>console.log(s.length)).catch(e=>console.log(e.name))";
        mock.respond(
            "https://a.test/large",
            200,
            &[("Content-Length", "16777217")],
            b"",
        );
        assert_eq!(run(&mut v, script), ["TypeError"]);
        mock.respond("https://a.test/large", 200, &[], &vec![42; 16777217]);
        assert_eq!(run(&mut v, script), ["TypeError"]);
        mock.respond("https://a.test/large", 204, &[], b"no response body");
        assert_eq!(run(&mut v, script), ["0"]);
    });
}

#[test]
fn a_response_of_several_megabytes_is_read_whole_and_in_parts() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/data", 200, &[], &vec![b'7'; 5 << 20]);
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const r=await fetch("/data"), copy=r.clone(), reader=r.body.getReader();
                let size=0,parts=0;
                for(;;){
                    const part=await reader.read();
                    if(part.done)break;
                    size+=part.value.length;++parts;
                }
                console.log(size,parts>1,(await copy.text())==="7".repeat(5<<20));
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(out, ["5242880 true true"]);
    });
}

#[test]
fn an_opaque_html_page_cannot_read_the_site_named_in_its_base_url() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        v.load_html(
            "<script>fetch('/secret').catch(e=>console.log(e.name))</script>",
            Url::parse(PAGE).unwrap(),
        );
        assert_eq!(wait(&mut v, 1), ["TypeError"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[derive(Default)]
struct Blocked {
    entered: AtomicBool,
    cancelled: AtomicBool,
}

impl Fetcher for Blocked {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        if req.destination == Destination::Document {
            return Ok(FetchResponse::new(
                200,
                vec![("Content-Type".into(), "text/html".into())],
                Box::new(Cursor::new(b"<!doctype html")),
            ));
        }
        self.entered.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(8);
        while !cancel.is_cancelled() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        self.cancelled
            .store(cancel.is_cancelled(), Ordering::SeqCst);
        Err(FetchError::Cancelled)
    }
}

fn wait_flag(flag: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !flag.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < deadline,
            "worker did not observe the expected signal"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn inflight_cap_and_stop_cancel_pending_fetches_and_reject_exactly_once() {
    big_stack(|| {
        let fetcher = Arc::new(Blocked::default());
        let mut v = view(fetcher.clone(), None);
        // Eight run and 4096 wait; one more is refused.
        assert!(v.evaluate_script(
            "let n=0;for(let i=0;i<4105;i++) fetch('/blocked').catch(e=>{
               if(e.name!=='AbortError'||++n===4104)console.log(e.name,n)})"
        ));
        assert_eq!(messages(&mut v), ["TypeError 0"]);
        wait_flag(&fetcher.entered);
        v.stop();
        wait_flag(&fetcher.cancelled);
        assert_eq!(wait(&mut v, 1), ["AbortError 4104"]);
        v.pump(Instant::now());
        assert!(messages(&mut v).is_empty());
    });
}

#[test]
fn more_fetches_than_slots_all_answer_and_a_waiting_one_can_be_aborted() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        for i in 0..40 {
            mock.respond(&format!("https://a.test/r{i}"), 200, &[], b"ok");
        }
        assert!(v.evaluate_script(
            "const c=new AbortController();
             for(let i=0;i<40;i++)
               fetch('/r'+i,i===39?{signal:c.signal}:{}).then(r=>r.text())
                 .then(t=>console.log(i+t),e=>console.log(e.name));
             c.abort();"
        ));
        let mut lines = wait(&mut v, 40);
        lines.sort();
        let mut want: Vec<String> = (0..39).map(|i| format!("{i}ok")).collect();
        want.push("AbortError".into());
        want.sort();
        assert_eq!(lines, want);
        assert!(!mock.calls().iter().any(|r| r.url.path() == "/r39"));
    });
}

#[test]
fn leaving_a_document_cancels_its_requests_without_delivering_to_the_new_realm() {
    big_stack(|| {
        let fetcher = Arc::new(Blocked::default());
        let mut v = view(fetcher.clone(), None);
        assert!(v.evaluate_script("fetch('/blocked').catch(e=>console.log('old page'))"));
        wait_flag(&fetcher.entered);
        v.load_url("https://a.test/next");
        wait_flag(&fetcher.cancelled);
        v.pump(Instant::now());
        assert!(messages(&mut v).is_empty());
    });
}

#[test]
fn removing_a_meta_during_parsing_does_not_remove_its_constraints() {
    big_stack(|| {
        let (mut v, mock) = setup(
            r#"
            <meta http-equiv=content-security-policy content="connect-src 'none'; form-action 'none'">
            <script>document.querySelector("meta").remove()</script>
            <form action="/blocked"></form>
            <script>fetch("/denied").catch(e=>console.log(e.name)); document.querySelector("form").submit()</script>
        "#,
        );
        assert_eq!(wait(&mut v, 1), ["TypeError"]);
        assert_eq!(mock.calls().len(), 1);
        assert_eq!(v.url().unwrap().as_str(), PAGE);
    });
}

#[test]
fn abort_controller_rejects_all_its_fetches_and_cancels_their_tokens() {
    big_stack(|| {
        let transport = Arc::new(Blocked::default());
        let mut v = view(transport.clone(), None);
        assert!(v.evaluate_script(r#"
            const c=new AbortController(), signal=c.signal;
            const why={cancel:true};
            const request=new Request('/one',{signal});
            signal.onabort=e=>console.log(e.type,e.target===signal,signal.aborted,signal.reason===why);
            fetch(request).catch(e=>console.log(e===why));
            fetch('/two',{signal}).catch(e=>console.log(e===why));
        "#));
        assert!(messages(&mut v).is_empty());
        wait_flag(&transport.entered);
        assert_eq!(
            run(&mut v, "c.abort(why);c.abort(1);"),
            ["abort true true true", "true", "true"]
        );
        wait_flag(&transport.cancelled);
        assert_eq!(
            run(
                &mut v,
                "try {signal.throwIfAborted()} catch(e){console.log(e===why)}"
            ),
            ["true"]
        );
        v.pump(Instant::now());
        assert!(messages(&mut v).is_empty());
    });
}

#[test]
fn already_aborted_and_forged_signals_are_rejected_before_fetching() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        assert_eq!(
            run(
                &mut v,
                r#"
            fetch('/no',{signal:AbortSignal.abort()}).catch(e=>console.log(e.name));
            fetch('/no',{signal:{aborted:false}}).catch(e=>console.log(e.name));
        "#
            ),
            ["AbortError", "TypeError"]
        );
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn timeout_aborts_a_worker_and_delivers_the_timeout_reason() {
    big_stack(|| {
        let transport = Arc::new(Blocked::default());
        let mut v = view(transport.clone(), None);
        assert!(v.evaluate_script(
            r#"
            const signal=AbortSignal.timeout(10);
            signal.addEventListener("abort",()=>console.log(signal.reason.name));
            fetch("/never",{signal}).catch(e=>console.log(e.name))
        "#
        ));
        wait_flag(&transport.entered);
        let now = Instant::now();
        v.pump(now);
        assert!(messages(&mut v).is_empty());
        v.pump(now + Duration::from_secs(1));
        assert_eq!(messages(&mut v), ["TimeoutError", "TimeoutError"]);
        wait_flag(&transport.cancelled);
    });
}

#[test]
fn abort_after_worker_wakeup_discards_queued_bytes_without_affecting_other_requests() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/done", 200, &[], b"ok");
        let wake = Arc::new(AtomicBool::new(false));
        let flag = wake.clone();
        v.set_waker(Arc::new(move || flag.store(true, Ordering::SeqCst)));
        v.pump(Instant::now());
        wake.store(false, Ordering::SeqCst);
        assert!(v.evaluate_script(r#"
            const ac = new AbortController();
            fetch('/done',{signal:ac.signal}).then(()=>console.log('unwanted'),e=>console.log(e.name));
        "#));
        wait_flag(&wake);
        assert!(v.evaluate_script(
            r#"
            ac.abort();
            const other=new AbortController();
            fetch('/done',{signal:other.signal}).then(r=>r.text()).then(s=>console.log(s));
            other.signal.dispatchEvent(new Event('abort'));
        "#
        ));
        assert_eq!(wait(&mut v, 2), ["AbortError", "ok"]);
        assert_eq!(mock.calls().len(), 3);
    });
}

#[test]
fn headers_are_sorted_and_combined_and_request_edits_keep_the_core_guards() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/p", 200, &[("Set-Cookie", "private")], b"ok");
        let result = run(
            &mut v,
            r#"
            const h=new Headers([['X-B',' a '],['X-A','one'],['x-b','b']]);
            h.append('set-cookie','one'); h.append('Set-Cookie','two');
            const cookies=h.getSetCookie().join('/');
            h.delete('set-cookie');
            const names=[];
            h.forEach((v,k)=>names.push(k+'='+v));
            const input=new Request('/p',{headers:h});
            input.headers.set('Cookie','forbidden');
            input.headers.append('x-b','c');
            const copy=input.clone();
            input.headers.delete('x-a');
            fetch(copy).then(r=>{
              let guarded=false;
              try { r.headers.append('x','bad') } catch(e) {guarded=e instanceof TypeError}
              console.log([...h.keys()].join('/'),names.join('|'),cookies,copy.headers.has('cookie'),
                          r.headers.getSetCookie().length,guarded);
            });
        "#,
        );
        assert_eq!(result, ["x-a/x-b x-a=one|x-b=a, b one/two false 0 true"]);
        let req = &mock.calls()[1];
        assert_eq!(header(req, "x-b"), Some("a, b, c"));
        assert_eq!(header(req, "x-a"), Some("one"));
        assert_eq!(header(req, "cookie"), None);
    });
}

#[test]
fn response_factories_and_clones_consume_independent_binary_views() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/bin", 200, &[], &[255, 0, 254]);
        let result = run(
            &mut v,
            r#"
            (async()=>{
              const r=await fetch('/bin');
              const clone=r.clone();
              const a=new Uint8Array(await r.arrayBuffer());
              a[0]=1;
              const b=new Uint8Array(await clone.arrayBuffer());
              let error='';
              try { r.clone() } catch(e) {error=e.name}
              const json=Response.json({ok:true},{status:201});
              const redirect=Response.redirect('/home');
              const invalid=new Response('not json');
              let bad=false;try{await invalid.json()}catch(e){bad=e.name}
              console.log(b.join('/'),r.bodyUsed,clone.bodyUsed,error,json.status,json.headers.get('content-type'),
                (await json.json()).ok,redirect.status,redirect.headers.get('location'),Response.error().type,bad);
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(
            result,
            [
                "255/0/254 true true TypeError 201 application/json true 302 https://a.test/home error SyntaxError"
            ]
        );
    });
}

#[test]
fn urlencoded_and_multipart_bodies_are_bounded_and_guarded() {
    big_stack(|| {
        let (mut v, mock) = setup("<form><input name=a value=x></form>");
        mock.respond("https://a.test/form", 200, &[], br#"{"ok":1}"#);
        let result = run(
            &mut v,
            r#"
            (async()=>{
              const data=new URLSearchParams([['a','hello world']]);
              const req=new Request('/form',{method:'post',body:data});
              const copy=req.clone();
              const body=await copy.text();
              const value=await (await fetch(req)).json();
              const fd=new FormData(document.querySelector('form'));
              fd.append('a','y');fd.set('b"\n','value\nnext');
              await fetch('/form',{method:'POST',body:fd});
              let quota=false;
              try{fd.append('long','xx'.repeat(8388609))}catch(e){quota=e.name}
              console.log(req.bodyUsed,copy.bodyUsed,body,value.ok,fd.getAll('a').join(','),quota);
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(result, ["true true a=hello+world 1 x,y TypeError"]);
        let calls = mock.calls();
        assert_eq!(
            calls[1].content_type.as_deref(),
            Some("application/x-www-form-urlencoded;charset=UTF-8")
        );
        assert_eq!(calls[1].body.as_deref(), Some(&b"a=hello+world"[..]));
        let boundary = calls[2]
            .content_type
            .as_deref()
            .unwrap()
            .strip_prefix("multipart/form-data; boundary=")
            .unwrap();
        let body = std::str::from_utf8(calls[2].body.as_deref().unwrap()).unwrap();
        assert!(body.contains("name=\"b%22%0D%0A\"\r\n\r\nvalue\r\nnext\r\n"));
        assert!(body.ends_with(&format!("--{boundary}--\r\n")));
    });
}

#[test]
fn xhr_uses_script_fetch_guards_and_reports_ordered_states() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond(
            "https://a.test/x",
            201,
            &[
                ("Content-Type", "application/json"),
                ("X-Ok", "yes"),
                ("Set-Cookie", "private"),
            ],
            br#"{"ok":1}"#,
        );
        let result = run(
            &mut v,
            r#"
            const xhr=new XMLHttpRequest(), log=[];
            xhr.onreadystatechange=()=>log.push(xhr.readyState);
            xhr.open('POST','/x');
            xhr.setRequestHeader('Cookie','forbidden');
            xhr.setRequestHeader('X-Token','one');
            xhr.setRequestHeader('x-token','two');
            xhr.responseType='json';
            xhr.onload=e=>log.push(e.type,xhr.status,xhr.statusText,xhr.response.ok,
                xhr.getResponseHeader('X-Ok'),xhr.getResponseHeader('set-cookie')===null,
                xhr.getAllResponseHeaders()==='content-type: application/json\r\nx-ok: yes\r\n');
            xhr.onloadend=e=>console.log(log.join('/'),e.type);
            xhr.send('payload');
        "#,
        );
        assert_eq!(result, ["1/2/3/4/load/201/Created/1/yes/true/true loadend"]);
        let req = &mock.calls()[1];
        assert_eq!(header(req, "cookie"), None);
        assert_eq!(header(req, "x-token"), Some("one, two"));
        assert_eq!(req.body.as_deref(), Some(&b"payload"[..]));
    });
}

#[test]
fn xhr_gives_every_response_type_and_an_overridden_mime_type() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let xml: &[u8] = b"<r a='1'><c>t</c></r>";
        for (path, mime, body) in [
            ("bin", "image/x-raw", &[0u8, 255, 65][..]),
            ("xml", "application/xml; charset=utf-8", xml),
            ("bad", "text/xml", b"<r><c></r>"),
            ("rss", "application/rss+xml", b"<rss/>"),
            (
                "html",
                "text/html",
                b"<title>T</title><p>x<script>window.ran=1</script>",
            ),
            ("latin", "text/plain; charset=iso-8859-1", b"\xe5"),
        ] {
            mock.respond(
                &format!("https://a.test/{path}"),
                200,
                &[("Content-Type", mime)],
                body,
            );
        }
        let result = run(
            &mut v,
            r#"
            const load = (path, type, mime) => new Promise(done => {
                const x = new XMLHttpRequest(); x.open('GET', '/' + path); x.responseType = type;
                if (mime) x.overrideMimeType(mime);
                x.onload = () => done(x); x.send();
            });
            const thrown = f => { try { return f() } catch (e) { return e.name } };
            (async () => {
                const out = [];
                let x = await load('bin', 'arraybuffer');
                out.push(x.response instanceof ArrayBuffer, x.response === x.response, [...new Uint8Array(x.response)].join('.'),
                    thrown(() => x.responseText), thrown(() => x.responseXML), thrown(() => x.overrideMimeType('a/b')));
                x = await load('bin', 'blob');
                out.push(x.response instanceof Blob, x.response.size, x.response.type);
                x = await load('xml', '');
                out.push(x.responseText.length, x.responseXML.documentElement.getAttribute('a'), x.responseXML === x.responseXML);
                x = await load('bad', 'document');
                out.push(x.response, (await load('rss', 'document')).response.documentElement.nodeName);
                x = await load('html', 'document');
                out.push(x.response.title, x.responseXML === x.response, typeof ran);
                out.push((await load('html', '')).responseXML, (await load('bin', '')).responseXML);
                out.push((await load('latin', 'text')).response, (await load('bin', '', 'text/plain; charset=x-user-defined')).response.charCodeAt(1));
                out.push((await load('html', 'nonsense')).responseType === '');
                console.log(out.join());
            })();
        "#,
        );
        assert_eq!(
            result,
            [
                "true,true,0.255.65,InvalidStateError,InvalidStateError,InvalidStateError,true,3,image/x-raw,\
              21,1,true,,rss,T,true,undefined,,,\u{e5},63487,true"
            ]
        );
    });
}

#[test]
fn xhr_exposes_only_cors_visible_headers_and_refuses_sync() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond(
            API,
            200,
            &[
                ORIGIN,
                ("X-Private", "secret"),
                ("X-Public", "yes"),
                ("Access-Control-Expose-Headers", "x-public"),
            ],
            b"hello",
        );
        assert_eq!(
            run(
                &mut v,
                r#"
            const xhr=new XMLHttpRequest();
            let sync;
            try {xhr.open("GET","/sync",false)}catch(e){sync=e.name}
            xhr.open("GET","https://b.test/api");
            xhr.onload=()=>console.log(sync,xhr.status,xhr.responseText,xhr.getResponseHeader("x-private")===null,
                xhr.getAllResponseHeaders()==="x-public: yes\r\n",xhr.readyState===XMLHttpRequest.DONE);
            xhr.send();
        "#
            ),
            ["NotSupportedError 200 hello true true true"]
        );
        mock.respond(API, 200, &[], b"secret");
        assert_eq!(
            run(
                &mut v,
                r#"
            xhr.open("GET","https://b.test/api");
            xhr.onerror=e=>console.log(e.type,xhr.status,xhr.responseText==="",xhr.getAllResponseHeaders()==="");
            xhr.send();
        "#
            ),
            ["error 0 true true"]
        );
        assert_eq!(mock.calls().len(), 3);
    });
}

#[test]
fn xhr_abort_and_timeout_cancel_the_worker_exactly_once() {
    big_stack(|| {
        for timed in [false, true] {
            let transport = Arc::new(Blocked::default());
            let mut v = view(transport.clone(), None);
            assert!(v.evaluate_script(r#"
                const xhr=new XMLHttpRequest();
                xhr.open('GET','/blocked');
                xhr.onabort=xhr.ontimeout=xhr.onerror=xhr.onload=xhr.onloadend=e=>console.log(e.type,xhr.readyState,xhr.status);
            "#));
            if timed {
                assert!(v.evaluate_script("xhr.timeout=20;"));
            }
            assert!(v.evaluate_script("xhr.send();"));
            wait_flag(&transport.entered);
            if timed {
                let t = Instant::now();
                v.pump(t);
                v.pump(t + Duration::from_secs(1));
                assert_eq!(messages(&mut v), ["timeout 4 0", "loadend 4 0"]);
            } else {
                assert_eq!(
                    run(
                        &mut v,
                        "xhr.abort();xhr.abort();console.log(xhr.readyState)"
                    ),
                    ["abort 4 0", "loadend 4 0", "0"]
                );
            }
            wait_flag(&transport.cancelled);
            v.pump(Instant::now());
            assert!(messages(&mut v).is_empty());
        }
    });
}

#[test]
fn xhr_progress_counts_buffered_bytes_and_can_abort_before_load() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond(
            "https://a.test/bytes",
            200,
            &[("Content-Length", "3")],
            &[0xc3, 0xa5, 0xff],
        );
        assert_eq!(
            run(
                &mut v,
                r#"
            const xhr=new XMLHttpRequest(), log=[];
            xhr.onreadystatechange=e=>{if (e instanceof ProgressEvent) log.push('wrong')};
            xhr.onloadstart=xhr.onprogress=xhr.onload=xhr.onloadend=e=>{
                log.push([e.type,e instanceof ProgressEvent,e.loaded,e.total,e.lengthComputable,xhr.readyState].join(':'));
                if(e.type==='loadend') console.log(log.join('/'),xhr.responseText.length);
            };
            xhr.open('GET','/bytes'); xhr.send();
        "#
            ),
            [
                "loadstart:true:0:0:false:1/progress:true:3:3:true:3/load:true:3:3:true:4/loadend:true:3:3:true:4 2"
            ]
        );
        mock.respond("https://a.test/unknown", 200, &[], b"ok");
        assert_eq!(
            run(
                &mut v,
                r#"
            log.length=0;
            xhr.onloadstart=null;
            xhr.onabort=e=>log.push(e.type,e.loaded,e.total);
            xhr.onprogress=e=>{log.push(e.type,e.loaded,e.lengthComputable);xhr.abort()};
            xhr.open('GET','/unknown'); xhr.send();
        "#
            ),
            ["progress/2/false/abort/0/0/loadend:true:0:0:false:4 0"]
        );
    });
}

#[test]
fn xhr_cannot_follow_a_redirect_blocked_by_connect_src() {
    big_stack(|| {
        let (mut v, mock) =
            setup("<meta http-equiv=content-security-policy content=\"connect-src 'self'\">");
        mock.respond("https://a.test/jump", 302, &[("Location", API)], b"");
        mock.respond(API, 200, &[ORIGIN], b"private");
        assert_eq!(
            run(
                &mut v,
                r#"
            const xhr=new XMLHttpRequest(), events=[];
            xhr.onload=xhr.onprogress=xhr.onerror=xhr.onloadend=e=>{
                events.push(e.type,e.loaded);
                if(e.type==='loadend') console.log(events.join('/'),xhr.status,xhr.responseText.length);
            };
            xhr.open('GET','/jump'); xhr.send();
        "#
            ),
            ["error/0/loadend/0 0 0"]
        );
        assert_eq!(mock.calls().len(), 2);
    });
}

#[test]
fn blob_metadata_uses_the_mime_parser_without_altering_headers_or_transport() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond(
            "https://a.test/mime",
            200,
            &[("Content-Type", "text/plain; charset=windows-1252")],
            &[0xe5],
        );
        let logs = run(
            &mut v,
            r#"
            const load=(mime,type="blob")=>new Promise(resolve=>{
              const x=new XMLHttpRequest();
              x.open("GET","/mime");
              x.responseType=type;
              x.overrideMimeType(mime);
              x.onload=()=>resolve(x);
              x.send();
            });
            (async()=>{
              const lines=[];
              const x=await load('Text/Plain; X="a;b";CHARSET=GBK; charset=lost');
              lines.push(x.response.type,structuredClone(x.response).type,
                x.getResponseHeader("Content-Type"),x.response.size);
              lines.push((await load("text/bad name")).response.type);
              lines.push((await load("text/plain;v="+"x".repeat(65536))).response.type);
              lines.push((await load('text/plain;x=";charset=utf-8"', "text")).response);
              const value='Multipart/Form-Data; Boundary=AuTo';
              const req=new Request("/mime",{headers:{"Content-Type":value}});
              lines.push((await req.blob()).type,req.headers.get("content-type"));
              const r=new Response("ok",{headers:{"Content-Type":'text/html; charset=GBK, text/html; x="a,b"'}});
              lines.push((await r.blob()).type,(await new Response(null,{headers:{"content-type":"invalid"}}).blob()).type==="");
              lines.push(new Blob([],{type:"TEXT/PLAIN; X=Ab"}).type);
              console.log(lines.join("|"));
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(
            logs,
            [
                "text/plain;x=\"a;b\";charset=GBK|text/plain;x=\"a;b\";charset=GBK|\
              text/plain; charset=windows-1252|1|application/octet-stream|application/octet-stream|\
              å|multipart/form-data;boundary=AuTo|Multipart/Form-Data; Boundary=AuTo|\
              text/html;x=\"a,b\";charset=GBK|true|text/plain; x=ab"
            ]
        );
        assert_eq!(mock.calls().len(), 5);
    });
}

#[test]
fn response_blob_preserves_exposed_type_and_binary_data() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond(
            "https://a.test/bin",
            200,
            &[("Content-Type", "application/octet-stream")],
            &[255, 0, 254],
        );
        let result = run(
            &mut v,
            r#"
            (async()=>{
                const r=await fetch("/bin"), b=await r.blob();
                const request=new Request("/bin",{method:"POST",body:b});
                const local=new Response(b), c=await local.clone().blob();
                const bytes=new Uint8Array(await local.arrayBuffer());
                console.log(c.type,c.size,(await c.bytes()).join("/"),r.bodyUsed,(await request.bytes()).join("/"),bytes[2]);
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(
            result,
            ["application/octet-stream 3 255/0/254 true 255/0/254 254"]
        );
    });
}

#[test]
fn buffered_response_stream_locks_and_clones_independently() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/bin", 200, &[], &[1, 2, 255]);
        let result = run(
            &mut v,
            r#"
            (async()=>{
                const r=await fetch("/bin"), s=r.body, clone=r.clone(),reader=s.getReader();
                let error;try{await r.text()}catch(e){error=e.name}
                const b=await reader.read(),end=await reader.read();b.value[0]=4;
                console.log(error,s===r.body,r.bodyUsed,end.done,new Uint8Array(await clone.arrayBuffer()).join("/"),Response.error().body);
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(result, ["TypeError true true true 1/2/255 null"]);
    });
}

#[test]
fn canvas_taint_follows_no_cors_redirects_and_copies() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[("Content-Type", "text/html")],
            br#"
            <img id=a src="https://a.test/a"><img id=b src="https://b.test/b">
            <img id=c src="https://b.test/c" crossorigin><img id=d src="https://a.test/redir">"#,
        );
        let img = lode_paint::encode_png_rgba(1, 1, &[10, 20, 30, 255]);
        for url in ["https://a.test/a", "https://b.test/b", "https://b.test/c"] {
            mock.respond(url, 200, &[("Content-Type", "image/png"), ORIGIN], &img);
        }
        mock.respond(
            "https://a.test/redir",
            302,
            &[("Location", "https://b.test/b")],
            &[],
        );
        let mut v = view(mock, None);
        let end = Instant::now() + Duration::from_secs(5);
        while v.pending_subresources() > 0 && Instant::now() < end {
            v.pump(Instant::now());
            std::thread::sleep(Duration::from_millis(1))
        }
        let result = run(
            &mut v,
            r#"
            const a=document.createElement('canvas'),b=document.createElement('canvas'),ctx=a.getContext('2d'),other=b.getContext('2d');
            const out=[];
            for(const id of ['a','b','c','d']){
                a.width=b.width=2;
                ctx.drawImage(document.getElementById(id),0,0);other.drawImage(a,0,0);
                try{out.push(other.getImageData(0,0,1,1).data[0])}catch(e){out.push(e.name)}
                try{a.toDataURL()}catch(e){out.push(e.name)}
            }
            console.log(out.join());
        "#,
        );
        assert_eq!(
            result,
            ["10,SecurityError,SecurityError,10,SecurityError,SecurityError"]
        );
        let offscreen = run(
            &mut v,
            r#"
            (async()=>{
                const o=new OffscreenCanvas(2,2),g=o.getContext('2d');
                g.drawImage(document.getElementById('b'),0,0);
                try{await o.convertToBlob()}catch(e){console.log(e.name)}
                const transferred=o.transferToImageBitmap();
                console.log(g.getImageData(0,0,1,1).data[3]);
                const target=document.createElement('canvas'),out=target.transferControlToOffscreen();
                out.getContext('2d').drawImage(transferred,0,0);
                try{target.toDataURL()}catch(e){console.log(e.name)}
                try{await out.convertToBlob()}catch(e){console.log(e.name)}
            })().catch(e=>console.log("unexpected",e.name));
        "#,
        );
        assert_eq!(
            offscreen,
            ["SecurityError", "0", "SecurityError", "SecurityError"]
        );
    });
}

const FONT_BYTES: &[u8] = include_bytes!("../../lode-text/fonts/DejaVuSerif.ttf");

fn font_page(html: &str) -> (View, Arc<MockFetcher>) {
    let mock = Arc::new(MockFetcher::new());
    mock.respond(PAGE, 200, &[("Content-Type", "text/html")], html.as_bytes());
    mock.respond("https://a.test/dir/article.ttf", 200, &[], FONT_BYTES);
    mock.respond("https://b.test/a.ttf", 200, &[], FONT_BYTES);
    mock.respond("https://b.test/b.ttf", 200, &[ORIGIN], FONT_BYTES);
    mock.respond("https://a.test/dir/binary.ttf", 200, &[], FONT_BYTES);
    (view(mock.clone(), None), mock)
}

#[test]
fn font_set_enumerates_stylesheet_faces_and_loads_only_the_requested_family() {
    big_stack(|| {
        let (mut v, mock) = font_page(
            r#"<style>@font-face {font-family: Article;src:url(article.ttf)}
            @font-face {font-family: Other;src:url(other.ttf)}</style>
            <script>
            let fonts=document.fonts, article=[...fonts][0], events=[];
            fonts.onloading=e=>events.push(e.type);
            fonts.addEventListener("loadingdone",e=>events.push(e.type+"-"+e.fontfaces.length));
            console.log(fonts instanceof FontFaceSet,fonts.size,article.family,article.status,fonts.delete(article),fonts.check("16px Article"));
            let loaded=fonts.load("16px Article");
            console.log(fonts.status);
            Promise.all([loaded,fonts.ready]).then(([[face],set])=>{
                console.log(face===article,set===fonts,article.status,set.check("16px Article"),set.status,events.join(","));
            });
            </script>"#,
        );
        assert_eq!(
            wait(&mut v, 3),
            [
                "true 2 Article unloaded false false",
                "loading",
                "true true loaded true loaded loading,loadingdone-1"
            ]
        );
        assert_eq!(v.font_stats().loaded, 1);
        assert_eq!(mock.calls().len(), 2);
    });
}

#[test]
fn font_face_uses_the_cores_font_cors_check() {
    big_stack(|| {
        let (mut v, mock) = font_page(
            r#"<script>
            const a=new FontFace("Blocked","url(https://b.test/a.ttf)"),
                b=new FontFace("Allowed","url(https://b.test/b.ttf)",{weight:"700",style:"italic"});
            document.fonts.add(a).add(b);
            let err=[];
            document.fonts.onloadingerror=e=>err.push(e.fontfaces[0].family);
            Promise.all([a.load().catch(e=>e.name),b.load(),document.fonts.ready]).then(([name,f,set])=>{
                console.log(name,a.status,b===f,b.status,set.has(b),set.check("italic 700 12px Allowed"),err.join(","));
            });
            </script>"#,
        );
        assert_eq!(
            wait(&mut v, 1),
            ["NetworkError error true loaded true true Blocked"]
        );
        let calls = mock.calls();
        assert_eq!(calls.len(), 3);
        assert!(
            calls[1..]
                .iter()
                .all(|r| r.destination == Destination::Font && !r.include_credentials())
        );
        assert_eq!(v.font_stats().failed, 1);
    });
}

#[test]
fn font_face_binary_and_detached_membership_relayout() {
    big_stack(|| {
        let (mut v, _) = font_page(
            r#"<style>span{font:32px Sample,sans-serif}</style>
            <span>iiiiiiiiiiiiiiiiiii</span>
            <script>
            let measure=()=>document.querySelector("span").getBoundingClientRect().width;
            let bad=new FontFace("Broken",new Uint8Array([1,2,3]).buffer);
            const failed=bad.loaded.catch(e=>e.name);
            fetch("binary.ttf").then(r=>r.arrayBuffer()).then(async data=>{
                const before=measure(), f=new FontFace("Sample",data);
                await f.loaded;
                const detached=measure();
                const set=document.fonts.add(f);
                await set.ready;
                const after=measure(), removed=set.delete(f);
                console.log(await failed,f.status,before===detached,after!==before,removed,!set.has(f),measure()===before);
            });
            </script>"#,
        );
        assert_eq!(
            wait(&mut v, 1),
            ["SyntaxError loaded true true true true true"]
        );
        assert_eq!(v.font_stats().bytes, FONT_BYTES.len() as u64 + 3);
    });
}

#[test]
fn font_face_still_obeys_font_src_and_the_single_font_byte_cap() {
    big_stack(|| {
        let (mut v, mock) = font_page(
            r#"<meta http-equiv="Content-Security-Policy" content="font-src 'none'">
        <script>
        let oversized;
        try {new FontFace("Large",new ArrayBuffer(16*1024*1024+1))}
        catch(e){oversized=e.name}
        const f=new FontFace("Banned","url(article.ttf)");
        f.load().catch(e=>console.log(oversized,e.name,f.status));
        </script>"#,
        );
        assert_eq!(wait(&mut v, 1), ["QuotaExceededError NetworkError error"]);
        assert_eq!(mock.calls().len(), 1);
        assert_eq!(v.font_stats().failed, 1);
    });
}

#[test]
fn a_pipe_can_abort_while_waiting_for_the_first_source_chunk() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let result = run(
            &mut v,
            r#"
            (async()=>{
                const signaler=new AbortController();
                let cancelled,aborted;
                const r=new ReadableStream({cancel(x){cancelled=x}});
                const w=new WritableStream({abort(x){aborted=x}});
                const pending=r.pipeTo(w,{signal:signaler.signal});
                signaler.abort("stop");
                const failure=await pending.catch(e=>e);
                console.log(cancelled,aborted,failure,r.locked,w.locked);
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(result, ["stop stop stop false false"]);
    });
}

#[test]
fn formdata_uses_file_bytes_and_preserves_entry_order_on_replacement() {
    big_stack(|| {
        let (mut v, _) = setup("<form></form>");
        let result = run(
            &mut v,
            r#"
          const f=new FormData(),big=new File([new Uint8Array(16777216)],"data");
          Object.defineProperty(big,"size",{value:0});
          try{f.append("x",big)}catch(e){console.log(e.name)}
          f.append("a","1");f.append("b","2");f.append("a","3");
          f.set("a","4");console.log(Array.from(f).join("|"));f.delete("b");
          console.log(Array.from(f).join("|"));
        "#,
        );
        assert_eq!(result, ["TypeError", "a,4|b,2", "a,4"]);
    });
}
#[test]
fn internals_supply_text_file_and_entry_list_values() {
    big_stack(|| {
        let (mut v, _) = setup(r#"<form><x-amount name=amt></x-amount></form>"#);
        let result = run(
            &mut v,
            r#"
        class X extends HTMLElement{static formAssociated=true; constructor(){super();this.i=this.attachInternals()}}
        customElements.define('x-amount',X);
        let f=document.forms[0],i=f.firstChild.i;
        i.setFormValue("42");
        try { i.setFormValue(); } catch(e) { console.log(e.name); }
        const n=new FormData(f).get("amt");
        i.setFormValue(new File(["x"],"a.txt"));const file=new FormData(f).get("amt");
        const entries=new FormData();entries.append("k","a");entries.append("k","b");
        i.setFormValue(entries);entries.append("k","later");
        console.log(n,file.name,new FormData(f).getAll("k").join());
        "#,
        );
        assert_eq!(result, ["TypeError", "42 a.txt a,b"]);
    });
}

#[test]
fn timeline_observer_registered_in_the_head_sees_the_completed_navigation() {
    big_stack(|| {
        let (mut v, _) = setup(
            r#"<script>
          const early=performance.getEntriesByType("navigation")[0];
          let loaded=false;
          addEventListener("load",()=>{loaded=true});
          new PerformanceObserver(list=>{
              const a=list.getEntries();
              const t=a[0];
              console.log(a.length,t===early,loaded,t.domInteractive<=t.domContentLoadedEventStart,
                t.domContentLoadedEventEnd<=t.domComplete,t.domComplete<=t.loadEventStart,
                t.duration===t.loadEventEnd);
          }).observe({type:"navigation"});
        </script>"#,
        );
        assert_eq!(wait(&mut v, 1), ["1 true true true true true true"]);
        let logs = run(
            &mut v,
            r#"
          new PerformanceObserver(list=>console.log(list.getEntries().length))
            .observe({type:"navigation",buffered:true})
        "#,
        );
        assert_eq!(logs, ["1"]);
    });
}

#[test]
fn a_page_sees_the_times_of_its_own_load() {
    big_stack(|| {
        let (mut v, _) =
            setup("<p>x</p><script>console.log(performance.timing.loadEventEnd)</script>");
        assert_eq!(wait(&mut v, 1), ["0"]);
        let _ = v.render();
        let logs = run(
            &mut v,
            r#"
          const n = performance.getEntriesByType('navigation')[0], t = performance.timing;
          const up = list => list.every((x, i) => i === 0 || list[i - 1] <= x);
          console.log(n.responseStatus, n.decodedBodySize > 0, n.transferSize > n.encodedBodySize,
            up([0, n.fetchStart, n.requestStart, n.responseStart, n.responseEnd]),
            n.domInteractive > 0, up([n.domInteractive, n.domContentLoadedEventStart,
              n.domContentLoadedEventEnd, n.domComplete, n.loadEventStart, n.loadEventEnd]),
            n.duration === n.loadEventEnd, n.loadEventEnd <= performance.now());
          console.log(up([t.navigationStart, t.fetchStart, t.domainLookupStart, t.connectEnd,
              t.requestStart, t.responseStart, t.responseEnd]),
            up([t.navigationStart, t.domInteractive, t.domContentLoadedEventStart, t.domComplete,
              t.loadEventStart, t.loadEventEnd]),
            t.domLoading >= t.navigationStart, t.toJSON().loadEventEnd === t.loadEventEnd,
            t.redirectStart, t.redirectEnd, t.unloadEventEnd,
            performance.measure('x', 'domComplete', 'loadEventEnd').duration >= 0);
        "#,
        );
        assert_eq!(
            logs,
            [
                "200 true true true true true true true",
                "true true true true 0 0 0 true"
            ]
        );
    });
}

#[test]
fn a_background_image_is_a_contentful_paint_and_a_gradient_is_none() {
    const DOT: &str =
        "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAAAAAAALAAAAAABAAEAAAIBRAA7";
    big_stack(|| {
        for (image, paints) in [
            ("linear-gradient(red, blue)".to_owned(), "first-paint"),
            (format!("url({DOT})"), "first-paint,first-contentful-paint"),
        ] {
            let (mut v, _) = setup(&format!(
                "<div style='height: 50px; background: {image}'></div><script>console.log(1)</script>"
            ));
            assert_eq!(wait(&mut v, 1), ["1"]);
            let _ = v.render();
            let logs = run(
                &mut v,
                "console.log(performance.getEntriesByType('paint').map(e => e.name).join())",
            );
            assert_eq!(logs, [paints], "{image}");
        }
    });
}

#[test]
fn timeline_filters_cross_origin_sizes_and_delivers_buffered_entries() {
    big_stack(|| {
        let (mut v, m) = setup("<p>visible</p><script>console.log('ready')</script>");
        m.respond(
            API,
            200,
            &[ORIGIN, ("Timing-Allow-Origin", "*")],
            b"private",
        )
        .respond("https://a.test/own", 200, &[], b"abc");
        assert_eq!(wait(&mut v, 1), ["ready"]);
        let _ = v.render();
        let logs = run(
            &mut v,
            r#"
          const nav=performance.getEntriesByType('navigation')[0];
          console.log(nav instanceof PerformanceNavigationTiming,nav.name.includes('/dir/page'),
            performance.getEntriesByType('paint').map(e=>e.name).join());
        "#,
        );
        assert_eq!(logs, ["true true first-paint,first-contentful-paint"]);
        assert!(v.evaluate_script(r#"
          let seen=0;
          Object.setPrototypeOf(PerformanceResourceTiming,class extends PerformanceEntry {
              constructor(){super();console.log("unexpected parent")}
          });
          const po=new PerformanceObserver(list=>{
            for(const e of list.getEntriesByType('resource')){
                console.log(e.name,e.transferSize,e.responseStatus,e instanceof PerformanceResourceTiming);
                seen++;
            }
          });
          po.observe({entryTypes:['resource']});
          performance.setResourceTimingBufferSize(1);
          performance.onresourcetimingbufferfull=()=>console.log('full');
          fetch('/own').then(()=>fetch('https://b.test/api'));
        "#));
        let logs = wait(&mut v, 3);
        // Both pass the timing allow check (same origin, and `Timing-Allow-Origin: *` on a CORS
        // response): sizes are exposed, transferSize adds Resource Timing's 300 header bytes.
        for k in [
            "https://a.test/own 303 200 true",
            "https://b.test/api 307 200 true",
            "full",
        ] {
            assert!(logs.iter().any(|s| s == k), "{logs:?}");
        }
        let logs = run(
            &mut v,
            r#"
          po.disconnect();
          const buff=new PerformanceObserver((list,obs,options)=>console.log(
              list.getEntriesByName('https://a.test/own').length,seen,options?.droppedEntriesCount));
          buff.observe({type:'resource',buffered:true});
        "#,
        );
        assert_eq!(logs, ["1 2 1"]);
    })
}
#[test]
fn timeline_includes_sheet_script_and_user_marks() {
    big_stack(|| {
        let m = Arc::new(MockFetcher::new());
        m.respond(
            PAGE,
            200,
            &[("Content-Type", "text/html")],
            b"<link rel=stylesheet href='/test.css'><script src='/test.js'></script>",
        );
        m.respond(
            "https://a.test/test.css",
            200,
            &[("Content-Type", "text/css")],
            b"body{color:red}",
        )
        .respond(
            "https://a.test/test.js",
            200,
            &[("Content-Type", "text/javascript")],
            b"console.log('ready')",
        );
        let mut v = view(m, None);
        assert_eq!(wait(&mut v, 1), ["ready"]);
        let deadline = Instant::now() + Duration::from_secs(8);
        while v.pending_subresources() > 0 {
            assert!(Instant::now() < deadline);
            v.pump(Instant::now());
        }
        v.pump(Instant::now());
        let logs = run(
            &mut v,
            r#"
          new PerformanceObserver(l=>console.log(l.getEntries().length,performance.getEntriesByType('resource').map(e=>e.initiatorType).sort().join())).observe({entryTypes:['mark','measure']});
          performance.mark('a'); performance.measure('m','a')
        "#,
        );
        assert_eq!(logs, ["2 link,script"]);
    })
}

#[test]
fn svg_draw_image_preserves_the_loader_origin_decision() {
    big_stack(|| {
        let m = Arc::new(MockFetcher::new());
        m.respond(PAGE,200,&[("Content-Type","text/html")],
            br#"<img id=a src="/s"><img id=b src="https://b.test/s"><img id=c src="https://b.test/s" crossorigin>"#);
        for url in ["https://a.test/s", "https://b.test/s"] {
            m.respond(
                url,
                200,
                &[("Content-Type", "image/svg+xml"), ORIGIN],
                br#"<svg viewBox="0 0 4 4"><rect width="4" height="4" fill="red"/></svg>"#,
            );
        }
        let mut v = view(m, None);
        let deadline = Instant::now() + Duration::from_secs(8);
        while v.pending_subresources() > 0 {
            assert!(Instant::now() < deadline);
            v.pump(Instant::now());
        }
        let result = run(
            &mut v,
            r#"
            console.log(['a','b','c'].map(id=>{
                const ctx=document.createElement('canvas').getContext('2d');
                ctx.drawImage(document.getElementById(id),0,0);
                try{return ctx.getImageData(1,1,1,1).data[0]}catch(e){return e.name}
            }).join());
        "#,
        );
        assert_eq!(result, ["255,SecurityError,255"]);
        let result = run(
            &mut v,
            r#"
        (async()=>{
            const img=document.getElementById("b");
            const bm=await createImageBitmap(img,0,0,1,1,{resizeWidth:2});
            const c=document.createElement("canvas"),g=c.getContext("2d");
            g.drawImage(bm,0,0);
            const copy=await createImageBitmap(c);
            const pat=g.createPattern(copy,"repeat");
            bm.close();copy.close();
            c.width=8;g.fillStyle=pat;g.fillRect(0,0,8,8);
            const failed=[];
            for(const f of [()=>c.toBlob(()=>{}),()=>c.toDataURL(),()=>g.getImageData(0,0,1,1),()=>g.drawImage(bm,0,0)]){
                try{f()}catch(e){failed.push(e.name)}
            }
            console.log(failed.join());
        })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(
            result,
            ["SecurityError,SecurityError,SecurityError,InvalidStateError"]
        );
    })
}

#[test]
fn secure_context_and_response_compression_streams() {
    big_stack(|| {
        let (mut v, _) =
            setup("<script>console.log(isSecureContext,typeof crypto.subtle)</script>");
        assert_eq!(wait(&mut v, 1), ["true object"]);
        assert!(v.evaluate_script(
            r#"
 (async()=>{
 const body=new Response('compressed body').body
    .pipeThrough(new CompressionStream("gzip")).pipeThrough(new DecompressionStream("gzip"));
 let text="";for await(const chunk of body)text+=new TextDecoder().decode(chunk);
 console.log(text);
 })().catch(e=>console.log(e.message));
 "#
        ));
        assert_eq!(wait(&mut v, 1), ["compressed body"]);
        let m = Arc::new(MockFetcher::new());
        let url = "http://untrusted.test/path";
        m.respond(
            url,
            200,
            &[("Content-Type", "text/html")],
            b"<script>console.log(isSecureContext,typeof crypto.subtle)</script>",
        );
        m.respond(PAGE, 200, &[("Content-Type", "text/html")], b"<body>");
        let mut insecure = view(m, None);
        insecure.load_url(url);
        assert_eq!(wait(&mut insecure, 1), ["false undefined"]);
    })
}

#[test]
fn keepalive_and_beacon_share_a_byte_limit_and_the_fetch_host() {
    big_stack(|| {
        let (mut v, m) = setup("<p>send</p>");
        let endpoint = "https://a.test/ping";
        m.respond(endpoint, 200, &[], b"ok");
        assert!(v.evaluate_script(
            r#"
 const r=new Request('/ping',{method:"POST",body:"x".repeat(65534),keepalive:true});
 console.log(r.keepalive,r.clone().keepalive);
 fetch(r).then(()=>console.log('done'));
 console.log(navigator.sendBeacon('/ping','é'),navigator.sendBeacon('/ping','y'));
 fetch('/ping',{method:'POST',body:'z',keepalive:true}).catch(e=>console.log(e.name));
 "#
        ));
        let lines = wait(&mut v, 4);
        assert_eq!(&lines[..2], ["true true", "true false"]);
        assert!(lines.contains(&"TypeError".into()) && lines.contains(&"done".into()));
        assert_eq!(
            run(
                &mut v,
                "console.log(navigator.sendBeacon('/ping',new Uint8Array(65537)),navigator.sendBeacon('/ping','released'))"
            ),
            ["false true"]
        );
        let deadline = Instant::now() + Duration::from_secs(8);
        while m.calls().len() < 4 {
            assert!(Instant::now() < deadline);
            v.pump(Instant::now());
        }
        let calls = m.calls();
        assert!(
            calls
                .iter()
                .skip(1)
                .all(|c| c.method == Method::Post && c.url.as_str() == endpoint)
        );
        assert!(
            calls
                .iter()
                .any(|c| c.body.as_deref() == Some("é".as_bytes()))
        );
    });
}
#[test]
fn beacons_use_connect_src_and_cross_origin_json_needs_a_preflight() {
    big_stack(|| {
        for blocked in [true, false] {
            let (mut v, m) = setup(if blocked {
                "<meta http-equiv=content-security-policy content=\"connect-src 'self'\">"
            } else {
                "<p>ok"
            });
            m.respond(API, 200, &[], b"denied")
                .respond("https://a.test/sync", 200, &[], b"sync");
            // Beacons are not load-blocking subresources. An independent
            // fetch can finish first on another worker. A full-budget
            // keepalive probe can start only after this beacon's two bytes
            // have been released, including when CSP or preflight refused it.
            assert!(v.evaluate_script(
                r#"
                const data=new Blob(['{}'],{type:'application/json'});
                console.log(navigator.sendBeacon('https://b.test/api',data));
                const full=new Uint8Array(65536);
                function probe(){
                    if(!navigator.sendBeacon('/sync',full)){
                        setTimeout(probe,1);
                        return;
                    }
                    console.log('sync');
                }
                probe();
            "#
            ));
            assert_eq!(wait(&mut v, 2), ["true", "sync"]);
            let calls = m.calls();
            let methods: Vec<_> = calls
                .iter()
                .filter(|c| c.url.as_str() == API)
                .map(|c| c.method)
                .collect();
            if blocked {
                assert!(methods.is_empty())
            } else {
                assert_eq!(methods, [Method::Options])
            }
        }
    });
}

#[test]
fn canvas_path_geometry_bitmap_crops_pattern_axes_and_blob_roundtrip() {
    big_stack(|| {
        let (mut v, _) = setup("<canvas width=12 height=10></canvas>");
        assert!(v.evaluate_script(r#"
 (async()=>{
 const c=document.querySelector("canvas"),g=c.getContext("2d");
 const p=new Path2D("M0 0h6v6H0z"),q=new Path2D();q.addPath(p,{e:2,f:2});
 g.lineWidth=2;
 console.log(g.isPointInPath(q,4,4),g.isPointInPath(q,10,5),g.isPointInStroke(q,2,4),g.isPointInStroke(q,4,4));
 g.fillStyle="red";g.fill(q);
 const pix=(x,y)=>g.getImageData(x,y,1,1).data.join("/");
 console.log(pix(3,4),pix(0,0));
 const data=new ImageData(new Uint8ClampedArray([10,0,0,255,0,0,255,255]),2,1);
 const img=await createImageBitmap(data,1,0,1,1,{resizeWidth:2,resizeHeight:2});
 const pattern=g.createPattern(img,"repeat-x");pattern.setTransform({f:7});
 img.close();g.fillStyle=pattern;g.fillRect(0,0,12,10);
 console.log(img.width,pix(10,8),pix(10,6));
 const blob=await new Promise(r=>c.toBlob(r));
 const fromPng=await createImageBitmap(blob);g.clearRect(0,0,12,10);g.drawImage(fromPng,0,0);
 console.log(blob.type,fromPng.width,pix(3,3),pix(10,8));
 })().catch(e=>console.log("error",e.name,e.message));
 "#));
        assert_eq!(
            wait(&mut v, 4),
            [
                "true false true false",
                "255/0/0/255 0/0/0/0",
                "0 0/0/255/255 0/0/0/0",
                "image/png 12 255/0/0/255 0/0/255/255"
            ]
        );
    })
}

#[test]
fn bounded_half_duplex_uploads_and_following_signals() {
    big_stack(|| {
        let (mut v, m) = setup("<p>streams</p>");
        m.respond("https://a.test/upload", 200, &[], b"ok");
        assert!(v.evaluate_script(r#"
        const make=()=>new ReadableStream({start(c){c.enqueue(new Uint8Array([0,1]));c.enqueue(new Uint8Array([255]));c.close()}});
        const ac=new AbortController();ac.signal.addEventListener("abort",e=>e.stopImmediatePropagation());const r=new Request('/upload',{method:'POST',duplex:'half',signal:ac.signal,body:make()});
        console.log(r.duplex,r.signal!==ac.signal,r.bodyUsed);
        const clone=r.clone();clone.bytes().then(b=>console.log(b.join("/"),clone.bodyUsed));
        fetch(r).then(resp=>resp.bytes()).then(b=>console.log(b.join("/"),r.bodyUsed)).catch(e=>console.log(e.message));
        "#));
        let out = wait(&mut v, 3);
        assert!(
            out.contains(&"half true false".into())
                && out.contains(&"0/1/255 true".into())
                && out.contains(&"111/107 true".into()),
            "{out:?}"
        );
        assert_eq!(
            m.calls().last().unwrap().body.as_deref(),
            Some([0, 1, 255].as_slice())
        );
        assert_eq!(
            run(
                &mut v,
                r#"
        ac.abort("gone");console.log(r.signal.reason,clone.signal.reason);
        for(const opts of [{},{duplex:"full"},{duplex:"half",keepalive:true},{duplex:"half",mode:"no-cors"}]){
            try{new Request('/deny',{method:"POST",body:make(),...opts})}catch(e){console.log(e.name)}
        }"#
            ),
            [
                "gone gone",
                "TypeError",
                "TypeError",
                "TypeError",
                "TypeError"
            ]
        );
        assert!(v.evaluate_script(r#"
        for(const val of ["bad",new Uint8Array(16777217)])fetch('/deny',{method:'POST',duplex:"half",body:new ReadableStream({pull(c){c.enqueue(val);c.close()}},{highWaterMark:0})}).catch(e=>console.log(e.name));
        fetch('/deny',{method:'POST',duplex:"half",signal:AbortSignal.timeout(5),body:new ReadableStream()}).catch(e=>console.log(e.name));
        "#));
        let out = wait(&mut v, 3);
        assert_eq!(
            out.iter().filter(|s| *s == "TypeError").count(),
            2,
            "{out:?}"
        );
        assert!(out.contains(&"TimeoutError".into()), "{out:?}");
        assert!(!m.calls().iter().any(|r| r.url.path() == "/deny"));
    })
}

#[test]
fn binary_uploads_snapshot_views_files_and_blobs_for_fetch_and_xhr() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/bin", 200, &[], b"ok");
        let result = run(
            &mut v,
            r#"
          (async()=>{
            const raw=new Uint8Array([9,0,255,128,8]),view=raw.subarray(1,4);
            const blob=new Blob([view],{type:"APPLICATION/X-DATA"});
            const file=new File([blob],"alpha.bin",{type:"image/png",lastModified:9});
            const data=new FormData();
            data.append("alpha",blob);data.set("beta",file,'other"\r\n.bin');
            if(data.get("alpha").name!=="blob"||data.get("beta").lastModified!==9)throw Error("file");
            const xhr=body=>new Promise((res,rej)=>{
              const x=new XMLHttpRequest();x.open("POST","/bin");
              x.setRequestHeader("Cookie","private");x.onload=()=>res();x.onerror=()=>rej(Error("xhr"));
              x.send(body);
            });
            for(const b of [blob,file,raw.buffer,view,new DataView(raw.buffer,1,3),data]){
              const r=new Request("/bin",{body:b,method:"POST"}),copy=r.clone();
              await fetch(r);
              if(!r.bodyUsed||!(await copy.bytes()).length)throw Error("used");
              await xhr(b);
            }
            const request=new Request("/bin",{method:"POST",body:view});
            raw.fill(42);
            await fetch(request);
            console.log("sent");
          })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(result, ["sent"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 14);
        for (pair, expected) in calls[1..11].chunks_exact(2).zip([
            (Some("application/x-data"), &[0, 255, 128][..]),
            (Some("image/png"), &[0, 255, 128][..]),
            (None, &[9, 0, 255, 128, 8][..]),
            (None, &[0, 255, 128][..]),
            (None, &[0, 255, 128][..]),
        ]) {
            for call in pair {
                assert_eq!(call.body.as_deref(), Some(expected.1));
                assert_eq!(call.content_type.as_deref(), expected.0);
                assert_eq!(header(call, "cookie"), None);
            }
        }
        for call in &calls[11..13] {
            let boundary = call
                .content_type
                .as_deref()
                .unwrap()
                .strip_prefix("multipart/form-data; boundary=")
                .unwrap();
            let body = call.body.as_deref().unwrap();
            assert!(body.ends_with(format!("--{boundary}--\r\n").as_bytes()));
            for part in [
                &b"filename=\"blob\"\r\nContent-Type: application/x-data\r\n\r\n\0\xff\x80"[..],
                &b"filename=\"other%22%0D%0A.bin\"\r\nContent-Type: image/png\r\n\r\n\0\xff\x80"[..],
            ] {
                assert!(body.windows(part.len()).any(|x| x == part));
            }
        }
        assert_eq!(calls[13].body.as_deref(), Some(&[0, 255, 128][..]));
    });
}

#[test]
fn binary_request_limits_and_policy_denials_precede_transport() {
    big_stack(|| {
        let (mut v, mock) =
            setup("<meta http-equiv=content-security-policy content=\"connect-src 'self'\">");
        mock.respond("https://a.test/bin", 200, &[], b"ok");
        let result = run(
            &mut v,
            r#"
          (async()=>{
            const big=new Uint8Array(16777217),blob=new Blob([big.subarray(1)]),fd=new FormData();
            fd.append("",blob,"");
            let denied=0;
            for(const body of [big,big.buffer,new DataView(big.buffer),fd]){
                try{await fetch("/bin",{method:"POST",body})}catch(e){++denied}
                await new Promise(resolve=>{
                    const x=new XMLHttpRequest();x.open("POST","/bin");
                    x.onerror=()=>++denied;x.onloadend=()=>resolve();
                    try{x.send(body)}catch{++denied;resolve()}
                });
            }
            try{await fetch("https://b.test/api",{method:"POST",body:new File(["a"],"f")})}catch(e){++denied}
            try{await fetch("/bin",{method:"GET",body:blob})}catch(e){++denied}
            await fetch("/bin",{method:"POST",body:blob,headers:{"Content-Type":"application/octet-stream"}});
            console.log(denied);
          })().catch(e=>console.log(e.name,e.message))
        "#,
        );
        assert_eq!(result, ["10"]);
        assert_eq!(mock.calls().len(), 2);
        let last = &mock.calls()[1];
        assert_eq!(last.body.as_ref().unwrap().len(), 16777216);
        assert_eq!(
            last.content_type.as_deref(),
            Some("application/octet-stream")
        );
        let (mut v, mock) = setup("");
        mock.respond(API, 200, &[ORIGIN], b"");
        assert_eq!(
            run(
                &mut v,
                r#"fetch("https://b.test/api",{method:"POST",body:new Blob(["x"],{type:"application/json"})}).then(()=>console.log("unexpected"),e=>console.log(e.name))"#
            ),
            ["TypeError"]
        );
        assert_eq!(mock.calls().len(), 2);
        assert_eq!(mock.calls()[1].method, Method::Options);
    });
}

#[test]
fn blob_bodies_keep_the_size_type_default_and_preflight_rules_for_fetch_and_xhr() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/bin", 200, &[], b"ok")
            .respond(API, 200, &[ORIGIN], b"");
        let result = run(
            &mut v,
            r#"
          (async()=>{
            const xhr=(url,body)=>new Promise(res=>{
              const x=new XMLHttpRequest();x.open("POST",url);
              x.onload=()=>res("load");x.onerror=()=>res("error");
              try{x.send(body)}catch(e){res(e.name)}
            });
            const out=[];
            // A blob that fits holds more than a request may carry once framed.
            const big=new FormData();
            big.append("f",new Blob([new Uint8Array(16777152)]));
            await fetch("/bin",{method:"POST",body:big}).catch(e=>out.push(e.name));
            out.push(await xhr("/bin",big));
            const untyped=new Blob(["u"]);
            await fetch("/bin",{method:"POST",body:untyped});
            out.push(await xhr("/bin",untyped));
            out.push(await xhr("https://b.test/api",new Blob(["x"],{type:"application/json"})));
            out.push(await xhr("https://b.test/api",new File(["y"],"f",{type:"text/plain"})));
            console.log(out.join(" "));
          })().catch(e=>console.log(e.name,e.message))
        "#,
        );
        // The JSON blob forces a preflight the server does not answer: the request fails.
        assert_eq!(result, ["TypeError error load error load"]);
        let calls = mock.calls();
        let bin: Vec<_> = calls.iter().filter(|c| c.url.path() == "/bin").collect();
        assert_eq!(
            bin.len(),
            2,
            "the over-cap blob never reaches the transport"
        );
        for call in bin {
            assert_eq!(call.body.as_deref(), Some(&b"u"[..]));
            assert_eq!(call.content_type, None, "an untyped blob sends no type");
        }
        let api: Vec<_> = calls
            .iter()
            .filter(|c| c.url.as_str() == API)
            .map(|c| (c.method, c.content_type.clone()))
            .collect();
        assert_eq!(
            api,
            [
                (Method::Options, None),
                (Method::Post, Some("text/plain".to_owned())),
            ]
        );
    });
}

#[test]
fn local_csp_reports_keep_policy_status_and_limited_samples_without_sending() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        let policy = "script-src 'nonce-abc123' 'report-sample'; style-src-elem 'report-sample'; style-src-attr 'none'; connect-src 'none'; report-uri /never";
        mock.respond(PAGE,203,&[("Content-Type","text/html"),("Content-Security-Policy","script-src 'unsafe-eval' 'unsafe-inline'"),("Content-Security-Policy",policy)],
        br#"<!doctype html><script nonce=abc123>
            const events=[], reports=[];
            const original=SecurityPolicyViolationEvent;
            Object.setPrototypeOf(original,class extends Event{
              constructor(){super("invalid");console.log("unexpected parent")}
            });
            document.addEventListener("securitypolicyviolation",e=>{
                if(!(e instanceof original))console.log("bad event");
                events.push(e);
            });
            new ReportingObserver(rows=>reports.push(...rows),{types:["csp-violation"]}).observe();
            try{eval("1234567890123456789012345678901234567890truncated")}catch(e){console.log(e.name)}
            fetch("/api").catch(e=>console.log(e.name));
        </script>
        <style>body{color:red}</style><div style="color:gold"></div>
        <script>console.log("must not run")</script>"#);
        let mut v = view(mock.clone(), None);
        let out = wait(&mut v, 2);
        assert_eq!(out, ["EvalError", "TypeError"]);
        for _ in 0..3 {
            v.pump(Instant::now());
        }
        let out = run(
            &mut v,
            r#"console.log(events.length,reports.length,
          events.every(e=>e.statusCode===203),
          reports.every(r=>r.body.statusCode===203&&r.body.originalPolicy===events[0].originalPolicy),
          events.map(e=>e.effectiveDirective+"="+e.sample).sort().join("|"));
          const dynamic=events.find(e=>e.blockedURI==="eval");
          console.log(dynamic.originalPolicy,dynamic.sourceFile,dynamic.lineNumber>0,dynamic.columnNumber>0);"#,
        );
        assert_eq!(out,[
          "5 5 true true connect-src=|script-src-elem=console.log(\"must not run\")|script-src=1234567890123456789012345678901234567890|style-src-attr=|style-src-elem=body{color:red}".to_owned(),
          format!("{policy} https://a.test/dir/page?q=1 true true")
        ]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn local_csp_reports_later_style_edits_and_elides_samples_by_default() {
    big_stack(|| {
        let (mut v, _) = setup(
            r#"<!doctype html><meta http-equiv="Content-Security-Policy" content="style-src 'none'">
        <script>const audit=[];document.addEventListener('securitypolicyviolation',e=>audit.push(e.effectiveDirective+'='+e.sample));
        console.log('ready')</script><div>text</div>"#,
        );
        assert_eq!(wait(&mut v, 1), ["ready"]);
        assert!(v.evaluate_script(
            r#"
          const sheet=document.createElement('style');sheet.textContent="div{display:none}";
          document.head.appendChild(sheet);
          const box=document.querySelector('div');box.setAttribute('style','color:red');
          box.setAttribute('style','color:blue');
        "#
        ));
        for _ in 0..3 {
            v.pump(Instant::now());
        }
        assert_eq!(
            run(
                &mut v,
                "console.log(audit.sort().join('|'), getComputedStyle(box).display)"
            ),
            ["style-src-attr=|style-src-elem= block"]
        );
        assert!(v.evaluate_script("sheet.firstChild.data='div{color:blue}'"));
        for _ in 0..3 {
            v.pump(Instant::now());
        }
        assert_eq!(run(&mut v, "console.log(audit.length)"), ["3"]);
    });
}

#[test]
fn local_csp_reports_keep_redirect_paths_and_muted_script_text_private() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(PAGE,200,&[("Content-Type","text/html"),("Content-Security-Policy",
            "connect-src 'self'; script-src 'nonce-abc123' https://b.test 'report-sample'; script-src-attr 'report-sample'")],
            br#"<!doctype html><script nonce=abc123>
              document.addEventListener('securitypolicyviolation',e=>{
                  console.log(e.effectiveDirective,e.blockedURI,e.sample||'-',e.sourceFile||'-',e.documentURI);
              });
            </script><script src='https://b.test/foreign.js'></script>
            <button onclick="alert(5)">test</button><script nonce=abc123>
              document.querySelector("button").click();
              fetch('/jump').catch(()=>{});
            </script>"#);
        mock.respond(
            "https://b.test/foreign.js",
            200,
            &[("Content-Type", "text/javascript")],
            b"try{eval('secret()')}catch{}",
        );
        mock.respond(
            "https://a.test/jump",
            302,
            &[("Location", "https://b.test/unknown?private#frag")],
            b"",
        );
        let mut v = view(mock.clone(), None);
        let mut logs = wait(&mut v, 3);
        logs.sort();
        assert_eq!(
            logs,
            [
                "connect-src https://b.test - - https://a.test/dir/page?q=1",
                "script-src eval - - https://a.test/dir/page?q=1",
                "script-src-attr inline alert(5) - https://a.test/dir/page?q=1"
            ]
        );
        assert_eq!(mock.calls().len(), 3);
    });
}

#[test]
fn reports_of_a_muted_function_the_page_calls_directly_carry_no_position_or_sample() {
    big_stack(|| {
        for sample in [" 'report-sample'", ""] {
            let mock = Arc::new(MockFetcher::new());
            let policy = format!(
                "script-src 'nonce-abc123' https://b.test{sample}; require-trusted-types-for 'script'"
            );
            mock.respond(PAGE,200,&[("Content-Type","text/html"),("Content-Security-Policy",&policy)],
                br#"<!doctype html><div id=d></div><script nonce=abc123>
                  document.addEventListener('securitypolicyviolation',e=>{
                      console.log(e.effectiveDirective,e.blockedURI,e.sample||'-',e.sourceFile||'-',e.lineNumber,e.columnNumber);
                  });
                </script><script src='https://b.test/foreign.js'></script><script nonce=abc123>
                  f();
                  try{eval('own()')}catch{}
                </script>"#);
            // The page calls the cross-origin script's function itself, so the page's location
            // is in effect while the function's own code compiles strings and sets a sink.
            mock.respond(
                "https://b.test/foreign.js",
                200,
                &[("Content-Type", "text/javascript")],
                b"\n\n            window.f=function(){try{eval('secret()')}catch{}\
                  try{new Function('secret2()')}catch{}\
                  try{document.getElementById('d').innerHTML='secret3'}catch{}};",
            );
            let mut v = view(mock.clone(), None);
            let mut logs = wait(&mut v, 4);
            logs.sort();
            let own = if sample.is_empty() { "-" } else { "own()" };
            assert_eq!(
                logs,
                [
                    "require-trusted-types-for trusted-types-sink - - 0 0".to_owned(),
                    "script-src eval - - 0 0".to_owned(),
                    "script-src eval - - 0 0".to_owned(),
                    // The page's own eval keeps its file, position in the document and (if
                    // asked) sample.
                    format!("script-src eval {own} https://a.test/dir/page?q=1 7 27"),
                ],
                "{sample}"
            );
        }
    });
}

#[test]
fn detached_images_retire_a_replaced_fetch_and_resolve_only_the_new_decode() {
    big_stack(|| {
        let fetcher = Arc::new(Blocked::default());
        let mut v = view(fetcher.clone(), None);
        assert!(v.evaluate_script(
            r#"
            const img=new Image();
            img.onload=()=>console.log("loaded",img.naturalWidth);
            img.onerror=()=>console.log("unexpected error");
            img.src="/slow.gif";
            img.decode().then(()=>console.log("stale"),e=>console.log(e.name));
        "#
        ));
        v.pump(Instant::now());
        wait_flag(&fetcher.entered);
        assert_eq!(v.image_stats().pending, 1);
        assert!(v.evaluate_script(
            r#"
            img.src="data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==";
            img.decode().then(()=>console.log("current",img.isConnected,img.complete));
        "#
        ));
        v.pump(Instant::now());
        wait_flag(&fetcher.cancelled);
        let mut lines = wait(&mut v, 3);
        lines.sort();
        assert_eq!(lines, ["EncodingError", "current false true", "loaded 1"]);
        assert_eq!(v.image_stats().pending, 0);
        v.pump(Instant::now());
        assert!(messages(&mut v).is_empty());
    });
}

#[test]
fn detached_images_keep_shared_requests_live_and_cancel_on_navigation() {
    big_stack(|| {
        let fetcher = Arc::new(Blocked::default());
        let mut v = view(fetcher.clone(), None);
        assert!(v.evaluate_script("const a=new Image(), b=new Image();a.src=b.src='/shared';"));
        v.pump(Instant::now());
        wait_flag(&fetcher.entered);
        assert!(v.evaluate_script("a.removeAttribute('src');document.body.append(b);"));
        v.pump(Instant::now());
        assert_eq!(v.image_stats().pending, 1);
        assert!(!fetcher.cancelled.load(Ordering::SeqCst));
        v.load_html(
            "<!doctype html><body>new page",
            Url::parse("https://a.test/two").unwrap(),
        );
        wait_flag(&fetcher.cancelled);
        v.pump(Instant::now());
        assert!(messages(&mut v).is_empty());
        assert_eq!(v.image_stats().pending, 0);
    });
}

#[test]
fn detached_images_keep_the_loaders_origin_and_canvas_taint_decisions() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[("Content-Type", "text/html")],
            br#"<!doctype html><script>
            const img=new Image();
            img.src="https://b.test/image.svg";
            img.decode().then(()=>{
                const ctx=document.createElement("canvas").getContext("2d");
                ctx.drawImage(img,0,0);
                try {ctx.getImageData(0,0,1,1);console.log("unexpected pixel access")}
                catch(e){console.log(e.name,img.isConnected,img.naturalHeight)}
            },e=>console.log(e.name));
        </script>"#,
        );
        mock.respond("https://b.test/image.svg",200,&[("Content-Type","image/svg+xml")],
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="3" height="2"><rect width="3" height="2" fill="red"/></svg>"#);
        let mut v = view(mock.clone(), None);
        assert_eq!(wait(&mut v, 1), ["SecurityError false 2"]);
        assert_eq!(mock.calls().len(), 2);
    });
}

#[test]
fn xhr_uses_the_private_fetch_response_even_if_the_page_replaces_promise_hooks() {
    big_stack(|| {
        let (mut v, m) = setup("<p>xhr</p>");
        m.respond("https://a.test/x", 200, &[("content-length", "2")], b"ok");
        assert!(v.evaluate_script(r#"
            let traps=0;
            Object.defineProperty(Promise.prototype,"constructor",{get(){traps++;return Promise}});
            Object.defineProperty(Response.prototype,"then",{get(){traps++}});
            Object.defineProperty(Object.prototype,"then",{get(){
                if(typeof this.takeBytes==="function")traps++
            }});
            const RealEvent=Event;
            globalThis.ProgressEvent=class {constructor(){traps++}};
            globalThis.Request=globalThis.Response=globalThis.AbortController=class {constructor(){traps++}};
            globalThis.fetch=()=>{traps++};
            const x=new XMLHttpRequest();
            x.open("GET","/x");
            x.onload=e=>console.log(x.responseText,x.status,e instanceof RealEvent,e.loaded,e.total,traps);
            x.onerror=()=>console.log("failed",traps);
            x.send();
        "#));
        assert_eq!(wait(&mut v, 1), ["ok 200 true 2 2 0"]);
        assert_eq!(m.calls().len(), 2);
        assert_eq!(m.calls()[1].url.path(), "/x");
    });
}

#[test]
fn half_duplex_abort_cannot_be_blocked_or_faked_by_a_page_listener() {
    big_stack(|| {
        let (mut v, m) = setup("<p>cancel</p>");
        assert_eq!(
            run(
                &mut v,
                r#"
            const ac=new AbortController();
            let reason="none";
            const s=new ReadableStream({cancel(e){reason=e}});
            const r=new Request("/denied",{method:"POST",signal:ac.signal,duplex:"half",body:s});
            r.signal.addEventListener("abort",e=>e.stopImmediatePropagation());
            const p=r.bytes();
            r.signal.dispatchEvent(new Event("abort"));
            console.log(reason,s.locked);
            p.then(()=>console.log("unexpected"),e=>console.log(e,reason,s.locked));
            ac.abort("stopped");
        "#
            ),
            ["none true", "stopped stopped false"]
        );
        assert_eq!(m.calls().len(), 1);
        assert_eq!(m.calls()[0].url.as_str(), PAGE);
    });
}

#[test]
fn streamed_upload_and_blob_body_reads_use_original_byte_operations() {
    big_stack(|| {
        let (mut v, m) = setup("<p>bytes</p>");
        m.respond("https://a.test/upload", 200, &[], b"OK");
        assert!(v.evaluate_script(r#"
            let leaks=0;
            const promiseThen=Function.call.bind(Promise.prototype.then);
            const replaced=()=>{leaks++;throw 1};
            Promise.prototype.then=replaced;
            Blob.prototype.arrayBuffer=Blob.prototype.text=replaced;
            ReadableByteStreamController.prototype.enqueue=ReadableByteStreamController.prototype.close=replaced;
            Object.defineProperty(Uint8Array,Symbol.hasInstance,{value:replaced});
            Object.defineProperty(Object.prototype,"then",{get(){
                if(Object.hasOwn(this,"done")||typeof this.takeBytes==="function")leaks++
            }});
            const s=new ReadableStream({start(c){c.enqueue(new Uint8Array([65,66]));c.close()}});
            const done=fetch("/upload",{method:"POST",duplex:"half",body:s});
            promiseThen(done,r=>{promiseThen(r.text(),v=>console.log(v,leaks,s.locked))},e=>console.log("failed",leaks));
            const b=new Blob(['{"value":42}']);
            const json=new Response(b).json();
            promiseThen(json,v=>console.log(v.value,Object.hasOwn(json,"constructor")));
            const r=new Response(b);
            const body=r.body;
            promiseThen(r.text(),v=>console.log(v,body.locked));
        "#));
        let out = wait(&mut v, 3);
        assert!(
            out.contains(&"42 false".into())
                && out.contains(&"OK 0 false".into())
                && out.contains(&r#"{"value":42} false"#.into()),
            "{out:?}"
        );
        assert_eq!(m.calls().len(), 2);
        assert_eq!(m.calls()[1].body.as_deref(), Some(b"AB".as_slice()));
    });
}

#[test]
fn media_selection_and_webvtt_do_not_request_playback_or_remote_tracks() {
    big_stack(|| {
        let (mut v, m) = setup("<p>no player</p>");
        assert_eq!(
            run(
                &mut v,
                r#"
            const v=document.createElement("video"),bad=document.createElement("source");
            const ok=document.createElement("source"),track=document.createElement("track");
            bad.src="http://[";ok.src="/movie.mp4";
            track.src="https://b.test/data.vtt";v.append(bad,ok,track);
            document.body.append(v);
            const list=v.textTracks,cues=track.track.cues;
            v.load();console.log(v.currentSrc,v.networkState,track.readyState,list.length,cues.length);
            track.src="data:text/vtt,"+encodeURIComponent("WEBVTT\n\n00:00.000 --> 00:01.000\nlocal\n");
            console.log(cues[0].text,track.readyState);
            v.src="/other.mp4";v.load();console.log(v.currentSrc);
        "#
            ),
            [
                "https://a.test/movie.mp4 3 3 1 0",
                "local 2",
                "https://a.test/other.mp4"
            ]
        );
        v.pump(Instant::now());
        assert_eq!(m.calls().len(), 1);
        assert_eq!(m.calls()[0].url.as_str(), PAGE);
    });
}

#[test]
fn sanitizer_cleans_before_resources_or_handlers_can_be_discovered() {
    big_stack(|| {
        let (mut v, m) = setup("<main></main>");
        let out = run(
            &mut v,
            r#"
            const node=document.querySelector("main"),s=new Sanitizer({
              elements:["script","iframe",{name:"img",attributes:["onerror","alt"]},"a"],
              attributes:["onclick","href"]});
            const html="<script src='/script'></script><iframe src='/frame'></iframe>"+
              "<img src='/image' alt='ok' onerror='console.log(1)'><a href='javascript:void(0)' onclick='console.log(2)'>text</a>";
            const inert=Document.parseHTML(html,{sanitizer:s});
            node.setHTML(html,{sanitizer:s});node.lastChild.click();
            console.log(node.innerHTML===inert.body.innerHTML,node.firstChild.alt,node.textContent,
                node.querySelectorAll("script,iframe,[src],[onclick],[onerror],[href]").length);
        "#,
        );
        assert_eq!(out, ["true ok text 0"]);
        v.pump(Instant::now());
        assert_eq!(m.calls().len(), 1);
        assert_eq!(m.calls()[0].url.as_str(), PAGE);
    });
}

#[test]
fn font_set_waits_for_the_host_even_when_public_load_hooks_change() {
    big_stack(|| {
        let (mut v, mock) = font_page(
            r#"<style>@font-face {font-family: Article;src:url(article.ttf)}
                @font-face {font-family: Second;src:url(binary.ttf)}</style>
            <script>
            const fonts=document.fonts,[a,b]=fonts;
            let calls=0;
            function unexpected(){calls++;throw Error("replaced")}
            a.load=b.load=unexpected;
            Object.defineProperty(a.loaded,'constructor',{get:unexpected});
            Promise.all=unexpected;
            const both=fonts.load("12px Article, Second, Article");
            const again=fonts.load("12px Article");
            (async()=>{
                const result=await both, repeat=await again;
                console.log(result.length,result[0]===a,result[1]===b,repeat[0]===a,
                    a.status,b.status,calls);
            })();
            </script>"#,
        );
        assert_eq!(wait(&mut v, 1), ["2 true true true loaded loaded 0"]);
        assert_eq!(mock.calls().len(), 3);
    });
}

#[path = "script_fetch/event_source.rs"]
mod event_source;
#[path = "script_fetch/local_request.rs"]
mod local_request;
#[path = "script_fetch/web_socket.rs"]
mod web_socket;
#[path = "script_fetch/xhr_progress.rs"]
mod xhr_progress;

#[test]
fn nested_signal_cancellation_reaches_an_inflight_request_before_observers() {
    big_stack(|| {
        let fetcher = Arc::new(Blocked::default());
        let mut v = view(fetcher.clone(), None);
        assert!(v.evaluate_script(
            r#"
            const c=new AbortController(), base=c.signal;
            const combined=AbortSignal.any([new AbortController().signal,AbortSignal.any([base])]);
            const req=new Request('/blocked',{signal:combined});
            base.addEventListener("abort",e=>{
                e.stopImmediatePropagation();
                console.log("during",combined.reason,req.signal.reason);
            });
            fetch(req).catch(e=>console.log("rejected",e));
            combined.dispatchEvent(new Event("abort"));
        "#
        ));
        wait_flag(&fetcher.entered);
        assert!(messages(&mut v).is_empty());
        assert!(v.evaluate_script("c.abort('stop')"));
        wait_flag(&fetcher.cancelled);
        assert_eq!(wait(&mut v, 2), ["during stop stop", "rejected stop"]);
    });
}

#[test]
fn late_timeline_keeps_the_navigation_url_across_history_edits() {
    big_stack(|| {
        let (mut v, _) = setup("<p>visible</p><script>console.log('ready')</script>");
        assert_eq!(wait(&mut v, 1), ["ready"]);
        let _ = v.render();
        let logs = run(
            &mut v,
            r#"
            history.replaceState(null,"","/changed");
            const observer=new PerformanceObserver(list=>{
                console.log(list.getEntriesByType("navigation")[0].name,
                    list.getEntriesByType("paint").length, location.pathname);
            });
            observer.observe({type:"navigation",buffered:true});
            observer.observe({type:"paint",buffered:true});
        "#,
        );
        assert_eq!(logs, [format!("{PAGE} 2 /changed")]);
    });
}

#[test]
fn xhr_header_syntax_and_fetch_network_policy_are_separate_checks() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/p", 200, &[], b"ok");
        let logs = run(
            &mut v,
            r#"
            (async()=>{
            const x=new XMLHttpRequest();
            x.open("GET","/p");
            const errors=[];
            for(const [k,v] of [["bad key","a"],["a","b\rc"],["a","b\nc"],["a","\0"],["a","☃"]]){
              try {x.setRequestHeader(k,v)} catch(e) {errors.push(e.name)}
            }
            for(const value of ["\x01","\xa0"]){
              const h=new Headers({a:value});
              const local=new Request("/p",{headers:h});
              if(local.headers.get("a")!==value)throw Error("lost local header");
              try {await fetch(local.clone())} catch(e) {errors.push(e.name)}
              try {x.setRequestHeader("b",value)} catch(e) {errors.push(e.name)}
            }
            x.setRequestHeader("Cookie","secret");
            x.setRequestHeader("X-Ok","\r\n good \t");
            x.onload=()=>console.log(x.status,errors.join(" "));
            x.send();
            })().catch(e=>console.log("unexpected",e.message));
            "#,
        );
        assert_eq!(
            logs,
            [
                "200 SyntaxError SyntaxError SyntaxError SyntaxError TypeError TypeError TypeError TypeError TypeError"
            ]
        );
        let calls = mock.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(header(&calls[1], "x-ok"), Some("good"));
        for key in ["a", "b", "cookie"] {
            assert_eq!(header(&calls[1], key), None);
        }
    });
}

#[test]
fn xhr_installs_after_fetch_globals_are_replaced_and_keeps_native_header_guards() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond(
            "https://a.test/first",
            200,
            &[("Set-Cookie", "private")],
            b"ok",
        );
        let logs = run(
            &mut v,
            r#"
            function replacement(){throw Error("unexpected lookup")}
            for(const k of ["fetch","Headers","Request","Response","AbortController","TextDecoder"])
                Object.defineProperty(globalThis,k,{value:replacement,configurable:true});
            const x=new XMLHttpRequest();
            x.open("GET","/first");
            x.setRequestHeader("Cookie","forbidden");
            x.setRequestHeader("X-Ok","visible");
            x.onload=()=>console.log(x.status,x.responseText,x.getResponseHeader("set-cookie"),fetch===replacement);
            x.send();
        "#,
        );
        assert_eq!(logs, ["200 ok null true"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 2); // Initial document, then exactly one XHR.
        assert_eq!(calls[1].url.as_str(), "https://a.test/first");
        assert_eq!(header(&calls[1], "cookie"), None);
        assert_eq!(header(&calls[1], "x-ok"), Some("visible"));
    });
}

#[test]
fn formdata_uses_the_control_state_instead_of_public_properties() {
    big_stack(|| {
        let (mut v, _) = setup(
            r#"<form id=f>
            <input name=x value=a><input type=checkbox name=ok checked>
            <textarea name=text>Hello</textarea>
            <select name=pet multiple><option selected>cat</option><option selected>dog</option></select>
            <button name=action value=go>send</button>
            </form><input form=f name=extra value=outside>"#,
        );
        let result = run(
            &mut v,
            r#"
          const f=document.querySelector("form"), b=document.querySelector("button");
          const input=f.querySelector("input");
          input.value="edited";
          const select=f.querySelector("select");
          let calls=0;
          function trap(){calls++;throw Error("unexpected access")}
          for(const [object,key] of [[f,"elements"],[input,"localName"],[input,"value"],
              [b,"form"],[b,"type"],[b,"value"],[select,"selectedOptions"]]){
            Object.defineProperty(object,key,{get:trap});
          }
          for(const ctor of [HTMLFormElement,HTMLInputElement,HTMLButtonElement]){
            Object.defineProperty(ctor,Symbol.hasInstance,{value:trap});
          }
          Element.prototype.getAttribute=Element.prototype.hasAttribute=Element.prototype.matches=trap;
          try {
            const values=[];
            new FormData(f,b).forEach((value,k)=>values.push(k+"="+value));
            console.log(values.join("&"),calls);
          } catch(e) {console.log(e.message,calls)}
        "#,
        );
        assert_eq!(
            result,
            ["x=edited&ok=on&text=Hello&pet=cat&pet=dog&action=go&extra=outside 0"]
        );
    });
}

#[test]
fn formdata_filters_successful_controls_and_keeps_raw_text_in_tree_order() {
    big_stack(|| {
        let (mut v, _) = setup(
            r#"<input name=outside value=first form=f>
            <form id=f>
            <fieldset disabled><legend><input name=inlegend value=yes></legend><input name=no></fieldset>
            <datalist><input name=hidden value=omit></datalist>
            <input type=hidden name=_CHARSET_ value=wrong>
            <textarea name=lines>first
second</textarea>
            <input type=checkbox name=unchecked>
            <select multiple name=pet>
              <option selected>cat</option>
              <optgroup disabled><option selected>omit</option></optgroup>
              <option selected>dog</option>
            </select>
            <input type=image name=map><button name=b>submit</button>
            <input name=empty type=file>
            </form>"#,
        );
        let result = run(
            &mut v,
            r#"
          const f=document.querySelector("form");
          const data=new FormData(f,f.querySelector("input[type=image]"));
          const pairs=[];
          data.forEach((v,k)=>pairs.push(k+"="+(typeof v==="string"?v:[v.name,v.type,v.size].join(":"))));
          console.log(pairs.join("&"));
        "#,
        );
        assert_eq!(
            result,
            [
                "outside=first&inlegend=yes&_CHARSET_=UTF-8&lines=first\nsecond&pet=cat&pet=dog&map.x=0&map.y=0&empty=:application/octet-stream:0"
            ]
        );
    });
}

#[test]
fn formdata_rejects_spoofed_receivers_and_checks_the_native_submitter_owner() {
    big_stack(|| {
        let (mut v, _) = setup(r#"<form><input type=text></form><form><button></button></form>"#);
        let result = run(
            &mut v,
            r#"
           const form=document.querySelector("form"), btn=document.querySelector("button"), input=form.firstChild;
           const fake=Object.create(HTMLFormElement.prototype);
           Object.defineProperty(fake,"elements",{value:[]});
           Object.defineProperty(input,"type",{value:"submit"});
           Object.defineProperty(btn,"form",{value:form});
           const name=f=>{try{f();return "accepted"}catch(e){return e.name}};
           console.log(name(()=>new FormData(fake)),name(()=>new FormData(form,input)),
               name(()=>new FormData(form,btn)),name(()=>new FormData(new Proxy(form,{}))));
        "#,
        );
        assert_eq!(result, ["TypeError TypeError NotFoundError TypeError"]);
    });
}

#[test]
fn formdata_checks_the_entry_limit_before_dispatch_and_releases_the_form_on_failure() {
    big_stack(|| {
        let html = format!(
            "<form>{}<input name=last></form>",
            "<input name=x value=v>".repeat(1024)
        );
        let (mut v, _) = setup(&html);
        let result = run(
            &mut v,
            r#"
          const f=document.querySelector("form");
          let calls=0, failure;
          f.addEventListener("formdata",()=>calls++);
          try{new FormData(f)}catch(e){failure=e.name}
          f.lastElementChild.remove();
          const valid=new FormData(f);
          console.log(failure,valid.getAll("x").length,calls);
        "#,
        );
        assert_eq!(result, ["TypeError 1024 1"]);
    });
}

#[test]
fn formdata_and_headers_check_the_receiver_before_conversion_or_iteration() {
    big_stack(|| {
        let (mut v, _) = setup("<p></p>");
        let result = run(
            &mut v,
            r#"
          const f=new FormData(), calls=[], rejects=fn=>{try{fn();return false}catch(e){return e.name==="TypeError"}};
          const k={toString(){ calls.push("key");return "name" }};
          const bad=proto=>["keys","values","entries"].every(m=>rejects(()=>proto[m].call(null)));
          console.log(["get","getAll","has","delete"].every(m=>rejects(()=>f[m]())),
              ["get","getAll","has"].every(m=>rejects(()=>f[m].call({},k))),
              rejects(()=>Headers.prototype.get.call(null,k)), calls.length,
              bad(FormData.prototype),bad(Headers.prototype));
        "#,
        );
        assert_eq!(result, ["true true true 0 true true"]);
    });
}

#[test]
fn formdata_and_headers_return_own_list_items_and_use_private_records() {
    big_stack(|| {
        let (mut v, _) = setup("<p></p>");
        let result = run(
            &mut v,
            r#"
          const f=new FormData(), h=new Headers();
          h.append("Set-Cookie","one");h.append("Set-Cookie","two");
          f.append("name","one");f.append("name","two");
          let calls=0;
          f.get=()=>{calls++;return null};
          const found=f.has("name");
          let values,cookies;
          Object.defineProperty(Array.prototype,0,{configurable:true,set(){calls++}});
          try{values=f.getAll("name");cookies=h.getSetCookie()}finally{delete Array.prototype[0]}
          console.log(found,calls,values.join(),cookies.join());
        "#,
        );
        assert_eq!(result, ["true 0 one,two one,two"]);
    });
}

#[test]
fn formdata_uses_scalar_strings_and_processes_conversion_edits_before_commit() {
    big_stack(|| {
        let (mut v, _) = setup("<p></p>");
        let result = run(
            &mut v,
            r#"
          String.prototype.toWellFormed=()=>{throw new Error("patched scalar conversion")};
          const f=new FormData(), rejects=fn=>{try{fn();return false}catch(e){return e.name==="TypeError"}};
          f.append("\ud800","a\udfff");
          f.append("two",{toString(){f.append("one","1"); return "2"}});
          f.append("blob",new Blob([]),"b\ud800");
          const all=Array.from(f.keys());
          console.log(all.join()==="\ufffd,one,two,blob", f.get("\ufffd")==="a\ufffd",
              f.get("blob").name==="b\ufffd", f.has("\udfff"), rejects(()=>f.has(Symbol())),
              rejects(()=>f.append("value",Symbol())),rejects(()=>f.append(Symbol(),"value")),
              rejects(()=>new Headers().append("x",Symbol())));
        "#,
        );
        assert_eq!(result, ["true true true true true true true true"]);
    });
}

#[test]
fn formdata_appends_are_live_and_atomic_at_the_size_and_count_limits() {
    big_stack(|| {
        let (mut v, _) = setup("<p></p>");
        let result = run(
            &mut v,
            r#"
          const f=new FormData(), rejects=fn=>{try{fn();return false}catch(e){return e.name==="TypeError"}};
          f.append("a","first");
          const it=f.values();
          const first=it.next().value;
          f.append("a","second");
          const second=it.next().value;
          // Stay below the VM repetition counter while testing FormData's separate quota.
          f.set("a","x".repeat(1024).repeat(16384).slice(1));
          const over=rejects(()=>f.append("x",""))&&rejects(()=>f.set("b","x"));
          const same=f.get("a").length;
          f.delete("a");
          for(let i=0;i<1024;i++)f.append("b","v");
          const full=rejects(()=>f.append("c","v")), count=f.getAll("b").length;
          f.set("b","small");f.append("c","ok");
          console.log(first,second,over,same,full,count,Array.from(f.values()).join());
        "#,
        );
        assert_eq!(result, ["first second true 16777215 true 1024 small,ok"]);
    });
}

#[test]
fn rescheduled_resource_timings_keep_cross_origin_fields_redacted() {
    big_stack(|| {
        let (mut v, mock) = setup("<p>ready</p>");
        mock.respond(API, 200, &[ORIGIN], b"private");
        assert!(v.evaluate_script(
            r#"
          performance.setResourceTimingBufferSize(0);
          performance.onresourcetimingbufferfull=()=>{
              performance.setResourceTimingBufferSize(2);
              console.log("resized");
          };
          fetch("https://b.test/api");
        "#
        ));
        assert_eq!(wait(&mut v, 1), ["resized"]);
        let result = run(
            &mut v,
            r#"
          const list=performance.getEntriesByType("resource"), entry=list[0];
          const po=new PerformanceObserver(()=>{});
          po.observe({type:"resource",buffered:true});
          const buffered=po.takeRecords();
          console.log(list.length,entry.name,entry.transferSize,entry.responseStatus,
              entry.encodedBodySize,entry.decodedBodySize,entry.responseStart,
              buffered.length,buffered[0]===entry);
        "#,
        );
        // No Timing-Allow-Origin: sizes and phases stay 0. A CORS response's status is already
        // readable by the page, and Fetch reports it (only an opaque response reports 0).
        assert_eq!(result, ["1 https://b.test/api 0 200 0 0 0 1 true"]);
    });
}

#[test]
fn read_form_data_decodes_urlencoded_bytes_once_and_keeps_order() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let lines = run(
            &mut v,
            r#"
            (async()=>{
                const type="Application/X-WWW-Form-Urlencoded; charset=iso-8859-1";
                const r=new Response("?a=1&a=a+b&&b&=empty&a=%C3%A5&c=%ff&d=%2B%25",
                    {headers:{"content-type":type}});
                const copy=r.clone(), fd=await r.formData();
                let again;
                try{await r.formData()}catch(e){again=e.name}
                const req=new Request("/",{method:"POST",body:new URLSearchParams("q=one&q=two")});
                const q=await req.formData();
                console.log(fd instanceof FormData,r.bodyUsed,again,copy.bodyUsed,
                    Array.from(fd.keys()).join("|"),fd.get("?a"),fd.getAll("a").join(","),
                    fd.get("b")==="",fd.get(""),fd.get("c"),fd.get("d"),
                    req.bodyUsed,q.getAll("q").join(","));
            })().catch(e=>console.log(e.name,e.message));
            "#,
        );
        assert_eq!(
            lines,
            ["true true TypeError false ?a|a|b||a|c|d 1 a b,å true empty � +% true one,two"]
        );
    });
}

#[test]
fn read_form_data_round_trips_binary_files_without_calling_page_constructors() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let lines = run(
            &mut v,
            r#"
            (async()=>{
                const F=File, D=FormData, fd=new D();
                fd.append("a","one\ntwo");
                fd.append("a",new F([new Uint8Array([0,255,13,10])],"fö;o.bin",{type:"Text/PLAIN"}));
                fd.append("a","last");
                const req=new Request("/",{method:"POST",body:fd}), copy=req.clone();
                const response=new Response(await copy.blob());
                let calls=0;
                File=Blob=FormData=D.prototype.append=Headers.prototype.get=()=>{calls++;throw Error("unexpected")};
                const first=await req.formData(), second=await response.formData();
                const a=first.getAll("a"), b=second.getAll("a");
                console.log(first instanceof D,a.length,a[0]==="one\r\ntwo",a[1] instanceof F,
                    a[1].name,a[1].type,typeof a[1].lastModified,(await a[1].bytes()).join(","),
                    a[2],a[1]!==b[1],b[1].size,calls);
            })().catch(e=>console.log(e.name,e.message));
            "#,
        );
        assert_eq!(
            lines,
            ["true 3 true true fö;o.bin text/plain number 0,255,13,10 last true 4 0"]
        );
    });
}

#[test]
fn read_form_data_rejects_unreadable_bodies_and_invalid_syntax() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let lines = run(
            &mut v,
            r#"
            (async()=>{
                const init={headers:{"content-type":"application/x-www-form-urlencoded"}};
                const good=new Response("a=ok",init), reader=good.body.getReader();
                const missing=new Response("x"), empty=new Response(null,init);
                const broken=new Response("--b\r\nContent-Disposition: form-data; name=\"x\"\r\n\r\ny",
                    {headers:{"content-type":"multipart/form-data; boundary=b"}});
                const over=new Response("x&".repeat(1025),init);
                const log=[];
                for(const target of [good,missing,broken,over,{}]){
                    try{await Response.prototype.formData.call(target);log.push("unexpected")}
                    catch(e){log.push(e.name)}
                }
                reader.releaseLock();
                console.log(log.join(","),missing.bodyUsed,broken.bodyUsed,over.bodyUsed,
                    good.bodyUsed,(await good.formData()).get("a"),(await empty.formData()).has("a"),empty.bodyUsed);
            })().catch(e=>console.log(e.name,e.message));
            "#,
        );
        assert_eq!(
            lines,
            [
                "TypeError,TypeError,TypeError,TypeError,TypeError true true true false ok false false"
            ]
        );
    });
}

#[test]
fn read_form_data_uses_the_filtered_response_and_never_opens_opaque_bytes() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let content = ("Content-Type", "multipart/form-data; boundary=\"B+1\"");
        let bytes =
            b"--B+1\r\nContent-Disposition: form-data; name=\"field\"\r\n\r\nvisible\r\n--B+1--";
        mock.respond(API, 200, &[ORIGIN, content], bytes);
        mock.respond("https://b.test/no", 200, &[content], bytes);
        let lines = run(
            &mut v,
            r#"
            (async()=>{
                const good=await (await fetch("https://b.test/api")).formData();
                let blocked,opaque;
                try{await fetch("https://b.test/no")}catch(e){blocked=e.name}
                const hidden=await fetch("https://b.test/no",{mode:"no-cors"});
                try{await hidden.formData()}catch(e){opaque=e.name}
                console.log(good.get("field"),blocked,hidden.type,opaque,hidden.bodyUsed);
            })().catch(e=>console.log(e.name,e.message));
            "#,
        );
        assert_eq!(lines, ["visible TypeError opaque TypeError false"]);
    });
}

#[test]
fn read_form_data_uses_the_request_stream_reader_and_abort_signal() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let lines = run(
            &mut v,
            r#"
            (async()=>{
                const headers={"content-type":"application/x-www-form-urlencoded"};
                const input=new ReadableStream({start(c){
                    const t=new TextEncoder();
                    c.enqueue(t.encode("x=%c"));c.enqueue(t.encode("3%a5+y"));c.close();
                }});
                const make=(body,signal)=>new Request("/",{method:"POST",body,signal,duplex:"half",headers});
                const req=make(input), form=await req.formData();
                const ac=new AbortController();
                const r=make(new ReadableStream(),ac.signal);
                let failure;
                const pending=r.formData();ac.abort("stopped");
                try{await pending}catch(e){failure=e}
                console.log(form.get("x"),req.bodyUsed,r.bodyUsed,failure);
            })().catch(e=>console.log(e.name,e.message));
            "#,
        );
        assert_eq!(lines, ["å y true true stopped"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn read_form_data_rejects_an_oversized_network_response_after_consumption() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond(
            "https://a.test/big",
            200,
            &[("Content-Type", "application/x-www-form-urlencoded")],
            &"x=1&".repeat(1025).into_bytes(),
        );
        let lines = run(
            &mut v,
            r#"
            (async()=>{
                const r=await fetch("/big");
                let failure;
                try{await r.formData()}catch(e){failure=e.name}
                console.log(r.status,failure,r.bodyUsed);
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(lines, ["200 TypeError true"]);
    });
}

#[test]
fn buffered_body_is_present_after_consumption_even_with_lazy_stream_access() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const response=new Response("hello");
                const early=response.clone(), view=early.body;
                const request=new Request("/",{method:"POST",body:""});
                const empty=new Response(null);
                await early.text();await response.text();await request.bytes();await empty.text();
                const late=response.body;
                let clone;
                try{response.clone()}catch(e){clone=e.name}
                console.log(response.bodyUsed,late instanceof ReadableStream,late===response.body,
                    view===early.body,view.locked,(await view.getReader().read()).done,
                    request.bodyUsed,request.body instanceof ReadableStream,empty.bodyUsed,empty.body,clone);
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(
            out,
            ["true true true true false true true true false null TypeError"]
        );
    });
}

#[test]
fn buffered_request_can_replace_used_or_locked_body_without_reusing_it() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/send", 200, &[], b"ok");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const a=new Request("/send",{method:"POST",body:"old"});
                const before=a.body, hold=before.getReader();
                const b=new Request(a,{body:"first"});
                const old=await hold.read();hold.releaseLock();
                let denied;
                try{new Request(a)}catch(e){denied=e.name}
                const r=await fetch(a,{body:"replacement",headers:{Cookie:"never=sent"}});
                console.log(await b.text(),new TextDecoder().decode(old.value),denied,a.bodyUsed,await r.text());
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(out, ["first old TypeError true ok"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].body.as_deref(), Some(&b"replacement"[..]));
        assert_eq!(header(&calls[1], "cookie"), None);
    });
}

#[test]
fn buffered_request_checks_body_again_after_option_conversion_and_before_transport() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const make=()=>new Request("/send",{method:"POST",body:"old"});
                const a=make(), b=make(), c=make();
                let read, reader, failure1, failure2;
                try{new Request(a,{get method(){read=a.text();return "POST"}})}catch(e){failure1=e.name}
                try{new Request(b,{method:{toString(){reader=b.body.getReader();return "POST"}}})}
                catch(e){failure2=e.name}
                reader.releaseLock();
                const view=c.body, copy=new Request(c);
                console.log(failure1,await read,failure2,await b.text(),c.bodyUsed,
                    c.body!==view,c.body.locked,copy.body===view,await copy.text());
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(out, ["TypeError old TypeError old true true true true old"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn buffered_request_constant_accessors_check_the_receiver() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let out = run(
            &mut v,
            r#"
            const props=["duplex","cache","redirect","destination","referrer","referrerPolicy","integrity"];
            const r=new Request("/");
            let errors=0;
            for(const prop of props){
                const get=Object.getOwnPropertyDescriptor(Request.prototype,prop).get;
                try{get.call({})}catch(e){if(e instanceof TypeError)errors++}
            }
            console.log(errors,props.map(k=>r[k]).join("/"));
        "#,
        );
        assert_eq!(out, ["7 half/default/follow//about:client//"]);
    });
}

#[test]
fn buffered_body_streams_cannot_be_uploaded_again_after_direct_consumption() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const first=new Response("early"), last=new Response("late");
                const view=first.body;
                await first.blob();await last.arrayBuffer();
                const errors=[];
                for(const body of [view,last.body]){
                    try{new Request("/",{method:"POST",duplex:"half",body})}
                    catch(e){errors.push(e.name)}
                }
                console.log(errors.join(","),view.locked,last.body.locked,(await last.body.getReader().read()).done);
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(out, ["TypeError,TypeError false false true"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn local_response_stream_keeps_its_source_and_shares_all_body_readers() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const stream=(...parts)=>new ReadableStream({start(c){
                    for(const part of parts)c.enqueue(Uint8Array.from(part));
                    c.close();
                }});
                const bytes=s=>new TextEncoder().encode(s);
                const src=stream([0x61,0xf0,0x9f],[0x98,0x80]);
                const r=new Response(src), result=[];
                result.push(r.body===src,!r.bodyUsed,r.headers.get("content-type"));
                result.push(await r.text(),r.bodyUsed,!src.locked);
                try{await r.json()}catch(e){result.push(e.name)}
                const make=()=>new Response(stream([0,255],[2]));
                const b=await make().blob(), binary=new Uint8Array(await make().arrayBuffer());
                const json=await new Response(stream(bytes('{"n":'),bytes("42}"))).json();
                const fd=await new Response(stream(bytes("q=%"),bytes("C3%A5")),
                    {headers:{"Content-Type":"application/x-www-form-urlencoded"}}).formData();
                console.log(...result,b.size,(await make().bytes()).join(","),binary.join(","),json.n,fd.get("q"));
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(
            out,
            ["true true null a😀 true true TypeError 3 0,255,2 0,255,2 42 å"]
        );
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn local_response_stream_rejects_locked_used_and_invalid_chunks() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const source=new ReadableStream({start(c){c.enqueue(new Uint8Array([1]));c.close()}});
                const r=new Response(source),reader=source.getReader(),errors=[];
                const attempt=fn=>{try{fn()}catch(e){errors.push(e.name)}};
                attempt(()=>new Response(source));
                attempt(()=>r.clone());
                try{await r.blob()}catch(e){errors.push(e.name)}
                const before=r.bodyUsed;
                await reader.read();reader.releaseLock();
                attempt(()=>new Response(source));attempt(()=>r.clone());
                const cancelled=[];
                for(const value of ["not bytes",new Uint16Array([1])]){
                    const body=new ReadableStream({start(c){c.enqueue(value)},cancel(e){cancelled.push(e.name)}});
                    const res=new Response(body);
                    try{await res.bytes()}catch(e){errors.push(e.name)}
                    if(!res.bodyUsed||body.locked)throw Error("reader");
                }
                console.log(before,r.bodyUsed,errors.length,errors.every(e=>e==="TypeError"),
                    cancelled.join(","));
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(out, ["false true 7 true TypeError,TypeError"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn cloned_default_streams_preserve_view_types_and_share_no_memory_with_the_source() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const buffer=new ArrayBuffer(16);
                const words=new Uint16Array(buffer,2,2), data=new DataView(buffer,4,8);
                words[1]=1234;
                const original={buffer,words,data};
                original.self=original;
                const stream=value=>new ReadableStream({start(c){c.enqueue(value);c.close()}});
                globalThis.structuredClone=()=>{throw Error("unexpected page hook")};
                const response=new Response(stream(original)), copy=response.clone();
                const a=(await response.body.getReader().read()).value;
                const b=(await copy.body.getReader().read()).value;
                words[1]=0;
                const log=[a===original,b!==a,b.self===b,b.buffer!==buffer,
                    b.words instanceof Uint16Array,b.words.buffer===b.buffer,
                    b.words.byteOffset,b.words.length,b.words[1],b.data instanceof DataView,
                    b.data.buffer===b.buffer,b.data.byteOffset,b.data.byteLength];
                const bad=new Response(stream(words)),other=bad.clone();
                for(const r of [bad,other]){
                    try{await r.bytes()}catch(e){log.push(e.name,r.bodyUsed)}
                }
                console.log(log.join(" "));
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(
            out,
            ["true true true true true true 2 2 1234 true true 4 8 TypeError true TypeError true"]
        );
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn local_response_stream_clones_are_independent_even_for_default_byte_chunks() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const log=[];
                for(const type of [undefined,"bytes"]){
                    const src=new ReadableStream({type,start(c){
                        c.enqueue(new Uint8Array([2,9]));c.close();
                    }});
                    const first=new Response(src),second=first.clone();
                    const view=first.body.getReader();
                    (await view.read()).value[0]=99;
                    log.push(src.locked,first.bodyUsed,second.bodyUsed,(await second.bytes()).join(","));
                }
                console.log(log.join("|"));
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(out, ["true|true|false|2,9|true|true|false|2,9"]);
    });
}

#[test]
fn local_response_stream_reports_producer_errors_and_bounds_concurrent_readers() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const reason={id:1};
                const failed=new Response(new ReadableStream({start(c){c.error(reason)}}));
                let same,denied;
                try{await failed.bytes()}catch(e){same=e===reason}
                const controls=[],reads=[];
                for(let i=0;i<16;i++){
                    const s=new ReadableStream({start(c){controls.push(c)}});
                    reads.push(new Response(s).text());
                }
                const extra=new Response(new ReadableStream({start(c){c.close()}}));
                try{await extra.text()}catch(e){denied=e.name}
                const unused=!extra.bodyUsed&&!extra.body.locked;
                for(const c of controls)c.close();
                await Promise.all(reads);
                console.log(same,denied,unused,await extra.text()==="",extra.bodyUsed);
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(out, ["true TypeError true true true"]);
    });
}

#[test]
fn local_response_stream_respects_the_combined_byte_limit_and_null_body_statuses() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const body=(n,parts=15)=>new ReadableStream({pull(c){
                    if(parts--)return c.enqueue(new Uint8Array(1048576));
                    c.enqueue(new Uint8Array(n));
                    c.close();
                }});
                const good=await new Response(body(1048576)).bytes();
                const tooBig=new Response(body(1048577));
                let error;
                try{await tooBig.blob()}catch(e){error=e.name}
                const unused=body(1),errors=[];
                for(const status of [204,205,304]){
                    try{new Response(unused,{status})}catch(e){errors.push(e.name)}
                }
                console.log(good.length,error,tooBig.bodyUsed,errors.join(","),unused.locked);
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(
            out,
            ["16777216 TypeError true TypeError,TypeError,TypeError false"]
        );
    });
}

#[test]
fn local_response_stream_clone_copies_privately_without_changing_public_tee() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let out = run(
            &mut v,
            r#"
            (async()=>{
                const stream=chunk=>new ReadableStream({start(c){c.enqueue(chunk);c.close()}});
                const sentinel={value:1};
                const [a,b]=stream(sentinel).tee();
                const one=await a.getReader().read(),two=await b.getReader().read();
                const data=new Uint8Array([0,1,2,3]).subarray(1,3);
                const req=new Request("/",{method:"POST",duplex:"half",body:stream(data)});
                const res=new Response(stream(data));
                const trap=()=>{throw Error("page method")};
                ReadableStream.prototype.tee=ReadableStream.prototype.getReader=trap;
                ReadableStreamDefaultReader.prototype.read=trap;
                Uint8Array.prototype.slice=trap;
                const rc=req.clone(), sc=res.clone();
                const first=await req.bytes(), next=await res.bytes();
                data[0]=99;
                console.log(one.value===sentinel,two.value===sentinel,first.join("/"),next.join("/"),
                    (await rc.bytes()).join("/"),(await sc.bytes()).join("/"));
            })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(out, ["true true 1/2 1/2 1/2 1/2"]);
    });
}

#[test]
fn signal_handler_has_its_own_position_and_cannot_control_abort_steps() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let log = run(
            &mut v,
            r#"
            const c=new AbortController(), s=c.signal, follow=AbortSignal.any([s]), result=[];
            function count(e){result.push(e.target===s && this===s?s.aborted?"real":"fake":"bad")}
            s.onabort=()=>result.push("old");
            s.addEventListener("abort",()=>result.push("middle"));
            s.addEventListener("abort",count);
            s.onabort=count;
            s.dispatchEvent(new Event("abort"));
            result.push(s.aborted,follow.aborted);
            s.removeEventListener("abort",count);
            follow.onabort=()=>result.push(follow.reason);
            c.abort("done");
            c.abort("again");
            console.log(result.join());
        "#,
        );
        assert_eq!(log, ["fake,middle,fake,false,false,real,middle,done"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn signal_handler_replacement_during_dispatch_and_quota_failure_are_atomic() {
    big_stack(|| {
        let (mut v, _) = setup("");
        let log = run(
            &mut v,
            r#"
            const c=new AbortController(),s=c.signal,out=[];
            for(let i=0;i<4096;i++)s.addEventListener("other",()=>{});
            try{s.onabort=()=>{}}catch(e){out.push(e.name)}
            out.push(s.onabort===null);
            const d=new AbortController(), t=d.signal;
            t.addEventListener("abort",()=>{t.onabort=()=>out.push("current")});
            t.onabort=()=>out.push("old");
            d.abort();
            console.log(out.join());
        "#,
        );
        assert_eq!(log, ["QuotaExceededError,true,current"]);
    });
}

#[test]
fn transferring_a_request_is_atomic_during_option_conversion_and_cancellation() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let out = run(
            &mut v,
            r#"
        (async()=>{
            let moved,reason;
            const source=new ReadableStream({cancel(e){reason=e}});
            const r=new Request("/send",{method:"POST",body:source,duplex:"half"});
            try{new Request(r,{get method(){moved=new Request(r);return "POST"}})}
            catch(e){console.log(e.name,r.bodyUsed,r.body.locked,moved.body===source)}
            await moved.body.cancel("stop");
            console.log(reason,moved.bodyUsed);
            const bytes=new Request("/send",{method:"POST",body:"x"});
            const before=bytes.body;
            const second=new Request(bytes),third=new Request(second);
            console.log(third.body===before,bytes.body.locked,second.body.locked,
                (await before.getReader().read()).value[0],third.bodyUsed);
            const late=new ReadableStream();
            let hold;
            try{new Request("/send",{body:late,duplex:"half",get method(){
                hold=late.getReader();return "POST";
            }})}catch(e){console.log(e.name)}
            hold.releaseLock();
        })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(
            out,
            [
                "TypeError true true true",
                "stop true",
                "true true true 120 true",
                "TypeError"
            ]
        );
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn fetching_a_buffered_request_locks_the_saved_stream_too() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/send", 200, &[], b"ok");
        let out = run(
            &mut v,
            r#"
            const r=new Request("/send",{method:"POST",body:"x"}),saved=r.body;
            const pending=fetch(r),locked=saved.locked;
            pending.then(response=>response.text()).then(text=>
                console.log(text,locked,saved.locked,r.body.locked,r.body!==saved,r.bodyUsed));
        "#,
        );
        assert_eq!(out, ["ok true true true true true"]);
        assert_eq!(mock.calls().len(), 2);
    });
}

#[test]
fn monitoring_styles_and_fetch_is_passive_and_local() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(PAGE,200,&[("Content-Type","text/html"),("Content-Security-Policy-Report-Only","style-src 'none'; connect-src 'none'; report-uri /never")],br#"<!doctype html>
        <script>
        document.addEventListener("securitypolicyviolation", e => console.log(e.disposition + " " + e.effectiveDirective));
        fetch('/ok').then(r=>console.log(r.status));
        </script>
        <style>body{color:red}</style><div style="width:10px">x</div>"#);
        mock.respond("https://a.test/ok", 200, &[], b"ok");
        let mut v = view(mock.clone(), None);
        let mut lines = wait(&mut v, 4);
        lines.sort();
        assert_eq!(
            lines,
            [
                "200",
                "report connect-src",
                "report style-src-attr",
                "report style-src-elem"
            ]
        );
        assert!(!mock.calls().iter().any(|r| r.url.path() == "/never"));
    });
}

#[test]
fn a_script_uploads_a_photo_and_a_large_json_body() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/bin", 200, &[], b"ok");
        assert!(v.evaluate_script(
            r#"
          (async()=>{
            const photo=new File([new Uint8Array(10<<20).fill(7)],"p.jpg",{type:"image/jpeg"});
            const form=new FormData();
            form.append("photo",photo);
            await fetch("/bin",{method:"POST",body:form});
            await new Promise((done,fail)=>{
              const x=new XMLHttpRequest();x.open("POST","/bin");
              x.onload=done;x.onerror=fail;x.send(form);
            });
            await fetch("/bin",{method:"POST",body:JSON.stringify("j".repeat(10<<20))});
            console.log("sent");
          })().catch(e=>console.log(e.name,e.message))
        "#,
        ));
        assert_eq!(wait(&mut v, 1), ["sent"]);
        let calls = mock.calls();
        let sent: Vec<_> = calls.iter().filter(|c| c.url.path() == "/bin").collect();
        assert_eq!(sent.len(), 3);
        for call in &sent[..2] {
            let body = call.body.as_deref().unwrap();
            assert!((10 << 20..(10 << 20) + 512).contains(&body.len()));
            assert!(body.windows(12).any(|w| w == b"image/jpeg\r\n"));
            assert_eq!(body.iter().filter(|&&b| b == 7).count(), 10 << 20);
        }
        assert_eq!(sent[2].body.as_ref().unwrap().len(), (10 << 20) + 2);
    });
}

/// `(module (func (export "f") (result i32) i32.const 42))`
const MODULE: &[u8] = b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x7f\x03\x02\x01\0\x07\x05\x01\x01f\0\0\x0a\x06\x01\x04\0\x41\x2a\x0b";

#[test]
fn webassembly_streams_from_a_response_of_its_type() {
    let (mut v, mock) = setup("<p>x");
    let wasm = [("Content-Type", "Application/WASM ")];
    mock.respond("https://a.test/m.wasm", 200, &wasm, MODULE);
    mock.respond("https://a.test/gone.wasm", 404, &wasm, MODULE);
    let plain = [("Content-Type", "text/plain")];
    mock.respond("https://a.test/m.txt", 200, &plain, MODULE);
    let lines = run(
        &mut v,
        r#"(async()=>{
            const {instance}=await WebAssembly.instantiateStreaming(fetch("/m.wasm"));
            const out=[instance.exports.f()];
            const module=await WebAssembly.compileStreaming(await fetch("/m.wasm"));
            out.push(WebAssembly.Module.exports(module)[0].name);
            for(const url of ["/gone.wasm","/m.txt"])
                try{await WebAssembly.instantiateStreaming(fetch(url));out.push("ran")}catch(e){out.push(e.name)}
            const bytes=await (await fetch("/m.txt")).arrayBuffer();
            out.push((await WebAssembly.instantiate(bytes,{})).instance.exports.f());
            console.log(out.join())
        })()"#,
    );
    assert_eq!(lines, ["42,f,TypeError,TypeError,42"]);
}

#[test]
fn a_policy_without_an_eval_source_blocks_webassembly() {
    for (policy, expected) in [
        ("script-src 'unsafe-inline'", "CompileError,CompileError"),
        ("default-src 'unsafe-inline'", "CompileError,CompileError"),
        (
            "script-src 'unsafe-inline' 'wasm-unsafe-eval'",
            "42,EvalError",
        ),
        ("script-src 'unsafe-inline' 'unsafe-eval'", "42,1"),
        ("img-src 'none'", "42,1"),
    ] {
        let html = format!(
            r#"<!doctype html><script>
            const bytes=new Uint8Array({MODULE:?}), out=[];
            try{{out.push(new WebAssembly.Instance(new WebAssembly.Module(bytes)).exports.f());
                try{{out.push(eval("1"))}}catch(e){{out.push(e.name)}}
                console.log(out.join())
            }}catch(e){{WebAssembly.instantiate(bytes).catch(f=>console.log(e.name+","+f.name))}}
            </script>"#
        );
        let mock = Arc::new(MockFetcher::new());
        let headers = [
            ("Content-Type", "text/html"),
            ("Content-Security-Policy", policy),
        ];
        mock.respond(PAGE, 200, &headers, html.as_bytes());
        let mut v = view(mock, None);
        assert_eq!(wait(&mut v, 1), [expected], "{policy}");
    }
}

/// Runs `body` in an async function where `is(name, value, expected)` notes what differs and
/// `fails(name, error, promise)` what is not rejected with that error.
fn check_caches(v: &mut View, body: &str) {
    let script = format!(
        r#"(async()=>{{
            const bad=[],a='https://a.test/';
            const is=(n,x,y)=>{{if(JSON.stringify(x)!==JSON.stringify(y))bad.push(n+': '+JSON.stringify(x))}};
            const fails=async(n,e,p)=>{{let got='none';try{{await p}}catch(x){{got=x.name}}is(n,got,e)}};
            {body}
            console.log('done '+bad.join('; '));
        }})().catch(e=>console.log(e.name,e.message));"#
    );
    assert_eq!(run(v, &script), ["done "]);
}

#[test]
fn caches_keep_responses_and_give_them_out_again() {
    big_stack(|| {
        let (mut v, m) = setup("<body>");
        m.respond("https://a.test/one", 200, &[("X-Kind", "first")], b"one");
        m.respond("https://a.test/two", 200, &[], b"two");
        m.respond("https://a.test/no", 404, &[], b"gone");
        check_caches(
            &mut v,
            r"
            is('classes',[caches instanceof CacheStorage,typeof Cache,String(caches)],[true,'function','[object CacheStorage]']);
            is('has',await caches.has('v1'),false);
            const c=await caches.open('v1');
            is('cache',[c instanceof Cache,await caches.has('v1'),await caches.keys()],[true,true,['v1']]);
            await c.add('/one');
            // As often as wanted, and none reads the body of another.
            for(let i=0;i<2;i++){
                const r=await c.match('/one#part');
                is('match',[r.status,r.url,r.type,r.headers.get('x-kind'),await r.text()],[200,a+'one','basic','first','one']);
                await fails('headers','TypeError',(async()=>r.headers.set('a','b'))());
            }
            is('absent',await c.match('/other'),undefined);
            // One that fails keeps all out.
            await fails('addAll','TypeError',c.addAll(['/two','/no']));
            is('none',await c.match('/two'),undefined);
            await fails('twice','InvalidStateError',c.addAll(['/two','/two#x']));
            await c.addAll(['/two','/one']);
            is('keys',(await c.keys()).map(r=>r instanceof Request&&r.url),[a+'two',a+'one']);
            // The other caches of the document have the same entries.
            is('storage',await(await caches.match('/two')).text(),'two');
            is('by name',await caches.match('/two',{cacheName:'v2'}),undefined);
            is('again',(await(await caches.open('v1')).keys()).length,2);
            is('delete',[await c.delete('/two'),await c.delete('/two')],[true,false]);
            is('drop',[await caches.delete('v1'),await caches.delete('v1'),await caches.keys()],[true,false,[]]);
            // Whoever holds it goes on with it.
            is('held',await(await c.match('/one')).text(),'one');
            is('fresh',await(await caches.open('v1')).match('/one'),undefined);
            const code=`(async()=>{const c=await caches.open('w');await c.put('https://a.test/w',new Response('own'));
                postMessage([await caches.keys(),await(await c.match('https://a.test/w')).text(),c instanceof Cache])})()`;
            const w=new Worker(URL.createObjectURL(new Blob([code])));
            is('worker',await new Promise((r,f)=>{w.onmessage=e=>r(e.data);w.onerror=e=>f(new Error(e.message))}),[['w'],'own',true]);
            w.terminate();",
        );
    })
}

#[test]
fn caches_compare_requests_as_the_standard_says() {
    big_stack(|| {
        let (mut v, _) = setup("<body>");
        check_caches(
            &mut v,
            r"
            const c=await caches.open(''),made=new Response('a',{status:201,statusText:'Made',headers:{'Content-Type':'text/x',Vary:'Accept, X-B'}});
            await c.put(new Request('/p?q=1',{headers:{accept:'text/x'}}),made);
            is('used',made.bodyUsed,true);
            await fails('body','TypeError',c.put('/p',made));
            is('vary',await c.match('/p?q=1'),undefined);
            const like=new Request('/p?q=1',{headers:{accept:'text/x'}});
            is('same',[(await c.match(like)).status,(await c.match(like)).statusText],[201,'Made']);
            is('ignoreVary',(await c.matchAll('/p?q=1',{ignoreVary:true})).length,1);
            is('search',(await c.matchAll('/p',{ignoreVary:true})).length,0);
            is('ignoreSearch',(await c.matchAll('/p?z',{ignoreVary:true,ignoreSearch:true})).length,1);
            const post=new Request('/p?q=1',{method:'POST',body:'x'});
            is('method',await c.match(post),undefined);
            is('ignoreMethod',(await c.keys(post,{ignoreVary:true,ignoreMethod:true})).length,1);
            await c.put(like,new Response('b'));
            is('replaced',await(await c.match('/p?q=1')).text(),'b');
            await fails('post','TypeError',c.put(post,new Response('')));
            await fails('scheme','TypeError',c.put('data:,x',new Response('')));
            await fails('star','TypeError',c.put('/s',new Response('',{headers:{vary:'a, *'}})));
            await fails('part','TypeError',c.put('/s',new Response('',{status:206})));
            await fails('response','TypeError',c.put('/s',{}));
            await fails('brand','TypeError',Cache.prototype.match.call({},'/s'));
            await fails('brand 2','TypeError',CacheStorage.prototype.keys.call(c));
            await c.put('/s',new Response(new ReadableStream({start(s){s.enqueue(new Uint8Array([104,105]));s.close()}})));
            await c.put('/n',new Response(null,{status:204,headers:{vary:'not a name'}}));
            await c.put('/b',new Response(new Blob(['blob'],{type:'text/y'})));
            is('stream',await(await c.match('/s')).text(),'hi');
            is('null',[(await c.match('/n')).status,(await c.match('/n')).body],[204,null]);
            is('blob',(await(await c.match('/b')).blob()).type,'text/y');
            is('all',(await c.matchAll()).length,4);",
        );
    })
}

#[test]
fn caches_have_room_for_so_much_and_are_not_for_insecure_pages() {
    big_stack(|| {
        let (mut v, m) = setup("<body>");
        check_caches(
            &mut v,
            r"
            const c=await caches.open('big'),part=new Uint8Array(12<<20);
            await c.put('/1',new Response(part));
            await c.put('/2',new Response(part));
            await fails('full','QuotaExceededError',c.put('/3',new Response(part)));
            is('kept',(await c.keys()).length,2);
            await c.delete('/1');
            await c.put('/3',new Response(part));
            await caches.delete('big');
            // The entries of a deleted cache are free once, whatever its holder does then.
            await c.delete('/2');await c.delete('/3');
            const d=await caches.open('next');
            await d.put('/1',new Response(part));
            await d.put('/2',new Response(part));
            await fails('full again','QuotaExceededError',d.put('/3',new Response(part)));",
        );
        let url = "http://untrusted.test/";
        let html = b"<script>console.log(typeof caches,typeof Cache,'caches' in window)</script>";
        m.respond(url, 200, &[("Content-Type", "text/html")], html);
        v.load_url(url);
        assert_eq!(wait(&mut v, 1), ["undefined undefined false"]);
    })
}

#[test]
fn performance_entries_answer_through_accessors_of_their_interfaces() {
    big_stack(|| {
        let (mut v, m) = setup("<body>");
        m.respond("https://a.test/one", 200, &[], b"one");
        check_caches(
            &mut v,
            r"
            const get=(C,k,o)=>Object.getOwnPropertyDescriptor(C.prototype,k).get.call(o);
            await (await fetch('/one')).text();
            const [r]=performance.getEntriesByName(a+'one'),[n]=performance.getEntriesByType('navigation');
            const mark=performance.mark('m',{startTime:5,detail:{x:1}}),own=new PerformanceMark('o',{startTime:7});
            is('own',[r,n,mark,own].map(e=>Object.getOwnPropertyNames(e).length),[0,0,0,0]);
            is('entry',[get(PerformanceEntry,'name',r),get(PerformanceEntry,'entryType',r)],[a+'one','resource']);
            is('times',[get(PerformanceEntry,'startTime',mark),get(PerformanceEntry,'startTime',own)],[5,7]);
            is('detail',get(PerformanceMark,'detail',mark),{x:1});
            is('type',[get(PerformanceResourceTiming,'initiatorType',r),get(PerformanceNavigationTiming,'type',n)],['fetch','navigate']);
            is('duration',n.duration,n.loadEventEnd);
            is('json',Object.keys(mark.toJSON()),['name','entryType','startTime','duration','detail']);
            is('json 2',n.toJSON().domInteractive,n.domInteractive);
            await fails('brand','TypeError',(async()=>get(PerformanceEntry,'name',{}))());
            // What a page puts in their place is not asked.
            Object.defineProperty(PerformanceEntry.prototype,'entryType',{get(){bad.push('asked');return 'x'}});
            is('marks',performance.getEntriesByType('mark').length,1);",
        );
    })
}

#[test]
fn a_worker_draws_with_a_font_it_loaded() {
    big_stack(|| {
        let (mut v, mock) = font_page("<!doctype html>");
        let small = include_bytes!("../../lode-text/fonts/SbixTest.ttf");
        mock.respond("https://a.test/dir/small.ttf", 200, &[], small);
        let js = ("Content-Type", "text/javascript");
        mock.respond("https://a.test/dir/w.js", 200, &[js], br#"(async () => {
            const g = new OffscreenCanvas(100, 50).getContext("2d");
            const width = () => (g.font = "20px Sample", g.measureText("iiiiiiiiii").width);
            const before = width(), f = new FontFace("Sample", "url(article.ttf)");
            f.load();
            const loading = f.status, after = width();
            self.fonts.add(f);
            await self.fonts.ready;
            postMessage([loading, before === after, f.status, width() !== before, fonts.size, fonts.check("20px Sample")].join());
            fonts.delete(f);
            await 0;
            setTimeout(async () => {
                const gone = width() === before;
                const bytes = await (await fetch("binary.ttf")).arrayBuffer();
                const own = await new FontFace("Own", bytes).load();
                let text = "";
                const small = await (await fetch("small.ttf")).arrayBuffer();
                for (const byte of new Uint8Array(small)) text += String.fromCharCode(byte);
                const inline = await new FontFace("Inline", `url(data:font/ttf;base64,${btoa(text)})`).load();
                const foreign = await new FontFace("No", "url(https://b.test/a.ttf)").load().catch(e => e.name);
                const next = await new FontFace("Next", "url(missing.ttf), url(https://b.test/b.ttf)").load();
                postMessage([gone, own.status, inline.status, foreign, next.status, typeof document].join());
            }, 0);
        })().catch(e => postMessage(String(e)))"#);
        assert!(v.evaluate_script(
            "const w = new Worker('w.js'); w.onmessage = e => console.log(e.data); w.onerror = e => console.log(e.message)"
        ));
        assert_eq!(
            wait(&mut v, 2),
            [
                "loading,true,loaded,true,1,true",
                "true,loaded,loaded,NetworkError,loaded,undefined"
            ]
        );
        let calls = mock.calls();
        let font = |url: &str| calls.iter().find(|r| r.url.as_str() == url).unwrap();
        let article = font("https://a.test/dir/article.ttf");
        assert_eq!(article.destination, Destination::Font);
        assert_eq!(font("https://b.test/a.ttf").mode, RequestMode::Cors);
    });
}

#[test]
fn a_workers_font_is_under_the_pages_font_src() {
    big_stack(|| {
        let (mut v, mock) =
            font_page(r#"<meta http-equiv="Content-Security-Policy" content="font-src 'self'">"#);
        let js = ("Content-Type", "text/javascript");
        mock.respond(
            "https://a.test/dir/w.js",
            200,
            &[js],
            br#"Promise.all(["article.ttf", "https://b.test/b.ttf", "data:,x"].map(u =>
                new FontFace("F", `url(${u})`).load().then(f => f.status, e => e.name)))
                .then(a => postMessage(a.join()))"#,
        );
        assert!(v.evaluate_script(
            "const w = new Worker('w.js'); w.onmessage = e => console.log(e.data)"
        ));
        let mut lines = vec![];
        while lines.is_empty() {
            lines = wait(&mut v, 1);
            lines.retain(|l| !l.contains("font-src"));
        }
        assert_eq!(lines, ["loaded,NetworkError,NetworkError"]);
        assert!(!mock.calls().iter().any(|r| r.url.path() == "/b.ttf"));
    });
}
