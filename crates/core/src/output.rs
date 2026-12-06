//! Helpers for bounding text returned by tools.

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
pub fn limit_output(input: &str, limits: OutputLimits) -> LimitedOutput {
    if input.is_empty() {
        return LimitedOutput {
            text: String::new(),
            truncated: false,
        };
    }

    let byte_prefix = utf8_prefix(input, limits.max_bytes);
    let retained_bytes = byte_prefix
        .split_inclusive('\n')
        .take(limits.max_lines)
        .map(str::len)
        .sum();
    let byte_prefix = &byte_prefix[..retained_bytes];

    if byte_prefix == input {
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
    let prefix_without_line_end = byte_prefix.trim_end_matches(['\r', '\n']);
    let marker_bytes = TRUNCATION_MARKER.len();
    if limits.max_bytes < marker_bytes {
        return LimitedOutput {
            text: prefix_without_line_end.to_owned(),
            truncated: true,
        };
    }
    let prefix_budget = limits.max_bytes.saturating_sub(marker_bytes);
    let prefix = utf8_prefix(prefix_without_line_end, prefix_budget);
    let mut text = String::with_capacity(prefix.len() + marker_bytes);
    text.push_str(prefix);
    text.push_str(TRUNCATION_MARKER);

    LimitedOutput {
        text,
        truncated: true,
    }
}

fn utf8_prefix(input: &str, max_bytes: usize) -> &str {
    let end = input.len().min(max_bytes);
    let mut boundary = end;
    while boundary > 0 && !input.is_char_boundary(boundary) {
        boundary -= 1;
    }
    &input[..boundary]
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
        let result = limit_output("Türkçe 🙂", limits(10, 7));
        assert_eq!(result.text, "Tür…");
        assert!(result.text.len() <= 7);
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
        let result = limit_output("abc", limits(10, 2));
        assert_eq!(result.text, "ab");
        assert!(result.truncated);
    }
}
