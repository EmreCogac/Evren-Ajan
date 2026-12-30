//! A small Server-Sent Events decoder with hard limits. Only `data` fields are
//! kept; comments and other fields are dropped. Lines are cut on raw bytes, so
//! a character split across two chunks is decoded whole.

use std::collections::VecDeque;

pub(crate) const MAX_LINE_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_EVENT_BYTES: usize = 1024 * 1024;

/// A line or event over the limit, or one that is not UTF-8.
pub(crate) struct SseError;

#[derive(Default)]
pub(crate) struct SseParser {
    line: Vec<u8>,
    data: Option<String>,
    after_cr: bool,
}

impl SseParser {
    pub(crate) fn push(
        &mut self,
        chunk: &[u8],
        events: &mut VecDeque<String>,
    ) -> Result<(), SseError> {
        for &byte in chunk {
            let after_cr = std::mem::replace(&mut self.after_cr, byte == b'\r');
            match byte {
                // The second half of `\r\n`.
                b'\n' if after_cr => {}
                b'\n' | b'\r' => self.end_line(events)?,
                _ if self.line.len() >= MAX_LINE_BYTES => return Err(SseError),
                _ => self.line.push(byte),
            }
        }
        Ok(())
    }

    fn end_line(&mut self, events: &mut VecDeque<String>) -> Result<(), SseError> {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            events.extend(self.data.take());
            return Ok(());
        }
        let Some(value) = line.strip_prefix(b"data:") else {
            return Ok(());
        };
        let value = value.strip_prefix(b" ").unwrap_or(value);
        let value = std::str::from_utf8(value).map_err(|_| SseError)?;
        match &mut self.data {
            Some(data) if data.len() + value.len() >= MAX_EVENT_BYTES => return Err(SseError),
            Some(data) => {
                data.push('\n');
                data.push_str(value);
            }
            None => self.data = Some(value.to_owned()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(chunks: &[&[u8]]) -> Option<Vec<String>> {
        let mut parser = SseParser::default();
        let mut events = VecDeque::new();
        for chunk in chunks {
            parser.push(chunk, &mut events).ok()?;
        }
        Some(events.into_iter().collect())
    }

    #[test]
    fn every_split_point_gives_the_same_events() {
        let stream =
            "data: {\"t\":\"ğüşİ 🙂\"}\r\n\r\n: keep-alive\n\nevent: x\rdata:a\rdata: b\r\r"
                .as_bytes();
        let expected = ["{\"t\":\"ğüşİ 🙂\"}", "a\nb"];
        for split in 0..=stream.len() {
            let (head, tail) = stream.split_at(split);
            assert_eq!(parse(&[head, tail]).unwrap(), expected, "split at {split}");
        }
    }

    #[test]
    fn limits_and_bad_utf8_are_errors() {
        let long = vec![b'a'; MAX_LINE_BYTES + 1];
        assert!(parse(&[&long]).is_none());
        let line = [
            b"data: ".as_slice(),
            &vec![b'a'; MAX_LINE_BYTES - 10],
            b"\n",
        ]
        .concat();
        assert!(parse(&[&line, &line]).is_none());
        assert!(parse(&[b"data: \xff\n"]).is_none());
        assert!(parse(&[b"data: unfinished\n"]).unwrap().is_empty());
    }
}
