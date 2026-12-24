//! Turkish IBANs.

use std::ops::Range;

/// A Turkish IBAN has 26 characters: "TR", two check digits and 22 digits.
const IBAN_LEN: usize = 26;

/// Byte ranges of every valid IBAN in `text`.
///
/// A valid IBAN is "TR" followed by 24 digits whose ISO 13616 mod-97 check
/// passes. One space, no-break space or hyphen may sit between any two of its
/// characters. The range covers those separators but nothing around them.
pub fn find(text: &str) -> Vec<Range<usize>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut found = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        match match_at(&chars, start) {
            Some(last) => {
                let (last_at, last_char) = chars[last];
                found.push(chars[start].0..last_at + last_char.len_utf8());
                start = last + 1;
            }
            None => start += 1,
        }
    }
    found
}

/// Returns the index of the last character of an IBAN that starts at `chars[start]`.
fn match_at(chars: &[(usize, char)], start: usize) -> Option<usize> {
    if !matches!(chars[start].1, 'T' | 't') {
        return None;
    }
    let mut picked = [0usize; IBAN_LEN];
    let mut count = 0;
    let mut at = start;
    while count < IBAN_LEN {
        let c = chars.get(at)?.1;
        if c.is_ascii_alphanumeric() {
            picked[count] = at;
            count += 1;
            at += 1;
        } else if is_separator(c) {
            // A separator must sit between two characters of the IBAN.
            if !chars.get(at + 1)?.1.is_ascii_alphanumeric() {
                return None;
            }
            at += 1;
        } else {
            return None;
        }
    }
    let last = picked[IBAN_LEN - 1];
    if continues_digit_run(chars, last + 1) || !is_valid(chars, &picked) {
        return None;
    }
    Some(last)
}

/// True when a digit follows directly, or after one separator, so the run is longer.
fn continues_digit_run(chars: &[(usize, char)], at: usize) -> bool {
    match chars.get(at) {
        Some(&(_, c)) if c.is_ascii_digit() => true,
        Some(&(_, c)) if is_separator(c) => chars
            .get(at + 1)
            .is_some_and(|&(_, next)| next.is_ascii_digit()),
        _ => false,
    }
}

/// ISO 13616 mod-97 check on the characters picked for an IBAN.
fn is_valid(chars: &[(usize, char)], picked: &[usize; IBAN_LEN]) -> bool {
    let ch = |k: usize| chars[picked[k]].1;
    if !matches!(ch(0), 'T' | 't') || !matches!(ch(1), 'R' | 'r') {
        return false;
    }
    // Move "TR" and the check digits to the end, with T = 29 and R = 27.
    let mut remainder = 0u32;
    let mut feed = |digit: u32| remainder = (remainder * 10 + digit) % 97;
    for k in 4..IBAN_LEN {
        match ch(k).to_digit(10) {
            Some(d) => feed(d),
            None => return false,
        }
    }
    for d in [2, 9, 2, 7] {
        feed(d);
    }
    for k in [2, 3] {
        match ch(k).to_digit(10) {
            Some(d) => feed(d),
            None => return false,
        }
    }
    remainder == 1
}

fn is_separator(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '-')
}

#[cfg(test)]
mod tests {
    use super::find;

    const BBAN_A: &str = "0006101234567890123456";
    const BBAN_B: &str = "0004609876543210987654";

    /// Builds a synthetic Turkish IBAN. The check digits are computed here as
    /// `98 - (number mod 97)`, where the number is BBAN + "292700".
    fn iban(bban: &str) -> String {
        assert_eq!(bban.len(), 22);
        let number: u128 = format!("{bban}292700").parse().unwrap();
        format!("TR{:02}{bban}", 98 - number % 97)
    }

    fn valid() -> String {
        iban(BBAN_A)
    }

    /// Inserts `sep` after every four characters. The input must be ASCII.
    fn group(s: &str, sep: &str) -> String {
        s.as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join(sep)
    }

    fn texts<'a>(text: &'a str, ranges: &[std::ops::Range<usize>]) -> Vec<&'a str> {
        ranges.iter().map(|r| &text[r.clone()]).collect()
    }

    #[test]
    fn synthetic_iban_has_valid_check_digits() {
        let v = valid();
        assert_eq!(v.len(), 26);
        assert!(v.starts_with("TR"));
        assert_eq!(find(&v), vec![0..26]);
    }

    #[test]
    fn finds_contiguous_iban_in_sentence() {
        let v = valid();
        let text = format!("IBAN: {v} lütfen.");
        let ranges = find(&text);
        assert_eq!(texts(&text, &ranges), vec![v.as_str()]);
    }

    #[test]
    fn finds_spaced_groups_and_range_covers_inner_spaces() {
        let spaced = group(&valid(), " ");
        let text = format!("Hesap ({spaced}).");
        let ranges = find(&text);
        assert_eq!(texts(&text, &ranges), vec![spaced.as_str()]);
    }

    #[test]
    fn finds_no_break_space_and_hyphen_groups() {
        let v = valid();
        let nbsp = group(&v, "\u{a0}");
        let hyphen = group(&v, "-");
        let text = format!("{nbsp} ve {hyphen}");
        let ranges = find(&text);
        assert_eq!(texts(&text, &ranges), vec![nbsp.as_str(), hyphen.as_str()]);
    }

    #[test]
    fn finds_mixed_grouping_and_lowercase_prefix() {
        let v = valid();
        let mixed = format!("{}\u{a0}{}-{}{}", &v[..2], &v[2..9], &v[9..15], &v[15..]);
        let lower = format!("tr{}", &v[2..]);
        let lower_spaced = group(&lower, " ");
        let text = format!("{mixed}; {lower_spaced}");
        let ranges = find(&text);
        assert_eq!(
            texts(&text, &ranges),
            vec![mixed.as_str(), lower_spaced.as_str()]
        );
    }

    #[test]
    fn range_excludes_surrounding_separators() {
        let spaced = group(&valid(), " ");
        let text = format!("-{spaced} -");
        let ranges = find(&text);
        assert_eq!(ranges.len(), 1);
        assert_eq!(&text[ranges[0].clone()], spaced);
    }

    #[test]
    fn finds_every_iban_in_order() {
        let first = valid();
        let second = iban(BBAN_B);
        let spaced_second = group(&second, " ");
        let text = format!("{first} ve {spaced_second}");
        let ranges = find(&text);
        assert_eq!(
            texts(&text, &ranges),
            vec![first.as_str(), spaced_second.as_str()]
        );
        assert!(ranges[0].end <= ranges[1].start);
    }

    #[test]
    fn adjacent_ibans_are_both_found() {
        let text = format!("{}{}", valid(), iban(BBAN_B));
        assert_eq!(find(&text), vec![0..26, 26..52]);
    }

    #[test]
    fn failing_mod97_does_not_match() {
        let mut flipped_digit = valid();
        let last = flipped_digit.pop().unwrap();
        flipped_digit.push(if last == '1' { '2' } else { '1' });
        assert!(find(&flipped_digit).is_empty());

        let v = valid();
        let check: u32 = v[2..4].parse().unwrap();
        let wrong_check = format!("TR{:02}{}", (check + 1) % 100, &v[4..]);
        assert!(find(&wrong_check).is_empty());
        assert!(find(&group(&flipped_digit, " ")).is_empty());
    }

    #[test]
    fn other_country_codes_do_not_match() {
        assert!(find(&valid().replacen("TR", "DE", 1)).is_empty());
    }

    #[test]
    fn longer_digit_run_does_not_match() {
        let v = valid();
        assert!(find(&format!("{v}5")).is_empty());
        assert!(find(&format!("{v} 7")).is_empty());
        assert!(find(&format!("{v}-7")).is_empty());
        assert!(find(&format!("{}1", group(&v, " "))).is_empty());
    }

    #[test]
    fn truncated_iban_does_not_match() {
        let v = valid();
        assert!(find(&v[..25]).is_empty());
        assert!(find(&group(&v[..25], " ")).is_empty());
    }

    #[test]
    fn double_separator_does_not_match() {
        let v = valid();
        let text = format!("{}  {}", &v[..8], &v[8..]);
        assert!(find(&text).is_empty());
        let hyphen_space = format!("{} -{}", &v[..8], &v[8..]);
        assert!(find(&hyphen_space).is_empty());
    }

    #[test]
    fn turkish_and_emoji_text_keeps_ranges_on_char_boundaries() {
        let grouped = group(&valid(), "\u{a0}");
        let text = format!("İstanbul'da şöyle 🇹🇷 ünlü ğ: {grouped} ✅ bitti 😀 TR");
        let ranges = find(&text);
        assert_eq!(texts(&text, &ranges), vec![grouped.as_str()]);
    }

    #[test]
    fn hostile_input_does_not_panic_or_match() {
        let inputs: Vec<String> = vec![
            String::new(),
            "T".into(),
            "TR".into(),
            "TR ".into(),
            "TR-".into(),
            "T\u{a0}R -\u{a0}-".into(),
            "😀TR😀".into(),
            "İ🇹🇷TR".into(),
            "TR".repeat(200),
            "TR 1 ".repeat(100),
            "TR1234 ".repeat(100),
            "ğüşıöç TR\u{301}12".into(),
        ];
        for text in &inputs {
            for range in find(text) {
                assert!(text.is_char_boundary(range.start));
                assert!(text.is_char_boundary(range.end));
            }
        }
        assert!(find(&"TR".repeat(200)).is_empty());
        assert!(find(&"TR 1 ".repeat(100)).is_empty());
    }
}
