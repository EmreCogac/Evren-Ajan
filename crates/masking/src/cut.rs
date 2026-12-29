//! Where text may be cut without splitting a value this crate would hide.
//!
//! A cut is made before the masking layer sees the text, so half a number
//! would no longer be recognised and would reach the model. Everything that
//! shortens or pages text for the model takes its borders from here.
//!
//! A border never lies inside a value found in the whole text, nor inside a
//! word. Words hidden from the user's own list are not known here, so an entry
//! of several words can be split at a space; line and sentence ends are
//! preferred for that reason.

use std::ops::Range;

use crate::engine::value_spans;

/// The good places to cut one text. Offsets are in bytes.
pub struct Borders<'a> {
    text: &'a str,
    values: Vec<Range<usize>>,
}

impl<'a> Borders<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            values: value_spans(text),
        }
    }

    pub fn allows(&self, at: usize) -> bool {
        if at == 0 || at >= self.text.len() {
            return true;
        }
        if !self.text.is_char_boundary(at) {
            return false;
        }
        let next = self.values.partition_point(|value| value.end <= at);
        if self.values.get(next).is_some_and(|value| value.start < at) {
            return false;
        }
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        !(word(self.text[..at].chars().next_back()) && word(self.text[at..].chars().next()))
    }

    /// The best border after `from` and no later than `limit`: in the second
    /// half a line end, else a sentence end, else a space; otherwise the
    /// furthest one there is.
    pub fn before(&self, from: usize, limit: usize) -> Option<usize> {
        if limit >= self.text.len() {
            return Some(self.text.len());
        }
        let half = from + limit.saturating_sub(from) / 2;
        // Line, sentence, space.
        let mut best = [None; 3];
        let mut furthest = None;
        let mut at = limit;
        while at > from {
            if self.allows(at) {
                furthest = furthest.or(Some(at));
                if at < half {
                    break;
                }
                let mut back = self.text[..at].chars().rev();
                let rank = match (back.next(), back.next()) {
                    (Some('\n'), _) => Some(0),
                    (Some(c), Some('.' | '!' | '?' | '…' | ';')) if c.is_whitespace() => Some(1),
                    (Some(c), _) if c.is_whitespace() => Some(2),
                    _ => None,
                };
                if let Some(rank) = rank {
                    best[rank] = best[rank].or(Some(at));
                    if rank == 0 {
                        break;
                    }
                }
            }
            at -= 1;
        }
        best.into_iter().flatten().next().or(furthest)
    }

    /// The first border after `at`.
    fn after(&self, at: usize) -> usize {
        (at + 1..self.text.len())
            .find(|&next| self.allows(next))
            .unwrap_or(self.text.len())
    }
}

/// The longest good beginning of `text` that is at most `max_bytes` long.
pub fn head(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    &text[..Borders::new(text).before(0, max_bytes).unwrap_or(0)]
}

/// Like [`head`], counted in characters.
pub fn head_chars(text: &str, max_chars: usize) -> &str {
    match text.char_indices().nth(max_chars) {
        Some((limit, _)) => head(text, limit),
        None => text,
    }
}

/// One page of a longer text. Offsets are in characters.
#[derive(Debug, PartialEq, Eq)]
pub struct Page<'a> {
    pub body: &'a str,
    /// Where the next page starts, when more text remains.
    pub next: Option<usize>,
    pub total: usize,
    /// Characters of a run longer than a page that has no border in it. The
    /// body is then empty.
    pub left_out: usize,
}

/// The page that holds `start`, when the text is read from the beginning in
/// pages of at most `max_chars`. A `start` inside a page therefore gives that
/// whole page: whoever chooses it cannot move a border.
pub fn page(text: &str, start: usize, max_chars: usize) -> Page<'_> {
    let total = text.chars().count();
    let mut page = Page {
        body: "",
        next: None,
        total,
        left_out: 0,
    };
    let Some((start, _)) = text.char_indices().nth(start) else {
        return page;
    };
    let borders = Borders::new(text);
    let (mut from, mut seen) = (0, 0);
    loop {
        let limit = text[from..]
            .char_indices()
            .nth(max_chars.max(1))
            .map_or(text.len(), |(length, _)| from + length);
        let (to, whole) = match borders.before(from, limit) {
            Some(to) => (to, true),
            None => (borders.after(limit), false),
        };
        let length = text[from..to].chars().count();
        seen += length;
        if to > start {
            if whole {
                page.body = &text[from..to];
            } else {
                page.left_out = length;
            }
            page.next = (to < text.len()).then_some(seen);
            return page;
        }
        from = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_lines_then_sentences_then_spaces() {
        let end = |text, limit| head(text, limit).to_owned();
        assert_eq!(end("bir iki\nüç dört beş", 14), "bir iki\n");
        assert_eq!(end("bir iki. üç dört beş", 15), "bir iki. ");
        assert_eq!(end("bir iki üç dört", 10), "bir iki ");
        assert_eq!(end("birikiüçdört", 8), "");
        assert_eq!(end("a,b,c,d,e", 4), "a,b,");
    }

    #[test]
    fn keeps_an_ellipsis_with_the_number_it_shortened() {
        // Made up.
        let text = "no 10000000 … devam";
        assert!(!Borders::new(text).allows("no 10000000 ".len()));
    }

    #[test]
    fn every_start_makes_progress() {
        let text = "bir  iki\n\n\n              üç dört beş altı yedi sekiz";
        for max in 0..12 {
            for start in 0..text.chars().count() {
                let next = page(text, start, max).next;
                assert!(next.is_none_or(|next| next > start), "{start}/{max}");
            }
        }
        assert_eq!(page(text, 1_000, 10).body, "");
    }
}
