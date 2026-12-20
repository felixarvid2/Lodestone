//! Versioned, length-prefixed messages between the shell, renderer and HTTP
//! service. No OS handles, output paths, HTML objects or native pointer values.
use serde::{Deserialize, Serialize};
use std::io::{self, ErrorKind::InvalidData, Read, Write};

const MAGIC: [u8; 4] = *b"LD\0\x01";
pub const MAX_META: usize = 64 * 1024;
pub const MAX_BODY: usize = 16 << 20;
pub const MAX_PIXELS: usize = 16 << 20;
pub const MAX_URL: usize = 8192;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Size {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}
impl Size {
    pub fn bytes(self) -> io::Result<usize> {
        if self.width == 0
            || self.height == 0
            || self.width > 16384
            || self.height > 16384
            || !(0.1..=10.).contains(&self.scale)
        {
            return Err(bad());
        }
        let pixels = (self.width as usize) * (self.height as usize);
        if pixels > MAX_PIXELS {
            return Err(bad());
        }
        Ok(4 * pixels)
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Kind {
    Document,
    Frame,
    Image,
    Style,
    Font,
    Script,
    Connect,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub enum Input {
    Move(f32, f32),
    Leave,
    Button {
        x: f32,
        y: f32,
        down: bool,
        button: u8,
        modifiers: u8,
    },
    Wheel(f32, f32, f32, f32),
    Key {
        key: String,
        pressed: bool,
        modifiers: u8,
    },
    Text(String),
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub enum Message {
    Ready {
        landlock: bool,
    },
    Open {
        url: String,
        size: Size,
        local: bool,
        scripts: bool,
        full: bool,
        events: bool,
        window: bool,
    },
    Resize(Size),
    Input(Input),
    Tick,
    Render,
    Fetch {
        url: String,
        kind: Kind,
    },
    Response {
        status: u16,
        headers: Vec<(String, String)>,
    },
    Refused,
    // Events are plain text. The broker decides what, if anything, to display.
    Update {
        title: String,
        events: String,
        next_ms: Option<u32>,
        link: Option<String>,
        url: String,
    },
    Frame(Size),
    Failure(String),
}
fn bad() -> io::Error {
    io::Error::new(InvalidData, "invalid renderer IPC message")
}
impl Message {
    fn check(&self, len: usize) -> io::Result<()> {
        match self {
            Self::Open {
                url, size, local, ..
            } => {
                size.bytes()?;
                if url.len() > MAX_URL || len > MAX_BODY || (!local && len != 0) {
                    return Err(bad());
                }
            }
            Self::Response { status, headers } => {
                if !(100..=599).contains(status) || headers.len() > 256 || len > MAX_BODY {
                    return Err(bad());
                }
            }
            Self::Frame(s) => {
                if s.bytes()? != len {
                    return Err(bad());
                }
            }
            _ if len != 0 => return Err(bad()),
            Self::Input(input) => {
                let valid = match input {
                    Input::Move(x, y) => x.is_finite() && y.is_finite(),
                    Input::Button {
                        x,
                        y,
                        button,
                        modifiers,
                        ..
                    } => x.is_finite() && y.is_finite() && *button <= 2 && *modifiers <= 15,
                    Input::Wheel(x, y, dx, dy) => [x, y, dx, dy].into_iter().all(|n| n.is_finite()),
                    Input::Key { modifiers, .. } => *modifiers <= 15,
                    Input::Text(_) | Input::Leave => true,
                };
                if !valid {
                    return Err(bad());
                }
            }
            Self::Resize(s) => {
                s.bytes()?;
            }
            Self::Fetch { url, .. } if url.len() > MAX_URL => return Err(bad()),
            Self::Update { url, link, .. }
                if url.len() > MAX_URL || link.as_ref().is_some_and(|s| s.len() > MAX_URL) =>
            {
                return Err(bad());
            }
            _ => {}
        }
        Ok(())
    }
}
/// One request is outstanding per pipe. The peer must answer it before
/// the next one is written. Each connection is private to one child.
pub fn send(mut out: impl Write, msg: &Message, body: &[u8]) -> io::Result<()> {
    msg.check(body.len())?;
    let json = serde_json::to_vec(msg)?;
    if json.len() > MAX_META {
        return Err(bad());
    }
    out.write_all(&MAGIC)?;
    out.write_all(&(json.len() as u32).to_le_bytes())?;
    out.write_all(&(body.len() as u32).to_le_bytes())?;
    out.write_all(&json)?;
    out.write_all(body)?;
    out.flush()
}
pub fn receive(mut input: impl Read) -> io::Result<(Message, Vec<u8>)> {
    let mut tag = [0; 4];
    input.read_exact(&mut tag)?;
    if tag != MAGIC {
        return Err(bad());
    }
    input.read_exact(&mut tag)?;
    let len = u32::from_le_bytes(tag) as usize;
    if !(1..=MAX_META).contains(&len) {
        return Err(bad());
    }
    input.read_exact(&mut tag)?;
    let payload = u32::from_le_bytes(tag) as usize;
    let mut json = vec![0; len];
    input.read_exact(&mut json)?;
    let msg: Message = serde_json::from_slice(&json).map_err(|_| bad())?;
    msg.check(payload)?;
    // Grow only as bytes arrive. A truncated packet should not cost a frame.
    let mut body = Vec::new();
    input.take(payload as u64).read_to_end(&mut body)?;
    if body.len() != payload {
        return Err(bad());
    }
    Ok((msg, body))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn framing_round_trip_and_truncation() {
        let mut bytes = Vec::new();
        let m = Message::Frame(Size {
            width: 3,
            height: 2,
            scale: 1.,
        });
        send(&mut bytes, &m, &[1; 24]).unwrap();
        for n in 0..bytes.len() {
            assert!(receive(&bytes[..n]).is_err());
        }
        assert_eq!(receive(&bytes[..]).unwrap(), (m, vec![1; 24]));
        for i in [0, 3, 7, 11] {
            let mut broken = bytes.clone();
            broken[i] = 255;
            assert!(receive(&broken[..]).is_err())
        }
    }
    #[test]
    fn unexpected_bytes_and_hostile_dimensions() {
        let mut out = Vec::new();
        assert!(send(&mut out, &Message::Render, &[1]).is_err());
        for width in [0, 16385, u32::MAX] {
            assert!(
                Size {
                    width,
                    height: 12,
                    scale: 1.
                }
                .bytes()
                .is_err()
            );
        }
        assert!(
            Size {
                width: 16384,
                height: 16384,
                scale: 1.
            }
            .bytes()
            .is_err()
        );
        assert!(
            Size {
                width: 1,
                height: 1,
                scale: f32::NAN
            }
            .bytes()
            .is_err()
        );
        assert!(receive(&b"LD\0\x01\xff\xff\xff\xff"[..]).is_err());
    }
}
