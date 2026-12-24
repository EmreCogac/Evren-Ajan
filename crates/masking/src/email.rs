//! E-mail addresses.

use std::ops::Range;

/// Byte ranges of every e-mail address in `text`.
///
/// Each `@` is looked at once. The local part is the run of letters, digits and `._%+-`
/// before it, and the domain is the run of letters, digits, `.` and `-` after it, cut back
/// so that it does not end with a dot or a hyphen. Runs stop at the neighbouring `@`, so
/// the scan takes linear time whatever the input.
pub fn find(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    // End of the last match. A local part may not reach back into it.
    let mut floor = 0;
    for (at, _) in text.match_indices('@') {
        let Some(end) = domain_end(text, at) else {
            continue;
        };
        let Some(start) = local_start(text, at, floor) else {
            continue;
        };
        found.push(start..end);
        floor = end;
    }
    found
}

/// Byte offset just past the domain that follows the `@` at `at`, if there is a valid one.
fn domain_end(text: &str, at: usize) -> Option<usize> {
    let rest = &text[at + 1..];
    let run_len = rest
        .char_indices()
        .find(|&(_, c)| !is_domain(c))
        .map_or(rest.len(), |(i, _)| i);
    let domain = rest[..run_len].trim_end_matches(['.', '-']);
    let starts_well = domain.chars().next().is_some_and(char::is_alphanumeric);
    (starts_well && domain.contains('.')).then_some(at + 1 + domain.len())
}

/// Byte offset where the local part of the `@` at `at` starts, if there is one.
fn local_start(text: &str, at: usize, floor: usize) -> Option<usize> {
    let mut start = at;
    for (i, c) in text[..at].char_indices().rev() {
        if i < floor || !is_local(c) {
            break;
        }
        start = i;
    }
    let trimmed = text[start..at].trim_start_matches('.');
    let start = at - trimmed.len();
    (start < at).then_some(start)
}

fn is_local(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')
}

fn is_domain(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '-')
}

#[cfg(test)]
mod tests {
    use super::find;

    fn found(text: &str) -> Vec<&str> {
        find(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn finds_address_in_turkish_sentence() {
        assert_eq!(
            found("Adres: ali@example.com, lütfen yanıtlayın."),
            ["ali@example.com"]
        );
    }

    #[test]
    fn trailing_punctuation_is_not_part_of_the_address() {
        assert_eq!(found("Yazın ali@example.com."), ["ali@example.com"]);
        assert_eq!(found("ali@example.com!"), ["ali@example.com"]);
        assert_eq!(found("ali@example.com?"), ["ali@example.com"]);
        assert_eq!(found("ali@example.com;"), ["ali@example.com"]);
        assert_eq!(found("ali@example.com..."), ["ali@example.com"]);
        assert_eq!(found("(ali@example.com)"), ["ali@example.com"]);
        assert_eq!(found("<ali@example.com>,"), ["ali@example.com"]);
        assert_eq!(found("ali@example.com-"), ["ali@example.com"]);
    }

    #[test]
    fn turkish_suffix_after_apostrophe_is_not_part_of_the_address() {
        assert_eq!(found("ali@example.com'a gönderildi"), ["ali@example.com"]);
        assert_eq!(found("ali@example.com’a gönderildi"), ["ali@example.com"]);
        assert_eq!(found("ali@example.com'nin adresi."), ["ali@example.com"]);
        assert_eq!(
            found("ali@mail.example.edu.tr'de"),
            ["ali@mail.example.edu.tr"]
        );
    }

    #[test]
    fn multi_label_domains_are_whole() {
        assert_eq!(found("veli@example.edu.tr"), ["veli@example.edu.tr"]);
        assert_eq!(found("veli@a.b.example.org."), ["veli@a.b.example.org"]);
    }

    #[test]
    fn dots_tags_and_hyphens_are_part_of_the_address() {
        assert_eq!(
            found("ayse.kaya-1+is@example.org"),
            ["ayse.kaya-1+is@example.org"]
        );
        assert_eq!(found("ali_veli%x@example.org"), ["ali_veli%x@example.org"]);
        assert_eq!(
            found("ali@my-school.example.org."),
            ["ali@my-school.example.org"]
        );
        assert_eq!(found(".ali@example.com"), ["ali@example.com"]);
    }

    #[test]
    fn turkish_letters_are_masked() {
        assert_eq!(
            found("Şükrü.Çetin@example.com"),
            ["Şükrü.Çetin@example.com"]
        );
        assert_eq!(found("öğretmen@example.org."), ["öğretmen@example.org"]);
        assert_eq!(found("ali@örnek.example.com"), ["ali@örnek.example.com"]);
    }

    #[test]
    fn several_addresses_are_all_found() {
        assert_eq!(
            found("ali@example.com, veli@example.org."),
            ["ali@example.com", "veli@example.org"]
        );
    }

    #[test]
    fn overlapping_candidates_keep_the_first() {
        assert_eq!(found("a@b.c@d.e"), ["a@b.c"]);
    }

    #[test]
    fn non_addresses_are_not_matches() {
        assert!(found("").is_empty());
        assert!(found("@").is_empty());
        assert!(found("@@").is_empty());
        assert!(found("@ali").is_empty());
        assert!(found("ali@").is_empty());
        assert!(found("a@b").is_empty());
        assert!(found("ali@example").is_empty());
        assert!(found("ali@@example.com").is_empty());
        assert!(found("ali @ example.com").is_empty());
        assert!(found("ali@-example.com").is_empty());
        assert!(found("@ali.veli").is_empty());
    }

    #[test]
    fn hostile_input_is_scanned_quickly_and_matches_nothing() {
        assert!(found(&"@".repeat(1_000_000)).is_empty());
        assert!(found(&"a".repeat(1_000_000)).is_empty());
        assert!(found(&"a@".repeat(500_000)).is_empty());
        assert!(found(&"@a".repeat(500_000)).is_empty());
        assert!(found(&"a@b".repeat(300_000)).is_empty());
    }
}
