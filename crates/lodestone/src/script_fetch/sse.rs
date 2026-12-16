//! Bounded UTF-8 event-stream parser. One instance per HTTP response. Only
//! the committed id and retry delay survive a reconnect, never a partial line
//! or event. Parsing happens on the network worker, without access to JS.

use lode_js::dom::fetch::SourceEvent;
use lode_net::FetchError;

const MAX_LINE: usize = 16 * 1024;
const MAX_DATA: usize = 64 * 1024;
const MAX_ID: usize = 4096;
const MIN_RETRY_MS: u64 = 250;
pub(super) const MAX_RETRY_MS: u64 = 60_000;

#[derive(Default)]
pub(super) struct Parser {
    line: Vec<u8>,
    started: bool,
    after_cr: bool,
    event: String,
    data: Option<String>,
    pending_id: Option<String>,
    pub id: String,
    pub retry_ms: Option<u64>,
}

fn check(len: usize, cap: usize) -> Result<(), FetchError> {
    if len > cap {
        return Err(FetchError::TooLarge { limit: cap as u64 });
    }
    Ok(())
}

impl Parser {
    pub fn new(id: String) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }

    pub fn feed(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(SourceEvent) -> Result<(), FetchError>,
    ) -> Result<(), FetchError> {
        // CR and LF cannot split a UTF-8 sequence. Decode one complete line
        // at a time even when the BOM or a character straddles several reads.
        for &byte in bytes {
            let crlf = self.after_cr && byte == b'\n';
            self.after_cr = byte == b'\r';
            if crlf {
                continue;
            }
            if matches!(byte, b'\r' | b'\n') {
                self.finish_line(&mut emit)?;
                self.line.clear();
            } else {
                check(self.line.len() + 1, MAX_LINE)?;
                self.line.push(byte);
            }
        }
        Ok(())
    }

    fn finish_line(
        &mut self,
        emit: &mut impl FnMut(SourceEvent) -> Result<(), FetchError>,
    ) -> Result<(), FetchError> {
        let line = String::from_utf8_lossy(&self.line);
        let line = if self.started {
            &*line
        } else {
            self.started = true;
            line.strip_prefix('\u{feff}').unwrap_or(&line)
        };
        if line.is_empty() {
            if let Some(id) = self.pending_id.take() {
                self.id = id;
            }
            let event = std::mem::take(&mut self.event);
            if let Some(data) = self.data.take() {
                emit(SourceEvent::Message {
                    kind: if event.is_empty() {
                        "message".into()
                    } else {
                        event
                    },
                    data,
                    last_event_id: self.id.clone(),
                })?;
            }
            return Ok(());
        }
        let (field, value) = line
            .split_once(':')
            .map_or((line, ""), |(k, v)| (k, v.strip_prefix(' ').unwrap_or(v)));
        match field {
            "data" => {
                let separator = self.data.is_some();
                let data = self.data.get_or_insert_with(String::new);
                check(data.len() + usize::from(separator) + value.len(), MAX_DATA)?;
                if separator {
                    data.push('\n');
                }
                data.push_str(value);
            }
            "event" => {
                check(value.len(), lode_js::dom::MAX_EVENT_TYPE_BYTES)?;
                value.clone_into(&mut self.event);
            }
            "id" if !value.contains('\0') => {
                check(value.len(), MAX_ID)?;
                self.pending_id = Some(value.to_owned());
            }
            "retry" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                let ms = value.parse::<u64>().unwrap_or(MAX_RETRY_MS);
                self.retry_ms = Some(ms.clamp(MIN_RETRY_MS, MAX_RETRY_MS));
            }
            // Comments (an empty field name), unknown fields and malformed retry values.
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(chunks: &[&[u8]]) -> (Parser, Vec<SourceEvent>) {
        let mut parser = Parser::new("earlier".into());
        let mut events = vec![];
        for chunk in chunks {
            parser
                .feed(chunk, |e| {
                    events.push(e);
                    Ok(())
                })
                .unwrap();
        }
        (parser, events)
    }

    fn msg(kind: &str, data: &str, id: &str) -> SourceEvent {
        SourceEvent::Message {
            kind: kind.into(),
            data: data.into(),
            last_event_id: id.into(),
        }
    }

    #[test]
    fn every_split_including_crlf_bom_and_multibyte_text() {
        let input = "\u{feff}data:  雪🦊\r\n: comment\r\nid: 42\revent: old\nevent: update\rdata\n\r\ndata: a:b\nid: x\0y\n\ndata: incomplete\nid: lost\n".as_bytes();
        for split in 0..=input.len() {
            let (p, events) = parse(&[&input[..split], &input[split..]]);
            assert_eq!(
                events,
                vec![msg("update", " 雪🦊\n", "42"), msg("message", "a:b", "42")],
                "split {split}"
            );
            assert_eq!(p.id, "42");
        }
    }

    #[test]
    fn blank_lines_commit_ids_and_reset_event_names_without_spurious_events() {
        let (p, events) = parse(&[
            b"data:\n\nid: ok\nevent: skip\n\n\xef\xbb\xbfdata: x\ndata: \xff\r\rid\n\ndata:\n\n",
        ]);
        assert_eq!(
            events,
            vec![
                msg("message", "", "earlier"),
                msg("message", "\u{fffd}", "ok"),
                msg("message", "", "")
            ]
        );
        assert_eq!(p.id, "");
    }

    #[test]
    fn retry_is_ascii_decimal_clamped_without_overflow() {
        assert_eq!(
            parse(&[b"retry: 0\rretry: +4\nretry:  555\nretry: 1000ms\n"])
                .0
                .retry_ms,
            Some(MIN_RETRY_MS)
        );
        assert_eq!(
            parse(&[b"retry: 3401\nretry: \nretry: -8\n"]).0.retry_ms,
            Some(3401)
        );
        assert_eq!(
            parse(&[b"retry: 999999999999999999999999999999\n"])
                .0
                .retry_ms,
            Some(MAX_RETRY_MS)
        );
        assert_eq!(parse(&[b"retry: 42"]).0.retry_ms, None);
    }

    #[test]
    fn lengths_stop_before_dispatch_and_an_early_consumer_error_propagates() {
        let mut p = Parser::default();
        p.feed(&vec![b':'; MAX_LINE], |_| unreachable!()).unwrap();
        assert!(matches!(
            p.feed(b"x", |_| unreachable!()),
            Err(FetchError::TooLarge { .. })
        ));
        let oversized = format!("id:{}\n", "i".repeat(MAX_ID + 1));
        assert!(matches!(
            Parser::default().feed(oversized.as_bytes(), |_| unreachable!()),
            Err(FetchError::TooLarge { .. })
        ));
        let mut p = Parser::default();
        let data = format!("data:{}\n", "x".repeat(8191)).repeat(8);
        p.feed(data.as_bytes(), |_| unreachable!()).unwrap();
        p.feed(b"data:\n", |_| unreachable!()).unwrap();
        assert_eq!(p.data.as_ref().unwrap().len(), MAX_DATA);
        assert!(matches!(
            p.feed(b"data:\n", |_| unreachable!()),
            Err(FetchError::TooLarge { .. })
        ));
        assert_eq!(
            Parser::default().feed(b"data: 1\n\ndata: 2\n\n", |_| Err(FetchError::Cancelled)),
            Err(FetchError::Cancelled)
        );
    }
}
