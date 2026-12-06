//! Incremental Server-Sent Events parser with hard memory limits.
//!
//! Bytes are fed exactly as they arrive from the network, split at arbitrary
//! points. Line terminators (`\n`, `\r`, `\r\n`) are ASCII and never occur
//! inside a multi-byte UTF-8 sequence, so lines are cut on raw bytes and each
//! complete line is decoded as a whole. A character split across two network
//! chunks therefore never produces a replacement character or an error.
//!
//! Comment lines (starting with `:`) are keep-alives and are dropped without
//! being decoded. Only `data` fields are kept; `event`, `id` and `retry` are
//! ignored because the chat stream does not use them.
//!
//! Memory is bounded by the line limit plus the event limit. Neither error nor
//! `Debug` output ever contains stream content.

use std::{collections::VecDeque, fmt};

/// Longest accepted line, in bytes.
pub(crate) const MAX_LINE_BYTES: usize = 1024 * 1024;
/// Longest accepted event payload (all `data` lines joined), in bytes.
pub(crate) const MAX_EVENT_BYTES: usize = 1024 * 1024;

const BOM: &[u8] = b"\xEF\xBB\xBF";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SseError {
    LineTooLong,
    EventTooLarge,
    InvalidUtf8,
}

/// One dispatched event: the joined `data` lines.
#[derive(PartialEq, Eq)]
pub(crate) struct SseEvent {
    pub(crate) data: String,
}

impl fmt::Debug for SseEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SseEvent")
            .field("data_len", &self.data.len())
            .finish()
    }
}

pub(crate) struct SseParser {
    line: Vec<u8>,
    data: String,
    has_data: bool,
    after_cr: bool,
    at_start: bool,
    max_line: usize,
    max_event: usize,
}

impl SseParser {
    pub(crate) fn new() -> Self {
        Self::with_limits(MAX_LINE_BYTES, MAX_EVENT_BYTES)
    }

    pub(crate) fn with_limits(max_line: usize, max_event: usize) -> Self {
        Self {
            line: Vec::new(),
            data: String::new(),
            has_data: false,
            after_cr: false,
            at_start: true,
            max_line,
            max_event,
        }
    }

    /// Feeds one network chunk, appending every completed event to `events`.
    ///
    /// Events completed before an error are still appended. After an error
    /// the parser must not be fed again.
    pub(crate) fn push(
        &mut self,
        chunk: &[u8],
        events: &mut VecDeque<SseEvent>,
    ) -> Result<(), SseError> {
        let mut rest = chunk;
        // A `\n` directly after a `\r` belongs to the same terminator.
        if self.after_cr {
            self.after_cr = false;
            if let Some(stripped) = rest.strip_prefix(b"\n") {
                rest = stripped;
            }
        }

        while !rest.is_empty() {
            match rest.iter().position(|byte| matches!(byte, b'\n' | b'\r')) {
                None => {
                    self.extend_line(rest)?;
                    return Ok(());
                }
                Some(end) => {
                    self.extend_line(&rest[..end])?;
                    self.end_line(events)?;
                    let terminator = rest[end];
                    rest = &rest[end + 1..];
                    if terminator == b'\r' {
                        match rest.strip_prefix(b"\n") {
                            Some(stripped) => rest = stripped,
                            None => self.after_cr = rest.is_empty(),
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn extend_line(&mut self, bytes: &[u8]) -> Result<(), SseError> {
        if self.line.len() + bytes.len() > self.max_line {
            return Err(SseError::LineTooLong);
        }
        self.line.extend_from_slice(bytes);
        Ok(())
    }

    fn end_line(&mut self, events: &mut VecDeque<SseEvent>) -> Result<(), SseError> {
        let mut line = std::mem::take(&mut self.line);
        let result = self.handle_line(&line, events);
        line.clear();
        self.line = line;
        result
    }

    fn handle_line(
        &mut self,
        line: &[u8],
        events: &mut VecDeque<SseEvent>,
    ) -> Result<(), SseError> {
        let mut line = line;
        if self.at_start {
            self.at_start = false;
            line = line.strip_prefix(BOM).unwrap_or(line);
        }

        if line.is_empty() {
            self.dispatch(events);
            return Ok(());
        }
        if line[0] == b':' {
            return Ok(());
        }

        let (name, value) = match line.iter().position(|byte| *byte == b':') {
            Some(colon) => {
                let value = &line[colon + 1..];
                (&line[..colon], value.strip_prefix(b" ").unwrap_or(value))
            }
            None => (line, &line[line.len()..]),
        };
        if name != b"data" {
            return Ok(());
        }

        let value = std::str::from_utf8(value).map_err(|_| SseError::InvalidUtf8)?;
        if self.data.len() + value.len() + 1 > self.max_event {
            return Err(SseError::EventTooLarge);
        }
        self.data.push_str(value);
        self.data.push('\n');
        self.has_data = true;
        Ok(())
    }

    fn dispatch(&mut self, events: &mut VecDeque<SseEvent>) {
        if !self.has_data {
            return;
        }
        self.has_data = false;
        let mut data = std::mem::take(&mut self.data);
        data.pop();
        events.push_back(SseEvent { data });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(chunks: &[&[u8]]) -> Result<Vec<String>, SseError> {
        let mut parser = SseParser::new();
        let mut events = VecDeque::new();
        for chunk in chunks {
            parser.push(chunk, &mut events)?;
        }
        Ok(events.into_iter().map(|event| event.data).collect())
    }

    #[test]
    fn dispatches_an_event_on_the_blank_line() {
        assert_eq!(parse_all(&[b"data: hello\n\n"]).unwrap(), ["hello"]);
        assert_eq!(
            parse_all(&[b"data: hello\n"]).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn joins_multiple_data_lines_with_newlines() {
        assert_eq!(
            parse_all(&[b"data: a\ndata: b\ndata\n\n"]).unwrap(),
            ["a\nb\n"]
        );
    }

    #[test]
    fn strips_exactly_one_leading_space() {
        assert_eq!(
            parse_all(&[b"data:x\n\ndata:  y\n\n"]).unwrap(),
            ["x", " y"]
        );
    }

    #[test]
    fn accepts_lf_cr_and_crlf_terminators() {
        assert_eq!(
            parse_all(&[b"data: a\n\ndata: b\r\rdata: c\r\n\r\n"]).unwrap(),
            ["a", "b", "c"]
        );
    }

    #[test]
    fn crlf_split_between_chunks_is_one_terminator() {
        let events = parse_all(&[b"data: a\r", b"\n\r", b"\ndata: b\r\n\r\n"]).unwrap();
        assert_eq!(events, ["a", "b"]);
    }

    #[test]
    fn comment_lines_are_skipped_even_between_data_lines() {
        let events = parse_all(&[b": keep-alive\n\ndata: a\n: ping\ndata: b\n\n: tail\n"]).unwrap();
        assert_eq!(events, ["a\nb"]);
    }

    #[test]
    fn comments_with_invalid_utf8_are_ignored_without_decoding() {
        assert_eq!(parse_all(&[b":\xFF\xFE\n\ndata: ok\n\n"]).unwrap(), ["ok"]);
    }

    #[test]
    fn ignores_other_fields_and_blank_lines_without_data() {
        let events = parse_all(&[b"event: x\nid: 1\nretry: 5\n\n\n\ndata: a\n\n"]).unwrap();
        assert_eq!(events, ["a"]);
    }

    #[test]
    fn strips_a_leading_byte_order_mark_once() {
        assert_eq!(parse_all(&[b"\xEF\xBB\xBFdata: a\n\n"]).unwrap(), ["a"]);
        assert_eq!(
            parse_all(&[b"\xEF\xBB", b"\xBFdata: a\n\n", b"\xEF\xBB\xBFdata: b\n\n"]).unwrap(),
            ["a"]
        );
    }

    #[test]
    fn every_split_point_gives_the_same_events() {
        let stream =
            "data: {\"t\":\"ğüşiöç İI 🙂\"}\r\n\r\n: yorum\n\ndata: ikinci\ndata: satır\n\n";
        let whole = parse_all(&[stream.as_bytes()]).unwrap();
        assert_eq!(whole.len(), 2);

        for split in 0..=stream.len() {
            let (head, tail) = stream.as_bytes().split_at(split);
            assert_eq!(parse_all(&[head, tail]).unwrap(), whole, "split at {split}");
        }
        let bytewise: Vec<&[u8]> = stream.as_bytes().chunks(1).collect();
        assert_eq!(parse_all(&bytewise).unwrap(), whole);
    }

    #[test]
    fn multibyte_character_split_across_chunks_is_decoded_whole() {
        let emoji = "🙂".as_bytes();
        let events = parse_all(&[b"data: a", &emoji[..2], &emoji[2..], b"b\n\n"]).unwrap();
        assert_eq!(events, ["a🙂b"]);
    }

    #[test]
    fn invalid_utf8_in_a_data_line_is_an_error_without_content() {
        let error = parse_all(&[b"data: \xFF\xFE\n\n"]).unwrap_err();
        assert_eq!(error, SseError::InvalidUtf8);
        assert!(!format!("{error:?}").contains("FF"));
    }

    #[test]
    fn truncated_multibyte_sequence_never_dispatches() {
        let emoji = "🙂".as_bytes();
        let events = parse_all(&[b"data: a", &emoji[..3]]).unwrap();
        assert!(events.is_empty());
    }

    #[test]
    fn events_before_an_error_are_still_delivered() {
        let mut parser = SseParser::new();
        let mut events = VecDeque::new();
        let error = parser
            .push(b"data: ok\n\ndata: \xFF\n\n", &mut events)
            .unwrap_err();
        assert_eq!(error, SseError::InvalidUtf8);
        assert_eq!(events.pop_front().unwrap().data, "ok");
    }

    #[test]
    fn overlong_lines_are_rejected_before_they_are_buffered() {
        let mut parser = SseParser::with_limits(16, 64);
        let mut events = VecDeque::new();
        parser.push(b"data: 0123456", &mut events).unwrap();
        let error = parser.push(b"789abcdef", &mut events).unwrap_err();
        assert_eq!(error, SseError::LineTooLong);
        assert!(parser.line.len() <= 16);
    }

    #[test]
    fn a_huge_chunk_without_a_terminator_does_not_grow_the_buffer() {
        let mut parser = SseParser::new();
        let mut events = VecDeque::new();
        let chunk = vec![b'a'; MAX_LINE_BYTES * 3];
        assert_eq!(
            parser.push(&chunk, &mut events).unwrap_err(),
            SseError::LineTooLong
        );
        assert!(parser.line.is_empty());
    }

    #[test]
    fn oversized_events_are_rejected_even_when_each_line_is_small() {
        let mut parser = SseParser::with_limits(64, 20);
        let mut events = VecDeque::new();
        parser.push(b"data: 0123456789\n", &mut events).unwrap();
        let error = parser.push(b"data: 0123456789\n", &mut events).unwrap_err();
        assert_eq!(error, SseError::EventTooLarge);
    }

    #[test]
    fn debug_output_does_not_contain_event_data() {
        let event = SseEvent {
            data: "gizli-veri".to_owned(),
        };
        assert!(!format!("{event:?}").contains("gizli"));
    }
}
