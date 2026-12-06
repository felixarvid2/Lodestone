//! Bounded body reading.

use std::io::{ErrorKind, Read};
use std::time::Instant;

use crate::limits::BODY_CHUNK_BYTES;
use crate::request::{CancelToken, FetchError};

/// Reads `reader` to the end, at most `limit` bytes.
///
/// At most `limit + 1` bytes (saturating) are ever requested from the reader: reading one byte
/// more than the limit proves the body is too large without buffering more than that. Data is
/// read in [`BODY_CHUNK_BYTES`] chunks; before each read the cancel token and the deadline are
/// checked, so the call returns [`FetchError::Cancelled`] or [`FetchError::TimedOut`] after at
/// most one more read. A single blocking `read` cannot be interrupted from here: a transport
/// whose reads can block forever must apply its own read timeout (`limits::READ_TIMEOUT`).
///
/// `Interrupted` errors are retried (each retry re-checks cancel and deadline); other read errors
/// become [`FetchError::Io`].
pub fn read_body(
    reader: &mut dyn Read,
    limit: u64,
    deadline: Instant,
    cancel: &CancelToken,
) -> Result<Vec<u8>, FetchError> {
    let max = limit.saturating_add(1);
    let mut out: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; BODY_CHUNK_BYTES];
    loop {
        if cancel.is_cancelled() {
            return Err(FetchError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(FetchError::TimedOut);
        }
        let want = (max - out.len() as u64).min(chunk.len() as u64) as usize;
        if want == 0 {
            break;
        }
        let n = match reader.read(&mut chunk[..want]) {
            Ok(0) => break,
            // The reader may come from an embedder's `Fetcher`: one that claims more bytes than
            // the buffer it was given would otherwise make `take` or a slice index panic.
            Ok(n) if n > want => {
                return Err(FetchError::Io(
                    "reader returned more bytes than the buffer holds".into(),
                ));
            }
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(FetchError::Io(e.to_string())),
        };
        out.extend_from_slice(&chunk[..n]);
        if out.len() as u64 > limit {
            return Err(FetchError::TooLarge { limit });
        }
    }
    Ok(out)
}
