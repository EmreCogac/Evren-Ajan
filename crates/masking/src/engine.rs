//! Replaces personal data with placeholders and restores it in replies.
//!
//! A placeholder looks like `[[TCKN_1_c3fa]]`. The last part differs between conversations, and
//! text that already carries it is itself replaced by a `METIN` placeholder, so it comes back
//! unchanged instead of turning into somebody's data.
//!
//! The finders see the text as written and also as a reader would understand it: full-width
//! digits, unusual spaces, invisible characters, JSON escapes and underscores folded away.

use std::borrow::Borrow;
use std::collections::{BTreeMap, HashMap};
use std::fmt::{self, Write as _};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::mem;
use std::ops::Range;

use serde_json::Value;
use zeroize::Zeroize;

use crate::{FINDERS, Finder, Kind};

const TCKN: &str = "TCKN";
const IBAN: &str = "IBAN";
const PHONE: &str = "TELEFON";
const EMAIL: &str = "EPOSTA";
/// Text that was already shaped like one of this session's placeholders.
const LITERAL: &str = "METIN";
const LABELS: [&str; 5] = [TCKN, IBAN, PHONE, EMAIL, LITERAL];
const MAX_DIGITS: usize = 10;
/// Longest run of separators a known number is still recognized across.
const MAX_SEPARATORS: usize = 3;
/// Shorter numbers are only matched exactly as written.
const MIN_KEY: usize = 10;
/// What shortened text ends in; a value may have been cut in half right before it.
const CUT: char = '\u{2026}';
/// Fewest digits before a cut that are hidden as part of a value.
const MIN_CUT_DIGITS: usize = 5;

fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Tckn => TCKN,
        Kind::Iban => IBAN,
        Kind::Phone => PHONE,
        Kind::Email => EMAIL,
    }
}

/// A sensitive string that is wiped when dropped.
#[derive(Eq, Hash, PartialEq)]
struct Secret(String);

impl Borrow<str> for Secret {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

enum Token {
    /// A whole placeholder of this many bytes.
    Full(usize),
    /// The text ends inside what may become a placeholder.
    Partial,
    No,
}

/// Holds the mapping between values and placeholders, in memory only.
///
/// Keep one for the whole conversation: the same value then always gets the same placeholder.
pub struct Session {
    finders: &'static [(Kind, Finder)],
    nonce: String,
    by_value: HashMap<Secret, String>,
    by_placeholder: HashMap<String, Secret>,
    counts: BTreeMap<&'static str, usize>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("masked_values", &self.by_value.len())
            .finish_non_exhaustive()
    }
}

impl Session {
    pub fn new() -> Self {
        Self::with_finders(&FINDERS)
    }

    /// A session whose placeholders depend only on `seed`, so that a conversation loaded again
    /// is sent as the same bytes. The seed must not hold personal data.
    pub fn seeded(seed: &str) -> Self {
        // FNV-1a: unlike the standard hasher, the same in every build.
        let hash = seed.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
        let mut session = Self::new();
        session.nonce = nonce(hash);
        session
    }

    pub(crate) fn with_finders(finders: &'static [(Kind, Finder)]) -> Self {
        // `RandomState` is seeded by the operating system.
        let random = RandomState::new().build_hasher().finish();
        Self {
            finders,
            nonce: nonce(random),
            by_value: HashMap::new(),
            by_placeholder: HashMap::new(),
            counts: BTreeMap::new(),
        }
    }

    /// Returns `text` with every found value replaced by its placeholder.
    pub fn mask(&mut self, text: &str) -> String {
        // Start offset to end offset and label. The ranges never overlap.
        let mut found: BTreeMap<usize, (usize, &'static str)> = BTreeMap::new();

        // Every `[` is tried, because `[[[` holds a placeholder at its second byte.
        for (start, _) in text.match_indices('[') {
            if let Token::Full(len) = self.token(&text[start..]) {
                add(&mut found, text, start..start + len, LITERAL);
            }
        }
        self.detect(text, &mut |range, label| {
            add(&mut found, text, range, label)
        });
        for underscores in [false, true] {
            let view = View::new(text, underscores);
            if view.text != text {
                self.detect(&view.text, &mut |range, label| {
                    add(&mut found, text, view.original(range), label)
                });
            }
        }

        let mut out = String::with_capacity(text.len());
        let mut done = 0;
        for (start, (end, label)) in found {
            out.push_str(&text[done..start]);
            out.push_str(self.placeholder(&text[start..end], label));
            done = end;
        }
        out.push_str(&text[done..]);
        out
    }

    /// How many different values have been hidden so far.
    pub fn value_count(&self) -> usize {
        self.by_value.len()
    }

    fn detect(&self, text: &str, hit: &mut impl FnMut(Range<usize>, &'static str)) {
        for &(kind, find) in self.finders {
            for range in find(text) {
                hit(range, label(kind));
            }
        }
        self.find_known(text, hit);
        find_cut(text, hit);
    }

    /// Finds values that were masked before, also where no finder sees them: glued to other
    /// text, in another letter case, or with a number split differently.
    fn find_known(&self, text: &str, hit: &mut impl FnMut(Range<usize>, &'static str)) {
        if self.by_value.is_empty() {
            return;
        }
        let lower = text.to_ascii_lowercase();
        let compact = Compact::new(text);
        // Sorted, so that overlapping values are always merged the same way.
        let mut known: Vec<(&str, &str)> = self
            .by_placeholder
            .iter()
            .map(|(placeholder, value)| (placeholder.as_str(), value.0.as_str()))
            .collect();
        known.sort_unstable();
        for (placeholder, value) in known {
            let Some(label) = LABELS
                .into_iter()
                .find(|label| placeholder[2..].starts_with(label))
                .filter(|label| *label != LITERAL)
            else {
                continue;
            };
            let mut folded = View::new(value, false).text.clone();
            let mut needle = folded.to_ascii_lowercase();
            for (at, _) in lower.match_indices(&needle) {
                hit(at..at + needle.len(), label);
            }
            needle.zeroize();
            let mut key: String = folded
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_uppercase())
                .collect();
            if label == PHONE {
                // The national number, however the prefix was written.
                key.drain(..key.len().saturating_sub(MIN_KEY));
            }
            if label != EMAIL && key.len() >= MIN_KEY {
                for (at, _) in compact.text.match_indices(&key) {
                    let range = compact.starts[at]..compact.starts[at + key.len() - 1] + 1;
                    hit(range, label);
                }
            }
            key.zeroize();
            folded.zeroize();
        }
    }

    /// Whether a model reply holds a placeholder that was altered or made up, so it cannot be
    /// restored. `raw` is the reply as received, `sent` the text the model was given; a look-alike
    /// copied from there is the user's own text.
    pub fn has_damaged_placeholder(&self, raw: &str, sent: &str) -> bool {
        let fold = |text: &str| View::new(text, false).text.to_ascii_uppercase();
        // The session's own part never appears in restored text.
        if fold(&self.restore(raw)).contains(&format!("_{}", self.nonce.to_ascii_uppercase())) {
            return true;
        }
        let sent = fold(&self.without_placeholders(sent));
        let raw = fold(&self.without_placeholders(raw));
        LABELS.iter().chain(&["\u{130}BAN"]).any(|label| {
            raw.match_indices(label).any(|(at, _)| {
                let before = raw[..at].trim_end_matches(' ');
                let tail = &raw[at + label.len()..];
                let after = tail.trim_start_matches([' ', '_', '-', '\\']);
                let digits =
                    after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
                let underscore = tail[..tail.len() - after.len()].contains('_');
                let opened = before.ends_with("[[") || before.ends_with("{{");
                // `[[TCKN]]`: the number was dropped.
                let bare = before.ends_with("[[") && tail.trim_start().starts_with("]]");
                if !bare && (digits == 0 || !(underscore || opened)) {
                    return false;
                }
                let start = if opened { before.len() - 2 } else { at };
                let end = if bare {
                    raw.len() - tail.trim_start().len() + 2
                } else {
                    raw.len() - after.len() + digits
                };
                !sent.contains(&raw[start..end])
            })
        })
    }

    /// `text` with this session's placeholders blanked out.
    fn without_placeholders(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut done = 0;
        for (start, _) in text.match_indices('[') {
            if start < done {
                continue;
            }
            if let Token::Full(len) = self.token(&text[start..])
                && self.by_placeholder.contains_key(&text[start..start + len])
            {
                out.push_str(&text[done..start]);
                out.push(' ');
                out.push('\0');
                done = start + len;
            }
        }
        out.push_str(&text[done..]);
        out
    }

    /// Puts the real values back. Unknown placeholders stay as they are.
    pub fn restore(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        self.restore_into(text, true, &mut out);
        out
    }

    /// Restores every string and object key, however deeply nested.
    pub fn restore_json(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.restore(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.restore_json(item)),
            Value::Object(map) => {
                *map = mem::take(map)
                    .into_iter()
                    .map(|(key, mut item)| {
                        self.restore_json(&mut item);
                        (self.restore(&key), item)
                    })
                    .collect();
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }

    fn placeholder(&mut self, value: &str, label: &'static str) -> &str {
        if !self.by_value.contains_key(value) {
            let count = self.counts.entry(label).or_default();
            *count += 1;
            let placeholder = format!("[[{label}_{count}_{}]]", self.nonce);
            self.by_placeholder
                .insert(placeholder.clone(), Secret(value.to_owned()));
            self.by_value.insert(Secret(value.to_owned()), placeholder);
        }
        &self.by_value[value]
    }

    /// Restores into `out` and returns how many bytes of `text` were consumed. Unless `last`,
    /// a possible placeholder at the end is left unconsumed.
    fn restore_into(&self, text: &str, last: bool, out: &mut String) -> usize {
        let mut done = 0;
        let mut from = 0;
        while let Some(start) = text[from..].find('[').map(|at| from + at) {
            from = start + 1;
            if self.by_placeholder.is_empty() {
                break;
            }
            match self.token(&text[start..]) {
                Token::Full(len) => {
                    if let Some(value) = self.by_placeholder.get(&text[start..start + len]) {
                        out.push_str(&text[done..start]);
                        out.push_str(&value.0);
                        done = start + len;
                        from = done;
                    }
                }
                Token::Partial if !last => {
                    out.push_str(&text[done..start]);
                    return start;
                }
                Token::Partial | Token::No => {}
            }
        }
        out.push_str(&text[done..]);
        text.len()
    }

    /// Whether `text` starts with `[[LABEL_number_nonce]]`, or with the beginning of one.
    fn token(&self, text: &str) -> Token {
        let text = text.as_bytes();
        let mut at = 0;
        // Consumes `part`, or stops at the end of a text that ends inside it.
        let mut expect = |part: &str| -> Result<(), Token> {
            let rest = &text[at..];
            if rest.starts_with(part.as_bytes()) {
                at += part.len();
                Ok(())
            } else if part.as_bytes().starts_with(rest) {
                Err(Token::Partial)
            } else {
                Err(Token::No)
            }
        };

        if let Err(token) = expect("[[") {
            return token;
        }
        let rest = &text[2..];
        let Some(label) = LABELS
            .iter()
            .find(|label| rest.starts_with(label.as_bytes()) || label.as_bytes().starts_with(rest))
        else {
            return Token::No;
        };
        if let Err(token) = expect(label).and_then(|()| expect("_")) {
            return token;
        }
        let start = 2 + label.len() + 1;
        let digits = text[start..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if start + digits == text.len() && digits <= MAX_DIGITS {
            return Token::Partial;
        }
        if digits == 0 || digits > MAX_DIGITS {
            return Token::No;
        }
        let tail = format!("_{}]]", self.nonce);
        let rest = &text[start + digits..];
        if rest.starts_with(tail.as_bytes()) {
            Token::Full(start + digits + tail.len())
        } else if tail.as_bytes().starts_with(rest) {
            Token::Partial
        } else {
            Token::No
        }
    }
}

/// Four characters starting with a letter, so no date or number in a file name looks like one.
fn nonce(seed: u64) -> String {
    let mut out = String::new();
    let letter = b'a' + (seed >> 12) as u8 % 6;
    let _ = write!(out, "{}{:03x}", char::from(letter), seed & 0xfff);
    out
}

/// A text as a reader would understand it, with the way back to the original.
struct View {
    text: String,
    /// The original range behind every byte of `text`.
    from: Vec<Range<usize>>,
}

impl View {
    fn new(original: &str, underscores: bool) -> Self {
        let mut text = String::with_capacity(original.len());
        let mut from = Vec::with_capacity(original.len());
        let mut at = 0;
        while let Some(first) = original[at..].chars().next() {
            let (c, len) = match first {
                '\\' => unescape(&original[at..]),
                c => (c, c.len_utf8()),
            };
            let c = match c {
                // Full-width forms of ASCII.
                '\u{ff01}'..='\u{ff5e}' => shifted(c, 0xff01, '!'),
                // Arabic-Indic digits.
                '\u{660}'..='\u{669}' => shifted(c, 0x660, '0'),
                '\u{6f0}'..='\u{6f9}' => shifted(c, 0x6f0, '0'),
                '\u{a0}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => ' ',
                '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
                // Invisible characters disappear.
                '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}' => {
                    at += len;
                    continue;
                }
                c => c,
            };
            let c = if underscores && c == '_' { ' ' } else { c };
            text.push(c);
            from.extend(std::iter::repeat_n(at..at + len, c.len_utf8()));
            at += len;
        }
        Self { text, from }
    }

    fn original(&self, range: Range<usize>) -> Range<usize> {
        match (
            self.from.get(range.start),
            range
                .end
                .checked_sub(1)
                .and_then(|last| self.from.get(last)),
        ) {
            (Some(first), Some(last)) => first.start..last.end,
            _ => 0..0,
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

fn shifted(c: char, from: u32, to: char) -> char {
    char::from_u32(u32::from(c) - from + u32::from(to)).unwrap_or(c)
}

/// Reads the JSON escape at the start of `text`, also one that was escaped again. Returns the
/// character it stands for and its length; anything else is just a backslash.
fn unescape(text: &str) -> (char, usize) {
    let slashes = text.len() - text.trim_start_matches('\\').len();
    let rest = &text[slashes..];
    match rest.as_bytes().first() {
        Some(b'u') => {
            let code = rest
                .get(1..5)
                .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .and_then(char::from_u32);
            match code {
                Some(c) => (c, slashes + 5),
                None => ('\\', 1),
            }
        }
        Some(b'/') => ('/', slashes + 1),
        Some(b'n' | b'r') => ('\n', slashes + 1),
        Some(b't') => ('\t', slashes + 1),
        _ => ('\\', 1),
    }
}

/// Hides what is left of a value that shortening cut in half: enough of an identity number
/// gives away the rest, because its last digits are checksums.
fn find_cut(text: &str, hit: &mut impl FnMut(Range<usize>, &'static str)) {
    for (end, _) in text.match_indices(CUT) {
        let head = &text[..end];
        let run = head.len()
            - head
                .trim_end_matches(|c: char| c.is_ascii_digit() || " -./()+".contains(c))
                .len();
        let tail = &head[head.len() - run..];
        if tail.bytes().filter(u8::is_ascii_digit).count() >= MIN_CUT_DIGITS {
            let trimmed = tail.trim_start_matches([' ', '-', '.', '/', ')']);
            let mut start = end - trimmed.len();
            let country = start.checked_sub(2).and_then(|at| head.get(at..start));
            if country.is_some_and(|code| code.eq_ignore_ascii_case("TR")) {
                start -= 2;
            }
            hit(start..end, LITERAL);
        }
        let word = head.rsplit(char::is_whitespace).next().unwrap_or("");
        if word.contains('@') {
            hit(end - word.len()..end, LITERAL);
        }
    }
}

/// A text without the separators people put inside numbers.
struct Compact {
    text: String,
    /// The offset in the original of every byte of an ASCII character in `text`.
    starts: Vec<usize>,
}

impl Compact {
    fn new(original: &str) -> Self {
        let mut text = String::with_capacity(original.len());
        let mut starts = Vec::with_capacity(original.len());
        let mut skipped = 0;
        for (at, c) in original.char_indices() {
            if matches!(
                c,
                ' ' | '\t' | '\u{a0}' | '-' | '.' | '/' | '(' | ')' | '_' | '*'
            ) {
                skipped += 1;
                continue;
            }
            if skipped > MAX_SEPARATORS {
                text.push('|');
                starts.push(at);
            }
            skipped = 0;
            text.push(c.to_ascii_uppercase());
            starts.extend(std::iter::repeat_n(at, c.len_utf8()));
        }
        Self { text, starts }
    }
}

impl Drop for Compact {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

/// Records a match. One that overlaps earlier matches widens them, so no part stays readable.
fn add(
    found: &mut BTreeMap<usize, (usize, &'static str)>,
    text: &str,
    range: Range<usize>,
    label: &'static str,
) {
    let Range { mut start, mut end } = range;
    end = end.min(text.len());
    if start >= end {
        return;
    }
    // A faulty range is widened rather than left to panic with the text in the message.
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    while !text.is_char_boundary(end) {
        end += 1;
    }
    let mut label = label;
    while let Some((&other_start, &(other_end, other_label))) = found
        .range(..end)
        .next_back()
        .filter(|(_, (other_end, _))| *other_end > start)
    {
        found.remove(&other_start);
        start = start.min(other_start);
        end = end.max(other_end);
        label = other_label;
    }
    found.insert(start, (end, label));
}

/// Restores a reply that arrives in pieces. Use one per stream of text.
///
/// Only a tail that may still become a placeholder is held back.
#[derive(Default)]
pub struct StreamRestorer {
    pending: String,
}

impl fmt::Debug for StreamRestorer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamRestorer").finish_non_exhaustive()
    }
}

impl StreamRestorer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next piece and returns the text that is ready to show.
    pub fn push(&mut self, session: &Session, delta: &str) -> String {
        self.pending.push_str(delta);
        let mut out = String::with_capacity(self.pending.len());
        let consumed = session.restore_into(&self.pending, false, &mut out);
        self.pending.drain(..consumed);
        out
    }

    /// Returns whatever is still held back. Call it when the stream ends.
    pub fn finish(&mut self, session: &Session) -> String {
        session.restore(&mem::take(&mut self.pending))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    // Made-up values, matched as whole words by the test finders.
    const ID: &str = "ID-ALPHA";
    const ID_2: &str = "ID-BRAVO";
    const MAIL: &str = "kişi@örnek.test";

    fn all_of(text: &str, words: &[&str]) -> Vec<Range<usize>> {
        let mut ranges: Vec<_> = words
            .iter()
            .flat_map(|word| text.match_indices(word))
            .map(|(at, found)| at..at + found.len())
            .collect();
        ranges.sort_by_key(|range| range.start);
        ranges
    }

    fn ids(text: &str) -> Vec<Range<usize>> {
        all_of(text, &[ID, ID_2])
    }

    fn mails(text: &str) -> Vec<Range<usize>> {
        all_of(text, &[MAIL])
    }

    const TEST_FINDERS: &[(Kind, Finder)] = &[(Kind::Email, mails), (Kind::Tckn, ids)];

    fn session() -> Session {
        Session::with_finders(TEST_FINDERS)
    }

    fn name(session: &Session, label: &str, n: usize) -> String {
        format!("[[{label}_{n}_{}]]", session.nonce)
    }

    #[test]
    fn same_value_keeps_its_placeholder() {
        let mut s = session();
        let first = s.mask(&format!("{ID}, {MAIL}, {ID_2}, {ID}"));
        let (a, b) = (name(&s, TCKN, 1), name(&s, TCKN, 2));
        let mail = name(&s, EMAIL, 1);
        assert_eq!(first, format!("{a}, {mail}, {b}, {a}"));
        assert_eq!(s.mask(&format!("yine {ID_2}")), format!("yine {b}"));
        assert_eq!(s.mask(&format!("{ID}, {MAIL}, {ID_2}, {ID}")), first);
    }

    #[test]
    fn restoring_is_exact() {
        let mut s = session();
        for text in [
            String::new(),
            "düz metin [[ ] [ ][".to_owned(),
            format!("{ID}{ID_2}{MAIL}"),
            format!("şğü [{ID}] [[{ID}]] [[TCKN_{ID}"),
        ] {
            let masked = s.mask(&text);
            assert!(!masked.contains(ID) && !masked.contains(MAIL));
            assert_eq!(s.restore(&masked), text);
        }
    }

    #[test]
    fn placeholders_from_elsewhere_are_not_filled_in() {
        let mut s = session();
        s.mask(ID);
        let text = "[TCKN_1] [[TCKN_1]] [[TCKN_1_zzzz]] {{TCKN_1}} [[TCKN_99999999999_x]]";
        assert_eq!(s.mask(text), text);
        assert_eq!(s.restore(text), text);
    }

    #[test]
    fn document_text_that_guesses_a_placeholder_stays_itself() {
        let mut s = session();
        s.mask(ID);
        // One that exists, and one that will only exist later.
        let guess = format!("{} [{}", name(&s, TCKN, 1), name(&s, TCKN, 2));
        let masked = s.mask(&guess);
        s.mask(ID_2);
        assert_eq!(
            masked,
            format!("{} [{}", name(&s, LITERAL, 1), name(&s, LITERAL, 2))
        );
        assert_eq!(s.restore(&masked), guess);
    }

    #[test]
    fn unknown_placeholders_stay() {
        let mut s = session();
        s.mask(ID);
        let unknown = format!("{} [{}", name(&s, TCKN, 2), name(&s, IBAN, 1));
        assert_eq!(s.restore(&unknown), unknown);
    }

    #[test]
    fn sessions_do_not_share_values() {
        let mut first = session();
        let mut other = session();
        // Nonces are random, so make sure these two differ.
        while other.nonce == first.nonce {
            other = session();
        }
        let masked = first.mask(ID);
        other.mask(ID_2);
        assert_eq!(other.restore(&masked), masked);
    }

    #[test]
    fn overlapping_matches_become_one_so_nothing_stays_readable() {
        fn wide(text: &str) -> Vec<Range<usize>> {
            all_of(text, &["abcd"])
        }
        fn narrow(text: &str) -> Vec<Range<usize>> {
            all_of(text, &["cdef", "bc", "gh"])
        }
        let mut s = Session::with_finders(&[(Kind::Iban, wide), (Kind::Phone, narrow)]);
        let masked = s.mask("abcdef gh");
        assert_eq!(
            masked,
            format!("{} {}", name(&s, IBAN, 1), name(&s, PHONE, 1))
        );
        assert_eq!(s.restore(&masked), "abcdef gh");
        let mut s = Session::with_finders(&[(Kind::Phone, narrow), (Kind::Iban, wide)]);
        assert_eq!(s.mask("abcd"), name(&s, PHONE, 1));
    }

    #[test]
    fn the_real_finders_hide_a_class_list_and_restore_it() {
        let text =
            "Ali,10000000146,0532 555 12 34,ali@example.com,85\nTR330006100519786457841326 500 TL";
        let mut s = Session::new();
        let masked = s.mask(text);
        for secret in ["10000000146", "555 12 34", "example.com", "0006100519"] {
            assert!(!masked.contains(secret), "{masked}");
        }
        assert!(
            masked.contains(",85\n") && masked.ends_with(" 500 TL"),
            "{masked}"
        );
        assert_eq!(s.restore(&masked), text);
    }

    #[test]
    fn faulty_ranges_do_not_panic() {
        #[allow(clippy::single_range_in_vec_init)]
        fn broken(_: &str) -> Vec<Range<usize>> {
            vec![1..99]
        }
        let mut s = Session::with_finders(&[(Kind::Phone, broken)]);
        let masked = s.mask("şş");
        assert_eq!(s.restore(&masked), "şş");
    }

    #[test]
    fn json_is_restored_at_every_depth() {
        let mut s = session();
        let a = s.mask(ID);
        let mail = s.mask(MAIL);
        let mut value = json!({
            "path": format!("kayıt-{a}.txt"),
            "rows": [[a.clone(), 3, null, true], { a.clone(): mail }],
        });
        s.restore_json(&mut value);
        assert_eq!(
            value,
            json!({
                "path": format!("kayıt-{ID}.txt"),
                "rows": [[ID, 3, null, true], { ID: MAIL }],
            })
        );
    }

    fn stream(s: &Session, chunks: &[&str]) -> String {
        let mut restorer = StreamRestorer::new();
        let mut out: String = chunks.iter().map(|c| restorer.push(s, c)).collect();
        out.push_str(&restorer.finish(s));
        out
    }

    #[test]
    fn every_split_restores_like_the_whole_text() {
        let mut s = session();
        let masked = s.mask(&format!("ö {ID} [x] [[{MAIL}{ID_2}]] son"));
        let text = format!(
            "{masked} [{} [[TCKN_9 {} [[TC",
            name(&s, TCKN, 1),
            name(&s, IBAN, 1)
        );
        let whole = s.restore(&text);
        let cuts: Vec<usize> = (0..=text.len())
            .filter(|&at| text.is_char_boundary(at))
            .collect();
        for (i, &a) in cuts.iter().enumerate() {
            for &b in &cuts[i..] {
                let chunks = [&text[..a], &text[a..b], &text[b..]];
                assert_eq!(stream(&s, &chunks), whole, "cut at {a} and {b}");
            }
        }
        let chars: Vec<String> = text.chars().map(String::from).collect();
        let chars: Vec<&str> = chars.iter().map(String::as_str).collect();
        assert_eq!(stream(&s, &chars), whole);
    }

    #[test]
    fn only_a_possible_placeholder_is_held_back() {
        let mut s = session();
        let placeholder = s.mask(ID);
        let mut restorer = StreamRestorer::new();
        for end in 1..placeholder.len() {
            let mut restorer = StreamRestorer::new();
            assert_eq!(restorer.push(&s, &placeholder[..end]), "", "{end}");
            assert_eq!(restorer.finish(&s), &placeholder[..end]);
        }
        for text in ["a[0] = b", "[[not", "[[TCKN_x", "[[TCKN_1_-", "[link]"] {
            assert_eq!(restorer.push(&s, text), text);
        }
        assert_eq!(restorer.push(&s, "son ["), "son ");
        assert_eq!(restorer.push(&s, "1]"), "[1]");
        assert_eq!(restorer.push(&s, &placeholder), ID);
    }

    #[test]
    fn a_session_without_values_holds_nothing_back() {
        let s = session();
        let mut restorer = StreamRestorer::new();
        assert_eq!(restorer.push(&s, "[["), "[[");
    }

    #[test]
    fn a_known_value_is_found_where_the_finders_miss_it() {
        let mut s = Session::new();
        s.mask("10000000146, 0532 123 45 67, ali@example.com, TR330006100519786457841326");
        for text in [
            "kayit10000000146x",
            "100.000.001.46 ve 100 000 001 46",
            "no:905321234567999",
            "(532) 123-45-67",
            "5 3 2 1 2 3 4 5 6 7",
            "xxALI@Example.COMyy",
            "tr33 0006 1005 1978 6457 8413 26ek",
            "TR33-0006-1005-1978-6457-8413-26",
        ] {
            let masked = s.mask(text);
            let digits: String = masked
                .split("[[")
                .map(|part| part.split_once("]]").map_or(part, |(_, rest)| rest))
                .flat_map(|part| part.chars().filter(char::is_ascii_alphanumeric))
                .collect();
            for secret in ["10000000146", "5321234567", "example", "0006100519"] {
                assert!(
                    !digits.to_ascii_lowercase().contains(secret),
                    "{text} -> {masked}"
                );
            }
            assert_eq!(s.restore(&masked), text);
        }
        // Digits spread over separate lines are not one number.
        let apart = "1000000\n0146 ve 100    00000146";
        assert_eq!(s.mask(apart), apart);
    }

    #[test]
    fn altered_and_invented_placeholders_are_noticed() {
        let mut s = session();
        let good = s.mask(ID);
        let nonce = s.nonce.clone();
        for bad in [
            format!("[TCKN_1_{nonce}]"),
            format!("[[TCKN_1_{nonce}]"),
            format!("TCKN_1_{nonce}"),
            format!("[[TCKN_2_{nonce}]]"),
            format!("[[AD_1_{nonce}]]"),
            "[[TCKN_1]]".to_owned(),
            "[[ tckn 1 ]]".to_owned(),
            "{{TELEFON_3}}".to_owned(),
            "TCKN\\_1".to_owned(),
            "[[TCKN]]".to_owned(),
            "[[ iban ]]".to_owned(),
            "［［TCKN_1］］".to_owned(),
            r"\u005b\u005bTCKN_1\u005d\u005d".to_owned(),
            format!("TCKN_1_{}", nonce.to_ascii_uppercase()),
            "\u{130}BAN_1".to_owned(),
            format!("{good} {{{{EPOSTA-1}}}}"),
        ] {
            assert!(s.has_damaged_placeholder(&bad, &good), "{bad}");
        }
        for fine in [
            good.clone(),
            format!("a{good}b [[{good}]]"),
            "[Telefon 1] ve iban 2 satır, [[link]], TCKN: 5".to_owned(),
        ] {
            assert!(!s.has_damaged_placeholder(&fine, &good), "{fine}");
        }
        // A look-alike the user wrote is theirs to copy.
        let theirs = "şablon: [[TCKN_1]] ve TELEFON_2";
        assert!(!s.has_damaged_placeholder(theirs, theirs));
    }

    /// The text as a reader would see it, without the placeholders.
    fn readable(masked: &str) -> String {
        let text: String = masked
            .split("[[")
            .map(|part| part.split_once("]]").map_or(part, |(_, rest)| rest))
            .collect();
        View::new(&text, true)
            .text
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    }

    #[test]
    fn disguised_values_are_hidden_and_come_back_as_written() {
        for text in [
            // Full-width and Arabic-Indic digits.
            "１０００００００１４６",
            "١٠٠٠٠٠٠٠١٤٦",
            // Spaces that are not the space bar, and invisible characters.
            "100\u{a0}000\u{202f}001\u{2009}46",
            "1000\u{200b}0000\u{ad}146",
            // JSON escapes, once and twice.
            r#"{"no":"\u0031\u0030000000146"}"#,
            r#"{\"no\":\"\\u0031\\u0030000000146\"}"#,
            r#"{"iban":"TR33\u00200006 1005 1978 6457 8413 26"}"#,
            r#"{"posta":"ali\u0040example.com"}"#,
            "ali＠example．com",
            // File names.
            "ali_0532_555_12_34.pdf",
            "0532\u{2011}555\u{2013}12 34",
        ] {
            let mut s = Session::new();
            let masked = s.mask(text);
            let shown = readable(&masked);
            for secret in ["10000000146", "5321234", "5555", "example", "0006100519"] {
                assert!(!shown.contains(secret), "{text} -> {masked}");
            }
            assert!(masked.contains("[["), "{text}");
            assert_eq!(s.restore(&masked), text);
        }
    }

    #[test]
    fn a_known_value_is_found_when_disguised() {
        let mut s = Session::new();
        s.mask("10000000146 ve ali@example.com");
        for text in [
            "x１０００００００１４６x",
            "no\\u003110000000146x",
            "x1000\u{200b}0000146y",
            "xxali\\u0040EXAMPLE.comyy",
        ] {
            let masked = s.mask(text);
            assert!(!readable(&masked).contains("0000000146"), "{masked}");
            assert!(!readable(&masked).contains("example"), "{masked}");
            assert_eq!(s.restore(&masked), text);
        }
    }

    #[test]
    fn what_is_left_of_a_shortened_value_is_hidden() {
        let mut s = Session::new();
        for (text, rest) in [
            ("Ali 1000000014…", "1000000014"),
            ("IBAN TR33 0006 1005 19…\n[kısaltıldı]", "0006"),
            ("Tel: 0532 555 1…", "555"),
            ("Adres: ali.kaya@exam…", "kaya"),
        ] {
            let masked = s.mask(text);
            assert!(!masked.contains(rest), "{masked}");
            assert_eq!(s.restore(&masked), text);
        }
        for text in ["Sayfa 12…", "bekliyoruz… 2026 yılında"] {
            assert_eq!(s.mask(text), text);
        }
    }

    #[test]
    fn placeholders_follow_the_seed_and_never_look_like_a_number() {
        let text = "10000000146, ali@example.com";
        let masked = Session::seeded("merhaba").mask(text);
        assert_eq!(Session::seeded("merhaba").mask(text), masked);
        assert_ne!(Session::seeded("başka").mask(text), masked);
        for number in 0..200 {
            let s = Session::seeded(&number.to_string());
            assert!(s.nonce.len() == 4 && s.nonce.starts_with(|c| ('a'..='f').contains(&c)));
        }
    }

    #[test]
    fn debug_output_shows_no_values() {
        let mut s = session();
        s.mask(&format!("{ID} {MAIL}"));
        let shown = format!("{s:?} {s:#?}");
        for secret in [ID, MAIL, s.nonce.as_str()] {
            assert!(!shown.contains(secret));
        }
        assert!(shown.contains("masked_values: 2"));
    }
}
