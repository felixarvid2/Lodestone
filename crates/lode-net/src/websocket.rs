//! WebSocket (RFC 6455 and the WHATWG WebSockets Standard): the transport interface, the opening
//! handshake's text and the frame codec. Nothing here does I/O; the client on top of it is
//! `HttpFetcher::open_socket` (feature `http-client`).
//!
//! No extension is offered, so a frame with a reserved bit is an error. A server frame must not
//! be masked, and a message is at most [`MAX_MESSAGE_BYTES`], however it is cut in frames.
use std::fmt;

use url::Url;

/// One message in either direction, bytes.
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
/// Message bytes a transport hands over before the page has taken them. Then it stops reading,
/// and the server has to wait. One message may pass it.
pub const WINDOW_BYTES: usize = 1024 * 1024;
/// What a message costs of [`WINDOW_BYTES`] on top of its bytes, so that empty ones count.
pub const MESSAGE_COST: usize = 64;
/// Most bytes of a close reason, and of any control frame.
pub const MAX_REASON_BYTES: usize = 123;
/// The answer to the opening handshake: status line and headers, bytes.
pub const MAX_HANDSHAKE_BYTES: usize = 64 * 1024;
/// Sub-protocols one page may name, and bytes of all together.
pub const MAX_PROTOCOLS: usize = 32;
pub const MAX_PROTOCOL_BYTES: usize = 4096;

/// What a transport reports, in order. Nothing follows [`SocketEvent::Closed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketEvent {
    /// The handshake succeeded. `cookies` are the `Set-Cookie` values of a transport without a
    /// jar; a page never sees them.
    Opened {
        protocol: String,
        cookies: Vec<String>,
    },
    Message(SocketMessage),
    /// This many bytes of messages from [`Socket::send`] went to the network.
    Sent(usize),
    /// The end. A connection that never opened, failed or was cut has code 1006 and is not
    /// `clean`.
    Closed {
        code: u16,
        reason: String,
        clean: bool,
    },
}

impl SocketEvent {
    /// The end of a connection that failed.
    pub fn failed() -> SocketEvent {
        SocketEvent::Closed {
            code: 1006,
            reason: String::new(),
            clean: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SocketMessage {
    Text(String),
    Binary(Vec<u8>),
}

impl SocketMessage {
    pub fn len(&self) -> usize {
        match self {
            SocketMessage::Text(t) => t.len(),
            SocketMessage::Binary(b) => b.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What it takes of [`WINDOW_BYTES`] until the page has it.
    pub fn cost(&self) -> usize {
        self.len() + MESSAGE_COST
    }
}

/// Where a transport puts its events. Called on the transport's threads; it must not block.
pub type SocketSink = Box<dyn Fn(SocketEvent) + Send + Sync>;

/// One connection, opening, open or closing. No method blocks. Dropping it ends the connection
/// without another event.
pub trait Socket: Send {
    /// Queues a message. The caller bounds what it has queued by the
    /// [`SocketEvent::Sent`] it gets.
    fn send(&self, message: SocketMessage);
    /// Starts the closing handshake after what is queued, or gives up a connection that is not
    /// open yet. A close frame without a code when `None`.
    fn close(&self, code: Option<(u16, String)>);
    /// The page took messages that cost this much ([`SocketMessage::cost`]).
    fn taken(&self, cost: usize);
}

/// The `http(s)` URL of the opening handshake: URL policy, CSP, cookies and mixed content all
/// apply to it. `None` for any other scheme than `ws` and `wss`.
pub fn request_url(url: &Url) -> Option<Url> {
    let scheme = match url.scheme() {
        "ws" => "http",
        "wss" => "https",
        _ => return None,
    };
    // `set_scheme` works between special schemes and keeps an explicit port.
    let mut out = url.clone();
    out.set_scheme(scheme).ok()?;
    Some(out)
}

/// An HTTP token, which a sub-protocol must be.
pub fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Whether a page may ask for these sub-protocols: tokens, no duplicates, within the caps.
pub fn valid_protocols(protocols: &[String]) -> bool {
    protocols.len() <= MAX_PROTOCOLS
        && protocols.iter().map(String::len).sum::<usize>() <= MAX_PROTOCOL_BYTES
        && protocols
            .iter()
            .enumerate()
            .all(|(i, p)| is_token(p) && !protocols[..i].contains(p))
}

/// The head of the opening handshake. `None` when a part would break out of its line.
pub fn request_head(
    url: &Url,
    key: &str,
    origin: &str,
    protocols: &[String],
    cookie: Option<&str>,
) -> Option<String> {
    let host = url.host_str()?;
    let mut head = format!("GET {}", url.path());
    if let Some(query) = url.query() {
        head.push('?');
        head.push_str(query);
    }
    head.push_str(" HTTP/1.1\r\nHost: ");
    head.push_str(host);
    if let Some(port) = url.port() {
        head.push_str(&format!(":{port}"));
    }
    head.push_str("\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13");
    let protocols = protocols.join(", ");
    for (name, value) in [
        ("Sec-WebSocket-Key", key),
        ("Origin", origin),
        ("User-Agent", crate::DEFAULT_USER_AGENT),
        ("Sec-WebSocket-Protocol", &protocols),
        ("Cookie", cookie.unwrap_or_default()),
    ] {
        if value.bytes().any(|b| b < b' ' || b == 0x7f) {
            return None;
        }
        if !value.is_empty() {
            head.push_str(&format!("\r\n{name}: {value}"));
        }
    }
    head.push_str("\r\n\r\n");
    Some(head)
}

/// The server's part of a finished opening handshake.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accepted {
    pub protocol: String,
    pub cookies: Vec<String>,
}

/// Checks the answer to the opening handshake, up to and with its empty line. `accept` is the
/// value the key calls for. A redirect or any other status than 101 is a failure.
pub fn check_answer(head: &[u8], accept: &str, protocols: &[String]) -> Option<Accepted> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.strip_suffix("\r\n\r\n")?.split("\r\n");
    let mut status = lines.next()?.splitn(3, ' ');
    if status.next()? != "HTTP/1.1" || status.next()? != "101" {
        return None;
    }
    let (mut upgrade, mut connection, mut accepted) = (false, false, false);
    let mut protocol = None;
    let mut out = Accepted::default();
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if !is_token(name) || value.contains(['\r', '\n', '\0']) {
            return None;
        }
        let value = value.trim_matches([' ', '\t']);
        match name.to_ascii_lowercase().as_str() {
            "upgrade" => upgrade |= value.eq_ignore_ascii_case("websocket"),
            "connection" => {
                connection |= (value.split(',')).any(|t| t.trim().eq_ignore_ascii_case("upgrade"));
            }
            "sec-websocket-accept" if !accepted => accepted = value == accept,
            // None was offered.
            "sec-websocket-extensions" if !value.is_empty() => return None,
            "sec-websocket-accept" => return None,
            "sec-websocket-protocol" => {
                if protocol.is_some() || !protocols.iter().any(|p| p == value) {
                    return None;
                }
                protocol = Some(value.to_owned());
            }
            "set-cookie" => out.cookies.push(value.to_owned()),
            _ => {}
        }
    }
    // A page that named sub-protocols gets one of them or no connection.
    if !(upgrade && connection && accepted) || (protocol.is_none() && !protocols.is_empty()) {
        return None;
    }
    out.protocol = protocol.unwrap_or_default();
    Some(out)
}

/// A frame's meaning once it is whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    Message(SocketMessage),
    Ping(Vec<u8>),
    Pong,
    /// With the code and reason, if it has any.
    Close(Option<(u16, String)>),
}

/// Why a connection must fail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    Protocol,
    /// Text or a close reason that is not UTF-8.
    Encoding,
    TooLarge,
}

impl FrameError {
    /// The close code to tell the server.
    pub fn code(self) -> u16 {
        match self {
            FrameError::Protocol => 1002,
            FrameError::Encoding => 1007,
            FrameError::TooLarge => 1009,
        }
    }
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FrameError::Protocol => "WebSocket protocol error",
            FrameError::Encoding => "WebSocket text is not UTF-8",
            FrameError::TooLarge => "WebSocket message is too large",
        })
    }
}

impl std::error::Error for FrameError {}

/// Reads a server's frames from bytes that arrive in any pieces.
#[derive(Debug, Default)]
pub struct Decoder {
    /// What is left of an unfinished frame header or control frame.
    head: Vec<u8>,
    /// The data frame being read: bytes still to come and whether it is the last of its message.
    body: Option<(usize, bool)>,
    /// The message being read, text or not.
    message: Option<(bool, Vec<u8>)>,
    closed: bool,
}

const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

impl Decoder {
    /// Hands every frame that `bytes` completes to `out`. After an error or a close frame it
    /// ignores the rest.
    pub fn feed(&mut self, mut bytes: &[u8], mut out: impl FnMut(Frame)) -> Result<(), FrameError> {
        while !self.closed {
            if let Some((left, last)) = &mut self.body {
                let Some((_, data)) = &mut self.message else {
                    return self.fail(FrameError::Protocol);
                };
                let n = bytes.len().min(*left);
                data.extend_from_slice(&bytes[..n]);
                bytes = &bytes[n..];
                *left -= n;
                if *left != 0 {
                    return Ok(());
                }
                let last = *last;
                self.body = None;
                if last && let Some((text, data)) = self.message.take() {
                    out(Frame::Message(if text {
                        let Ok(text) = String::from_utf8(data) else {
                            return self.fail(FrameError::Encoding);
                        };
                        SocketMessage::Text(text)
                    } else {
                        SocketMessage::Binary(data)
                    }));
                }
                continue;
            }
            // A header is at most 10 bytes; a control frame is read whole, at most 127.
            let Some(need) = self.missing()? else {
                self.frame(&mut out)?;
                continue;
            };
            if bytes.is_empty() {
                return Ok(());
            }
            let n = need.min(bytes.len());
            self.head.extend_from_slice(&bytes[..n]);
            bytes = &bytes[n..];
        }
        Ok(())
    }

    fn fail<T>(&mut self, error: FrameError) -> Result<T, FrameError> {
        *self = Decoder {
            closed: true,
            ..Decoder::default()
        };
        Err(error)
    }

    /// Bytes that the header (with a control frame's payload) still needs, `None` when whole.
    fn missing(&mut self) -> Result<Option<usize>, FrameError> {
        let &[first, second, ..] = self.head.as_slice() else {
            return Ok(Some(2 - self.head.len()));
        };
        let (opcode, last, len) = (first & 0x0f, first & 0x80 != 0, second & 0x7f);
        // Reserved bits, a masked frame, an unknown opcode, and a message inside another or
        // the continuation of none.
        let ok = match opcode {
            0 => self.message.is_some(),
            TEXT | BINARY => self.message.is_none(),
            CLOSE | PING | PONG => last && len <= 125,
            _ => false,
        };
        if first & 0x70 != 0 || second & 0x80 != 0 || !ok {
            return self.fail(FrameError::Protocol);
        }
        let whole = 2 + match (opcode, len) {
            (CLOSE.., len) => usize::from(len),
            (_, 126) => 2,
            (_, 127) => 8,
            _ => 0,
        };
        Ok(Some(whole - self.head.len()).filter(|&n| n != 0))
    }

    /// A whole header or control frame.
    fn frame(&mut self, out: &mut impl FnMut(Frame)) -> Result<(), FrameError> {
        let head = std::mem::take(&mut self.head);
        let (first, rest) = (head[0], &head[2..]);
        match first & 0x0f {
            PING => out(Frame::Ping(rest.to_vec())),
            PONG => out(Frame::Pong),
            CLOSE => {
                let close = match rest {
                    [] => None,
                    [_] => return self.fail(FrameError::Protocol),
                    [a, b, reason @ ..] => {
                        let code = u16::from_be_bytes([*a, *b]);
                        if !valid_code(code) {
                            return self.fail(FrameError::Protocol);
                        }
                        let Ok(reason) = std::str::from_utf8(reason) else {
                            return self.fail(FrameError::Encoding);
                        };
                        Some((code, reason.to_owned()))
                    }
                };
                self.closed = true;
                self.message = None;
                out(Frame::Close(close));
            }
            opcode => {
                let len = match *rest {
                    [] => u64::from(head[1] & 0x7f),
                    [a, b] => u64::from(u16::from_be_bytes([a, b])),
                    [a, b, c, d, e, f, g, h] => u64::from_be_bytes([a, b, c, d, e, f, g, h]),
                    _ => return self.fail(FrameError::Protocol),
                };
                let (_, data) = (self.message).get_or_insert_with(|| (opcode == TEXT, Vec::new()));
                // Grows as bytes arrive, not by what the header promises.
                match usize::try_from(len) {
                    Ok(len) if len <= MAX_MESSAGE_BYTES - data.len() => {
                        self.body = Some((len, first & 0x80 != 0));
                    }
                    _ => return self.fail(FrameError::TooLarge),
                }
            }
        }
        Ok(())
    }
}

/// Whether a close code may be on the wire.
fn valid_code(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
}

fn encode(opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | opcode);
    match payload.len() {
        n @ 0..=125 => out.push(0x80 | n as u8),
        n @ 126..=0xffff => {
            out.push(0x80 | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(0x80 | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(&mask);
    out.extend(payload.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
    out
}

/// A client's frame with a whole message. `mask` must be unpredictable for each frame, so that
/// a page cannot choose the bytes on the wire.
pub fn encode_message(message: &SocketMessage, mask: [u8; 4]) -> Vec<u8> {
    match message {
        SocketMessage::Text(t) => encode(TEXT, t.as_bytes(), mask),
        SocketMessage::Binary(b) => encode(BINARY, b, mask),
    }
}

/// The answer to a ping.
pub fn encode_pong(payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    encode(PONG, &payload[..payload.len().min(125)], mask)
}

/// A close frame. A reason over [`MAX_REASON_BYTES`] is cut at a character.
pub fn encode_close(code: Option<&(u16, String)>, mask: [u8; 4]) -> Vec<u8> {
    let mut payload = Vec::new();
    if let Some((code, reason)) = code {
        payload.extend_from_slice(&code.to_be_bytes());
        payload
            .extend_from_slice(&reason.as_bytes()[..reason.floor_char_boundary(MAX_REASON_BYTES)]);
    }
    encode(CLOSE, &payload, mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server's frame, unmasked.
    fn frame(first: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![first];
        match payload.len() {
            n @ 0..=125 => out.push(n as u8),
            n @ 126..=0xffff => {
                out.push(126);
                out.extend((n as u16).to_be_bytes());
            }
            n => {
                out.push(127);
                out.extend((n as u64).to_be_bytes());
            }
        }
        out.extend(payload);
        out
    }

    fn decode(bytes: &[u8], step: usize) -> (Vec<Frame>, Result<(), FrameError>) {
        let (mut decoder, mut frames) = (Decoder::default(), vec![]);
        for piece in bytes.chunks(step) {
            if let Err(e) = decoder.feed(piece, |f| frames.push(f)) {
                return (frames, Err(e));
            }
        }
        (frames, Ok(()))
    }

    #[test]
    fn frames_are_read_from_any_pieces() {
        let long = vec![7u8; 70_000];
        let bytes = [
            frame(0x81, "hå".as_bytes()),
            frame(0x02, b"a"),
            frame(0x89, b"now"),
            frame(0x00, b""),
            frame(0x80, &[1; 200]),
            frame(0x82, &long),
            frame(0x8a, b""),
            frame(0x81, b""),
            frame(0x88, b"\x03\xe8bye"),
            frame(0x81, b"ignored"),
        ]
        .concat();
        let mut joined = b"a".to_vec();
        joined.extend([1; 200]);
        let want = vec![
            Frame::Message(SocketMessage::Text("hå".into())),
            Frame::Ping(b"now".to_vec()),
            Frame::Message(SocketMessage::Binary(joined)),
            Frame::Message(SocketMessage::Binary(long)),
            Frame::Pong,
            Frame::Message(SocketMessage::Text(String::new())),
            Frame::Close(Some((1000, "bye".into()))),
        ];
        for step in [1, 2, 3, 7, 1000, bytes.len()] {
            assert_eq!(decode(&bytes, step), (want.clone(), Ok(())), "{step}");
        }
    }

    #[test]
    fn a_broken_frame_fails_the_connection() {
        use FrameError::*;
        let start = frame(0x01, b"a");
        for (bytes, want) in [
            (frame(0xc1, b"a"), Protocol),               // reserved bit
            (vec![0x81, 0x81, 0, 0, 0, 0, 1], Protocol), // masked
            (frame(0x83, b""), Protocol),                // unknown opcode
            (frame(0x80, b""), Protocol),                // continues nothing
            ([start.clone(), start].concat(), Protocol), // a message in a message
            (frame(0x09, b""), Protocol),                // a ping in parts
            (frame(0x89, &[0; 126]), Protocol),          // a long ping
            (frame(0x88, b"\x03"), Protocol),            // half a code
            (frame(0x88, b"\x03\xed"), Protocol),        // 1005 is never sent
            (frame(0x88, b"\x03\xe8\xff"), Encoding),
            (frame(0x81, b"\xff"), Encoding),
            (
                vec![0x82, 127, 255, 255, 255, 255, 255, 255, 255, 255],
                TooLarge,
            ),
        ] {
            for step in [1, bytes.len()] {
                assert_eq!(decode(&bytes, step).1, Err(want), "{bytes:?}");
            }
        }
        // The limit is for the message, not for each frame.
        let half = vec![0; MAX_MESSAGE_BYTES / 2 + 1];
        let both = [frame(0x02, &half), frame(0x80, &half)].concat();
        assert_eq!(decode(&both, 1 << 20).1, Err(TooLarge));
    }

    #[test]
    fn a_clients_frames_are_masked() {
        let mask = [1, 2, 3, 4];
        let text = SocketMessage::Text("abcde".into());
        assert_eq!(
            encode_message(&text, mask),
            [
                0x81,
                0x85,
                1,
                2,
                3,
                4,
                b'a' ^ 1,
                b'b' ^ 2,
                b'c' ^ 3,
                b'd' ^ 4,
                b'e' ^ 1
            ]
        );
        let long = encode_message(&SocketMessage::Binary(vec![0; 300]), mask);
        assert_eq!(long[..4], [0x82, 0xfe, 1, 44]);
        assert_eq!(
            encode_message(&SocketMessage::Binary(vec![0; 70_000]), mask)[1],
            0xff
        );
        assert_eq!(encode_close(None, mask), [0x88, 0x80, 1, 2, 3, 4]);
        // A cut in the middle of a character takes all of it away.
        let reason = "å".repeat(MAX_REASON_BYTES);
        assert_eq!(encode_close(Some(&(1000, reason)), mask).len(), 6 + 2 + 122);
    }

    #[test]
    fn the_handshake_is_checked_on_both_sides() {
        let url = Url::parse("wss://a.test:8443/x?y=1").unwrap();
        let http = request_url(&url).unwrap();
        assert_eq!(http.as_str(), "https://a.test:8443/x?y=1");
        assert_eq!(request_url(&http), None);
        let two = ["a".to_owned(), "b".to_owned()];
        let head = request_head(&http, "k", "https://b.test", &two, Some("c=1")).unwrap();
        assert!(head.starts_with("GET /x?y=1 HTTP/1.1\r\nHost: a.test:8443\r\n"));
        assert!(head.contains("\r\nOrigin: https://b.test\r\n"));
        assert!(head.ends_with("\r\nSec-WebSocket-Protocol: a, b\r\nCookie: c=1\r\n\r\n"));
        assert_eq!(request_head(&http, "k", "o", &[], Some("a\r\nb: c")), None);

        let answer = |status: &str, lines: &str| {
            format!(
                "HTTP/1.1 {status}\r\nupgrade: WebSocket\r\nConnection: keep-alive, Upgrade\r\n{lines}\r\n"
            )
        };
        let ok = "Sec-WebSocket-Accept: s\r\n";
        let check =
            |text: String, protocols: &[String]| check_answer(text.as_bytes(), "s", protocols);
        let plain = answer("101 Switching Protocols", ok);
        assert_eq!(check(plain.clone(), &[]), Some(Accepted::default()));
        assert_eq!(check(plain.clone(), &two), None, "none of those asked for");
        let chosen = answer(
            "101 ",
            &format!("{ok}Sec-WebSocket-Protocol: b\r\nSet-Cookie: a=1\r\n"),
        );
        assert_eq!(
            check(chosen.clone(), &two),
            Some(Accepted {
                protocol: "b".into(),
                cookies: vec!["a=1".into()],
            })
        );
        assert_eq!(check(chosen, &[]), None, "a protocol nobody asked for");
        for bad in [
            answer("200 OK", ok),
            answer("302 Found", &format!("{ok}Location: /\r\n")),
            answer("101 x", ""),
            answer("101 x", "Sec-WebSocket-Accept: S\r\n"),
            answer("101 x", &format!("{ok}{ok}")),
            answer("101 x", &format!("{ok}Sec-WebSocket-Extensions: x\r\n")),
            answer("101 x", &format!("{ok} folded\r\n")),
            plain.replace("WebSocket\r\nC", "h2c\r\nC"),
            plain.replace("keep-alive, Upgrade", "close"),
            plain.replace("HTTP/1.1", "HTTP/1.0"),
        ] {
            assert_eq!(check(bad.clone(), &[]), None, "{bad}");
        }
    }

    #[test]
    fn sub_protocols_are_unique_tokens() {
        let ok = |list: &[&str]| {
            valid_protocols(&list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
        };
        assert!(ok(&[]) && ok(&["chat", "v1.x"]));
        assert!(!ok(&[""]) && !ok(&["a", "a"]) && !ok(&["a b"]) && !ok(&["a,b"]));
        assert!(!ok(&[&"a".repeat(MAX_PROTOCOL_BYTES + 1)]));
    }
}
