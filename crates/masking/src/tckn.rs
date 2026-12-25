//! Turkish identity numbers (TC kimlik no).
//!
//! A number has 11 digits. The first digit is not 0 and the last two are
//! checksums. Digits may be grouped by single spaces ("123 4567 8901"), and grouped
//! 3-3-3-2 also by dots ("123.456.789.50", "123.456.789 50"). Amounts group their digits
//! from the right, so they never look like that.
//! Letters and punctuation next to a number do not block it, so "TCKN:123..."
//! and "123...'in" are masked. That includes `,` and `.` before another digit:
//! in comma separated tables the next cell is often a grade. A digit run longer
//! than 11 digits never matches.

use std::ops::Range;

const LEN: usize = 11;

/// Byte ranges of every valid identity number in `text`.
pub fn find(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let groups = digit_groups(bytes);

    let mut found = Vec::new();
    let mut first = 0;
    while first < groups.len() {
        match match_from(bytes, &groups, first).or_else(|| match_dotted(bytes, &groups, first)) {
            Some(last) => {
                found.push(groups[first].start..groups[last].end);
                first = last + 1;
            }
            None => first += 1,
        }
    }
    found
}

/// Maximal runs of ASCII digits. Every byte in a run is a digit, so the
/// range ends are always char boundaries.
fn digit_groups(bytes: &[u8]) -> Vec<Range<usize>> {
    let mut groups = Vec::new();
    let mut start = None;
    for (index, byte) in bytes.iter().enumerate() {
        match (byte.is_ascii_digit(), start) {
            (true, None) => start = Some(index),
            (false, Some(begin)) => {
                groups.push(begin..index);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(begin) = start {
        groups.push(begin..bytes.len());
    }
    groups
}

/// Index of the last group of a valid number that starts at group `first`.
/// Groups must be joined by exactly one space to count as one number.
fn match_from(bytes: &[u8], groups: &[Range<usize>], first: usize) -> Option<usize> {
    let mut digits = [0u8; LEN];
    let mut count = 0;
    for index in first..groups.len() {
        if index > first && !is_joined(bytes, &groups[index - 1], &groups[index]) {
            return None;
        }
        for &byte in &bytes[groups[index].clone()] {
            if count == LEN {
                return None;
            }
            digits[count] = byte - b'0';
            count += 1;
        }
        if count == LEN {
            return is_valid(&digits).then_some(index);
        }
    }
    None
}

/// Like `match_from`, for the 3-3-3-2 grouping with a dot or a space between the groups.
fn match_dotted(bytes: &[u8], groups: &[Range<usize>], first: usize) -> Option<usize> {
    let four = groups.get(first..first + 4)?;
    let shaped = four.iter().map(ExactSizeIterator::len).eq([3, 3, 3, 2])
        && four.windows(2).all(|pair| {
            pair[1].start == pair[0].end + 1 && matches!(bytes[pair[0].end], b'.' | b' ')
        });
    // More dotted digits on either side make it a longer code.
    let (start, end) = (four.first()?.start, four.last()?.end);
    let longer = (start >= 2 && bytes[start - 1] == b'.' && bytes[start - 2].is_ascii_digit())
        || (bytes.get(end) == Some(&b'.') && bytes.get(end + 1).is_some_and(u8::is_ascii_digit));
    if !shaped || longer {
        return None;
    }
    let mut digits = [0u8; LEN];
    let all = four.iter().flat_map(|group| &bytes[group.clone()]);
    for (digit, &byte) in digits.iter_mut().zip(all) {
        *digit = byte - b'0';
    }
    is_valid(&digits).then_some(first + 3)
}

/// True when `next` follows `prev` after exactly one space.
fn is_joined(bytes: &[u8], prev: &Range<usize>, next: &Range<usize>) -> bool {
    next.start == prev.end + 1 && bytes.get(prev.end) == Some(&b' ')
}

/// Checks the first digit and both checksum digits.
fn is_valid(digits: &[u8; LEN]) -> bool {
    if digits[0] == 0 {
        return false;
    }
    let digit = |index: usize| i32::from(digits[index]);
    let odd = digit(0) + digit(2) + digit(4) + digit(6) + digit(8);
    let even = digit(1) + digit(3) + digit(5) + digit(7);
    let tenth = (odd * 7 - even).rem_euclid(10);
    let eleventh = (0..10).map(digit).sum::<i32>() % 10;
    digit(9) == tenth && digit(10) == eleventh
}

#[cfg(test)]
mod tests {
    use super::find;

    /// Builds a number with correct checksums from its first nine digits.
    fn with_checksums(first_nine: &str) -> String {
        let digits: Vec<i32> = first_nine.bytes().map(|b| i32::from(b - b'0')).collect();
        assert_eq!(digits.len(), 9);
        let odd = digits[0] + digits[2] + digits[4] + digits[6] + digits[8];
        let even = digits[1] + digits[3] + digits[5] + digits[7];
        let tenth = (odd * 7 - even).rem_euclid(10);
        let eleventh = (digits.iter().sum::<i32>() + tenth) % 10;
        format!("{first_nine}{tenth}{eleventh}")
    }

    /// Changes one digit of a number, so its checksum no longer holds.
    fn with_wrong_digit(number: &str, index: usize) -> String {
        let mut bytes = number.as_bytes().to_vec();
        bytes[index] = b'0' + (bytes[index] - b'0' + 1) % 10;
        String::from_utf8(bytes).expect("ASCII digits")
    }

    /// The text of every match, sliced from `text`. Slicing also checks that
    /// each range sits on char boundaries.
    fn matches(text: &str) -> Vec<&str> {
        find(text).into_iter().map(|range| &text[range]).collect()
    }

    fn sample() -> String {
        with_checksums("123456789")
    }

    #[test]
    fn finds_number_in_turkish_sentence_with_emoji() {
        let n = sample();
        let text = format!("Ayşe Hanım'ın TCKN'si {n}, ğüşıöç ve 😀 notu.");
        assert_eq!(matches(&text), vec![n.as_str()]);
    }

    #[test]
    fn finds_number_next_to_letters_and_punctuation() {
        let n = sample();
        for text in [
            format!("TCKN:{n}"),
            format!("{n}'in"),
            format!("({n})"),
            format!("A{n}B"),
            format!("Ahmet.{n}"),
            format!("ı😀{n}ç"),
        ] {
            assert_eq!(matches(&text), vec![n.as_str()], "text: {text}");
        }
    }

    #[test]
    fn skips_wrong_tenth_digit() {
        let n = sample();
        assert!(matches(&format!("No: {}", with_wrong_digit(&n, 9))).is_empty());
    }

    #[test]
    fn skips_wrong_eleventh_digit() {
        let n = sample();
        assert!(matches(&format!("No: {}", with_wrong_digit(&n, 10))).is_empty());
    }

    #[test]
    fn skips_leading_zero_even_with_valid_checksums() {
        let n = with_checksums("012345678");
        assert!(matches(&format!("No: {n}")).is_empty());
    }

    #[test]
    fn skips_digit_runs_longer_or_shorter_than_eleven() {
        let n = sample();
        for text in [
            format!("{n}5"),
            format!("5{n}"),
            format!("12{n}"),
            n[..10].to_string(),
            format!("{n}{n}"),
        ] {
            assert!(matches(&text).is_empty(), "text: {text}");
        }
    }

    #[test]
    fn finds_numbers_in_comma_separated_rows() {
        let n = sample();
        for text in [
            format!("Ali,{n},85"),
            format!("1,{n},70.5"),
            format!("{n}.2"),
        ] {
            assert_eq!(matches(&text), vec![n.as_str()], "text: {text}");
        }
    }

    #[test]
    fn finds_numbers_separated_by_space_tab_or_newline() {
        let a = sample();
        let b = with_checksums("987654321");
        for separator in [" ", "\t", "\n"] {
            let text = format!("{a}{separator}{b}");
            assert_eq!(
                matches(&text),
                vec![a.as_str(), b.as_str()],
                "separator: {separator:?}"
            );
        }
    }

    #[test]
    fn finds_number_grouped_by_single_spaces() {
        let n = sample();
        let grouped = format!("{} {} {}", &n[..3], &n[3..7], &n[7..]);
        assert_eq!(
            matches(&format!("Kimlik {grouped}.")),
            vec![grouped.as_str()]
        );
    }

    #[test]
    fn finds_number_grouped_3_3_3_2_by_dots_or_spaces() {
        let n = sample();
        let (a, b, c, d) = (&n[..3], &n[3..6], &n[6..9], &n[9..]);
        for grouped in [
            format!("{a}.{b}.{c} {d}"),
            format!("{a}.{b}.{c}.{d}"),
            format!("{a} {b} {c} {d}"),
        ] {
            for text in [
                format!("No: {grouped}."),
                format!("Ali,{grouped},85"),
                format!("3) {grouped}"),
            ] {
                assert_eq!(matches(&text), vec![grouped.as_str()], "{text}");
            }
        }
    }

    #[test]
    fn dotted_amounts_dates_and_codes_are_not_numbers() {
        let n = sample();
        let (a, b, c, d) = (&n[..3], &n[3..6], &n[6..9], &n[9..]);
        for text in [
            // Thousands separators count from the right.
            format!("{}.{}.{}.{} TL", &n[..2], &n[2..5], &n[5..8], &n[8..]),
            // Cents, not two more digits.
            format!("{a}.{b}.{c},{d} TL"),
            format!("{a}.{b}.{c}.{d}.7"),
            format!("7.{a}.{b}.{c}.{d}"),
            format!("{a}-{b}-{c}-{d}"),
            format!("{a}.{b}.{c}  {d}"),
            format!("{a}.{b}.{c}.{}", with_wrong_digit(&n, 10).split_off(9)),
            "25.12.2026 14.30".to_owned(),
            "E-12345678-903.07.01".to_owned(),
        ] {
            assert!(matches(&text).is_empty(), "{text}");
        }
    }

    #[test]
    fn skips_groups_joined_by_double_space() {
        let n = sample();
        let text = format!("{}  {}", &n[..4], &n[4..]);
        assert!(matches(&text).is_empty());
    }

    #[test]
    fn does_not_take_a_neighbouring_group_into_the_match() {
        let n = sample();
        assert_eq!(matches(&format!("{n} 2 kişi")), vec![n.as_str()]);
        assert_eq!(matches(&format!("2 {n}")), vec![n.as_str()]);
    }

    #[test]
    fn finds_several_numbers_in_order_without_overlap() {
        let numbers: Vec<String> = (0..3)
            .map(|i| with_checksums(&format!("10000000{i}")))
            .collect();
        let text = format!(
            "ilk {} ikinci {}; üçüncü {}",
            numbers[0], numbers[1], numbers[2]
        );
        let found = find(&text);
        assert_eq!(found.len(), 3);
        for window in found.windows(2) {
            assert!(window[0].end <= window[1].start);
        }
        let texts: Vec<&str> = found.iter().map(|range| &text[range.clone()]).collect();
        let expected: Vec<&str> = numbers.iter().map(String::as_str).collect();
        assert_eq!(texts, expected);
    }

    #[test]
    fn handles_empty_and_non_ascii_text_without_panicking() {
        assert!(find("").is_empty());
        assert!(find("ığüşöç 😀 ñ 日本語 ۱۲۳").is_empty());
    }

    #[test]
    fn finds_every_generated_number_and_rejects_its_wrong_checksum() {
        for i in 0..200 {
            let n = with_checksums(&format!("{:09}", 100_000_000 + i * 7_919));
            let text = format!("No: {n}");
            assert_eq!(matches(&text), vec![n.as_str()], "number: {n}");
            assert!(matches(&format!("No: {}", with_wrong_digit(&n, 10))).is_empty());
        }
    }
}
