//! Words the user chooses to hide, such as names, which no finder can recognize.
//!
//! An entry is found as a whole word, in any letter case, with or without the Turkish letters
//! it was written with, and with Turkish endings. The ending stays outside the match.
//!
//! Where it is unclear whether a word is the entry with an ending or another word, it is hidden:
//! hiding too much costs the model a word, which comes back unchanged, while missing costs
//! privacy. So "Ali" also hides the start of "Aliye", and "Can" of "cana". Derivations are not
//! endings: "canlı", "cancel" and "Alişan" stay.
//!
//! # Known misses
//!
//! - One word of a longer entry on its own; [`Added::not_hidden_alone`] lists them.
//! - An entry typed without Turkish letters does not find the text with them.
//! - Nicknames and derived forms: "Ayşecik", "Canlar" is found but "Canlı" is not.
//! - Names that lose a vowel ("Nehir", "Nehri") and words glued together ("AyşeYılmaz").
//! - A name broken by a hyphen at a line end, by two line breaks, or by other punctuation,
//!   and names written with `%` or HTML encoding.
//! - Fewer than four letters left of a name before a "…".

use std::fmt;
use std::ops::Range;

use zeroize::Zeroize;

use crate::engine::{View, looks_like_placeholder};
use crate::known::Trie;

/// Most entries a list holds.
pub const MAX_ENTRIES: usize = 200;
/// Most characters in one entry.
pub const MAX_CHARS: usize = 100;
/// Fewest letters and digits in one entry.
pub const MIN_CHARS: usize = 2;
/// Fewest characters of an entry that are hidden right before a "…".
const MIN_CUT: usize = 4;
/// Longer than any chain of endings that is recognized.
const MAX_ENDING: usize = 24;
/// Stands for a gap that no entry reaches across.
const GAP: char = '\u{1}';

/// Why an entry was refused. The messages never repeat the entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HideError {
    Empty,
    TooShort,
    TooLong,
    NoLetters,
    Placeholder,
    Full,
}

impl fmt::Display for HideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "Gizlenecek bir sözcük yazmadın.",
            Self::TooShort => "Bu çok kısa. En az 2 harflik bir sözcük yaz.",
            Self::TooLong => "Bu çok uzun. En fazla 100 karakterlik bir ad ya da ifade yaz.",
            Self::NoLetters => {
                "Yalnızca rakam ya da noktalama eklenemez. İçinde en az bir harf olan bir sözcük yaz."
            }
            Self::Placeholder => "Bu bir gizli bilgi koduna benziyor, listeye eklenemez.",
            Self::Full => "Liste dolu (en fazla 200 sözcük). Yeni eklemek için birini çıkar.",
        })
    }
}

impl std::error::Error for HideError {}

/// What adding an entry did.
#[derive(Default, Eq, PartialEq)]
pub struct Added {
    /// False if the list already had it.
    pub new: bool,
    /// Words of the entry that stay readable when they appear without the rest. Show them and
    /// ask whether to add them too.
    pub not_hidden_alone: Vec<String>,
}

impl fmt::Debug for Added {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Added")
            .field("new", &self.new)
            .field("not_hidden_alone", &self.not_hidden_alone.len())
            .finish()
    }
}

struct Entry {
    /// As the user wrote it, with single spaces.
    shown: String,
    /// Folded for comparing.
    key: String,
}

impl Drop for Entry {
    fn drop(&mut self) {
        self.shown.zeroize();
        self.key.zeroize();
    }
}

struct Needle {
    letters: Vec<char>,
    /// The last consonant was softened, as in "Mehmet" and "Mehmedi".
    soft: bool,
}

impl Drop for Needle {
    fn drop(&mut self) {
        self.letters.zeroize();
    }
}

/// The user's own list. It lives in memory only and is wiped when dropped.
#[derive(Default)]
pub struct HideList {
    entries: Vec<Entry>,
    needles: Vec<Needle>,
    /// The needles without their Turkish marks, each tagged with its index.
    trie: Trie<usize>,
}

impl fmt::Debug for HideList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HideList")
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl HideList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries as written, in the order they were added. Only for showing to the user.
    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.shown.as_str())
    }

    pub fn add(&mut self, entry: &str) -> Result<Added, HideError> {
        if entry.trim().chars().count() > MAX_CHARS {
            return Err(HideError::TooLong);
        }
        let mut shown = entry.split_whitespace().collect::<Vec<_>>().join(" ");
        shown.truncate(shown.trim_end_matches([',', ';', ':', ' ']).len());
        let key = key(&shown);
        let checked = if key.is_empty() {
            Err(HideError::Empty)
        } else if looks_like_placeholder(&shown) {
            Err(HideError::Placeholder)
        } else if !key.chars().any(char::is_alphabetic) {
            Err(HideError::NoLetters)
        } else if key.chars().filter(|c| c.is_alphanumeric()).count() < MIN_CHARS {
            Err(HideError::TooShort)
        } else {
            Ok(())
        };
        let new = !self.entries.iter().any(|entry| entry.key == key);
        let mut entry = Entry { shown, key };
        checked?;
        if new && self.entries.len() >= MAX_ENTRIES {
            return Err(HideError::Full);
        }
        let words: Vec<&str> = entry.shown.split(' ').collect();
        let not_hidden_alone = words
            .iter()
            .filter(|_| words.len() > 1)
            .filter(|word| {
                word.chars().any(char::is_alphabetic)
                    && word.chars().filter(|c| c.is_alphanumeric()).count() >= MIN_CHARS
            })
            .filter(|word| {
                let word = self::key(word);
                !self.entries.iter().any(|entry| entry.key == word)
            })
            .map(|word| word.trim_end_matches([',', ';', ':']).to_owned())
            .collect();
        if new {
            self.insert(&entry.key);
            self.entries.push(Entry {
                shown: std::mem::take(&mut entry.shown),
                key: std::mem::take(&mut entry.key),
            });
        }
        Ok(Added {
            new,
            not_hidden_alone,
        })
    }

    /// Removes an entry, however its letter case was typed. False if there was none.
    pub fn remove(&mut self, entry: &str) -> bool {
        let mut wanted = key(entry
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_end_matches([',', ';', ':', ' ']));
        let found = self.entries.iter().position(|entry| entry.key == wanted);
        wanted.zeroize();
        let Some(found) = found else {
            return false;
        };
        self.entries.remove(found);
        self.needles.clear();
        self.trie = Trie::default();
        let mut entries = std::mem::take(&mut self.entries);
        for entry in &entries {
            self.insert(&entry.key);
        }
        self.entries.append(&mut entries);
        true
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn insert(&mut self, key: &str) {
        let letters: Vec<char> = key.chars().collect();
        if let Some(soft) = softened(&letters) {
            self.push(Needle {
                letters: soft,
                soft: true,
            });
        }
        self.push(Needle {
            letters,
            soft: false,
        });
    }

    fn push(&mut self, needle: Needle) {
        let skeleton = needle.letters.iter().copied().map(plain).collect();
        self.trie.insert(skeleton, self.needles.len());
        self.needles.push(needle);
    }

    /// The ranges of `view` to hide, unordered and possibly overlapping.
    pub(crate) fn find(&self, view: &View, hit: &mut impl FnMut(Range<usize>)) {
        if self.entries.is_empty() {
            return;
        }
        let folded = Folded::new(view.text());
        let letters = &folded.letters;
        let mut skeleton = String::with_capacity(letters.len());
        // The letter every byte of the skeleton belongs to.
        let mut index = Vec::with_capacity(letters.len());
        for (at, &letter) in letters.iter().enumerate() {
            let letter = plain(letter);
            skeleton.push(letter);
            index.extend(std::iter::repeat_n(at, letter.len_utf8()));
        }
        self.trie.find_overlapping(&skeleton, |at, len, &id| {
            let needle = &self.needles[id];
            let (start, end) = (index[at], index[at + len - 1] + 1);
            if same(&letters[start..end], &needle.letters)
                && starts_word(letters, start)
                && ends_word(letters, end, needle.soft)
            {
                hit(folded.range(start..end));
            }
        });
        for (cut, _) in letters
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == '\u{2026}')
        {
            // Only where a word starts, the earliest first, so that text full of "…" stays cheap.
            let start = (cut.saturating_sub(MAX_CHARS)..(cut + 1).saturating_sub(MIN_CUT))
                .filter(|&start| starts_word(letters, start))
                .find(|&start| {
                    let left = &letters[start..cut];
                    self.needles.iter().any(|needle| {
                        needle
                            .letters
                            .get(..left.len())
                            .is_some_and(|head| same(left, head))
                    })
                });
            if let Some(start) = start {
                hit(folded.range(start..cut));
            }
        }
        skeleton.zeroize();
    }
}

/// How an entry is compared: folded, with single spaces.
fn key(entry: &str) -> String {
    let view = View::new(entry, false);
    let folded = Folded::new(view.text());
    let mut key: String = folded
        .letters
        .iter()
        // Only the text may leave the dot of a capital `I` open.
        .map(|&c| if c == 'I' { 'ı' } else { c })
        .collect();
    let trimmed = key.trim().to_owned();
    key.zeroize();
    trimmed
}

/// A text folded letter by letter: Turkish lower case, marks joined to their letter and every
/// gap between two words as one space. A capital `I` stays, because text typed without Turkish
/// letters uses it for both `ı` and `İ`.
struct Folded {
    letters: Vec<char>,
    ranges: Vec<Range<usize>>,
}

impl Folded {
    fn new(text: &str) -> Self {
        let mut letters: Vec<char> = Vec::with_capacity(text.len());
        let mut ranges: Vec<Range<usize>> = Vec::with_capacity(text.len());
        let mut chars = text.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let mut end = at + c.len_utf8();
            // A hyphen between two letters or digits joins words, as in a file name. One
            // that starts a list item or stands alone does not.
            if c == '-'
                && letters.last().is_some_and(|c| c.is_alphanumeric())
                && chars
                    .peek()
                    .is_some_and(|&(_, next)| next.is_alphanumeric())
            {
                letters.push(' ');
                ranges.push(at..end);
                continue;
            }
            if c.is_whitespace() || c == '_' {
                let mut breaks = usize::from(c == '\n');
                let mut underscores = usize::from(c == '_');
                while let Some(&(next_at, next)) = chars.peek() {
                    if !(next.is_whitespace() || next == '_') {
                        break;
                    }
                    breaks += usize::from(next == '\n');
                    underscores += usize::from(next == '_');
                    end = next_at + next.len_utf8();
                    chars.next();
                }
                letters.push(if breaks <= 1 && underscores <= 1 {
                    ' '
                } else {
                    GAP
                });
                ranges.push(at..end);
                continue;
            }
            let mut letter = c;
            while let Some(&(next_at, mark @ '\u{300}'..='\u{36f}')) = chars.peek() {
                letter = composed(letter, mark);
                end = next_at + mark.len_utf8();
                chars.next();
            }
            letters.push(match letter {
                'I' => 'I',
                '\u{130}' => 'i',
                '\'' | '\u{2018}' | '\u{2019}' | '\u{2bc}' | '\u{b4}' | '`' | '\u{2032}' => '\'',
                c => c.to_lowercase().next().unwrap_or(c),
            });
            ranges.push(at..end);
        }
        Self { letters, ranges }
    }

    fn range(&self, letters: Range<usize>) -> Range<usize> {
        self.ranges[letters.start].start..self.ranges[letters.end - 1].end
    }
}

impl Drop for Folded {
    fn drop(&mut self) {
        self.letters.zeroize();
    }
}

/// The single character for a letter followed by a combining mark; an unknown mark is dropped.
fn composed(letter: char, mark: char) -> char {
    let (from, to) = match mark {
        '\u{300}' => ("aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
        '\u{301}' => ("aeiouAEIOU", "áéíóúÁÉÍÓÚ"),
        '\u{302}' => ("aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
        '\u{306}' => ("gG", "ğĞ"),
        '\u{307}' => ("iI", "i\u{130}"),
        '\u{308}' => ("aeiouAEIOU", "äëïöüÄËÏÖÜ"),
        '\u{327}' => ("csCS", "çşÇŞ"),
        _ => return letter,
    };
    from.chars()
        .zip(to.chars())
        .find(|&(from, _)| from == letter)
        .map_or(letter, |(_, to)| to)
}

/// A folded letter as typed without Turkish letters.
fn plain(letter: char) -> char {
    match letter {
        'ç' => 'c',
        'ğ' => 'g',
        'ı' | 'I' | 'î' | 'í' | 'ì' | 'ï' => 'i',
        'ö' | 'ô' | 'ó' | 'ò' => 'o',
        'ş' => 's',
        'ü' | 'û' | 'ú' | 'ù' => 'u',
        'â' | 'á' | 'à' | 'ä' => 'a',
        'ê' | 'é' | 'è' | 'ë' => 'e',
        c => c,
    }
}

/// Whether text letters read as the letters of an entry. Only the text may lack Turkish marks:
/// "Can" must not find "çan".
fn same(text: &[char], entry: &[char]) -> bool {
    text.len() == entry.len()
        && text
            .iter()
            .zip(entry)
            .all(|(&t, &e)| t == e || t == plain(e) || (t == 'I' && matches!(e, 'i' | 'ı')))
}

fn joined(left: char, right: char) -> bool {
    (left.is_alphabetic() && right.is_alphabetic()) || (left.is_numeric() && right.is_numeric())
}

fn starts_word(letters: &[char], start: usize) -> bool {
    start == 0 || !joined(letters[start - 1], letters[start])
}

fn ends_word(letters: &[char], end: usize, soft: bool) -> bool {
    let (Some(&last), Some(&next)) = (letters.get(end - 1), letters.get(end)) else {
        return true;
    };
    if !joined(last, next) {
        return true;
    }
    if !next.is_alphabetic() {
        return false;
    }
    let ending = &letters[end..];
    let len = ending
        .iter()
        .take(MAX_ENDING + 1)
        .take_while(|c| c.is_alphabetic())
        .count();
    len <= MAX_ENDING && (!soft || vowel(next)) && is_ending(0, &ending[..len], last)
}

/// The entry with its last consonant softened, as before an ending that starts with a vowel.
fn softened(letters: &[char]) -> Option<Vec<char>> {
    let (&last, head) = letters.split_last()?;
    if head.len() < 2 {
        return None;
    }
    let soft = match last {
        't' => 'd',
        'p' => 'b',
        'ç' => 'c',
        'k' if head.last() == Some(&'n') => 'g',
        'k' => 'ğ',
        _ => return None,
    };
    let mut out = head.to_vec();
    out.push(soft);
    Some(out)
}

fn vowel(c: char) -> bool {
    "aeıioöuüâîûI".contains(c)
}

#[derive(Clone, Copy)]
enum After {
    Vowel,
    Consonant,
    Any,
}

use After::{Any, Consonant as C, Vowel as V};

/// Noun endings in the order they can follow each other. `A` is a or e, `I` any close vowel,
/// `D` d or t, `J` c or ç and `S` ş.
const ENDINGS: [&[(&str, After)]; 7] = [
    // Plural and family.
    &[("lAr", Any), ("gil", Any)],
    // Possessive.
    &[
        ("m", V),
        ("n", V),
        ("mIz", V),
        ("nIz", V),
        ("sI", V),
        ("Im", C),
        ("In", C),
        ("ImIz", C),
        ("InIz", C),
        ("I", C),
    ],
    // Case. The forms with `n` follow a possessive, also one that is part of the entry.
    &[
        ("yI", V),
        ("yA", V),
        ("nIn", V),
        ("ylA", V),
        ("I", C),
        ("A", C),
        ("In", C),
        ("lA", C),
        ("DA", Any),
        ("DAn", Any),
        ("JA", Any),
        ("nI", V),
        ("nA", V),
        ("nDA", V),
        ("nDAn", V),
        ("nJA", V),
    ],
    &[("ki", Any)],
    // What follows "ki".
    &[("lAr", Any)],
    &[
        ("nIn", Any),
        ("nI", Any),
        ("nA", Any),
        ("nDA", Any),
        ("nDAn", Any),
        ("yA", Any),
        ("yI", Any),
        ("DA", Any),
        ("DAn", Any),
        ("lA", Any),
    ],
    // "To be".
    &[
        ("DIr", Any),
        ("yDI", V),
        ("ymIS", V),
        ("ysA", V),
        ("yken", V),
        ("DI", C),
        ("mIS", C),
        ("sA", C),
        ("ken", C),
    ],
];

/// Who is meant, only after "to be".
const PERSONS: [&str; 7] = ["m", "n", "k", "nIz", "lAr", "Im", "sIn"];

/// Whether `rest` is a chain of endings after a word ending in `before`.
fn is_ending(slot: usize, rest: &[char], before: char) -> bool {
    if rest.is_empty() {
        return true;
    }
    let Some(endings) = ENDINGS.get(slot) else {
        return false;
    };
    let copula = slot + 1 == ENDINGS.len();
    let taken = endings.iter().any(|&(ending, after)| {
        let fits = match after {
            V => vowel(before),
            C => !vowel(before),
            Any => true,
        };
        fits && eat(rest, ending).is_some_and(|(rest, last)| {
            if copula {
                rest.is_empty()
                    || PERSONS
                        .iter()
                        .any(|person| eat(rest, person).is_some_and(|(rest, _)| rest.is_empty()))
            } else {
                is_ending(slot + 1, rest, last)
            }
        })
    });
    taken || is_ending(slot + 1, rest, before)
}

/// Reads one ending off the start of `rest`; returns what follows and the last letter read.
fn eat<'a>(rest: &'a [char], ending: &str) -> Option<(&'a [char], char)> {
    let mut at = 0;
    for expected in ending.chars() {
        let &c = rest.get(at)?;
        let fits = match expected {
            'A' => matches!(c, 'a' | 'e'),
            'I' => matches!(c, 'ı' | 'i' | 'u' | 'ü' | 'I'),
            'i' => matches!(c, 'i' | 'I'),
            'D' => matches!(c, 'd' | 't'),
            'J' => matches!(c, 'c' | 'ç'),
            'S' => matches!(c, 'ş' | 's'),
            c2 => c == c2,
        };
        if !fits {
            return None;
        }
        at += 1;
    }
    Some((&rest[at..], rest[at.checked_sub(1)?]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(entries: &[&str]) -> HideList {
        let mut list = HideList::new();
        for entry in entries {
            list.add(entry).unwrap();
        }
        list
    }

    /// The hidden parts of `text`, joined.
    fn found(list: &HideList, text: &str) -> Vec<String> {
        let view = View::new(text, false);
        let mut ranges = Vec::new();
        list.find(&view, &mut |range| ranges.push(view.original(range)));
        ranges.sort_by_key(|range| (range.start, range.end));
        ranges.dedup();
        ranges
            .into_iter()
            .map(|range| text[range].to_owned())
            .collect()
    }

    #[test]
    fn a_hyphen_between_words_reads_as_a_space() {
        let names = list(&["Ayşe Yılmaz", "Ali-Can"]);
        for (text, hidden) in [
            ("ayse-yilmaz-dilekce", "ayse-yilmaz"),
            ("Ayşe-Yılmaz'a", "Ayşe-Yılmaz"),
            ("Ali Can", "Ali Can"),
            ("ali-can.txt", "ali-can"),
        ] {
            assert_eq!(found(&names, text), [hidden], "{text}");
        }
        for text in ["Ayşe - Yılmaz", "Ayşe--Yılmaz", "Ayşe -Yılmaz"] {
            assert!(found(&names, text).is_empty(), "{text}");
        }
    }

    #[test]
    fn turkish_endings_stay_outside_the_match() {
        let list = list(&["Ayşe", "Can", "Ali", "Mehmet", "Ahmet", "Atatürk İlkokulu"]);
        for (text, hidden) in [
            ("Ayşe'nin", "Ayşe"),
            ("Ayşe’ye", "Ayşe"),
            ("Ayşeye", "Ayşe"),
            ("AYŞE'YE", "AYŞE"),
            ("AYŞEYE", "AYŞE"),
            ("Ayşelerin", "Ayşe"),
            ("Ayşedeki", "Ayşe"),
            ("Ayşeninki", "Ayşe"),
            ("Ayşeyle", "Ayşe"),
            ("Ayşeymiş", "Ayşe"),
            ("Ayşedirler", "Ayşe"),
            ("Ayseye", "Ayse"),
            ("AYSE", "AYSE"),
            ("Canın", "Can"),
            ("Candan", "Can"),
            ("Canlarla", "Can"),
            ("Alinin", "Ali"),
            ("ALİ'NİN", "ALİ"),
            ("ALI", "ALI"),
            ("Mehmedi", "Mehmed"),
            ("Mehmede", "Mehmed"),
            ("MEHMEDİN", "MEHMED"),
            ("Mehmed'i", "Mehmed"),
            ("Mehmet'i", "Mehmet"),
            ("Ahmedi", "Ahmed"),
            ("Ahmetten", "Ahmet"),
            ("Atatürk İlkokulunda", "Atatürk İlkokulu"),
            ("ATATÜRK İLKOKULUNDAKİ", "ATATÜRK İLKOKULU"),
            ("Ataturk Ilkokulu'na", "Ataturk Ilkokulu"),
        ] {
            assert_eq!(found(&list, text), [hidden], "{text}");
        }
    }

    #[test]
    fn other_words_stay() {
        let list = list(&["Can", "Ali", "Ayşe", "Mehmet"]);
        for text in [
            "canlı",
            "Canlılık",
            "cancel",
            "canlandı",
            "Canan",
            "Caner",
            "Cansel",
            "Cankaya",
            "cansız",
            "can\u{131}ml\u{131}",
            "çan",
            "alışveriş",
            "alisveris",
            "Alişan",
            "Alisan",
            "Alican",
            "Salim",
            "Vali",
            "Alı",
            "Ayşegül",
            "Ayşenur",
            "Mehmetçik",
            "3Alix",
        ] {
            assert_eq!(found(&list, text), [""; 0], "{text}");
        }
    }

    #[test]
    fn unclear_words_are_hidden_rather_than_missed() {
        let list = list(&["Can", "Ali"]);
        for text in ["cana", "cani", "Aliye", "alim", "ALIN"] {
            assert_eq!(found(&list, text).len(), 1, "{text}");
        }
    }

    #[test]
    fn decomposed_letters_gaps_and_disguises() {
        let list = list(&["Ayşe Yılmaz", "İsmail Çağrı"]);
        for text in [
            "Ays\u{327}e Yılmaz",
            "I\u{307}smail C\u{327}ag\u{306}rı",
            "ayşe   yılmaz",
            "AYŞE\tYILMAZ",
            "Ayşe\r\n  Yılmaz",
            "Ayşe\u{a0}Yıl\u{200b}maz",
            "Ayşe_Yilmaz",
            r#"{"ad":"Ay\u015fe\nYılmaz"}"#,
        ] {
            assert_eq!(found(&list, text).len(), 1, "{text:?}");
        }
        for text in ["Ayşe\n\nYılmaz", "Ayşe, Yılmaz", "Ayşe__Yılmaz", "Ayşe"] {
            assert_eq!(found(&list, text), [""; 0], "{text:?}");
        }
        // Decomposed entry, composed text.
        let list = self::list(&["Go\u{308}nu\u{308}l"]);
        assert_eq!(found(&list, "Gönül"), ["Gönül"]);
    }

    #[test]
    fn what_is_left_of_a_cut_name_is_hidden() {
        let list = list(&["Mustafa Yıldırım"]);
        assert_eq!(found(&list, "Sayın Mustafa Yıld…"), ["Mustafa Yıld"]);
        assert_eq!(found(&list, "Must…"), ["Must"]);
        assert_eq!(found(&list, "Mus… bir de HaMusta…"), [""; 0]);
    }

    #[test]
    fn entries_are_checked_and_listed() {
        let mut list = HideList::new();
        for (entry, error) in [
            ("", HideError::Empty),
            ("  \n ", HideError::Empty),
            (",;", HideError::Empty),
            ("a", HideError::TooShort),
            ("a.", HideError::TooShort),
            ("12345", HideError::NoLetters),
            ("?!.-", HideError::NoLetters),
            ("[[GIZLI_1_c3fa]]", HideError::Placeholder),
            ("tckn_12", HideError::Placeholder),
            ("x ]] y", HideError::Placeholder),
            (&"a".repeat(101), HideError::TooLong),
        ] {
            assert_eq!(list.add(entry), Err(error), "{entry:?}");
            assert!(entry.trim().len() < 3 || !error.to_string().contains(entry.trim()));
        }
        assert!(list.is_empty());
        assert!(list.add(&"a".repeat(100)).unwrap().new);
        assert!(list.add(" Ayşe \n Yılmaz, ").unwrap().new);
        assert!(!list.add("AYŞE YILMAZ").unwrap().new);
        assert_eq!(list.entries().last(), Some("Ayşe Yılmaz"));
        for n in list.len()..MAX_ENTRIES {
            list.add(&format!("ad{n}x")).unwrap();
        }
        assert_eq!(list.add("fazla"), Err(HideError::Full));
        assert!(!list.add("ayşe yılmaz").unwrap().new);
    }

    #[test]
    fn parts_of_a_full_name_are_reported_and_removal_works() {
        let mut list = HideList::new();
        list.add("Ayşe").unwrap();
        let added = list.add("Ayşe Nur Yılmaz").unwrap();
        assert_eq!(added.not_hidden_alone, ["Nur", "Yılmaz"]);
        assert!(!format!("{added:?}").contains("Nur"));
        assert!(list.add("Can").unwrap().not_hidden_alone.is_empty());
        assert!(list.remove("AYŞE"));
        assert!(!list.remove("Ayşe"));
        assert_eq!(found(&list, "Ayşe ve Can"), ["Can"]);
        list.clear();
        assert_eq!(found(&list, "Ayşe Nur Yılmaz Can"), [""; 0]);
    }

    #[test]
    fn debug_output_shows_no_entry() {
        let list = list(&["Zeynep"]);
        let shown = format!("{list:?} {list:#?}");
        assert!(!shown.to_lowercase().contains("zeynep"), "{shown}");
        assert!(shown.contains("entries: 1"));
    }

    /// The same search done the slow way: every entry at every place.
    fn slowly(entries: &[String], text: &str) -> Vec<Range<usize>> {
        let lower = |c: char| match c {
            'İ' => 'i',
            'I' => 'ı',
            c => c.to_lowercase().next().unwrap_or(c),
        };
        let fits = |t: char, e: char| {
            let (t2, e) = (lower(t), lower(e));
            t2 == e || t2 == plain(e) || (t == 'I' && matches!(e, 'i' | 'ı'))
        };
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut found = Vec::new();
        for entry in entries {
            let entry: Vec<char> = entry.chars().collect();
            let mut needles = vec![(entry.clone(), false)];
            let lowered: Vec<char> = entry.iter().copied().map(lower).collect();
            needles.extend(softened(&lowered).map(|soft| (soft, true)));
            for (needle, soft) in needles {
                for start in 0..chars.len() {
                    let mut at = start;
                    let all = needle.iter().all(|&e| {
                        let Some(&(_, t)) = chars.get(at) else {
                            return false;
                        };
                        if e != ' ' {
                            at += 1;
                            return fits(t, e);
                        }
                        let gap: String = chars[at..]
                            .iter()
                            .map(|&(_, c)| c)
                            .take_while(|c| c.is_whitespace())
                            .collect();
                        at += gap.chars().count();
                        !gap.is_empty() && gap.matches('\n').count() <= 1
                    });
                    if !all || (start > 0 && chars[start - 1].1.is_alphabetic()) {
                        continue;
                    }
                    let ending: Vec<char> = chars[at..]
                        .iter()
                        .map(|&(_, c)| if c == 'I' { 'I' } else { lower(c) })
                        .take_while(|c| c.is_alphabetic())
                        .collect();
                    let whole = ending.is_empty()
                        || ((!soft || vowel(ending[0]))
                            && is_ending(0, &ending, lower(chars[at - 1].1)));
                    if whole {
                        let end = chars.get(at).map_or(text.len(), |&(at, _)| at);
                        found.push(chars[start].0..end);
                    }
                }
            }
        }
        found.sort_by_key(|range| (range.start, range.end));
        found.dedup();
        found
    }

    #[test]
    fn finds_what_a_slow_search_finds() {
        const ENTRIES: [&str; 10] = [
            "Ali", "Can", "Ayşe", "Mehmet", "Ali Can", "Işıl", "Ali Ali", "ahenk", "Çağ", "al",
        ];
        const PIECES: [&str; 32] = [
            "Ali", "ali", "ALI", "ALİ", "Can", "can", "Ayşe", "Ayse", "AYŞE", "Mehmet", "Mehmed",
            "Işıl", "ISIL", "isil", "aheng", "ahenk", "çağ", "Cag", "al", " ", " ", "  ", "\n",
            "'", ".", "e", "i", "nin", "lı", "de", "ye", "5",
        ];
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move |below: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below
        };
        let mut hits = 0;
        for round in 0..10_000 {
            let entries: Vec<String> = (0..1 + next(4))
                .map(|_| ENTRIES[next(ENTRIES.len())].to_owned())
                .collect();
            let mut list = HideList::new();
            for entry in &entries {
                list.add(entry).unwrap();
            }
            let text: String = (0..next(20)).map(|_| PIECES[next(PIECES.len())]).collect();
            let view = View::new(&text, false);
            let mut fast = Vec::new();
            list.find(&view, &mut |range| fast.push(view.original(range)));
            fast.sort_by_key(|range| (range.start, range.end));
            fast.dedup();
            assert_eq!(
                fast,
                slowly(&entries, &text),
                "{round}: {entries:?} {text:?}"
            );
            hits += fast.len();
        }
        assert!(hits > 1000, "{hits}");
    }
}
