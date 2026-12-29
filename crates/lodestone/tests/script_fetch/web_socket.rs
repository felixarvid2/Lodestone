//! `WebSocket` in a real page, over a transport that the test plays the server of.
use lode_net::websocket::{Socket, SocketEvent, SocketMessage, SocketSink};

use super::*;

/// What the page did with one connection, and where its events go.
#[derive(Default)]
struct Log {
    sent: Vec<SocketMessage>,
    closed: Vec<Option<(u16, String)>>,
    taken: usize,
    dropped: bool,
}

struct Link {
    req: FetchRequest,
    protocols: Vec<String>,
    log: Arc<Mutex<Log>>,
    sink: SocketSink,
}

struct End(Arc<Mutex<Log>>);

impl Socket for End {
    fn send(&self, message: SocketMessage) {
        self.0.lock().unwrap().sent.push(message);
    }
    fn close(&self, code: Option<(u16, String)>) {
        self.0.lock().unwrap().closed.push(code);
    }
    fn taken(&self, cost: usize) {
        self.0.lock().unwrap().taken += cost;
    }
}

impl Drop for End {
    fn drop(&mut self) {
        self.0.lock().unwrap().dropped = true;
    }
}

struct Net {
    pages: MockFetcher,
    links: Mutex<Vec<Arc<Link>>>,
}

impl Net {
    fn link(&self, i: usize) -> Arc<Link> {
        self.links.lock().unwrap()[i].clone()
    }
    fn count(&self) -> usize {
        self.links.lock().unwrap().len()
    }
}

impl Fetcher for Net {
    fn fetch(&self, req: &FetchRequest, cancel: &CancelToken) -> Result<FetchResponse, FetchError> {
        self.pages.fetch(req, cancel)
    }
    fn open_socket(
        &self,
        req: &FetchRequest,
        protocols: &[String],
        sink: SocketSink,
    ) -> Option<Box<dyn Socket>> {
        let log = Arc::new(Mutex::new(Log::default()));
        self.links.lock().unwrap().push(Arc::new(Link {
            req: req.clone(),
            protocols: protocols.to_vec(),
            log: log.clone(),
            sink,
        }));
        Some(Box::new(End(log)))
    }
}

impl Link {
    fn event(&self, event: SocketEvent) {
        (self.sink)(event);
    }
    fn open(&self, protocol: &str) {
        self.event(SocketEvent::Opened {
            protocol: protocol.into(),
            cookies: vec!["secret=1".into()],
        });
    }
    fn text(&self, text: &str) {
        self.event(SocketEvent::Message(SocketMessage::Text(text.into())));
    }
    fn close(&self, code: u16, reason: &str, clean: bool) {
        self.event(SocketEvent::Closed {
            code,
            reason: reason.into(),
            clean,
        });
    }
}

fn page(url: &str, html: &str, policy: Option<Arc<dyn ResourcePolicy>>) -> (View, Arc<Net>) {
    let net = Arc::new(Net {
        pages: MockFetcher::new(),
        links: Mutex::default(),
    });
    let html = html.as_bytes();
    (net.pages).respond(url, 200, &[("Content-Type", "text/html")], html);
    let mut v = view(net.clone(), policy);
    if url != PAGE {
        v.load_url(url);
    }
    let _ = v.drain_events();
    (v, net)
}

/// Pumps until the page has had time for everything that waits.
fn quiet(v: &mut View) -> Vec<String> {
    for _ in 0..20 {
        v.pump(Instant::now());
        std::thread::sleep(Duration::from_millis(1));
    }
    messages(v)
}

/// Logs every event of `s`.
const WATCH: &str = r#"
    const watch = s => {
        for (const t of ["open", "message", "error", "close"])
            s.addEventListener(t, e => console.log(t, s.readyState, e.target === s,
                t === "message" ? `${e instanceof MessageEvent} ${e.origin} ${e.data}` :
                t === "close" ? `${e instanceof CloseEvent} ${e.code} ${e.reason} ${e.wasClean}` : ""));
        return s;
    };
"#;

#[test]
fn a_socket_goes_through_its_states_and_carries_messages() {
    big_stack(|| {
        let (mut v, net) = page(PAGE, "<!doctype html>", None);
        assert!(v.evaluate_script(WATCH));
        let lines = run(
            &mut v,
            r#"
            const s = watch(new WebSocket("wss://b.test/chat?a=1", ["v1", "v2"]));
            const first = [s.url, s.readyState, s.protocol, s.extensions, s.binaryType,
                s.bufferedAmount, s instanceof EventTarget, WebSocket.CLOSING, s.CLOSED,
                Object.prototype.toString.call(s), WebSocket.length].join();
            try { s.send("early") } catch (e) { console.log(first, e.name) }
        "#,
        );
        assert_eq!(
            lines,
            ["wss://b.test/chat?a=1,0,,,blob,0,true,2,3,[object WebSocket],1 InvalidStateError"]
        );
        let link = net.link(0);
        assert_eq!(link.req.url.as_str(), "https://b.test/chat?a=1");
        assert_eq!(link.req.mode, RequestMode::WebSocket);
        assert_eq!(link.req.destination, Destination::Connect);
        assert_eq!(link.req.credentials, CredentialsMode::Include);
        let initiator = link.req.initiator.as_ref().unwrap();
        assert_eq!(initiator.ascii_serialization(), "https://a.test");
        assert_eq!(link.req.top_level_url.as_ref().unwrap().as_str(), PAGE);
        assert_eq!(link.protocols, ["v1", "v2"]);
        link.open("v2");
        link.text("hej å");
        assert_eq!(
            wait(&mut v, 2),
            ["open 1 true ", "message 1 true true wss://b.test hej å"]
        );
        assert_eq!(link.log.lock().unwrap().taken, 6 + 64);

        assert_eq!(
            run(
                &mut v,
                r#"
                s.send("å\ud800");
                s.send(new Uint8Array([1, 2, 3, 4]).subarray(1, 3));
                s.send(new Uint8Array([5]).buffer);
                s.send(new Blob(["bl", "ob"]));
                s.send(12);
                console.log(s.protocol, s.bufferedAmount);
            "#
            ),
            ["v2 14"]
        );
        let binary = |b: &[u8]| SocketMessage::Binary(b.to_vec());
        assert_eq!(
            link.log.lock().unwrap().sent,
            [
                SocketMessage::Text("å\u{fffd}".into()),
                binary(&[2, 3]),
                binary(&[5]),
                binary(b"blob"),
                SocketMessage::Text("12".into()),
            ]
        );
        for n in [5, 2, 1, 4] {
            link.event(SocketEvent::Sent(n));
        }
        link.event(SocketEvent::Message(binary(b"\x00\xff")));
        assert_eq!(
            wait(&mut v, 1),
            ["message 1 true true wss://b.test [object Blob]"]
        );
        assert!(v.evaluate_script(
            "s.binaryType = 'arraybuffer'; s.binaryType = 'other'; \
             s.onmessage = e => console.log(s.bufferedAmount, new Uint8Array(e.data).join())"
        ));
        link.event(SocketEvent::Message(binary(b"\x00\xff")));
        assert_eq!(
            wait(&mut v, 2),
            [
                "message 1 true true wss://b.test [object ArrayBuffer]",
                "2 0,255"
            ]
        );

        // The page closes: what arrives after that is dropped.
        assert_eq!(
            run(
                &mut v,
                "s.close(3001, 'done'); s.close(); s.send('late'); \
                 console.log(s.readyState, s.bufferedAmount)"
            ),
            ["2 6"]
        );
        link.text("late");
        link.close(3001, "done", true);
        assert_eq!(wait(&mut v, 1), ["close 3 true true 3001 done true"]);
        link.text("after the end");
        assert!(quiet(&mut v).is_empty());
        let log = link.log.lock().unwrap();
        assert_eq!(log.closed, [Some((3001, "done".into()))]);
        assert_eq!(log.sent.len(), 5);
        assert!(log.dropped);
    });
}

#[test]
fn arguments_are_checked_as_in_the_standard() {
    big_stack(|| {
        let (mut v, net) = page(PAGE, "<base href=/base/><p>x", None);
        assert!(v.evaluate_script(
            r#"
            const name = f => { try { return f().url ?? "ok" } catch (e) { return e.name } };
            const make = (...a) => name(() => new WebSocket(...a));
        "#
        ));
        for (script, want) in [
            ("make()", "TypeError"),
            ("make('ftp://b.test/')", "SyntaxError"),
            ("make('wss://b.test/#x')", "SyntaxError"),
            ("make('wss://')", "SyntaxError"),
            ("make('wss://b.test/', 'a b')", "SyntaxError"),
            ("make('wss://b.test/', ['a', 'a'])", "SyntaxError"),
            ("make('wss://b.test/', ['a,b'])", "SyntaxError"),
            ("make('wss://b.test/', [''])", "SyntaxError"),
            ("make('live')", "wss://a.test/base/live"),
            ("make('https://b.test/x')", "wss://b.test/x"),
            ("make('http://localhost/x')", "ws://localhost/x"),
            ("make('wss://b.test/', [])", "wss://b.test/"),
            ("name(() => WebSocket('wss://b.test/'))", "TypeError"),
            ("name(() => WebSocket.prototype.url)", "TypeError"),
        ] {
            assert_eq!(
                run(&mut v, &format!("console.log({script})")),
                [want],
                "{script}"
            );
        }
        assert_eq!(net.count(), 4);
        let open = "const t = new WebSocket('wss://b.test/'); t.onopen = () => console.log('open')";
        assert!(v.evaluate_script(open));
        net.link(4).open("");
        assert_eq!(wait(&mut v, 1), ["open"]);
        for (script, want) in [
            ("t.close(999)", "InvalidAccessError"),
            ("t.close(1001)", "InvalidAccessError"),
            ("t.close(5000)", "InvalidAccessError"),
            ("t.close(1000, 'å'.repeat(62))", "SyntaxError"),
            ("t.close.call({})", "TypeError"),
            ("t.send()", "TypeError"),
            ("t.send(Symbol())", "TypeError"),
        ] {
            let line = format!("console.log(name(() => {script}), t.readyState)");
            assert_eq!(run(&mut v, &line), [format!("{want} 1")], "{script}");
        }
        assert!(net.link(4).log.lock().unwrap().closed.is_empty());
        assert_eq!(
            run(
                &mut v,
                "t.close(undefined, 'why'); console.log(t.readyState)"
            ),
            ["2"]
        );
        let closed = net.link(4).log.lock().unwrap().closed.clone();
        assert_eq!(closed, [Some((1000, "why".into()))]);
    });
}

/// Refuses every WebSocket and records its URL.
#[derive(Default)]
struct NoSockets(Mutex<Vec<String>>);
impl ResourcePolicy for NoSockets {
    fn resource_request(&self, r: &ResourceRequest) -> ResourceDecision {
        if r.mode == RequestMode::WebSocket {
            self.0.lock().unwrap().push(r.url.to_string());
            return ResourceDecision::Block;
        }
        ResourceDecision::Allow
    }
}

#[test]
fn a_refused_connection_looks_like_a_failed_one() {
    big_stack(|| {
        let failed = ["error 3 true ", "close 3 true true 1006  false"];
        let open = |url: &str| format!("console.log(watch(new WebSocket('{url}')).readyState)");
        let csp = "<meta http-equiv=content-security-policy content=\"connect-src wss://b.test\">";
        let (mut v, net) = page(PAGE, csp, None);
        assert!(v.evaluate_script(WATCH));
        for url in [
            "wss://c.test/",        // the page's policy
            "ws://b.test/",         // mixed content
            "wss://b.test:25/",     // a mail server
            "wss://user:a@b.test/", // credentials
        ] {
            assert!(v.evaluate_script(&open(url)));
            assert_eq!(wait(&mut v, 3), [&["0"][..], &failed].concat(), "{url}");
        }
        assert_eq!(net.count(), 0);
        assert!(v.evaluate_script(&open("wss://b.test/")));
        net.link(0).event(SocketEvent::failed());
        assert_eq!(wait(&mut v, 3), [&["0"][..], &failed].concat());

        let policy = Arc::new(NoSockets::default());
        let (mut v, net) = page(PAGE, "<p>x", Some(policy.clone()));
        assert!(v.evaluate_script(WATCH));
        assert!(v.evaluate_script(&open("wss://b.test/x")));
        assert_eq!(wait(&mut v, 3), [&["0"][..], &failed].concat());
        assert_eq!(net.count(), 0);
        assert_eq!(*policy.0.lock().unwrap(), ["wss://b.test/x"]);

        // A transport without WebSockets.
        let (mut v, _) = setup("<p>x");
        assert!(v.evaluate_script(WATCH));
        assert!(v.evaluate_script(&open("wss://b.test/")));
        assert_eq!(wait(&mut v, 3), [&["0"][..], &failed].concat());
    });
}

#[test]
fn connections_and_unsent_bytes_have_limits() {
    big_stack(|| {
        let (mut v, net) = page(PAGE, "<p>x", None);
        // 32 at a time; one that ends gives its place to another.
        assert_eq!(
            run(
                &mut v,
                r#"
                let ended = 0;
                const add = () => {
                    const s = new WebSocket("wss://b.test/");
                    s.onclose = () => { ended++ };
                    return s;
                };
                const list = Array.from({length: 40}, add);
                setTimeout(() => console.log(ended), 30);
            "#
            ),
            ["8"]
        );
        assert_eq!(net.count(), 32);
        net.link(0).close(1000, "", true);
        assert!(quiet(&mut v).is_empty());
        assert_eq!(run(&mut v, "add(); console.log(ended)"), ["9"]);
        assert_eq!(net.count(), 33);

        // Over 16 MiB on the way out ends the connection.
        net.link(1).open("");
        assert!(quiet(&mut v).is_empty());
        let send = "list[1].onerror = () => console.log('error', list[1].bufferedAmount >> 20); \
                    const mib = new ArrayBuffer(1 << 20); \
                    for (let i = 0; i < 17; i++) list[1].send(mib); console.log(list[1].readyState)";
        assert!(v.evaluate_script(send));
        assert_eq!(wait(&mut v, 2), ["1", "error 17"]);
        let link = net.link(1);
        assert_eq!(link.log.lock().unwrap().sent.len(), 15);
        assert!(link.log.lock().unwrap().dropped);
    });
}

#[test]
fn a_page_that_is_left_closes_its_connections() {
    big_stack(|| {
        let (mut v, net) = page(
            PAGE,
            "<script>new WebSocket('wss://b.test/')</script>",
            None,
        );
        assert_eq!(net.count(), 1);
        assert!(!net.link(0).log.lock().unwrap().dropped);
        let next = "https://a.test/next";
        (net.pages).respond(next, 200, &[("Content-Type", "text/html")], b"<p>next");
        v.load_url(next);
        assert!(net.link(0).log.lock().unwrap().dropped);
        assert_eq!(v.url().unwrap().as_str(), next);
    });
}

#[test]
fn a_worker_has_sockets_of_its_own() {
    big_stack(|| {
        let (mut v, net) = page(PAGE, "<!doctype html>", None);
        let lines = run(
            &mut v,
            r#"
            const code = `const s = new WebSocket("wss://b.test/chat", "v1"), left = new WebSocket("wss://c.test/");
                s.binaryType = "arraybuffer";
                for (const t of ["open", "message", "error", "close"])
                    s.addEventListener(t, e => postMessage([t, s.readyState, s.protocol, t === "message" ? e.origin + " " +
                        (typeof e.data === "string" ? e.data : e.data.byteLength) : e.code ?? "", s.bufferedAmount].join()));
                onmessage = e => { s.send(e.data); s.close(4000, "done") };
                postMessage("made " + s.url + s.readyState);`;
            var w = new Worker(URL.createObjectURL(new Blob([code], {type: "text/javascript"})));
            w.onmessage = e => console.log(e.data);
            w.onerror = e => console.log(e.message);
        "#,
        );
        assert_eq!(lines, ["made wss://b.test/chat0"]);
        quiet(&mut v);
        let link = net.link(0);
        assert_eq!(link.req.url.as_str(), "https://b.test/chat");
        let initiator = link.req.initiator.as_ref().unwrap();
        assert_eq!(initiator.ascii_serialization(), "https://a.test");
        assert_eq!(link.protocols, ["v1"]);
        link.open("v1");
        link.text("hello");
        link.event(SocketEvent::Message(SocketMessage::Binary(vec![1, 2, 3])));
        assert_eq!(
            wait(&mut v, 3),
            [
                "open,1,v1,,0",
                "message,1,v1,wss://b.test hello,0",
                "message,1,v1,wss://b.test 3,0"
            ]
        );
        assert!(v.evaluate_script("w.postMessage('bye')"));
        quiet(&mut v);
        assert_eq!(
            link.log.lock().unwrap().sent,
            [SocketMessage::Text("bye".into())]
        );
        assert_eq!(
            link.log.lock().unwrap().closed,
            [Some((4000, "done".into()))]
        );
        link.close(4000, "done", true);
        assert_eq!(wait(&mut v, 1), ["close,3,v1,4000,3"]);
        // The other one is still open when the worker ends.
        let other = net.link(1);
        other.open("");
        assert!(v.evaluate_script("w.terminate()"));
        quiet(&mut v);
        assert_eq!(other.log.lock().unwrap().closed.len(), 1);
    });
}

#[test]
fn a_busy_worker_holds_its_socket_back_and_loses_nothing() {
    big_stack(|| {
        let (mut v, net) = page(PAGE, "<!doctype html>", None);
        let lines = run(
            &mut v,
            r#"
            const code = `const s = new WebSocket("wss://b.test/"); let bytes = 0, next = 0, inOrder = true;
                s.binaryType = "arraybuffer";
                s.onopen = () => { postMessage("busy"); const end = performance.now() + 300; while (performance.now() < end); };
                s.onmessage = e => { bytes += e.data.byteLength; inOrder &&= new Uint8Array(e.data)[0] === next++ };
                s.onclose = e => postMessage([bytes / 1048576, inOrder, e.code].join());
                postMessage("made")`;
            var w = new Worker(URL.createObjectURL(new Blob([code], {type: "text/javascript"})));
            w.onmessage = e => console.log(e.data);
            w.onerror = e => console.log(e.message);
        "#,
        );
        assert_eq!(lines, ["made"]);
        quiet(&mut v);
        let link = net.link(0);
        link.open("");
        assert_eq!(wait(&mut v, 1), ["busy"]);
        for i in 0..12 {
            let data = vec![i; 8 << 20];
            link.event(SocketEvent::Message(SocketMessage::Binary(data)));
        }
        link.close(1000, "", true);
        assert_eq!(wait(&mut v, 1), ["96,true,1000"]);
    });
}

#[test]
fn a_worker_cannot_queue_more_to_send_than_its_messages_may_hold() {
    big_stack(|| {
        let (mut v, net) = page(PAGE, "<!doctype html>", None);
        run(
            &mut v,
            r#"
            const code = `const s = new WebSocket("wss://b.test/"), data = new ArrayBuffer(16 << 20);
                s.onopen = () => { for (let i = 0; i < 40; i++) s.send(data) };
                s.onclose = e => postMessage([e.code, e.wasClean].join());
                postMessage("made")`;
            var w = new Worker(URL.createObjectURL(new Blob([code], {type: "text/javascript"})));
            w.onmessage = e => console.log(e.data);
            w.onerror = e => console.log(e.message);
        "#,
        );
        quiet(&mut v);
        net.link(0).open("");
        assert_eq!(wait(&mut v, 1), ["1006,false"]);
    });
}

#[test]
fn a_workers_socket_is_under_the_pages_policy() {
    big_stack(|| {
        let html = r#"<!doctype html>
            <meta http-equiv=Content-Security-Policy content="connect-src https://a.test">
            <script>const code = `const s = new WebSocket("wss://b.test/");
                s.onerror = () => postMessage("error");
                s.onclose = e => postMessage([e.code, e.wasClean].join())`;
            const w = new Worker(URL.createObjectURL(new Blob([code], {type: "text/javascript"})));
            w.onmessage = e => console.log(e.data);</script>"#;
        let (mut v, net) = page(PAGE, html, None);
        v.load_url(PAGE);
        let mut lines = vec![];
        for _ in 0..200 {
            lines.extend(quiet(&mut v));
            if lines.iter().any(|l| l == "1006,false") {
                break;
            }
        }
        lines.retain(|l| l == "error" || l.starts_with("1006"));
        assert_eq!(lines, ["error", "1006,false"]);
        assert_eq!(net.count(), 0);
    });
}
