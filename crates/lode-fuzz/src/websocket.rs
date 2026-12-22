//! What a WebSocket server sends: the answer to the handshake and the frames.
use lode_net::websocket::{
    Decoder, Frame, FrameError, MAX_REASON_BYTES, SocketMessage, check_answer, encode_close,
    encode_message, encode_pong,
};

const ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";

/// What `bytes` decode to in pieces of `step`.
fn decode(bytes: &[u8], step: usize) -> (Vec<Frame>, Option<FrameError>) {
    let (mut decoder, mut frames) = (Decoder::default(), Vec::new());
    for piece in bytes.chunks(step) {
        if let Err(e) = decoder.feed(piece, |f| frames.push(f)) {
            // Nothing comes after an error.
            decoder.feed(bytes, |f| panic!("{f:?}")).unwrap();
            return (frames, Some(e));
        }
    }
    (frames, None)
}

/// A client's frame as the server would send it: without its mask.
fn unmasked(frame: &[u8]) -> Vec<u8> {
    let (first, len) = (frame[0], frame[1] & 0x7f);
    let extended = match len {
        126 => 2,
        127 => 8,
        _ => 0,
    };
    let (head, rest) = frame.split_at(2 + extended);
    let (mask, body) = rest.split_at(4);
    let mut out = head.to_vec();
    (out[0], out[1]) = (first, len);
    out.extend(body.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
    out
}

pub fn fuzz_websocket(data: &[u8]) {
    let Some((&first, bytes)) = data.split_first() else {
        return;
    };
    // However the bytes arrive, they mean the same.
    let whole = decode(bytes, usize::MAX);
    assert_eq!(whole, decode(bytes, 1 + usize::from(first % 16)));
    let mask = [first, 7, 0, 255];
    for frame in &whole.0 {
        let again = match frame {
            Frame::Message(m) => encode_message(m, mask),
            Frame::Ping(p) => encode_pong(p, mask),
            Frame::Pong => continue,
            Frame::Close(c) => {
                assert!(c.as_ref().is_none_or(|(_, r)| r.len() <= MAX_REASON_BYTES));
                encode_close(c.as_ref(), mask)
            }
        };
        let expect = match frame {
            Frame::Ping(_) => Frame::Pong,
            frame => frame.clone(),
        };
        assert_eq!(decode(&unmasked(&again), 3), (vec![expect], None));
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        let message = SocketMessage::Text(text.to_owned());
        let frame = unmasked(&encode_message(&message, mask));
        assert_eq!(decode(&frame, 5), (vec![Frame::Message(message)], None));
    }

    let protocols = ["chat".to_owned(), "v2".to_owned()];
    let asked = &protocols[..usize::from(first % 3)];
    if let Some(answer) = check_answer(bytes, ACCEPT, asked) {
        assert_eq!(answer.protocol.is_empty(), asked.is_empty());
        assert!(asked.is_empty() || asked.contains(&answer.protocol));
        assert!((answer.cookies.iter()).all(|c| !c.contains(['\r', '\n', '\0'])));
    }
}

#[test]
fn generated_inputs_reach_messages_and_accepted_answers() {
    let mut rng = crate::rng::Rng::new(1);
    let (mut messages, mut answers) = (0, 0);
    for _ in 0..500 {
        let input = crate::generate::websocket(&mut rng);
        let (_, bytes) = input.split_first().unwrap();
        let (frames, _) = decode(bytes, usize::MAX);
        messages += usize::from(frames.iter().any(|f| matches!(f, Frame::Message(_))));
        answers += usize::from(check_answer(bytes, ACCEPT, &[]).is_some());
    }
    assert!(messages > 50 && answers > 20, "{messages} {answers}");
}
