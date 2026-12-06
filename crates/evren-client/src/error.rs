//! Error types for the EVREN API gateway.
//!
//! Decisions are always made from the structured `error.code` value (with the
//! HTTP status as a fallback only when no recognised code is present), never
//! from human-readable message text. Parse and transport failures are distinct
//! variants so callers such as the user-facing message layer (T1.4) can branch
//! programmatically.
//!
//! Raw response bodies and credentials are never stored in these errors, so
//! neither `Debug` nor `Display` can leak them.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use thiserror::Error;

/// A `Retry-After` header value.
///
/// The header may be either a delay in seconds or an HTTP-date (RFC 7231
/// IMF-fixdate, for example `Wed, 21 Oct 2015 07:28:00 GMT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryAfter {
    /// A relative delay in seconds.
    Delay(Duration),
    /// An absolute instant at which the client may retry.
    DateTime(SystemTime),
}

impl RetryAfter {
    /// Parses a raw `Retry-After` header value.
    ///
    /// Returns `None` for an empty value, a value that is neither a
    /// non-negative integer nor a valid HTTP-date, or a value that cannot be
    /// represented as a [`SystemTime`]. Never panics.
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        if value.bytes().all(|byte| byte.is_ascii_digit()) {
            let seconds = value.parse::<u64>().ok()?;
            return Some(RetryAfter::Delay(Duration::from_secs(seconds)));
        }
        parse_http_date(value).map(RetryAfter::DateTime)
    }

    /// Returns how long to wait before retrying, measured from `now`.
    ///
    /// An absolute date that has already passed yields a zero duration.
    pub fn wait_duration(&self, now: SystemTime) -> Duration {
        match self {
            RetryAfter::Delay(delay) => *delay,
            RetryAfter::DateTime(when) => when.duration_since(now).unwrap_or(Duration::ZERO),
        }
    }
}

/// Classified errors returned by the EVREN API.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EvrenError {
    /// `429` (or code `rate_limited`): wait for `Retry-After`, then retry.
    #[error("EVREN rate limit reached")]
    RateLimited { retry_after: Option<RetryAfter> },

    /// `503 model_capacity_exhausted`: wait briefly, then retry.
    #[error("EVREN model capacity exhausted")]
    ModelCapacityExhausted { retry_after: Option<RetryAfter> },

    /// `503 service_busy`: wait briefly, then retry.
    #[error("EVREN service busy")]
    ServiceBusy { retry_after: Option<RetryAfter> },

    /// `503 execution_unknown`: the outcome is unknown, so the client must
    /// **not** retry automatically (the tool call may already have run).
    /// Query `GET /v1/requests/{id}` instead.
    #[error("EVREN execution outcome unknown")]
    ExecutionUnknown { request_id: Option<String> },

    /// `403 terms_not_accepted`: start the terms flow.
    #[error("EVREN terms not accepted")]
    TermsNotAccepted,

    /// `402 insufficient_credits`: direct the user to the credit center.
    #[error("EVREN insufficient credits")]
    InsufficientCredits,

    /// Any other code, or a response with no parseable code. Handled as a
    /// regular, non-retryable error.
    #[error("unexpected EVREN response (status {status})")]
    Unexpected { status: u16 },

    /// The connection to EVREN could not be established at all.
    #[error("could not connect to EVREN")]
    Connection,
}

impl EvrenError {
    /// Classifies a gateway response from its structured fields.
    ///
    /// The decision uses `code` first. The HTTP status is consulted only when
    /// no recognised code is present (for example a bare `429`). Human-readable
    /// message text is never inspected.
    pub fn classify(status: u16, code: Option<&str>, retry_after: Option<RetryAfter>) -> Self {
        match code {
            Some("rate_limited") => EvrenError::RateLimited { retry_after },
            Some("model_capacity_exhausted") => EvrenError::ModelCapacityExhausted { retry_after },
            Some("service_busy") => EvrenError::ServiceBusy { retry_after },
            Some("execution_unknown") => EvrenError::ExecutionUnknown { request_id: None },
            Some("terms_not_accepted") => EvrenError::TermsNotAccepted,
            Some("insufficient_credits") => EvrenError::InsufficientCredits,
            _ => match status {
                429 => EvrenError::RateLimited { retry_after },
                _ => EvrenError::Unexpected { status },
            },
        }
    }

    /// Returns the `Retry-After` hint, if the server sent one.
    pub fn retry_after(&self) -> Option<RetryAfter> {
        match self {
            EvrenError::RateLimited { retry_after }
            | EvrenError::ModelCapacityExhausted { retry_after }
            | EvrenError::ServiceBusy { retry_after } => *retry_after,
            _ => None,
        }
    }

    /// Returns `true` when the client may retry automatically.
    ///
    /// `ExecutionUnknown` is deliberately **not** retryable: the tool call may
    /// already have run. Callers must query `GET /v1/requests/{id}` instead.
    pub fn is_auto_retryable(&self) -> bool {
        matches!(
            self,
            EvrenError::RateLimited { .. }
                | EvrenError::ModelCapacityExhausted { .. }
                | EvrenError::ServiceBusy { .. }
        )
    }
}

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Parses an RFC 7231 IMF-fixdate such as `Sun, 06 Nov 1994 08:49:37 GMT`.
fn parse_http_date(value: &str) -> Option<SystemTime> {
    let mut parts = value.split_whitespace();
    let weekday = parts.next()?;
    let day = parts.next()?;
    let month = parts.next()?;
    let year = parts.next()?;
    let time = parts.next()?;
    let zone = parts.next()?;
    if parts.next().is_some() || zone != "GMT" {
        return None;
    }

    let weekday = weekday.strip_suffix(',')?;
    if !WEEKDAYS.contains(&weekday) {
        return None;
    }

    let day = parse_two_digits(day)?;
    if !(1..=31).contains(&day) {
        return None;
    }
    let month = MONTHS.iter().position(|name| *name == month)? as u32 + 1;
    let year = parse_four_digits(year)?;
    let (hour, minute, second) = parse_time(time)?;

    let days = days_from_civil(i64::from(year), month, day);
    let seconds =
        days * 86_400 + i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second);
    unix_time(seconds)
}

/// Parses exactly two ASCII digits.
fn parse_two_digits(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    if bytes.len() != 2 || !bytes.iter().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(u32::from(bytes[0] - b'0') * 10 + u32::from(bytes[1] - b'0'))
}

/// Parses exactly four ASCII digits.
fn parse_four_digits(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    if bytes.len() != 4 || !bytes.iter().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(
        u32::from(bytes[0] - b'0') * 1_000
            + u32::from(bytes[1] - b'0') * 100
            + u32::from(bytes[2] - b'0') * 10
            + u32::from(bytes[3] - b'0'),
    )
}

/// Parses an `HH:MM:SS` time of day.
fn parse_time(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split(':');
    let hour = parse_two_digits(parts.next()?)?;
    let minute = parse_two_digits(parts.next()?)?;
    let second = parse_two_digits(parts.next()?)?;
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some((hour, minute, second))
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index: i64 = if month > 2 {
        i64::from(month - 3)
    } else {
        i64::from(month + 9)
    };
    let day_of_year = (153 * month_index + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Converts Unix seconds to a [`SystemTime`], returning `None` on overflow.
fn unix_time(seconds: i64) -> Option<SystemTime> {
    if seconds >= 0 {
        UNIX_EPOCH.checked_add(Duration::from_secs(seconds as u64))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(seconds.unsigned_abs()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delay(seconds: u64) -> Option<RetryAfter> {
        Some(RetryAfter::Delay(Duration::from_secs(seconds)))
    }

    #[test]
    fn parses_delay_seconds() {
        assert_eq!(RetryAfter::parse("120"), delay(120));
        assert_eq!(RetryAfter::parse(" 0 "), delay(0));
    }

    #[test]
    fn parses_http_date() {
        // Sun, 06 Nov 1994 08:49:37 GMT == 784111777 Unix seconds.
        let parsed = RetryAfter::parse("Sun, 06 Nov 1994 08:49:37 GMT").unwrap();
        assert_eq!(
            parsed,
            RetryAfter::DateTime(UNIX_EPOCH + Duration::from_secs(784_111_777))
        );
        assert_eq!(
            parsed.wait_duration(UNIX_EPOCH),
            Duration::from_secs(784_111_777)
        );
    }

    #[test]
    fn parses_second_http_date() {
        // Wed, 21 Oct 2015 07:28:00 GMT == 1445412480 Unix seconds.
        let parsed = RetryAfter::parse("Wed, 21 Oct 2015 07:28:00 GMT").unwrap();
        assert_eq!(
            parsed,
            RetryAfter::DateTime(UNIX_EPOCH + Duration::from_secs(1_445_412_480))
        );
    }

    #[test]
    fn past_http_date_yields_zero_wait() {
        let parsed = RetryAfter::parse("Sun, 06 Nov 1994 08:49:37 GMT").unwrap();
        let now = UNIX_EPOCH + Duration::from_secs(784_111_777 + 60);
        assert_eq!(parsed.wait_duration(now), Duration::ZERO);
    }

    #[test]
    fn rejects_invalid_retry_after() {
        for value in [
            "",
            "   ",
            "-5",
            "3.5",
            "1 2",
            "Sun, 06 Foo 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 08:49:37 CEST",
            "Sun, 06 Nov 1994 08:49 GMT",
            "Sun, 6 Nov 1994 08:49:37 GMT",
            "Sun, 06 Nov 1994 25:49:37 GMT",
            "Sun, 06 Nov 1994 08:49:37 GMT extra",
        ] {
            assert_eq!(RetryAfter::parse(value), None, "should reject {value:?}");
        }
    }

    #[test]
    fn classifies_every_documented_code() {
        assert_eq!(
            EvrenError::classify(429, Some("rate_limited"), None),
            EvrenError::RateLimited { retry_after: None }
        );
        assert_eq!(
            EvrenError::classify(503, Some("model_capacity_exhausted"), None),
            EvrenError::ModelCapacityExhausted { retry_after: None }
        );
        assert_eq!(
            EvrenError::classify(503, Some("service_busy"), None),
            EvrenError::ServiceBusy { retry_after: None }
        );
        assert_eq!(
            EvrenError::classify(503, Some("execution_unknown"), None),
            EvrenError::ExecutionUnknown { request_id: None }
        );
        assert_eq!(
            EvrenError::classify(403, Some("terms_not_accepted"), None),
            EvrenError::TermsNotAccepted
        );
        assert_eq!(
            EvrenError::classify(402, Some("insufficient_credits"), None),
            EvrenError::InsufficientCredits
        );
    }

    #[test]
    fn code_wins_over_status() {
        // Even if the status looks like a rate limit, a specific code decides.
        assert_eq!(
            EvrenError::classify(429, Some("execution_unknown"), None),
            EvrenError::ExecutionUnknown { request_id: None }
        );
        assert_eq!(
            EvrenError::classify(503, Some("insufficient_credits"), None),
            EvrenError::InsufficientCredits
        );
    }

    #[test]
    fn bare_429_is_rate_limited() {
        assert_eq!(
            EvrenError::classify(429, None, delay(30)),
            EvrenError::RateLimited {
                retry_after: delay(30)
            }
        );
    }

    #[test]
    fn unknown_code_is_unexpected() {
        assert_eq!(
            EvrenError::classify(503, Some("something_new"), None),
            EvrenError::Unexpected { status: 503 }
        );
    }

    #[test]
    fn missing_code_is_unexpected() {
        assert_eq!(
            EvrenError::classify(500, None, None),
            EvrenError::Unexpected { status: 500 }
        );
    }

    #[test]
    fn retry_after_is_attached_to_retryable_errors() {
        let hint = delay(5);
        assert_eq!(
            EvrenError::classify(503, Some("service_busy"), hint).retry_after(),
            hint
        );
        assert_eq!(
            EvrenError::classify(503, Some("execution_unknown"), hint).retry_after(),
            None
        );
        assert_eq!(EvrenError::TermsNotAccepted.retry_after(), None);
    }

    #[test]
    fn execution_unknown_is_not_auto_retryable() {
        assert!(!EvrenError::ExecutionUnknown { request_id: None }.is_auto_retryable());
        assert!(!EvrenError::TermsNotAccepted.is_auto_retryable());
        assert!(!EvrenError::InsufficientCredits.is_auto_retryable());
        assert!(!EvrenError::Unexpected { status: 500 }.is_auto_retryable());
        assert!(!EvrenError::Connection.is_auto_retryable());
    }

    #[test]
    fn retryable_errors_are_auto_retryable() {
        assert!(EvrenError::RateLimited { retry_after: None }.is_auto_retryable());
        assert!(EvrenError::ModelCapacityExhausted { retry_after: None }.is_auto_retryable());
        assert!(EvrenError::ServiceBusy { retry_after: None }.is_auto_retryable());
    }

    #[test]
    fn messages_never_contain_input_code() {
        // An unknown code may carry sensitive text; it must not surface in
        // Display or Debug output.
        let secret = "evren_llm_super_secret_token";
        let error = EvrenError::classify(400, Some(secret), None);
        let display = format!("{error}");
        let debug = format!("{error:?}");
        assert!(!display.contains(secret));
        assert!(!debug.contains(secret));
        assert!(display.contains("status 400"));
    }
}
