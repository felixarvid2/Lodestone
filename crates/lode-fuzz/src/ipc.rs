//! Exercise both raw pipe framing and the JSON decoder behind the length checks.
use lode_ipc::{MAGIC, MAX_META, receive, send};

pub fn fuzz_ipc(data: &[u8]) {
    check(data);
    if let Ok(text) = std::str::from_utf8(data)
        && let Some(message) = lode_js::dom::windows::Message::from_remote(text, vec![1, 2])
        && let Some(wire) = message.to_remote()
    {
        assert!(lode_js::dom::windows::Message::from_remote(&wire, vec![1, 2]).is_some());
    }
    if let Ok(mail) = lode_ipc::split_mail(data) {
        lodestone::exercise_mail(&[mail]);
    }
    let mail: Vec<_> = data.chunks(16).take(64).map(lines).collect();
    lodestone::exercise_mail(&mail);
    if data.len() <= MAX_META {
        let mut wire = MAGIC.to_vec();
        wire.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wire.extend_from_slice(&0u32.to_le_bytes());
        wire.extend_from_slice(data);
        check(&wire);
    }
}

/// Lines of mail about a few ports, so that many of them name one that exists.
fn lines(data: &[u8]) -> Vec<String> {
    let line = |b: &[u8]| {
        let (kind, a) = (b[0] % 8, b[1 % b.len()] % 48);
        let c = b[0] / 8;
        match kind {
            0 => format!("@:{a} {{\"root\":[\"port\",0]}}"),
            1 => format!("@:{a},{c} {{\"root\":[\"port\",1]}}"),
            2 => format!("@o{a}: {{\"root\":1}}"),
            3 => format!("@y{a}: {{\"root\":1}}"),
            4 => format!("@o{a}:{c} {{\"root\":1}}"),
            5 => format!("!o{a}"),
            6 => format!("!y{a}"),
            _ => "{\"root\":1}".into(),
        }
    };
    data.chunks(2).map(line).collect()
}

fn check(data: &[u8]) {
    if let Ok((message, body)) = receive(data) {
        let surfaces = match &message {
            lode_ipc::Message::Content => {
                if let Ok(content) = lode_ipc::Content::parse(&body) {
                    assert!(content.controls.len() <= lode_ipc::MAX_CONTROLS);
                }
                &[]
            }
            lode_ipc::Message::Surfaces(list) => list.as_slice(),
            lode_ipc::Message::Open {
                container: Some(s), ..
            } => std::slice::from_ref(s),
            _ => &[],
        };
        for s in surfaces {
            let (x, y) = s.local(0.5, 0.5);
            assert!(x.is_finite() && y.is_finite());
            assert_eq!(s.local(f64::from(s.x), f64::from(s.y)), (0., 0.));
        }
        let mut bytes = Vec::new();
        // Escaping can push the normalized metadata above the wire limit.
        if send(&mut bytes, &message, &body).is_ok() {
            let (decoded, payload) = receive(&bytes[..]).unwrap();
            assert_eq!(decoded, message);
            assert_eq!(payload, body);
        }
    }
}
