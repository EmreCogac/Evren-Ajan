//! Remaining daily token quota parsed from the EVREN response header.

/// Canonical response header carrying the remaining daily token quota.
pub const DAILY_REMAINING_TOKENS_HEADER: &str = "x-evren-daily-remaining-tokens";

/// Quota information returned by `GET /v1/quota`.
///
/// The response body shape is undocumented (see `docs/TASKS.md` Ö7), so no
/// body fields are modelled. Only the value documented by `AGENTS.md` is
/// exposed: the remaining daily token count from the response header.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Quota {
    pub remaining_tokens: Option<u64>,
}

/// Reads the remaining daily token quota from a raw header value.
///
/// Returns `None` when the header is absent, its bytes are not valid UTF-8,
/// the value is not a non-negative integer, or the value overflows `u64`.
/// The value may have surrounding whitespace. This function never panics.
pub fn remaining_tokens(value: Option<&[u8]>) -> Option<u64> {
    let text = std::str::from_utf8(value?).ok()?;
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_name_is_canonical() {
        assert_eq!(
            DAILY_REMAINING_TOKENS_HEADER,
            "x-evren-daily-remaining-tokens"
        );
    }

    #[test]
    fn parses_valid_value() {
        assert_eq!(remaining_tokens(Some(b"12345")), Some(12_345));
    }

    #[test]
    fn parses_zero() {
        assert_eq!(remaining_tokens(Some(b"0")), Some(0));
    }

    #[test]
    fn trims_surrounding_whitespace() {
        assert_eq!(remaining_tokens(Some(b" 42 ")), Some(42));
    }

    #[test]
    fn parses_u64_max() {
        assert_eq!(
            remaining_tokens(Some(b"18446744073709551615")),
            Some(u64::MAX)
        );
    }

    #[test]
    fn missing_header_is_none() {
        assert_eq!(remaining_tokens(None), None);
    }

    #[test]
    fn empty_value_is_none() {
        assert_eq!(remaining_tokens(Some(b"")), None);
    }

    #[test]
    fn whitespace_only_is_none() {
        assert_eq!(remaining_tokens(Some(b"   ")), None);
    }

    #[test]
    fn negative_value_is_none() {
        assert_eq!(remaining_tokens(Some(b"-5")), None);
    }

    #[test]
    fn overflow_is_none() {
        assert_eq!(remaining_tokens(Some(b"18446744073709551616")), None);
    }

    #[test]
    fn non_numeric_value_is_none() {
        assert_eq!(remaining_tokens(Some(b"12a")), None);
        assert_eq!(remaining_tokens(Some(b"3.5")), None);
        assert_eq!(remaining_tokens(Some(b"1 2")), None);
    }

    #[test]
    fn invalid_utf8_is_none() {
        assert_eq!(remaining_tokens(Some(b"\xff\xfe")), None);
    }
}
