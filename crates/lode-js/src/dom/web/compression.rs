//! The native sink enforces the expansion limit *before* accepting bytes.
//! Raw DEFLATE needs an explicit StreamEnd check, even without a checksum.
use super::{MAX_BYTES, encoding, illegal, type_error};
use boa_engine::{Context, JsData, JsObject, JsResult, JsValue, object::builtins::JsUint8Array};
use boa_gc::{Finalize, Trace};
use flate2::{
    Compression, Decompress, FlushDecompress, Status,
    write::{DeflateEncoder, GzDecoder, GzEncoder, ZlibEncoder},
};
use std::{
    cell::{Cell, RefCell},
    io::{self, Write},
    rc::Rc,
};

#[derive(Default)]
struct Output {
    bytes: Vec<u8>,
    remaining: usize,
}
impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.remaining = self
            .remaining
            .checked_sub(data.len())
            .ok_or_else(|| io::Error::other("Output limit"))?;
        self.bytes.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
enum Codec {
    Gzip(GzEncoder<Output>),
    Zlib(ZlibEncoder<Output>),
    Raw(DeflateEncoder<Output>),
    Gunzip(GzDecoder<Output>),
    Inflate(Decompress, bool),
}
struct Stream {
    codec: Codec,
    read: usize,
    written: usize,
    chunks: usize,
}
impl Stream {
    fn step(&mut self, data: &[u8], end: bool) -> Option<Vec<u8>> {
        self.read += data.len();
        self.chunks += usize::from(!end);
        if self.read > MAX_BYTES || self.chunks > 1024 {
            return None;
        }
        let max = match self.codec {
            Codec::Gunzip(_) | Codec::Inflate(..) => MAX_BYTES.min(self.read * 128),
            _ => MAX_BYTES + 4096,
        };
        let limit = max.checked_sub(self.written)?;
        macro_rules! feed {
            ($c:ident) => {{
                $c.get_mut().remaining = limit;
                if end {
                    $c.try_finish().ok()?
                } else {
                    $c.write_all(data).ok()?
                }
                std::mem::take(&mut $c.get_mut().bytes)
            }};
        }
        let out = match &mut self.codec {
            Codec::Gzip(c) => feed!(c),
            Codec::Zlib(c) => feed!(c),
            Codec::Raw(c) => feed!(c),
            Codec::Gunzip(c) => feed!(c),
            Codec::Inflate(d, done) => {
                let mut out = Output {
                    remaining: limit,
                    ..Default::default()
                };
                let mut src = data;
                let mut buf = [0; 8192];
                if *done && !src.is_empty() {
                    return None;
                }
                while !*done {
                    let (i, o) = (d.total_in(), d.total_out());
                    let status = d
                        .decompress(
                            src,
                            &mut buf,
                            if end {
                                FlushDecompress::Finish
                            } else {
                                FlushDecompress::None
                            },
                        )
                        .ok()?;
                    let n = (d.total_in() - i) as usize;
                    let m = (d.total_out() - o) as usize;
                    out.write_all(&buf[..m]).ok()?;
                    src = &src[n..];
                    *done = status == Status::StreamEnd;
                    if n == 0 && m == 0 {
                        break;
                    }
                    if src.is_empty() && m < buf.len() {
                        break;
                    }
                }
                if !src.is_empty() || (end && !*done) {
                    return None;
                }
                out.bytes
            }
        };
        self.written += out.len();
        Some(out)
    }
}
struct Usage(Rc<Cell<usize>>);
#[derive(Trace, JsData)]
struct Handle {
    #[unsafe_ignore_trace]
    inner: RefCell<Option<Stream>>,
    #[unsafe_ignore_trace]
    usage: Rc<Cell<usize>>,
}
impl Handle {
    fn close(&self) {
        if self.inner.take().is_some() {
            self.usage.set(self.usage.get().saturating_sub(1))
        }
    }
}
impl Finalize for Handle {
    fn finalize(&self) {
        self.close()
    }
}
fn open(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let usage = ctx.get_data::<Usage>().ok_or_else(illegal)?.0.clone();
    if usage.get() >= 32 {
        return Err(type_error("Too many active codecs"));
    }
    let name = a[0]
        .as_string()
        .ok_or_else(illegal)?
        .to_std_string_escaped();
    let w = Output::default();
    let c = Compression::fast();
    let codec = match (name.as_str(), a[1].to_boolean()) {
        ("gzip", true) => Codec::Gunzip(GzDecoder::new(w)),
        ("deflate" | "deflate-raw", true) => {
            Codec::Inflate(Decompress::new(name == "deflate"), false)
        }
        ("gzip", false) => Codec::Gzip(GzEncoder::new(w, c)),
        ("deflate", false) => Codec::Zlib(ZlibEncoder::new(w, c)),
        ("deflate-raw", false) => Codec::Raw(DeflateEncoder::new(w, c)),
        _ => return Err(type_error("Unknown compression format")),
    };
    usage.set(usage.get() + 1);
    Ok(JsObject::from_proto_and_data(
        None,
        Handle {
            usage,
            inner: RefCell::new(Some(Stream {
                codec,
                read: 0,
                written: 0,
                chunks: 0,
            })),
        },
    )
    .into())
}
fn step(_: &JsValue, a: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let obj = a[0].as_object().ok_or_else(illegal)?;
    let h = obj.downcast_ref::<Handle>().ok_or_else(illegal)?;
    let end = a[1].to_boolean();
    let err = || type_error("Invalid, incomplete or oversized compressed stream");
    let data = if end {
        vec![]
    } else {
        if a[2].is_undefined() {
            return Err(err());
        }
        encoding::bytes(&a[2], ctx).map_err(|_| err())?
    };
    let out = h
        .inner
        .borrow_mut()
        .as_mut()
        .and_then(|s| s.step(&data, end));
    if end || out.is_none() {
        h.close()
    }
    let out = out.ok_or_else(err)?;
    if out.is_empty() {
        Ok(JsValue::undefined())
    } else {
        Ok(JsUint8Array::from_iter(out, ctx)?.into())
    }
}
pub(super) fn install(ctx: &mut Context) -> JsResult<()> {
    ctx.insert_data(Usage(Rc::default()));
    super::super::platform::factory(ctx, include_str!("compression.js"), &[open, step])?;
    Ok(())
}
