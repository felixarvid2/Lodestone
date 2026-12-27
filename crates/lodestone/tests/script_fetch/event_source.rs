use super::*;

const MIME: (&str, &str) = ("Content-Type", "Text/Event-Stream; charset=utf-8");
const STREAM: &str = "https://a.test/stream";

#[test]
fn redirected_stream_dispatches_named_messages_and_close_discards_the_suffix() {
    big_stack(|| {
        let (mut v, mock) = setup("<base href='/'>");
        mock.respond(STREAM, 302, &[("Location", API)], b"never")
            .respond(API, 200, &[MIME, ORIGIN], b"\xef\xbb\xbf:ignore\r\nid: 42\revent: news\ndata: hello\ndata: world\r\n\r\ndata\n\ndata: stale\n\n");
        assert!(v.evaluate_script(
            r#"
            const s = new EventSource("stream#part");
            console.log(s.url,s.withCredentials,s.readyState,s.CONNECTING,s instanceof EventTarget);
            s.onopen=e=>console.log(e.type,e.target===s,s.readyState===s.OPEN);
            s.addEventListener("news", e=>console.log(e instanceof MessageEvent,e instanceof Event,
                e.type,JSON.stringify(e.data),e.lastEventId,e.origin,e.source,e.ports.length));
            s.onmessage=function(e){
                console.log(e.type,e.data.length,e.lastEventId,this===s);
                s.close();s.close();console.log(s.readyState===EventSource.CLOSED);
            };
            s.onerror=()=>console.log("unexpected error");
        "#
        ));
        assert_eq!(
            wait(&mut v, 5),
            [
                "https://a.test/stream#part false 0 0 true",
                "open true true",
                r#"true true news "hello\nworld" 42 https://b.test null 0"#,
                "message 0 42 true",
                "true"
            ]
        );
        v.pump(Instant::now() + Duration::from_secs(90));
        assert!(messages(&mut v).is_empty());
        let calls = mock.calls();
        assert_eq!(calls.len(), 3);
        for req in &calls[1..] {
            assert_eq!(req.method, Method::Get);
            assert_eq!(req.mode, RequestMode::Cors);
            assert_eq!(req.credentials, CredentialsMode::SameOrigin);
            assert_eq!(req.destination, Destination::Connect);
            assert_eq!(req.cache_mode, lode_net::CacheMode::NoStore);
            assert_eq!(header(req, "Accept"), Some("text/event-stream"));
            assert!(req.url.fragment().is_none());
        }
    });
}

fn assert_closed(v: &mut View, url: &str, credentials: bool) {
    assert!(v.evaluate_script(&format!(
        r#"
        (()=>{{
            const s = new EventSource('{url}', {{withCredentials:{credentials}}});
            s.onopen = s.onmessage = ()=>console.log("exposed");
            s.onerror = e=>console.log(e.type,s.readyState);
        }})();
    "#
    )));
    assert_eq!(wait(v, 1), ["error 2"], "{url}");
}

#[test]
fn security_failures_are_terminal_including_redirect_and_credential_checks() {
    big_stack(|| {
        let (mut v, mock) =
            setup("<meta http-equiv=content-security-policy content=\"connect-src 'self'\">");
        mock.respond(STREAM, 302, &[("Location", API)], b"")
            .respond(API, 200, &[MIME, ORIGIN], b"data: secret\n\n");
        assert_closed(&mut v, API, false);
        assert_closed(&mut v, STREAM, false);
        assert_eq!(mock.calls().len(), 2);

        let policy = Arc::new(DenyRedirect::default());
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[("Content-Type", "text/html")],
            b"<!doctype html>",
        )
        .respond(STREAM, 302, &[("Location", API)], b"");
        let mut v = view(mock.clone(), Some(policy));
        assert_closed(&mut v, STREAM, false);
        assert_eq!(mock.calls().len(), 2);

        let (mut v, mock) = setup("<!doctype html>");
        assert_closed(&mut v, "http://b.test/data", false);
        assert_eq!(mock.calls().len(), 1);
        mock.respond(API, 200, &[MIME], b"data: not cors\n\n");
        assert_closed(&mut v, API, false);
        mock.respond(API, 200, &[MIME, ORIGIN], b"data: no credentials\n\n");
        assert_closed(&mut v, API, true);
        mock.respond(
            API,
            200,
            &[
                MIME,
                ("Access-Control-Allow-Origin", "*"),
                ("Access-Control-Allow-Credentials", "true"),
            ],
            b"data: wildcard\n\n",
        );
        assert_closed(&mut v, API, true);
        mock.respond(
            API,
            200,
            &[MIME, ORIGIN, ("Access-Control-Allow-Credentials", "true")],
            b"data: ok\n\n",
        );
        assert_eq!(
            run(
                &mut v,
                r#"
            const good = new EventSource("https://b.test/api",{withCredentials:true});
            good.onmessage=e=>{console.log(good.withCredentials,e.data);good.close()};
        "#
            ),
            ["true ok"]
        );
        assert_eq!(
            mock.calls().last().unwrap().credentials,
            CredentialsMode::Include
        );
    });
}

#[test]
fn invalid_mime_status_and_urls_and_per_page_quota() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        for (status, ty) in [
            (200, "text/plain"),
            (200, "text/event-stream-x"),
            (204, MIME.1),
            (503, MIME.1),
        ] {
            mock.respond(STREAM, status, &[("Content-Type", ty)], b"data: wrong\n\n");
            assert_closed(&mut v, STREAM, false);
        }
        let lines = run(
            &mut v,
            r#"
            for (const url of ["https://[","file:///tmp/no","https://user:pass@a.test/"]) {
                try {new EventSource(url)} catch(e) {console.log(e.name)}
            }
            const a = new EventSource('/stream'), b = new EventSource('/stream');
            try { new EventSource('/third') } catch(e) { console.log(e.name) }
            a.close(); b.close();
            const c = new EventSource('/stream'); c.close(); console.log(c.readyState);
        "#,
        );
        assert_eq!(
            lines,
            [
                "SyntaxError",
                "SyntaxError",
                "SyntaxError",
                "QuotaExceededError",
                "2"
            ]
        );
        assert!(mock.calls().iter().all(|r| r.url.path() != "/third"));
    });
}

#[test]
fn close_stop_and_teardown_cancel_workers_and_discard_late_work() {
    big_stack(|| {
        for action in ["close", "stop", "leave"] {
            let fetcher = Arc::new(Blocked::default());
            let mut v = view(fetcher.clone(), None);
            assert!(v.evaluate_script(
                r#"
                const s = new EventSource('/blocked');
                s.onopen = s.onmessage = ()=>console.log("stale");
                s.onerror = ()=>console.log("error",s.readyState);
            "#
            ));
            wait_flag(&fetcher.entered);
            match action {
                "close" => assert!(v.evaluate_script("s.close()")),
                "stop" => v.stop(),
                _ => {
                    v.load_url("https://a.test/next");
                }
            }
            wait_flag(&fetcher.cancelled);
            if action == "stop" {
                assert_eq!(wait(&mut v, 1), ["error 2"]);
            }
            v.pump(Instant::now() + Duration::from_secs(90));
            assert!(messages(&mut v).is_empty());
        }
    });
}

fn at(v: &mut View, now: Instant, count: usize) -> (Vec<String>, Option<Instant>) {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut lines = messages(v);
    loop {
        assert!(Instant::now() < deadline, "missing events: {lines:?}");
        let result = v.pump(now);
        lines.extend(messages(v));
        if lines.len() >= count {
            return (lines, result.next_wakeup);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn retry_uses_the_view_clock_preserves_only_committed_ids_and_stops_during_backoff() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        mock.respond(
            STREAM,
            200,
            &[MIME],
            b"retry: 1\nid: 14\n\ndata: incomplete\nid: 15\n",
        );
        assert!(v.evaluate_script(
            r#"
            const s=new EventSource('/stream');
            s.onopen=()=>console.log("open");
            s.onerror=()=>console.log("error",s.readyState);
            s.onmessage=()=>console.log("unexpected");
        "#
        ));
        let now = Instant::now();
        let (lines, due) = at(&mut v, now, 2);
        assert_eq!(lines, ["open", "error 0"]);
        let next = now + Duration::from_millis(250);
        assert_eq!(due, Some(next));
        v.pump(next - Duration::from_millis(1));
        assert_eq!(mock.calls().len(), 2);
        mock.fail(STREAM, FetchError::Network("offline".into()));
        let (lines, due) = at(&mut v, next, 1);
        assert_eq!(lines, ["error 0"]);
        assert_eq!(due, Some(next + Duration::from_millis(500)));
        assert_eq!(mock.calls().len(), 3);
        assert_eq!(header(&mock.calls()[2], "Last-Event-ID"), Some("14"));
        v.stop();
        assert_eq!(at(&mut v, next, 1).0, ["error 2"]);
        v.pump(next + Duration::from_secs(120));
        assert_eq!(mock.calls().len(), 3);
    });
}

#[test]
fn reconnect_reenters_header_guards_and_cross_origin_preflight() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        mock.respond(
            API,
            200,
            &[MIME, ORIGIN],
            b"id: 9\nretry: 250\n\ndata: ok\n\n",
        );
        assert!(v.evaluate_script(
            r#"
            const s=new EventSource("https://b.test/api");
            s.onmessage=e=>console.log(e.data,e.lastEventId);
            s.onerror=()=>console.log("error",s.readyState);
        "#
        ));
        let now = Instant::now();
        assert_eq!(at(&mut v, now, 2).0, ["ok 9", "error 0"]);
        assert_eq!(at(&mut v, now + Duration::from_secs(1), 1).0, ["error 2"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[2].method, Method::Options);
        assert_eq!(
            header(&calls[2], "Access-Control-Request-Headers"),
            Some("last-event-id")
        );
        assert_eq!(calls[2].credentials, CredentialsMode::Omit);

        mock.respond(
            STREAM,
            200,
            &[MIME],
            b"id: blocked\x01value\n\nretry: 250\n",
        );
        assert!(v.evaluate_script(
            r#"
            const second = new EventSource("/stream");
            second.onerror=()=>console.log("error",second.readyState);
        "#
        ));
        assert_eq!(at(&mut v, now + Duration::from_secs(2), 1).0, ["error 0"]);
        assert_eq!(at(&mut v, now + Duration::from_secs(3), 1).0, ["error 2"]);
        assert_eq!(mock.calls().len(), 4);
    });
}

#[test]
fn original_event_and_collection_operations_and_distinct_handler_slots() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        mock.respond(STREAM, 200, &[MIME], b"data: delivered\n\n");
        assert!(v.evaluate_script(r#"
            const listen = Function.call.bind(EventTarget.prototype.addEventListener);
            const fail=()=>{throw new Error("changed builtin")};
            Map.prototype.get=Map.prototype.set=Map.prototype.delete=fail;
            WeakMap.prototype.get=WeakMap.prototype.set=fail;
            EventTarget.prototype.dispatchEvent=EventTarget.prototype.addEventListener=fail;
            Object.defineProperty=Object.setPrototypeOf=Object.freeze=fail;
            window.Event=window.EventTarget=window.Map=window.WeakMap=fail;
            const source = new EventSource('/stream');
            const M = MessageEvent;
            window.MessageEvent = window.EventSource = fail;
            source.onopen = ()=>console.log("open");
            source.onmessage = ()=>console.log("replaced");
            const twice=function(e){ console.log(e instanceof M,e.data,this===source);source.close() };
            listen(source,"message",twice);
            source.onmessage = twice;
            __lodeDeliverEventSource();
        "#));
        assert_eq!(
            wait(&mut v, 3),
            ["open", "true delivered true", "true delivered true"]
        );
    });
}

#[test]
fn response_limits_and_opaque_documents_cannot_leak_messages() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        mock.respond(
            STREAM,
            200,
            &[MIME, ("Content-Length", "16777217")],
            b"data: too large\n\n",
        );
        assert_closed(&mut v, STREAM, false);
        for body in [
            format!("event:{}\ndata: hidden\n\n", "X".repeat(257)),
            format!("data: {}\n\n", "x".repeat(16384)),
            format!("id: {}\ndata: hidden\n\n", "x".repeat(4097)),
            format!("{}\n", format!("data: {}\n", "x".repeat(8192)).repeat(8)),
        ] {
            mock.respond(STREAM, 200, &[MIME], body.as_bytes());
            assert!(v.evaluate_script(
                r#"
                (()=>{
                    const s=new EventSource('/stream');
                    s.onopen=()=>console.log("open");
                    s.onmessage=()=>console.log("exposed");
                    s.onerror=()=>console.log("error",s.readyState);
                })();
            "#
            ));
            assert_eq!(wait(&mut v, 2), ["open", "error 2"]);
        }
        let count = mock.calls().len();
        v.load_html("<!doctype html>", Url::parse(PAGE).unwrap());
        assert_closed(&mut v, STREAM, false);
        assert_eq!(mock.calls().len(), count);
    });
}

#[test]
fn event_tasks_allow_due_timers_and_microtasks_to_close_a_busy_source() {
    big_stack(|| {
        let (mut v, mock) = setup("<!doctype html>");
        mock.respond(STREAM, 200, &[MIME], &b"data: more\n\n".repeat(100));
        assert!(v.evaluate_script(
            r#"
            const source = new EventSource('/stream');
            source.onopen = () => {
                console.log("open");
                queueMicrotask(()=>console.log("microtask"));
            };
            let n=0;
            source.onmessage=()=>{
                if (++n===1) setTimeout(()=>{source.close(); console.log("timer",n)},0);
            };
        "#
        ));
        assert_eq!(wait(&mut v, 3), ["open", "microtask", "timer 1"]);
        v.pump(Instant::now() + Duration::from_secs(10));
        assert!(messages(&mut v).is_empty());
    });
}

#[test]
fn source_handler_replacement_follows_the_assigning_scripts_error_policy() {
    big_stack(|| {
        let mock = Arc::new(MockFetcher::new());
        mock.respond(
            PAGE,
            200,
            &[("Content-Type", "text/html")],
            br#"
          <script>
            const s=new EventSource("/stream");
            s.close();
            s.onmessage=()=>{};
            window.onerror=(msg,url,line,col,error)=>{
                console.log(msg,url==="",line,col,error===null);
                return true;
            };
          </script>
          <script src="https://b.test/other.js"></script>
          <script>
            s.dispatchEvent(new MessageEvent("message"));
            console.log("done");
          </script>
        "#,
        )
        .respond(STREAM, 204, &[], b"")
        .respond(
            "https://b.test/other.js",
            200,
            &[("Content-Type", "text/javascript")],
            br#"s.onmessage=()=>{throw Error("private")}"#,
        );
        let mut v = view(mock, None);
        assert_eq!(wait(&mut v, 2), ["Script error. true 0 0 true", "done"]);
    })
}

#[test]
fn a_worker_reads_a_stream_through_its_page() {
    big_stack(|| {
        let (mut v, mock) = setup("<base href='/'>");
        mock.respond(
            STREAM,
            200,
            &[MIME],
            b"id: 7\nevent: news\ndata: a\ndata: b\n\n",
        )
        .respond(
            "https://a.test/w.js",
            200,
            &[("Content-Type", "text/javascript")],
            br#"const s = new EventSource("stream", {withCredentials: true});
                    s.onopen = () => postMessage([s.url, s.readyState, s.withCredentials].join());
                    s.addEventListener("news", e => {
                        postMessage([e.data, e.lastEventId, e.origin].join());
                        s.close();
                        const bad = new EventSource("w.js");
                        bad.onerror = () => postMessage("error " + bad.readyState);
                    })"#,
        );
        assert!(v.evaluate_script(
            "const w = new Worker('/w.js'); w.onmessage = e => console.log(e.data); w.onerror = e => console.log(e.message)"
        ));
        assert_eq!(
            wait(&mut v, 3),
            [
                "https://a.test/stream,1,true",
                "a\nb,7,https://a.test",
                "error 2"
            ]
        );
        let calls = mock.calls();
        let stream = calls.iter().find(|r| r.url.as_str() == STREAM).unwrap();
        assert_eq!(stream.credentials, CredentialsMode::Include);
        assert_eq!(stream.destination, Destination::Connect);
    });
}
