//! The client against servers on this machine, with and without TLS.
use std::net::TcpListener;
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;

use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use super::*;

const WAIT: Duration = Duration::from_secs(20);

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}
type Peer = Box<dyn Stream>;

/// The two sides' TLS. The certificate is for `localhost`, from a CA made for these tests.
fn configs() -> (Arc<ClientConfig>, Arc<ServerConfig>) {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = rustls::RootCertStore::empty();
    let ca = include_bytes!("../tests/data/websocket_ca.der");
    roots.add(CertificateDer::from(ca.as_slice())).unwrap();
    let client = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let leaf = include_bytes!("../tests/data/websocket_leaf.der");
    let key = include_bytes!("../tests/data/websocket_leaf_key.der");
    let server = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(leaf.as_slice())],
            PrivatePkcs8KeyDer::from(key.as_slice()).into(),
        )
        .unwrap();
    (Arc::new(client), Arc::new(server))
}

/// A server for one connection. `serve` gets it with the request's head.
fn server(
    tls: Option<Arc<ServerConfig>>,
    serve: impl FnOnce(Peer, String) + Send + 'static,
) -> (Url, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let url = match tls {
        Some(_) => format!("https://localhost:{port}/chat?a=1"),
        None => format!("http://127.0.0.1:{port}/chat?a=1"),
    };
    let thread = std::thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(WAIT)).unwrap();
        let mut peer: Peer = match tls {
            Some(tls) => Box::new(StreamOwned::new(ServerConnection::new(tls).unwrap(), tcp)),
            None => Box::new(tcp),
        };
        let mut head = Vec::new();
        let mut byte = [0];
        while !head.ends_with(b"\r\n\r\n") {
            match peer.read(&mut byte) {
                Ok(1) => head.push(byte[0]),
                _ => return, // The client gave up in the TLS handshake.
            }
        }
        serve(peer, String::from_utf8(head).unwrap());
    });
    (Url::parse(&url).unwrap(), thread)
}

/// The answer to a request's head, with more header lines.
fn accept(head: &str, more: &str) -> Vec<u8> {
    let key = head.split("Sec-WebSocket-Key: ").nth(1).unwrap();
    let key = key.split("\r\n").next().unwrap();
    let digest = ring::digest::digest(
        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}{GUID}").as_bytes(),
    );
    let accept = base64::prelude::BASE64_STANDARD.encode(digest);
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n{more}\r\n"
    )
    .into_bytes()
}

/// A client's frame: opcode and payload. `None` when the connection is gone.
fn receive(peer: &mut Peer) -> Option<(u8, Vec<u8>)> {
    let mut head = [0; 2];
    peer.read_exact(&mut head).ok()?;
    assert_eq!((head[0] & 0xf0, head[1] & 0x80), (0x80, 0x80));
    let len = match head[1] & 0x7f {
        126 => {
            let mut n = [0; 2];
            peer.read_exact(&mut n).ok()?;
            u64::from(u16::from_be_bytes(n))
        }
        127 => {
            let mut n = [0; 8];
            peer.read_exact(&mut n).ok()?;
            u64::from_be_bytes(n)
        }
        n => u64::from(n),
    };
    let mut mask = [0; 4];
    peer.read_exact(&mut mask).ok()?;
    let mut data = vec![0; len as usize];
    peer.read_exact(&mut data).ok()?;
    for (i, b) in data.iter_mut().enumerate() {
        *b ^= mask[i % 4];
    }
    Some((head[0] & 0x0f, data))
}

fn frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x80 | opcode, 127];
    out.extend((payload.len() as u64).to_be_bytes());
    if payload.len() < 126 {
        out.truncate(1);
        out.push(payload.len() as u8);
    }
    out.extend(payload);
    out
}

fn connect_to(
    url: &Url,
    protocols: &[&str],
    space: Option<crate::AddressSpace>,
    config: Option<Arc<ClientConfig>>,
) -> (Box<dyn Socket>, Receiver<SocketEvent>) {
    let (tx, rx) = mpsc::channel();
    let opening = Opening {
        url: url.clone(),
        origin: "https://page.test".into(),
        protocols: protocols.iter().map(|p| (*p).to_owned()).collect(),
        cookie: Some("a=1".into()),
        reach: space.map_or_else(Default::default, crate::reach::Reach::within),
        store: Box::new(|cookies| cookies),
    };
    let sink: SocketSink = Box::new(move |event| drop(tx.send(event)));
    (open(opening, config, sink).unwrap(), rx)
}

fn next(events: &Receiver<SocketEvent>) -> SocketEvent {
    events.recv_timeout(WAIT).unwrap()
}

fn text(s: &str) -> SocketMessage {
    SocketMessage::Text(s.into())
}

/// Messages both ways, a ping, and the page's closing handshake.
fn converse(tls: bool) {
    let (client, server_config) = configs();
    let (url, thread) = server(tls.then_some(server_config), |mut peer, head| {
        assert!(head.starts_with("GET /chat?a=1 HTTP/1.1\r\n"), "{head}");
        assert!(head.contains("\r\nOrigin: https://page.test\r\n"), "{head}");
        assert!(head.contains("\r\nCookie: a=1\r\n"), "{head}");
        // The first frames come with the head.
        let mut out = accept(&head, "Sec-WebSocket-Protocol: v2\r\nSet-Cookie: b=2\r\n");
        // The page answers the message, so the client has read the ping before it closes.
        out.extend(frame(9, b"ping"));
        out.extend(frame(1, "hej å".as_bytes()));
        peer.write_all(&out).unwrap();
        peer.flush().unwrap();
        let mut got = vec![];
        let mut pongs = 0;
        while let Some((opcode, data)) = receive(&mut peer) {
            if opcode == 10 {
                assert_eq!(data, b"ping");
                pongs += 1;
                continue;
            }
            peer.write_all(&frame(opcode, &data)).unwrap();
            peer.flush().unwrap();
            got.push((opcode, data.len()));
            if opcode == 8 {
                assert_eq!(data, b"\x0b\xb8done");
                break;
            }
        }
        assert_eq!(got, [(1, 1), (2, 300_000), (2, 0), (8, 6)]);
        assert_eq!(pongs, 1);
    });
    let (socket, events) = connect_to(&url, &["v1", "v2"], None, Some(client));
    assert_eq!(
        next(&events),
        SocketEvent::Opened {
            protocol: "v2".into(),
            cookies: vec!["b=2".into()],
        }
    );
    assert_eq!(next(&events), SocketEvent::Message(text("hej å")));
    let big = SocketMessage::Binary((0..300_000).map(|i| (i * 7) as u8).collect());
    let sent = [text("x"), big, SocketMessage::Binary(vec![])];
    for message in &sent {
        socket.send(message.clone());
    }
    socket.close(Some((3000, "done".into())));
    socket.send(text("too late"));
    let (mut echoed, mut bytes) = (vec![], 0);
    let end = loop {
        match next(&events) {
            SocketEvent::Message(message) => echoed.push(message),
            SocketEvent::Sent(n) => bytes += n,
            end => break end,
        }
    };
    assert_eq!(echoed, sent);
    assert_eq!(bytes, 300_001);
    assert_eq!(
        end,
        SocketEvent::Closed {
            code: 3000,
            reason: "done".into(),
            clean: true,
        }
    );
    thread.join().unwrap();
    assert!(events.recv_timeout(WAIT).is_err(), "nothing after the end");
}

#[test]
fn a_connection_carries_messages_both_ways() {
    converse(false);
}

#[test]
fn a_connection_over_tls_carries_messages_both_ways() {
    converse(true);
}

#[test]
fn an_untrusted_certificate_is_refused() {
    let (_, tls) = configs();
    let (url, thread) = server(Some(tls), |_, _| panic!("no request may arrive"));
    let (_socket, events) = connect_to(&url, &[], None, None);
    assert_eq!(next(&events), SocketEvent::failed());
    thread.join().unwrap();
}

#[test]
fn an_address_the_page_does_not_reach_is_not_connected_to() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    for host in ["127.0.0.1", "localhost"] {
        let url = Url::parse(&format!("http://{host}:{port}/")).unwrap();
        for space in [crate::AddressSpace::Public, crate::AddressSpace::Private] {
            let (_socket, events) = connect_to(&url, &[], Some(space), None);
            assert_eq!(next(&events), SocketEvent::failed());
        }
    }
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn a_public_page_reaches_no_server_on_this_machine_but_its_own() {
    use crate::{Destination, FetchRequest, Fetcher, HttpFetcher, Origin};
    let ask = |page: &str, top: Option<&str>| {
        let (url, thread) = server(None, |mut peer, head| {
            peer.write_all(&accept(&head, "")).unwrap();
            peer.write_all(&frame(8, b"")).unwrap();
        });
        let mut req = FetchRequest::new(url.clone(), Destination::Connect);
        let page = if page == "own" { url.as_str() } else { page };
        req.initiator = Some(Origin::of(&Url::parse(page).unwrap()));
        req.top_level_url = top.map(|t| Url::parse(t).unwrap());
        let (tx, rx) = mpsc::channel();
        let sink: SocketSink = Box::new(move |event| drop(tx.send(event)));
        let socket = HttpFetcher::new().open_socket(&req, &[], sink).unwrap();
        let opened = matches!(next(&rx), SocketEvent::Opened { .. });
        drop(socket);
        if !opened {
            // Let the server go.
            let _ = TcpStream::connect((url.host_str().unwrap(), url.port().unwrap()));
        }
        thread.join().unwrap();
        opened
    };
    assert!(!ask("https://public.test/", None));
    assert!(!ask("http://192.168.1.1/", None));
    assert!(ask("http://localhost/", None));
    assert!(ask("own", None));
    // A frame reaches no more than the page around it.
    assert!(!ask("http://localhost/", Some("https://public.test/")));
    // An opaque origin gets no connection at all.
    let mut req = FetchRequest::new(
        Url::parse("http://127.0.0.1:1/").unwrap(),
        Destination::Connect,
    );
    let refused = |req: &FetchRequest| {
        let fetcher = HttpFetcher::new();
        fetcher.open_socket(req, &[], Box::new(|_| ())).is_none()
    };
    assert!(refused(&req));
    req.initiator = Some(Origin::opaque());
    assert!(refused(&req));
}

#[test]
fn a_server_that_closes_gets_its_answer() {
    for (close, code, reason, echo) in [
        (&b"\x03\xe9away"[..], 1001, "away", &b"\x03\xe9"[..]),
        (b"", 1005, "", b""),
    ] {
        let (url, thread) = server(None, move |mut peer, head| {
            peer.write_all(&accept(&head, "")).unwrap();
            peer.write_all(&frame(8, close)).unwrap();
            assert_eq!(receive(&mut peer), Some((8, echo.to_vec())));
        });
        let (_socket, events) = connect_to(&url, &[], None, None);
        assert!(matches!(next(&events), SocketEvent::Opened { .. }));
        assert_eq!(
            next(&events),
            SocketEvent::Closed {
                code,
                reason: reason.into(),
                clean: true,
            }
        );
        thread.join().unwrap();
    }
}

#[test]
fn a_connection_that_breaks_the_rules_or_ends_early_fails() {
    // What the server says after the handshake, and the close code it is told.
    for (bytes, code) in [
        (frame(3, b""), Some(1002u16)),
        (frame(1, b"\xff"), Some(1007)),
        (vec![], None),
    ] {
        let (url, thread) = server(None, move |mut peer, head| {
            peer.write_all(&accept(&head, "")).unwrap();
            peer.write_all(&bytes).unwrap();
            if let Some(code) = code {
                assert_eq!(receive(&mut peer), Some((8, code.to_be_bytes().to_vec())));
            }
        });
        let (_socket, events) = connect_to(&url, &[], None, None);
        assert!(matches!(next(&events), SocketEvent::Opened { .. }));
        assert_eq!(next(&events), SocketEvent::failed());
        thread.join().unwrap();
    }
    // No WebSocket server, or not the sub-protocol that was asked for.
    for answer in ["HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n", ""] {
        let (url, thread) = server(None, move |mut peer, head| {
            let accepted = accept(&head, "");
            let bytes = if answer.is_empty() {
                &accepted
            } else {
                answer.as_bytes()
            };
            peer.write_all(bytes).unwrap();
        });
        let (_socket, events) = connect_to(&url, &["v1"], None, None);
        assert_eq!(next(&events), SocketEvent::failed());
        thread.join().unwrap();
    }
}

#[test]
fn a_page_that_does_not_read_makes_the_server_wait() {
    const COUNT: usize = 256;
    let written = Arc::new(Mutex::new(0));
    let count = written.clone();
    let (url, thread) = server(None, move |mut peer, head| {
        peer.write_all(&accept(&head, "")).unwrap();
        for _ in 0..COUNT {
            peer.write_all(&frame(2, &vec![0; 256 << 10])).unwrap();
            *count.lock().unwrap() += 1;
        }
        assert_eq!(receive(&mut peer).unwrap().0, 8);
    });
    let (socket, events) = connect_to(&url, &[], None, None);
    assert!(matches!(next(&events), SocketEvent::Opened { .. }));
    let mut unread = 0;
    while let Ok(event) = events.recv_timeout(Duration::from_millis(300)) {
        let SocketEvent::Message(message) = event else {
            panic!("{event:?}");
        };
        unread += message.cost();
    }
    assert!(
        (WINDOW_BYTES..2 * WINDOW_BYTES).contains(&unread),
        "{unread}"
    );
    assert!(*written.lock().unwrap() < COUNT);
    let mut got = unread;
    socket.taken(unread);
    while got < COUNT * ((256 << 10) + 64) {
        let SocketEvent::Message(message) = next(&events) else {
            panic!("not a message");
        };
        got += message.cost();
        socket.taken(message.cost());
    }
    // The page goes away: the server hears of it and nothing more is reported.
    drop(socket);
    thread.join().unwrap();
    assert!(events.recv_timeout(WAIT).is_err());
}

#[test]
fn a_page_that_leaves_or_closes_ends_a_slow_handshake() {
    for close in [true, false] {
        let (url, thread) = server(None, move |mut peer, _| {
            let mut rest = vec![];
            // Never answers; sees the connection go.
            let _ = peer.read_to_end(&mut rest);
        });
        let (socket, events) = connect_to(&url, &[], None, None);
        std::thread::sleep(Duration::from_millis(300));
        let start = Instant::now();
        if close {
            socket.close(None);
            assert_eq!(next(&events), SocketEvent::failed());
        } else {
            drop(socket);
        }
        thread.join().unwrap();
        assert!(events.recv_timeout(WAIT).is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
