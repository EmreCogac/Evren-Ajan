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

use std::time::{Duration, SystemTime};

use thiserror::Error;

/// A `Retry-After` header value.
///
/// The header may be either a delay in seconds or an HTTP-date in any of the
/// three formats required by RFC 9110 Â§5.6.7: IMF-fixdate (for example
/// `Wed, 21 Oct 2015 07:28:00 GMT`), RFC 850 (`Sunday, 06-Nov-94 08:49:37 GMT`)
/// and asctime (`Sun Nov  6 08:49:37 1994`).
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
        httpdate::parse_http_date(value)
            .ok()
            .map(RetryAfter::DateTime)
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
    ///
    /// This is a unit variant on purpose: the request id can resemble a
    /// secret, so it is not stored here where `Debug`/`Display` could print
    /// it. Querying a request is done with [`crate::retry::RequestId`] and
    /// [`crate::client::EvrenClient::request_status`]; where the id comes
    /// from is undocumented (see [`crate::retry`]).
    #[error("EVREN execution outcome unknown")]
    ExecutionUnknown,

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

    /// The corporate proxy answered `407`: its user name and password are
    /// missing or wrong. EVREN was never reached.
    #[error("proxy authentication required")]
    ProxyAuthRequired,

    /// The administrator's settings cannot be used, so nothing connects.
    #[error("machine policy unusable")]
    Policy(evren_policy::config::AdminPolicyError),

    /// A model id was empty, a path traversal, or not a single URL segment.
    #[error("invalid model id")]
    InvalidModelId,
}

impl EvrenError {
    /// Classifies a gateway response from its structured fields.
    ///
    /// The decision uses `code` first. An unrecognised code is treated as a
    /// safe, non-retryable [`EvrenError::Unexpected`] regardless of the HTTP
    /// status, so a stray code cannot be swept into retry handling. The HTTP
    /// status is consulted only when no code is present (for example a bare
    /// `429`). Human-readable message text is never inspected.
    pub fn classify(status: u16, code: Option<&str>, retry_after: Option<RetryAfter>) -> Self {
        match code {
            Some("rate_limited") => EvrenError::RateLimited { retry_after },
            Some("model_capacity_exhausted") => EvrenError::ModelCapacityExhausted { retry_after },
            Some("service_busy") => EvrenError::ServiceBusy { retry_after },
            Some("execution_unknown") => EvrenError::ExecutionUnknown,
            Some("terms_not_accepted") => EvrenError::TermsNotAccepted,
            Some("insufficient_credits") => EvrenError::InsufficientCredits,
            Some(_) => EvrenError::Unexpected { status },
            None => match status {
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

#[cfg(test)]
mod tests {
    use std::time::UNIX_EPOCH;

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
    fn positive_delay_waits_for_full_duration() {
        let parsed = RetryAfter::parse("120").unwrap();
        assert_eq!(parsed.wait_duration(UNIX_EPOCH), Duration::from_secs(120));
    }

    /// The three HTTP-date formats of RFC 9110 §5.6.7 all denote the same
    /// instant: 1994-11-06 08:49:37 UTC == 784111777 Unix seconds.
    #[test]
    fn parses_all_three_http_date_formats() {
        let expected = UNIX_EPOCH + Duration::from_secs(784_111_777);
        for value in [
            "Sun, 06 Nov 1994 08:49:37 GMT",  // IMF-fixdate
            "Sunday, 06-Nov-94 08:49:37 GMT", // RFC 850
            "Sun Nov  6 08:49:37 1994",       // asctime
        ] {
            assert_eq!(
                RetryAfter::parse(value),
                Some(RetryAfter::DateTime(expected)),
                "should parse {value:?}"
            );
        }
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

    /// A day that does not exist in its month must be rejected outright rather
    /// than silently rolled into another date.
    #[test]
    fn rejects_nonexistent_calendar_date() {
        for value in [
            "Tue, 31 Feb 1994 08:49:37 GMT", // February has no 31st
            "Mon, 31 Apr 1994 08:49:37 GMT", // April has no 31st
            "Sun, 00 Nov 1994 08:49:37 GMT", // day zero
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
            EvrenError::ExecutionUnknown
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
            EvrenError::ExecutionUnknown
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

    /// An unrecognised code is a safe, non-retryable default even when the
    /// HTTP status looks retryable; the programmatic code takes priority over
    /// the bare-status fallback.
    #[test]
    fn unknown_code_with_429_is_not_retryable() {
        let error = EvrenError::classify(429, Some("something_new"), delay(30));
        assert_eq!(error, EvrenError::Unexpected { status: 429 });
        assert!(!error.is_auto_retryable());
        assert_eq!(error.retry_after(), None);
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
        assert!(!EvrenError::ExecutionUnknown.is_auto_retryable());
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
