//! Only the shell enables lode-net's HTTP client. Use that transport, with
//! a real cache, to prove the page receives an event before the response ends.

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

use lode_net::{CachingFetcher, HttpFetcher};
use lodestone::{AllowAll, Engine, EngineConfig, ViewConfig, ViewEvent, ViewServices};

const WAIT: Duration = Duration::from_secs(15);

#[test]
fn live_http_events_cross_the_cache_before_eof_and_resume_from_the_committed_id() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (ack, received) = mpsc::channel();
    let server = thread::spawn(move || {
        for attempt in 0..3 {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(WAIT)).unwrap();
            let headers = BufReader::new(&socket)
                .lines()
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .map(|line| line.to_ascii_lowercase())
                .collect::<Vec<_>>();
            if attempt == 0 {
                assert!(headers[0].starts_with("get / "));
                let html = r#"<!doctype html><script>
                    const s = new EventSource('/live');
                    s.onopen = () => console.log("open");
                    s.onmessage = e => console.log(e.origin,e.data,e.lastEventId);
                    s.addEventListener('done',e => console.log(e.type,e.data,e.lastEventId));
                    s.onerror = () => console.log("error",s.readyState);
                </script>"#;
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",html.len()).unwrap();
                continue;
            }
            assert!(headers[0].starts_with("get /live "));
            assert!(headers.iter().any(|h| h == "accept: text/event-stream"));
            if attempt == 1 {
                assert!(!headers.iter().any(|h| h.starts_with("last-event-id:")));
                let first = "\u{feff}retry: 250\r\nid: 6\r\ndata: first\r\n\r\n";
                let rest = "event: done\nid: 7\ndata: second\n\nid: 8\ndata: partial\n";
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: max-age=600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{first}",first.len()+rest.len()).unwrap();
                socket.flush().unwrap();
                // Only a JS callback can release the second half of the body.
                received.recv_timeout(WAIT).expect("no event before EOF");
                socket.write_all(rest.as_bytes()).unwrap();
            } else {
                assert!(
                    headers.iter().any(|h| h == "last-event-id: 7"),
                    "{headers:?}"
                );
                socket
                    .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                    .unwrap();
            }
        }
    });
    let page = thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let engine = Engine::new(EngineConfig {
                scripting: true,
                ..Default::default()
            });
            let mut view = engine.create_view_with(
                ViewConfig::default(),
                ViewServices {
                    delegate: Box::new(AllowAll),
                    fetcher: Some(Arc::new(CachingFetcher::new(HttpFetcher::new()))),
                    policy: None,
                },
            );
            view.load_url(&format!("{origin}/"));
            let first = format!("{origin} first 6");
            let mut messages = vec![];
            let deadline = Instant::now() + WAIT;
            loop {
                assert!(Instant::now() < deadline, "missing events: {messages:?}");
                view.pump(Instant::now());
                for event in view.drain_events() {
                    match event {
                        ViewEvent::Console { message, .. } => {
                            if message == first {
                                ack.send(()).unwrap();
                            }
                            messages.push(message);
                        }
                        ViewEvent::ScriptError { message } => panic!("{message}"),
                        ViewEvent::LoadFailed { error, .. } => panic!("{error:?}"),
                        _ => {}
                    }
                }
                if messages.last().is_some_and(|s| s == "error 2") {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(
                messages,
                ["open", &first, "done second 7", "error 0", "error 2"]
            );
            view.pump(Instant::now() + Duration::from_secs(120));
            assert!(
                view.drain_events()
                    .iter()
                    .all(|e| !matches!(e, ViewEvent::Console { .. }))
            );
        })
        .unwrap();
    page.join().unwrap();
    server.join().unwrap();
}
