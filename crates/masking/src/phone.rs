//! Turkish phone numbers.
//!
//! A phone number is a sequence of digit groups joined only by spaces, no-break
//! spaces, hyphens, dots, slashes or parentheses. Its national part has exactly
//! ten digits: a three-digit area code (2xx, 3xx, 4xx) or mobile prefix (5xx),
//! then seven subscriber digits. It may be prefixed with `0`, `+90`, `90`,
//! `0090` or `+90 (0)`.
//!
//! Choices made here:
//! - A bare run of ten digits with no prefix and no separators is matched only
//!   when it starts with 5 (mobile). Bare landline-looking runs are too close to
//!   reference and file numbers, so they are left alone.
//! - Unprefixed numbers with separators (`532 555 12 34`) are matched. A ten-digit
//!   candidate next to a lone digit is not, because it may be an identity number
//!   split by spaces.
//! - Amounts (`5.321.234,50 TL`) and dates do not fit the layout rules. A decimal
//!   part or a lira sign right after a candidate also rejects it.

use std::ops::Range;

/// The longest prefixed form: `0090` followed by ten digits.
const MAX_DIGITS: usize = 14;
const NATIONAL_DIGITS: usize = 10;

#[derive(Clone, Copy)]
struct Group {
    start: usize,
    end: usize,
    /// True when only separators sit between this group and the previous one.
    linked_prev: bool,
}

/// Byte ranges of every phone number in `text`.
pub fn find(text: &str) -> Vec<Range<usize>> {
    let groups = digit_groups(text);
    let mut found = Vec::new();
    let mut first = 0;
    while first < groups.len() {
        match longest_match(text, &groups, first) {
            Some((next, range)) => {
                found.push(range);
                first = next;
            }
            None => first += 1,
        }
    }
    found
}

/// Every maximal run of ASCII digits, marked when it is linked to the run before.
fn digit_groups(text: &str) -> Vec<Group> {
    let bytes = text.as_bytes();
    let mut groups: Vec<Group> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let linked_prev = groups
            .last()
            .is_some_and(|prev| text.get(prev.end..start).is_some_and(is_separator_gap));
        groups.push(Group {
            start,
            end: i,
            linked_prev,
        });
    }
    groups
}

fn is_separator_gap(gap: &str) -> bool {
    gap.chars().count() <= 3
        && gap
            .chars()
            .all(|c| matches!(c, ' ' | '\u{a0}' | '\u{202f}' | '-' | '.' | '/' | '(' | ')'))
}

/// The longest valid phone number that starts at group `first`, as the index of
/// the group after it and its byte range.
fn longest_match(text: &str, groups: &[Group], first: usize) -> Option<(usize, Range<usize>)> {
    let mut best = None;
    let mut digits = 0;
    for last in first..groups.len() {
        if last > first && !groups[last].linked_prev {
            break;
        }
        digits += groups[last].end - groups[last].start;
        if digits > MAX_DIGITS {
            break;
        }
        let candidate = (digits >= NATIONAL_DIGITS)
            .then(|| accept(text, groups, first, last + 1))
            .flatten();
        if let Some(range) = candidate {
            best = Some((last + 1, range));
        }
    }
    best
}

/// Checks the groups `first..after` as one phone number.
fn accept(text: &str, groups: &[Group], first: usize, after: usize) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let run = &groups[first..after];

    let mut digits = Vec::with_capacity(MAX_DIGITS);
    let mut group_ends = Vec::with_capacity(run.len());
    for group in run {
        digits.extend_from_slice(&bytes[group.start..group.end]);
        group_ends.push(digits.len());
    }
    let total = digits.len();
    let prefix_len = total.checked_sub(NATIONAL_DIGITS)?;

    let first_group = groups[first];
    let plus = first_group.start > 0 && bytes[first_group.start - 1] == b'+';
    let prefix_ok = match prefix_len {
        0 => true,
        1 => digits[0] == b'0',
        2 => digits.starts_with(b"90"),
        3 => digits.starts_with(b"900"),
        4 => digits.starts_with(b"0090"),
        _ => false,
    };
    if !prefix_ok || (plus && !matches!(prefix_len, 2 | 3)) {
        return None;
    }

    let national = &digits[prefix_len..];
    if !matches!(national[0], b'2'..=b'5') {
        return None;
    }

    // Group boundaries inside the national number, counted from its first digit.
    let cuts: Vec<usize> = group_ends
        .iter()
        .copied()
        .filter(|&end| end > prefix_len && end < total)
        .map(|end| end - prefix_len)
        .collect();
    let layout_ok = if cuts.is_empty() {
        // One unbroken run: fine after a prefix, or as a bare mobile number.
        prefix_len > 0 || national[0] == b'5'
    } else {
        let mut lengths = Vec::with_capacity(cuts.len() + 1);
        let mut from = 0;
        for &to in cuts.iter().chain(std::iter::once(&NATIONAL_DIGITS)) {
            lengths.push(to - from);
            from = to;
        }
        // Area code of three digits, then subscriber groups of two to four digits,
        // or a single group of seven.
        lengths[0] == 3
            && (lengths[1..] == [7] || lengths[1..].iter().all(|len| (2..=4).contains(len)))
    };
    if !layout_ok {
        return None;
    }

    let last_group = groups[after - 1];
    if prefix_len == 0 {
        let lone_before = first_group.linked_prev && is_lone_digit(&groups[first - 1]);
        let lone_after = groups
            .get(after)
            .is_some_and(|next| next.linked_prev && is_lone_digit(next));
        if lone_before || lone_after {
            return None;
        }
    }
    if money_suffix(text, last_group.end) {
        return None;
    }

    let mut start = first_group.start;
    if plus || (start > 0 && bytes[start - 1] == b'(') {
        start -= 1;
    }
    let open = bytes[start] == b'('
        || run
            .windows(2)
            .any(|pair| bytes[pair[0].end..pair[1].start].contains(&b'('));
    let mut stop = last_group.end;
    if open && bytes.get(stop) == Some(&b')') {
        stop += 1;
    }
    Some(start..stop)
}

fn is_lone_digit(group: &Group) -> bool {
    group.end - group.start == 1
}

/// True when the text right after a candidate shows it is an amount: a decimal
/// part (`,50` or `.50`), a lira sign or the word `TL` or `lira`.
fn money_suffix(text: &str, end: usize) -> bool {
    let rest = text.get(end..).unwrap_or("");
    let bytes = rest.as_bytes();
    if bytes.len() > 1 && matches!(bytes[0], b',' | b'.') && bytes[1].is_ascii_digit() {
        return true;
    }
    let tail = rest.trim_start_matches([' ', '\u{a0}', '\u{202f}']);
    tail.starts_with('₺')
        || ["tl", "lira"].iter().any(|word| {
            tail.get(..word.len())
                .is_some_and(|w| w.eq_ignore_ascii_case(word))
                && !tail
                    .get(word.len()..)
                    .unwrap_or("")
                    .starts_with(|c: char| c.is_alphabetic())
        })
}

#[cfg(test)]
mod tests {
    use super::find;

    fn matches(text: &str) -> Vec<&str> {
        find(text).into_iter().map(|range| &text[range]).collect()
    }

    #[test]
    fn mobile_numbers_in_common_forms() {
        for text in [
            "0532 555 12 34",
            "0 532 555 12 34",
            "0532-555-12-34",
            "0532.555.12.34",
            "0532/555 12 34",
            "0532\u{a0}555\u{a0}12\u{a0}34",
            "05325551234",
            "+90 532 555 12 34",
            "+905325551234",
            "+90 (532) 555 12 34",
            "+90 (0) 532 555 12 34",
            "90 532 555 12 34",
            "0090 532 555 12 34",
            "532 555 12 34",
            "5325551234",
            "(532) 555 12 34",
        ] {
            assert_eq!(matches(text), vec![text], "{text}");
        }
    }

    #[test]
    fn landline_numbers_in_common_forms() {
        for text in [
            "0212 555 12 34",
            "(0212) 555 12 34",
            "0 (212) 555 12 34",
            "+90 (212) 555 12 34",
            "0212 555 1234",
            "0312.555.12.34",
            "0242-555-12-34",
        ] {
            assert_eq!(matches(text), vec![text], "{text}");
        }
    }

    #[test]
    fn numbers_inside_turkish_and_emoji_text() {
        assert_eq!(
            matches("Müdürlüğe ulaşmak için 0532 555 12 34 numaralı telefonu arayın."),
            vec!["0532 555 12 34"]
        );
        assert_eq!(
            matches("📞 0212 555 12 34 ☎️ İşçi ÇĞÜŞÖ"),
            vec!["0212 555 12 34"]
        );
        assert_eq!(
            matches("Ali: 0532 555 12 34, Ayşe: 0212 555 12 34."),
            vec!["0532 555 12 34", "0212 555 12 34"]
        );
        assert_eq!(
            matches("Tel: +90 532 555 12 34."),
            vec!["+90 532 555 12 34"]
        );
        assert_eq!(matches("(0532 555 12 34)"), vec!["(0532 555 12 34)"]);
        assert_eq!(
            matches("0532 555 12 34 0212 555 12 34"),
            vec!["0532 555 12 34", "0212 555 12 34"]
        );
        assert_eq!(matches("Kod 12 0532 555 12 34"), vec!["0532 555 12 34"]);
        assert_eq!(matches("0532 555 12 34 5678"), vec!["0532 555 12 34"]);
    }

    #[test]
    fn identity_numbers_are_not_phones() {
        for text in [
            "23456789012",
            "TC 23456789012.",
            "234 567 89 01 2",
            "2 345 678 90 12",
            "234 567 890 12",
        ] {
            assert!(matches(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn iban_digits_are_not_phones() {
        for text in [
            "TR330006100519786457841326",
            "TR33 0006 1005 1978 6457 8413 26",
        ] {
            assert!(matches(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn amounts_are_not_phones() {
        for text in [
            "5.321.234,50 TL",
            "1.250.000,00 TL",
            "2.345.678.901",
            "5.321.234.567",
            "5321234567 TL",
            "5321234567,50",
            "532 555 1234,50 TL",
            "250.000 TL",
        ] {
            assert!(matches(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn dates_and_times_are_not_phones() {
        for text in [
            "25.12.2026",
            "25.12.2026 10:30",
            "25/12/2026 14 30",
            "2026-12-25 10 34",
            "12.03.2026 15 30",
            "25.12.2026 10 34",
        ] {
            assert!(matches(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn long_runs_bare_landlines_and_short_numbers_are_not_phones() {
        for text in [
            "0532555123456789",
            "905325551234567",
            "5325551234567890",
            "2125551234",
            "123 45 67",
            "0532 555",
            "",
        ] {
            assert!(matches(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn hostile_input_gives_valid_ranges() {
        const PIECES: [&str; 24] = [
            "0", "1", "2", "3", "5", "9", "+", "(", ")", " ", "\u{a0}", "-", ".", "/", ",", "T",
            "L", "ş", "İ", "ı", "₺", "📞", "\n", "\u{202f}",
        ];
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize
        };
        for _ in 0..3000 {
            let mut text = String::new();
            for _ in 0..next() % 40 {
                text.push_str(PIECES[next() % PIECES.len()]);
            }
            let mut previous_end = 0;
            for range in find(&text) {
                assert!(range.start >= previous_end, "{text:?}");
                assert!(range.start < range.end, "{text:?}");
                assert!(text.is_char_boundary(range.start), "{text:?}");
                assert!(text.is_char_boundary(range.end), "{text:?}");
                let digits = text[range.clone()]
                    .chars()
                    .filter(char::is_ascii_digit)
                    .count();
                assert!((10..=14).contains(&digits), "{text:?}");
                previous_end = range.end;
            }
        }
    }
}
