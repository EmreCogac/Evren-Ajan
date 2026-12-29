//! Helpers for bounding text returned by tools.

use evren_masking::cut::Borders;

/// The marker appended when output had to be shortened.
pub const TRUNCATION_MARKER: &str = "…";

/// Maximum size allowed for a tool result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLimits {
    pub max_lines: usize,
    pub max_bytes: usize,
}

/// A bounded tool result and whether the original text was shortened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitedOutput {
    pub text: String,
    pub truncated: bool,
}

/// Bounds `input` by lines and UTF-8 bytes without writing the original text.
/// The cut is made before masking, so it never splits a word or a value the
/// masking layer hides, even if less than the limit is then kept.
pub fn limit_output(input: &str, limits: OutputLimits) -> LimitedOutput {
    let line_end: usize = input
        .split_inclusive('\n')
        .take(limits.max_lines)
        .map(str::len)
        .sum();
    if line_end == input.len() && input.len() <= limits.max_bytes {
        return LimitedOutput {
            text: input.to_owned(),
            truncated: false,
        };
    }
    if limits.max_lines == 0 || limits.max_bytes == 0 {
        return LimitedOutput {
            text: String::new(),
            truncated: true,
        };
    }

    // Do not let the marker turn the final retained line into an extra line.
    let kept = input[..line_end].trim_end_matches(['\r', '\n']).len();
    let marker = if limits.max_bytes < TRUNCATION_MARKER.len() {
        ""
    } else {
        TRUNCATION_MARKER
    };
    let budget = kept.min(limits.max_bytes - marker.len());
    let end = Borders::new(input).before(0, budget).unwrap_or(0);
    let mut text = input[..end].trim_end_matches(['\r', '\n']).to_owned();
    text.push_str(marker);

    LimitedOutput {
        text,
        truncated: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(max_lines: usize, max_bytes: usize) -> OutputLimits {
        OutputLimits {
            max_lines,
            max_bytes,
        }
    }

    #[test]
    fn input_inside_both_limits_is_unchanged() {
        let result = limit_output("bir\niki", limits(2, 8));
        assert_eq!(result.text, "bir\niki");
        assert!(!result.truncated);
    }

    #[test]
    fn line_limit_adds_marker_without_extra_line() {
        let result = limit_output("bir\niki\nüç", limits(1, 100));
        assert_eq!(result.text, "bir…");
        assert!(result.truncated);
    }

    #[test]
    fn byte_limit_does_not_split_utf8() {
        let result = limit_output("Türkçe 🙂", limits(10, 12));
        assert_eq!(result.text, "Türkçe …");
        assert!(result.text.len() <= 12);
        assert!(result.truncated);
    }

    #[test]
    fn crlf_line_end_is_not_kept_before_marker() {
        let result = limit_output("ilk\r\nikinci", limits(1, 100));
        assert_eq!(result.text, "ilk…");
    }

    #[test]
    fn zero_limits_return_no_text_but_report_truncation() {
        assert_eq!(
            limit_output("x", limits(0, 100)),
            LimitedOutput {
                text: String::new(),
                truncated: true,
            }
        );
        assert_eq!(
            limit_output("x", limits(100, 0)),
            LimitedOutput {
                text: String::new(),
                truncated: true,
            }
        );
    }

    #[test]
    fn exact_limits_do_not_add_marker() {
        let result = limit_output("a\nb", limits(2, 3));
        assert_eq!(result.text, "a\nb");
        assert!(!result.truncated);
    }

    #[test]
    fn tiny_byte_limit_can_omit_marker_but_keeps_flag() {
        let result = limit_output("a,b", limits(10, 2));
        assert_eq!(result.text, "a,");
        assert!(result.truncated);
    }
}

#[cfg(test)]
mod cut_tests {
    use super::*;

    #[test]
    fn a_result_is_never_cut_inside_a_value_or_a_word() {
        // Made up values.
        let text = "Kimlik No: 10000000146\nTelefon 0532 123 45 67 ve ali.veli@example.com\n";
        for max_bytes in 3..text.len() {
            let limits = OutputLimits {
                max_lines: 10,
                max_bytes,
            };
            let shown = limit_output(text, limits).text;
            let body = shown.trim_end_matches(TRUNCATION_MARKER);
            for value in ["10000000146", "0532 123 45 67", "ali.veli@example.com"] {
                let started = &value[..3];
                assert!(
                    !body.contains(started) || body.contains(value),
                    "{max_bytes}: {shown}"
                );
            }
            assert!(
                !body.ends_with("Kim") && !body.ends_with("Telef"),
                "{shown}"
            );
        }
    }
}
