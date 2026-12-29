//! Replaces personal data with placeholders and restores it in replies.
//!
//! A placeholder looks like `[[TCKN_1_c3fa]]`. The last part differs between conversations, and
//! text that already carries it is itself replaced by a `METIN` placeholder, so it comes back
//! unchanged instead of turning into somebody's data.
//!
//! The finders see the text as written and also as a reader would understand it: full-width
//! digits, unusual spaces, invisible characters, JSON escapes, `%40` in an address and
//! underscores folded away. A value that was hidden once is also found glued to other text,
//! split differently or wrapped onto the next line.
//!
//! Words the user wants hidden come from a [`HideList`] given to [`Session::mask_hiding`]. They
//! get a `GIZLI` placeholder for every way they are written, so each comes back as it was.
//! Where such a word overlaps a found value, the value keeps its placeholder and only what is
//! left of the word gets its own.
//!
//! # Limits
//!
//! These are left readable, because hiding them would also hide ordinary numbers or words:
//!
//! - An identity number that was never seen on its own and is glued to other digits: about one
//!   in a hundred longer numbers holds a run that passes the checksums.
//! - A new value broken across two lines, except an IBAN, a phone number written with its
//!   leading `0` or `+90`, and an identity number grouped 3-3-3-2. A new e-mail address or an
//!   identity number broken in the middle of its digits cannot be told from two words or two
//!   cells of a column.
//! - An identity number with any other separator, such as commas, or grouped by dots in another
//!   way than 3-3-3-2: that is how amounts and document numbers are written.
//! - A line break followed by more than a little indentation, or by a table border.
//! - Percent encoding other than a single `%40`.

use std::borrow::Borrow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt::{self, Write as _};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::mem;
use std::ops::Range;

use serde_json::Value;
use zeroize::Zeroize;

use crate::hide::HideList;
use crate::known::Trie;
use crate::{FINDERS, Finder, Kind};

const TCKN: &str = "TCKN";
const IBAN: &str = "IBAN";
const PHONE: &str = "TELEFON";
const EMAIL: &str = "EPOSTA";
/// Text that was already shaped like one of this session's placeholders.
const LITERAL: &str = "METIN";
/// A word from the user's own list.
const HIDDEN: &str = "GIZLI";
const LABELS: [&str; 6] = [TCKN, IBAN, PHONE, EMAIL, LITERAL, HIDDEN];
/// How the digits of a number that was broken across lines must be grouped to count.
const WRAPPED_PHONES: [&[usize]; 3] = [&[4, 3, 2, 2], &[4, 3, 4], &[2, 3, 3, 2, 2]];
const WRAPPED_TCKN: &[usize] = &[3, 3, 3, 2];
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
    /// The same values, folded for searching: as written in lower case, and without separators.
    as_written: Trie<Needle>,
    compacted: Trie<Needle>,
}

/// What a needle stands for.
struct Needle {
    placeholder: String,
    label: &'static str,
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
            as_written: Trie::default(),
            compacted: Trie::default(),
        }
    }

    /// Returns `text` with every found value replaced by its placeholder.
    pub fn mask(&mut self, text: &str) -> String {
        self.mask_with(text, None)
    }

    /// Like [`Session::mask`], and also hides the entries of `list`.
    ///
    /// What was hidden for the list stays restorable after the entry is removed, but is no
    /// longer hidden in text masked from then on.
    pub fn mask_hiding(&mut self, text: &str, list: &HideList) -> String {
        self.mask_with(text, Some(list))
    }

    fn mask_with(&mut self, text: &str, list: Option<&HideList>) -> String {
        let found = self.find_all(text, list);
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

    /// Where the values are: start offset to end offset and label.
    fn find_all(
        &self,
        text: &str,
        list: Option<&HideList>,
    ) -> BTreeMap<usize, (usize, &'static str)> {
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
        let plain = View::new(text, false);
        if plain.text != text {
            self.detect(&plain.text, &mut |range, label| {
                add(&mut found, text, plain.original(range), label)
            });
        }
        if plain.text.contains('_') {
            let view = View::new(text, true);
            self.detect(&view.text, &mut |range, label| {
                add(&mut found, text, view.original(range), label)
            });
        }
        self.find_wrapped(&plain.text, &mut |range, label| {
            add(&mut found, text, plain.original(range), label)
        });

        if let Some(list) = list {
            add_listed(&mut found, text, &plain, list);
        }
        found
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
        let mut lower = text.to_ascii_lowercase();
        let compact = Compact::new(text);
        let mut hits = Vec::new();
        self.as_written.find(&lower, |at, len, needle| {
            hits.push((needle, false, at..at + len));
        });
        lower.zeroize();
        self.compacted.find(&compact.text, |at, len, needle| {
            let range = compact.starts[at]..compact.starts[at + len - 1] + 1;
            hits.push((needle, true, range));
        });
        // By placeholder, so that overlapping values are always merged the same way.
        hits.sort_by(|a, b| (&a.0.placeholder, a.1).cmp(&(&b.0.placeholder, b.1)));
        for (needle, _, range) in hits {
            hit(range, needle.label);
        }
    }

    /// Finds what a line break cut in two. Numbers are read with a space for the break and must
    /// be written the usual way; known addresses are read with nothing for it.
    fn find_wrapped(&self, text: &str, hit: &mut impl FnMut(Range<usize>, &'static str)) {
        if !text.contains('\n') {
            return;
        }
        let spaced = Unwrapped::new(text, " ");
        for &(kind, find) in self.finders {
            if kind == Kind::Email {
                continue;
            }
            for range in find(&spaced.text) {
                let whole = spaced.original(range.clone());
                // One break: more than that is a column, not a wrapped value.
                if text[whole.clone()].matches('\n').count() != 1 {
                    continue;
                }
                let found = &spaced.text[range];
                let groups: Vec<usize> = found
                    .split(|c: char| !c.is_ascii_digit())
                    .map(str::len)
                    .filter(|&len| len > 0)
                    .collect();
                let usual = match kind {
                    Kind::Iban => true,
                    Kind::Phone => {
                        found.trim_start_matches('(').starts_with(['0', '+'])
                            && WRAPPED_PHONES.contains(&groups.as_slice())
                    }
                    Kind::Tckn => groups == WRAPPED_TCKN,
                    Kind::Email => false,
                };
                if usual {
                    hit(whole, label(kind));
                }
            }
        }
        let joined = Unwrapped::new(text, "");
        let mut lower = joined.text.to_ascii_lowercase();
        self.as_written.find(&lower, |at, len, needle| {
            let whole = joined.original(at..at + len);
            if needle.label == EMAIL && text[whole.clone()].contains('\n') {
                hit(whole, EMAIL);
            }
        });
        lower.zeroize();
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
        // Folding everything that was sent is only worth it once something looks wrong.
        let folded = OnceCell::new();
        let raw = fold(&self.without_placeholders(raw));
        let dotted = ["\u{130}BAN", "G\u{130}ZL\u{130}"];
        LABELS.iter().chain(&dotted).any(|label| {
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
                !folded
                    .get_or_init(|| fold(&self.without_placeholders(sent)))
                    .contains(&raw[start..end])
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
            self.remember(value, &placeholder, label);
            self.by_placeholder
                .insert(placeholder.clone(), Secret(value.to_owned()));
            self.by_value.insert(Secret(value.to_owned()), placeholder);
        }
        &self.by_value[value]
    }

    /// Makes a new value findable by `find_known`.
    fn remember(&mut self, value: &str, placeholder: &str, label: &'static str) {
        // A list entry is matched as a whole word only, and may be removed again.
        if label == LITERAL || label == HIDDEN {
            return;
        }
        let needle = || Needle {
            placeholder: placeholder.to_owned(),
            label,
        };
        let mut folded = View::new(value, false);
        self.as_written
            .insert(folded.text.to_ascii_lowercase(), needle());
        let mut key: String = folded
            .text
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        folded.text.zeroize();
        if label == PHONE {
            // The national number, however the prefix was written.
            key.drain(..key.len().saturating_sub(MIN_KEY));
        }
        if label != EMAIL && key.len() >= MIN_KEY {
            self.compacted.insert(key, needle());
        } else {
            key.zeroize();
        }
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

/// The byte ranges [`Session::mask`] would hide in `text` as a whole. A value found once
/// is also looked for where it is written differently, as later in a conversation.
pub fn value_spans(text: &str) -> Vec<Range<usize>> {
    let mut session = Session::new();
    session.mask(text);
    session
        .find_all(text, None)
        .into_iter()
        .map(|(start, (mut end, _))| {
            // What shortening cut in half is only recognised with its mark.
            if text[end..].starts_with(CUT) {
                end += CUT.len_utf8();
            }
            start..end
        })
        .collect()
}

/// Four characters starting with a letter, so no date or number in a file name looks like one.
fn nonce(seed: u64) -> String {
    let mut out = String::new();
    let letter = b'a' + (seed >> 12) as u8 % 6;
    let _ = write!(out, "{}{:03x}", char::from(letter), seed & 0xfff);
    out
}

/// Adds the list's matches around what was already found, so that nothing of them stays
/// readable and a found value keeps its own placeholder.
fn add_listed(
    found: &mut BTreeMap<usize, (usize, &'static str)>,
    text: &str,
    plain: &View,
    list: &HideList,
) {
    let mut listed = BTreeMap::new();
    list.find(plain, &mut |range| {
        add(&mut listed, text, plain.original(range), HIDDEN);
    });
    for (start, (end, label)) in listed {
        let mut from = start;
        let mut taken: Vec<Range<usize>> = found
            .range(..end)
            .rev()
            .take_while(|&(_, &(other_end, _))| other_end > start)
            .map(|(&other_start, &(other_end, _))| other_start..other_end)
            .collect();
        taken.reverse();
        taken.push(end..end);
        for other in taken {
            if other.start > from && text[from..other.start].chars().any(char::is_alphanumeric) {
                found.insert(from, (other.start, label));
            }
            from = from.max(other.end);
        }
    }
}

/// Whether text is shaped like a placeholder, or a piece of one.
pub(crate) fn looks_like_placeholder(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    upper.contains("[[")
        || upper.contains("]]")
        || LABELS.iter().any(|label| {
            upper.match_indices(label).any(|(at, _)| {
                upper[at + label.len()..]
                    .strip_prefix('_')
                    .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            })
        })
}

/// A text as a reader would understand it, with the way back to the original.
pub(crate) struct View {
    text: String,
    /// The original range behind every byte of `text`.
    from: Vec<Range<usize>>,
}

impl View {
    pub(crate) fn new(original: &str, underscores: bool) -> Self {
        let mut text = String::with_capacity(original.len());
        let mut from = Vec::with_capacity(original.len());
        let mut at = 0;
        while let Some(first) = original[at..].chars().next() {
            let (c, len) = match first {
                '\\' => unescape(&original[at..]),
                '%' if is_encoded_at(&text, &original[at..]) => ('@', 3),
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

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn original(&self, range: Range<usize>) -> Range<usize> {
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

/// Whether `rest` starts with a `%40` that stands for the `@` of an address. A percentage,
/// as in "%40 indirim", has no name right before it.
fn is_encoded_at(before: &str, rest: &str) -> bool {
    before.ends_with(|c: char| c.is_ascii_alphanumeric() || "._+-".contains(c))
        && rest
            .strip_prefix("%40")
            .is_some_and(|domain| domain.starts_with(|c: char| c.is_ascii_alphabetic()))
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
                ' ' | '\t' | '\r' | '\n' | '\u{a0}' | '-' | '.' | '/' | '(' | ')' | '_' | '*'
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

/// A text with every single line break, and the indentation around it, replaced by `glue`.
/// Blank lines stay.
struct Unwrapped {
    text: String,
    /// The offset in the original of every byte of `text`.
    starts: Vec<usize>,
}

impl Unwrapped {
    fn new(original: &str, glue: &str) -> Self {
        let mut text = String::with_capacity(original.len());
        let mut starts = Vec::with_capacity(original.len());
        let mut at = 0;
        while let Some(c) = original[at..].chars().next() {
            let rest = &original[at..];
            let blank = rest.len() - rest.trim_start_matches([' ', '\t', '\r', '\n']).len();
            if blank > 0 {
                let gap = &rest[..blank];
                let kept = if gap.matches('\n').count() == 1 {
                    glue
                } else {
                    gap
                };
                text.push_str(kept);
                starts.extend((0..kept.len()).map(|i| at + i.min(blank - 1)));
                at += blank;
            } else {
                text.push(c);
                starts.extend(at..at + c.len_utf8());
                at += c.len_utf8();
            }
        }
        Self { text, starts }
    }

    /// The original range of a match, which starts and ends on something that was kept.
    fn original(&self, range: Range<usize>) -> Range<usize> {
        match (self.starts.get(range.start), range.end.checked_sub(1)) {
            (Some(&start), Some(last)) if last < self.starts.len() => start..self.starts[last] + 1,
            _ => 0..0,
        }
    }
}

impl Drop for Unwrapped {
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
        // Too far apart to be one number.
        let apart = "1000000\n\n\n\n0146 ve 100    00000146";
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
    fn listed_words_are_hidden_and_restored_as_written() {
        let mut list = HideList::new();
        list.add("Ayşe").unwrap();
        list.add("Mehmet").unwrap();
        let mut s = Session::new();
        let text = "Ayşe'nin notu, AYŞEYE ve Mehmedi; alışveriş. Ayşe";
        let masked = s.mask_hiding(text, &list);
        let ayse = name(&s, HIDDEN, 1);
        assert_eq!(
            masked,
            format!(
                "{ayse}'nin notu, {}YE ve {}i; alışveriş. {ayse}",
                name(&s, HIDDEN, 2),
                name(&s, HIDDEN, 3)
            )
        );
        assert_eq!(s.restore(&masked), text);
        // Endings the model chose itself.
        assert_eq!(
            s.restore(&format!("{ayse}'ye {ayse}den")),
            "Ayşe'ye Ayşeden"
        );
        // A listed word is not searched for inside other words, and can be taken back.
        assert_eq!(s.mask("Ayşe xAyşex"), "Ayşe xAyşex");
        list.remove("Ayşe");
        assert_eq!(s.mask_hiding("Ayşe", &list), "Ayşe");
        assert_eq!(s.restore(&ayse), "Ayşe");
    }

    #[test]
    fn listed_placeholders_stream_and_damage_is_noticed() {
        let mut list = HideList::new();
        list.add("Ayşe").unwrap();
        let mut s = Session::new();
        let masked = s.mask_hiding("Ayşe", &list);
        let reply = format!("Sayın {masked}'ye [");
        for cut in (0..=reply.len()).filter(|&at| reply.is_char_boundary(at)) {
            assert_eq!(
                stream(&s, &[&reply[..cut], &reply[cut..]]),
                "Sayın Ayşe'ye ["
            );
        }
        for bad in ["[GIZLI_1]", "[[gizli_7]]", "[[G\u{130}ZL\u{130}_1]]"] {
            assert!(s.has_damaged_placeholder(bad, &masked), "{bad}");
        }
        assert!(!s.has_damaged_placeholder("gizli 1 belge", &masked));
    }

    #[test]
    fn a_listed_word_over_a_found_value_leaves_nothing_readable() {
        let mut list = HideList::new();
        for entry in ["Kimlik 100", "46 nolu", "example", "Zeynep"] {
            list.add(entry).unwrap();
        }
        let mut s = Session::new();
        let text = "Zeynep Kimlik 100 000 001 46 ve 100 000 001 46 nolu, zeynep@example.com";
        let masked = s.mask_hiding(text, &list);
        let shown = readable(&masked);
        for secret in ["zeynep", "kimlik", "100", "146", "nolu", "example"] {
            assert!(!shown.contains(secret), "{masked}");
        }
        assert!(masked.contains("[[TCKN_") && masked.contains("[[EPOSTA_"));
        assert_eq!(s.restore(&masked), text);
    }

    #[test]
    fn text_shaped_like_a_placeholder_is_not_broken_up_by_the_list() {
        let mut list = HideList::new();
        list.add("GIZLI").unwrap();
        let mut s = Session::new();
        let guess = format!("[[GIZLI_1_{}]]", s.nonce);
        let masked = s.mask_hiding(&guess, &list);
        assert_eq!(masked, name(&s, LITERAL, 1));
        assert_eq!(s.restore(&masked), guess);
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

    /// The search as it was before the trie: every value on its own.
    fn one_by_one(s: &Session, text: &str) -> Vec<(Range<usize>, &'static str)> {
        let lower = text.to_ascii_lowercase();
        let compact = Compact::new(text);
        let mut known: Vec<_> = s.by_placeholder.iter().collect();
        known.sort_unstable_by_key(|(placeholder, _)| placeholder.as_str());
        let mut hits = Vec::new();
        for (placeholder, value) in known {
            let Some(label) = LABELS
                .into_iter()
                .find(|label| placeholder[2..].starts_with(label))
                .filter(|label| *label != LITERAL)
            else {
                continue;
            };
            let folded = View::new(&value.0, false).text.clone();
            let needle = folded.to_ascii_lowercase();
            for (at, _) in lower.match_indices(&needle) {
                hits.push((at..at + needle.len(), label));
            }
            let mut key: String = folded
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_uppercase())
                .collect();
            if label == PHONE {
                key.drain(..key.len().saturating_sub(MIN_KEY));
            }
            if label != EMAIL && key.len() >= MIN_KEY {
                for (at, _) in compact.text.match_indices(&key) {
                    let range = compact.starts[at]..compact.starts[at + key.len() - 1] + 1;
                    hits.push((range, label));
                }
            }
        }
        hits
    }

    #[test]
    fn known_values_are_found_as_when_searched_one_by_one() {
        const PIECES: [&str; 30] = [
            "10000000146",
            "100.000.001.46",
            "1000000",
            "0146",
            "0532 123 45 67",
            "532-123-4567",
            "+90",
            "5321234567",
            "ali@example.com",
            "ALI@Example.com",
            "ali@example.co",
            "xali@example.com",
            "aa@aa.aa",
            "aa",
            ".",
            "TR33",
            "0006 1005 1978 6457 8413 26",
            "330006100519786457841326",
            " ",
            "-",
            "\n",
            "\t",
            "_",
            "@",
            "ş",
            "😀",
            "７",
            "[[",
            "a",
            "1",
        ];
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = move |below: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below
        };
        let mut hits = 0;
        for _ in 0..300 {
            let mut s = Session::new();
            for _ in 0..6 {
                let text: String = (0..next(40)).map(|_| PIECES[next(PIECES.len())]).collect();
                s.mask(&text);
                let text: String = (0..next(40)).map(|_| PIECES[next(PIECES.len())]).collect();
                let mut found = Vec::new();
                s.find_known(&text, &mut |range, label| found.push((range, label)));
                assert_eq!(found, one_by_one(&s, &text), "{text:?}");
                hits += found.len();
            }
        }
        assert!(hits > 1000, "{hits}");
    }

    #[test]
    fn an_identity_number_grouped_with_dots_is_hidden() {
        let mut s = Session::new();
        for text in ["100.000.001 46", "No: 100.000.001.46", "100 000 001 46"] {
            let masked = s.mask(text);
            assert!(!readable(&masked).contains("100000001"), "{masked}");
            assert_eq!(s.restore(&masked), text);
        }
    }

    #[test]
    fn values_wrapped_onto_two_lines_are_hidden() {
        for text in [
            "IBAN: TR33 0006 1005 19\n78 6457 8413 26",
            "IBAN: TR3300061005\r\n   19786457841326",
            "Tel: 0532 555\n12 34",
            "Tel: 0532\n555 12 34",
            "Tel: +90 532\n  555 12 34",
            "Kimlik: 100.000\n001 46",
            "Kimlik: 100 000\n001 46",
            r#"{"not":"Tel: 0532 555\n12 34"}"#,
        ] {
            let mut s = Session::new();
            let masked = s.mask(text);
            let shown = readable(&masked.replace("\\n", " "));
            for secret in ["0006", "1978", "555", "001"] {
                assert!(!shown.contains(secret), "{text:?} -> {masked:?}");
            }
            assert_eq!(s.restore(&masked), text);
        }
    }

    #[test]
    fn a_known_value_is_found_across_a_line_break() {
        let mut s = Session::new();
        s.mask("10000000146, ali.veli@example.com");
        for text in [
            "1000000\n0146",
            "100000\r\n 00146",
            "ali.veli@exam\nple.com",
            "Ali.Veli@\n  example.com",
            "ali.\nveli@example.com",
        ] {
            let masked = s.mask(text);
            let shown = readable(&masked);
            assert!(
                !shown.contains("00146") && !shown.contains("ple.com"),
                "{masked:?}"
            );
            assert!(
                !shown.contains("example") && !shown.contains("veli"),
                "{masked:?}"
            );
            assert_eq!(s.restore(&masked), text);
        }
    }

    #[test]
    fn ordinary_numbers_on_neighbouring_lines_stay() {
        for text in [
            "1.250,00\n3.400,50\n12.500,00",
            "25.12.2026\n14.30\n2027",
            "Sayı: E-12345678-903.07.01\n2026/15",
            "Toplam 532 555\n12 34",
            "0532 555\n\n12 34",
            "1000000\n0146",
            "No 0532\n2026\n15 30",
            "100\n000\n001 46 TL, 12\n345",
        ] {
            assert_eq!(Session::new().mask(text), text, "{text:?}");
        }
    }

    #[test]
    fn a_percent_encoded_address_is_hidden_and_a_percentage_stays() {
        let mut s = Session::new();
        let text = "https://example.org/?posta=ali%40example.com&x=1";
        let masked = s.mask(text);
        assert!(!masked.contains("ali%40"), "{masked}");
        assert_eq!(s.restore(&masked), text);
        for text in [
            "KDV %40 olarak, artış%40,5 ve %40.example",
            "indirim:%40tl. net%40 oldu.",
        ] {
            assert_eq!(s.mask(text), text);
        }
    }
}
