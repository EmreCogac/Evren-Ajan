//! Retry rules and the request status query (`GET /v1/requests/{id}`).
//!
//! # Retry rules
//!
//! [`RetryPolicy`] decides, from the structured [`EvrenError`] only, whether
//! a failed call may be sent again and how long to wait first:
//!
//! - `429` (`RateLimited`): the call is sent again no earlier than the
//!   `Retry-After` the server gave (a delay or an HTTP date). A value below one
//!   second is raised to one second. A missing or unreadable header falls back
//!   to a doubling wait that starts at [`RATE_LIMIT_FALLBACK`].
//! - `model_capacity_exhausted` / `service_busy`: a short, doubling wait that
//!   starts at [`BUSY_FALLBACK`], or the server's `Retry-After` when present.
//! - A `Retry-After` longer than [`RetryPolicy::max_wait`] is **not** shortened
//!   (sending earlier than asked would break the server's instruction). The
//!   call gives up and returns the error, which still carries the hint.
//! - Retries are bounded by [`RetryPolicy::max_retries`] (never more than
//!   [`HARD_MAX_RETRIES`]) and each wait by `max_wait` (never more than
//!   [`HARD_MAX_WAIT`]).
//! - Everything else is **never** retried: `execution_unknown` (the call may
//!   already have run), a failed connection, an unexpected status, a cut-off
//!   or malformed stream, and every other code.
//!
//! Retrying is only offered where it is safe: opening a chat stream, see
//! [`crate::client::EvrenClient::chat_stream_with_retry`]. Once a stream has
//! been handed out nothing here can resend the request, so a stream that
//! breaks part-way is reported to the caller and never repeated.
//!
//! # Request status
//!
//! After `execution_unknown` the caller can ask the gateway what happened with
//! [`crate::client::EvrenClient::request_status`].
//!
//! Assumptions, because the EVREN documentation available to this project only
//! names the path `GET /v1/requests/{id}`:
//!
//! - **Where the request id comes from is not documented.** This crate does not
//!   take it from error text, a header or a body. [`RequestId`] is built by the
//!   caller from a value that came from a structured, documented source.
//! - **The response schema is not documented**, so it is not modelled.
//!   [`RequestStatus`] holds the bounded, UTF-8 body of a `2xx` answer and
//!   nothing else. It is not interpreted, and nothing may be repeated or
//!   decided from it until the schema is documented.
//! - Raw bodies and ids never appear in `Debug`, `Display` or error output.

use std::{fmt, future::Future, time::Duration, time::SystemTime};

use evren_policy::http::header::{HeaderValue, RETRY_AFTER};
use evren_policy::http::{HeaderMap, Method};
use thiserror::Error;
use tokio::time::timeout;

use crate::chat::READ_TIMEOUT;
use crate::client::error_code;
use crate::error::{EvrenError, RetryAfter};
use crate::transport::{BodyStream, Transport, TransportRequest};

/// Retries allowed by [`RetryPolicy::default`].
pub const DEFAULT_MAX_RETRIES: u32 = 3;
/// Most retries any policy can be built with.
pub const HARD_MAX_RETRIES: u32 = 5;
/// Longest single wait allowed by [`RetryPolicy::default`].
pub const DEFAULT_MAX_WAIT: Duration = Duration::from_secs(60);
/// Longest single wait any policy can be built with.
pub const HARD_MAX_WAIT: Duration = Duration::from_secs(300);
/// Shortest wait before a retry, also when the server says `0`.
pub const MIN_WAIT: Duration = Duration::from_secs(1);
/// First wait for a `429` without a usable `Retry-After`. It doubles each time.
pub const RATE_LIMIT_FALLBACK: Duration = Duration::from_secs(10);
/// First wait for a busy or full gateway without a usable `Retry-After`.
pub const BUSY_FALLBACK: Duration = Duration::from_secs(2);
/// Most bytes read from a request status body.
pub const MAX_STATUS_BODY_BYTES: usize = 64 * 1024;
/// Longest accepted request id.
pub const MAX_REQUEST_ID_LEN: usize = 128;

/// What to do after a failed call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryDecision {
    /// Send the call again, but not before this much time has passed.
    RetryAfter(Duration),
    /// Return the error to the caller.
    Stop,
}

/// Bounds for automatic retries. Build it with [`RetryPolicy::new`], which keeps
/// both limits inside the hard maximums.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    max_retries: u32,
    max_wait: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: DEFAULT_MAX_RETRIES,
            max_wait: DEFAULT_MAX_WAIT,
        }
    }
}

impl RetryPolicy {
    /// `max_retries` counts resends after the first attempt and is capped at
    /// [`HARD_MAX_RETRIES`]. `max_wait` is capped at [`HARD_MAX_WAIT`] and
    /// raised to at least [`MIN_WAIT`].
    pub fn new(max_retries: u32, max_wait: Duration) -> Self {
        Self {
            max_retries: max_retries.min(HARD_MAX_RETRIES),
            max_wait: max_wait.clamp(MIN_WAIT, HARD_MAX_WAIT),
        }
    }

    /// A policy that never retries.
    pub fn none() -> Self {
        Self {
            max_retries: 0,
            max_wait: DEFAULT_MAX_WAIT,
        }
    }

    pub fn max_retries(&self) -> u32 {
        self.max_retries
    }

    pub fn max_wait(&self) -> Duration {
        self.max_wait
    }

    /// Decides what to do after `error`, when `retries_done` resends have
    /// already happened. `now` only matters for an HTTP-date `Retry-After`.
    pub fn decide(&self, error: &EvrenError, retries_done: u32, now: SystemTime) -> RetryDecision {
        if retries_done >= self.max_retries || !error.is_auto_retryable() {
            return RetryDecision::Stop;
        }

        let wait = match error.retry_after() {
            Some(hint) => {
                let wait = hint.wait_duration(now).max(MIN_WAIT);
                if wait > self.max_wait {
                    return RetryDecision::Stop;
                }
                wait
            }
            None => {
                let first = match error {
                    EvrenError::RateLimited { .. } => RATE_LIMIT_FALLBACK,
                    _ => BUSY_FALLBACK,
                };
                first
                    .saturating_mul(1u32 << retries_done.min(HARD_MAX_RETRIES))
                    .min(self.max_wait)
            }
        };
        RetryDecision::RetryAfter(wait)
    }
}

/// Runs `op`, resending it while `policy` allows. `evren_error` picks the
/// [`EvrenError`] out of the caller's error type; an error without one is
/// returned at once.
pub(crate) async fn run<T, E, Fut>(
    policy: &RetryPolicy,
    evren_error: impl Fn(&E) -> Option<&EvrenError>,
    mut op: impl FnMut() -> Fut,
) -> Result<T, E>
where
    Fut: Future<Output = Result<T, E>>,
{
    let mut retries_done = 0;
    loop {
        let error = match op().await {
            Ok(value) => return Ok(value),
            Err(error) => error,
        };
        let Some(api_error) = evren_error(&error) else {
            return Err(error);
        };
        match policy.decide(api_error, retries_done, SystemTime::now()) {
            RetryDecision::Stop => return Err(error),
            RetryDecision::RetryAfter(wait) => {
                tokio::time::sleep(wait).await;
                retries_done += 1;
            }
        }
    }
}

/// The id of one gateway request, checked to be a single safe URL segment.
///
/// It may be sensitive, so `Debug` hides it and there is no `Display` or
/// public accessor. See the module docs: this crate never extracts it itself.
#[derive(Clone, PartialEq, Eq)]
pub struct RequestId(String);

/// The given text is not a usable request id. The text is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid request id")]
pub struct InvalidRequestId;

impl RequestId {
    /// Accepts 1 to [`MAX_REQUEST_ID_LEN`] ASCII letters, digits, `-`, `_` and
    /// `.`. `.` and `..` alone are refused, so the id always stays one plain
    /// path segment with nothing to encode.
    pub fn new(value: &str) -> Result<Self, InvalidRequestId> {
        let valid = !value.is_empty()
            && value.len() <= MAX_REQUEST_ID_LEN
            && value != "."
            && value != ".."
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
        if valid {
            Ok(Self(value.to_owned()))
        } else {
            Err(InvalidRequestId)
        }
    }

    pub(crate) fn as_segment(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RequestId(<redacted>)")
    }
}

/// The gateway's answer to a request status query, left uninterpreted.
#[derive(Clone, PartialEq, Eq)]
pub struct RequestStatus {
    body: String,
}

impl RequestStatus {
    /// The body exactly as received. Its schema is undocumented: do not log it,
    /// show it, or decide from it whether to resend anything.
    pub fn raw_body(&self) -> &str {
        &self.body
    }
}

impl fmt::Debug for RequestStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestStatus")
            .field("body_bytes", &self.body.len())
            .finish_non_exhaustive()
    }
}

pub(crate) enum BodyRead {
    Complete(Vec<u8>),
    /// More than the limit was sent; only the first `limit` bytes are kept.
    TooLarge(Vec<u8>),
    Failed,
}

pub(crate) async fn read_limited(body: &mut dyn BodyStream, limit: usize) -> BodyRead {
    let mut collected = Vec::new();
    loop {
        match timeout(READ_TIMEOUT, body.next_chunk()).await {
            Ok(Ok(Some(chunk))) => {
                let room = limit - collected.len();
                if chunk.len() > room {
                    collected.extend_from_slice(&chunk[..room]);
                    return BodyRead::TooLarge(collected);
                }
                collected.extend_from_slice(&chunk);
            }
            Ok(Ok(None)) => return BodyRead::Complete(collected),
            Ok(Err(_)) | Err(_) => return BodyRead::Failed,
        }
    }
}

/// Total time for a request whose answer is small, so a connection that only
/// trickles cannot hold it open for ever.
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// Sends the status query once. Errors are classified from `error.code`; the
/// body is read with a size limit and never copied into an error.
pub(crate) async fn fetch_status(
    transport: &dyn Transport,
    url: String,
    headers: HeaderMap,
) -> Result<RequestStatus, EvrenError> {
    timeout(REQUEST_TIMEOUT, async {
        let mut response = transport
            .send_stream(TransportRequest {
                method: Method::GET,
                url,
                headers,
                body: None,
            })
            .await
            .map_err(EvrenError::from)?;
        let status = response.status;
        let body = read_limited(response.body.as_mut(), MAX_STATUS_BODY_BYTES).await;

        if !(200..300).contains(&status) {
            let retry_after = response
                .headers
                .get(RETRY_AFTER)
                .and_then(|value: &HeaderValue| value.to_str().ok())
                .and_then(RetryAfter::parse);
            let bytes = match &body {
                BodyRead::Complete(bytes) | BodyRead::TooLarge(bytes) => bytes.as_slice(),
                BodyRead::Failed => &[],
            };
            let code = error_code(bytes);
            return Err(EvrenError::classify(status, code.as_deref(), retry_after));
        }

        match body {
            BodyRead::Complete(bytes) => String::from_utf8(bytes)
                .map(|body| RequestStatus { body })
                .map_err(|_| EvrenError::Unexpected { status }),
            BodyRead::TooLarge(_) => Err(EvrenError::Unexpected { status }),
            BodyRead::Failed => Err(EvrenError::Connection),
        }
    })
    .await
    .map_err(|_| EvrenError::Connection)?
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
        time::UNIX_EPOCH,
    };

    use evren_policy::http::header::{AUTHORIZATION, CONTENT_TYPE};
    use serde_json::{Value, json};
    use tokio::time::Instant;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::auth::ApiKey;
    use crate::chat::{ChatError, ChatMessage, ChatRequest};
    use crate::client::EvrenClient;
    use crate::transport::test_support::{ReqwestTransport, ScriptedBody, Step};
    use crate::transport::{PolicyTransport, StreamFuture, TransportError, TransportStream};

    const SECRET: &str = "evren_llm_test-secret_123";
    const BASE: &str = "https://evren.test/v1";

    fn secs(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    fn after(seconds: u64) -> Option<RetryAfter> {
        Some(RetryAfter::Delay(secs(seconds)))
    }

    fn rate_limited(retry_after: Option<RetryAfter>) -> EvrenError {
        EvrenError::RateLimited { retry_after }
    }

    fn busy(retry_after: Option<RetryAfter>) -> EvrenError {
        EvrenError::ServiceBusy { retry_after }
    }

    fn decide(error: &EvrenError, retries_done: u32) -> RetryDecision {
        RetryPolicy::default().decide(error, retries_done, UNIX_EPOCH)
    }

    // --- RetryPolicy::decide ---------------------------------------------

    #[test]
    fn rate_limit_waits_at_least_the_retry_after_delay() {
        assert_eq!(
            decide(&rate_limited(after(30)), 0),
            RetryDecision::RetryAfter(secs(30))
        );
        assert_eq!(
            decide(&rate_limited(after(60)), 2),
            RetryDecision::RetryAfter(secs(60))
        );
    }

    #[test]
    fn retry_after_http_date_is_measured_from_now() {
        let now = UNIX_EPOCH + secs(1_000_000);
        let hint = Some(RetryAfter::DateTime(now + secs(45)));
        assert_eq!(
            RetryPolicy::default().decide(&rate_limited(hint), 0, now),
            RetryDecision::RetryAfter(secs(45))
        );
    }

    #[test]
    fn past_http_date_and_zero_delay_still_wait_the_minimum() {
        let now = UNIX_EPOCH + secs(1_000_000);
        let past = Some(RetryAfter::DateTime(now - secs(500)));
        assert_eq!(
            RetryPolicy::default().decide(&rate_limited(past), 0, now),
            RetryDecision::RetryAfter(MIN_WAIT)
        );
        assert_eq!(
            decide(&rate_limited(after(0)), 0),
            RetryDecision::RetryAfter(MIN_WAIT)
        );
    }

    #[test]
    fn excessive_retry_after_stops_instead_of_resending_early() {
        assert_eq!(decide(&rate_limited(after(61)), 0), RetryDecision::Stop);
        assert_eq!(decide(&rate_limited(after(86_400)), 0), RetryDecision::Stop);
        let now = UNIX_EPOCH + secs(1_000_000);
        let far = Some(RetryAfter::DateTime(now + secs(7_200)));
        assert_eq!(
            RetryPolicy::default().decide(&busy(far), 0, now),
            RetryDecision::Stop
        );
        // The limit itself is still honoured.
        assert_eq!(
            decide(&rate_limited(after(60)), 0),
            RetryDecision::RetryAfter(secs(60))
        );
    }

    #[test]
    fn missing_retry_after_uses_a_doubling_fallback_within_the_cap() {
        assert_eq!(
            decide(&rate_limited(None), 0),
            RetryDecision::RetryAfter(secs(10))
        );
        assert_eq!(
            decide(&rate_limited(None), 1),
            RetryDecision::RetryAfter(secs(20))
        );
        assert_eq!(
            decide(&rate_limited(None), 2),
            RetryDecision::RetryAfter(secs(40))
        );
        // 80 s would pass the 60 s cap; with no server demand it is clamped.
        let long = RetryPolicy::new(5, secs(60));
        assert_eq!(
            long.decide(&rate_limited(None), 3, UNIX_EPOCH),
            RetryDecision::RetryAfter(secs(60))
        );
    }

    #[test]
    fn busy_errors_wait_briefly_and_are_bounded() {
        let capacity = EvrenError::ModelCapacityExhausted { retry_after: None };
        assert_eq!(decide(&capacity, 0), RetryDecision::RetryAfter(secs(2)));
        assert_eq!(decide(&busy(None), 1), RetryDecision::RetryAfter(secs(4)));
        assert_eq!(decide(&busy(None), 2), RetryDecision::RetryAfter(secs(8)));
        assert_eq!(decide(&busy(None), 3), RetryDecision::Stop);
        assert_eq!(decide(&capacity, 3), RetryDecision::Stop);
    }

    #[test]
    fn busy_errors_honour_a_server_hint() {
        assert_eq!(
            decide(&busy(after(7)), 0),
            RetryDecision::RetryAfter(secs(7))
        );
        assert_eq!(decide(&busy(after(600)), 0), RetryDecision::Stop);
    }

    #[test]
    fn nothing_else_is_ever_retried() {
        for error in [
            EvrenError::ExecutionUnknown,
            EvrenError::Connection,
            EvrenError::TermsNotAccepted,
            EvrenError::InsufficientCredits,
            EvrenError::Unexpected { status: 503 },
            EvrenError::Unexpected { status: 429 },
            EvrenError::InvalidModelId,
        ] {
            for done in 0..=HARD_MAX_RETRIES {
                assert_eq!(decide(&error, done), RetryDecision::Stop, "{error:?}");
            }
        }
    }

    #[test]
    fn policy_limits_are_clamped() {
        let policy = RetryPolicy::new(1_000, Duration::from_secs(86_400));
        assert_eq!(policy.max_retries(), HARD_MAX_RETRIES);
        assert_eq!(policy.max_wait(), HARD_MAX_WAIT);
        let policy = RetryPolicy::new(1, Duration::ZERO);
        assert_eq!(policy.max_wait(), MIN_WAIT);
        assert_eq!(
            RetryPolicy::none().decide(&rate_limited(after(1)), 0, UNIX_EPOCH),
            RetryDecision::Stop
        );
    }

    #[test]
    fn mixed_failures_share_one_retry_budget() {
        let policy = RetryPolicy::new(2, secs(60));
        assert!(matches!(
            policy.decide(&busy(None), 1, UNIX_EPOCH),
            RetryDecision::RetryAfter(_)
        ));
        assert_eq!(
            policy.decide(&rate_limited(after(1)), 2, UNIX_EPOCH),
            RetryDecision::Stop
        );
    }

    // --- RequestId and RequestStatus -------------------------------------

    #[test]
    fn request_ids_stay_one_plain_segment() {
        for id in ["abc", "req_123-ABC.x", "0", &"a".repeat(MAX_REQUEST_ID_LEN)] {
            assert!(RequestId::new(id).is_ok(), "{id:?}");
        }
        for id in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a?b=1",
            "a#b",
            "a%2Fb",
            "a b",
            "a\nb",
            "a\0b",
            "kimlik-ğ",
            "../etc",
            &"a".repeat(MAX_REQUEST_ID_LEN + 1),
        ] {
            assert_eq!(RequestId::new(id), Err(InvalidRequestId), "{id:?}");
        }
    }

    #[test]
    fn request_id_and_status_hide_their_contents() {
        let id = RequestId::new("req-secret-value").unwrap();
        assert!(!format!("{id:?}").contains("secret"));
        let status = RequestStatus {
            body: "private-body".into(),
        };
        let debug = format!("{status:?}");
        assert!(!debug.contains("private"));
        assert!(debug.contains("12"));
        assert!(!InvalidRequestId.to_string().contains("secret"));
    }

    // --- run(): retries over a scripted gateway ---------------------------

    enum Reply {
        Http {
            status: u16,
            retry_after: Option<String>,
            content_type: &'static str,
            steps: Vec<Step>,
        },
        ConnectFail,
    }

    fn error_reply(status: u16, code: &str, retry_after: Option<&str>) -> Reply {
        Reply::Http {
            status,
            retry_after: retry_after.map(str::to_owned),
            content_type: "application/json",
            steps: vec![Step::Chunk(
                json!({ "error": { "code": code, "message": "leaky-secret-value" } })
                    .to_string()
                    .into_bytes(),
            )],
        }
    }

    fn stream_reply(steps: Vec<Step>) -> Reply {
        Reply::Http {
            status: 200,
            retry_after: None,
            content_type: "text/event-stream",
            steps,
        }
    }

    fn sse(data: &str) -> Vec<u8> {
        format!("data: {data}\n\n").into_bytes()
    }

    fn content(text: &str) -> Vec<u8> {
        sse(&json!({ "choices": [{ "delta": { "content": text } }] }).to_string())
    }

    struct Seen {
        method: Method,
        url: String,
        at: Instant,
        authorization_headers: usize,
    }

    /// Answers requests from a queue and records each one with the (possibly
    /// paused) tokio time at which it arrived.
    struct Gateway {
        replies: Mutex<VecDeque<Reply>>,
        seen: Mutex<Vec<Seen>>,
    }

    impl Gateway {
        fn new(replies: Vec<Reply>) -> Arc<Self> {
            Arc::new(Self {
                replies: Mutex::new(replies.into()),
                seen: Mutex::new(Vec::new()),
            })
        }

        fn requests(&self) -> usize {
            self.seen.lock().unwrap().len()
        }

        fn gaps(&self) -> Vec<Duration> {
            let seen = self.seen.lock().unwrap();
            seen.windows(2)
                .map(|pair| pair[1].at - pair[0].at)
                .collect()
        }
    }

    impl Transport for Gateway {
        fn send_stream<'a>(&'a self, request: TransportRequest) -> StreamFuture<'a> {
            Box::pin(async move {
                self.seen.lock().unwrap().push(Seen {
                    method: request.method.clone(),
                    url: request.url.clone(),
                    at: Instant::now(),
                    authorization_headers: request.headers.get_all(AUTHORIZATION).iter().count(),
                });
                let reply = self
                    .replies
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("the test scripted a reply for every request");
                match reply {
                    Reply::ConnectFail => Err(TransportError::Connection),
                    Reply::Http {
                        status,
                        retry_after,
                        content_type,
                        steps,
                    } => {
                        let mut headers = HeaderMap::new();
                        headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
                        if let Some(value) = retry_after {
                            headers.insert(RETRY_AFTER, HeaderValue::from_str(&value).unwrap());
                        }
                        Ok(TransportStream {
                            status,
                            headers,
                            body: Box::new(ScriptedBody::new(steps, Default::default())),
                        })
                    }
                }
            })
        }
    }

    fn client_for(gateway: &Arc<Gateway>) -> EvrenClient {
        EvrenClient::for_test(
            gateway.clone(),
            BASE,
            ApiKey::new(SECRET).expect("valid test key"),
        )
    }

    fn request() -> ChatRequest {
        ChatRequest::new("model-a", vec![ChatMessage::user("Merhaba")])
    }

    async fn drain(stream: &mut crate::chat::ChatStream) -> Result<usize, ChatError> {
        let mut deltas = 0;
        while stream.next_delta().await?.is_some() {
            deltas += 1;
        }
        Ok(deltas)
    }

    #[tokio::test(start_paused = true)]
    async fn rate_limit_is_resent_only_after_retry_after() {
        let gateway = Gateway::new(vec![
            error_reply(429, "rate_limited", Some("30")),
            stream_reply(vec![Step::Chunk(content("x")), Step::Chunk(sse("[DONE]"))]),
        ]);
        let client = client_for(&gateway);

        let mut stream = client
            .chat_stream_with_retry(&request(), &RetryPolicy::default())
            .await
            .expect("second attempt succeeds");

        assert_eq!(gateway.requests(), 2);
        assert!(gateway.gaps()[0] >= secs(30), "{:?}", gateway.gaps());
        assert_eq!(drain(&mut stream).await, Ok(1));
        let seen = gateway.seen.lock().unwrap();
        assert!(seen.iter().all(|request| request.method == Method::POST));
        assert!(
            seen.iter()
                .all(|request| request.authorization_headers == 1)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn http_date_retry_after_is_honoured() {
        let when = SystemTime::now() + secs(90);
        let gateway = Gateway::new(vec![
            error_reply(429, "rate_limited", Some(&httpdate::fmt_http_date(when))),
            stream_reply(vec![Step::Chunk(sse("[DONE]"))]),
        ]);
        let client = client_for(&gateway);

        client
            .chat_stream_with_retry(&request(), &RetryPolicy::new(3, secs(120)))
            .await
            .expect("second attempt succeeds");

        // The date has whole-second precision, so allow for the dropped fraction.
        assert!(gateway.gaps()[0] >= secs(88), "{:?}", gateway.gaps());
    }

    #[tokio::test(start_paused = true)]
    async fn missing_and_zero_retry_after_get_a_safe_wait() {
        let gateway = Gateway::new(vec![
            error_reply(429, "rate_limited", None),
            error_reply(429, "rate_limited", Some("0")),
            stream_reply(vec![Step::Chunk(sse("[DONE]"))]),
        ]);
        let client = client_for(&gateway);

        client
            .chat_stream_with_retry(&request(), &RetryPolicy::default())
            .await
            .expect("third attempt succeeds");

        let gaps = gateway.gaps();
        assert!(gaps[0] >= RATE_LIMIT_FALLBACK, "{gaps:?}");
        assert!(gaps[1] >= MIN_WAIT, "{gaps:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn excessive_retry_after_is_not_waited_out_or_cut_short() {
        let gateway = Gateway::new(vec![error_reply(429, "rate_limited", Some("86400"))]);
        let client = client_for(&gateway);
        let started = Instant::now();

        let error = client
            .chat_stream_with_retry(&request(), &RetryPolicy::default())
            .await
            .expect_err("must give up");

        assert_eq!(gateway.requests(), 1);
        assert_eq!(started.elapsed(), Duration::ZERO);
        assert_eq!(
            error,
            ChatError::Api(rate_limited(after(86_400))),
            "the hint stays available to the caller"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn busy_gateway_is_retried_a_bounded_number_of_times() {
        for code in ["service_busy", "model_capacity_exhausted"] {
            let gateway = Gateway::new(vec![
                error_reply(503, code, None),
                error_reply(503, code, None),
                error_reply(503, code, None),
                error_reply(503, code, None),
            ]);
            let client = client_for(&gateway);

            let error = client
                .chat_stream_with_retry(&request(), &RetryPolicy::default())
                .await
                .expect_err("must give up");

            // One attempt plus DEFAULT_MAX_RETRIES resends; the fifth reply is unused.
            assert_eq!(gateway.requests(), 1 + DEFAULT_MAX_RETRIES as usize);
            assert_eq!(gateway.replies.lock().unwrap().len(), 0);
            assert!(matches!(
                error,
                ChatError::Api(
                    EvrenError::ServiceBusy { .. } | EvrenError::ModelCapacityExhausted { .. }
                )
            ));
            let gaps = gateway.gaps();
            assert!(
                gaps[0] >= secs(2) && gaps[1] >= secs(4) && gaps[2] >= secs(8),
                "{gaps:?}"
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn busy_gateway_recovers_on_a_later_attempt() {
        let gateway = Gateway::new(vec![
            error_reply(503, "service_busy", Some("3")),
            stream_reply(vec![Step::Chunk(sse("[DONE]"))]),
        ]);
        let client = client_for(&gateway);

        client
            .chat_stream_with_retry(&request(), &RetryPolicy::default())
            .await
            .expect("second attempt succeeds");

        assert_eq!(gateway.requests(), 2);
        assert!(gateway.gaps()[0] >= secs(3));
    }

    #[tokio::test(start_paused = true)]
    async fn execution_unknown_is_never_resent() {
        let gateway = Gateway::new(vec![
            error_reply(503, "execution_unknown", Some("1")),
            stream_reply(vec![Step::Chunk(sse("[DONE]"))]),
        ]);
        let client = client_for(&gateway);

        let error = client
            .chat_stream_with_retry(&request(), &RetryPolicy::default())
            .await
            .expect_err("must not retry");

        assert_eq!(error, ChatError::Api(EvrenError::ExecutionUnknown));
        assert_eq!(gateway.requests(), 1);
        assert!(!format!("{error:?}{error}").contains("leaky-secret-value"));
    }

    #[tokio::test(start_paused = true)]
    async fn other_failures_are_never_resent() {
        let cases = [
            (
                error_reply(403, "terms_not_accepted", None),
                EvrenError::TermsNotAccepted,
            ),
            (
                error_reply(402, "insufficient_credits", None),
                EvrenError::InsufficientCredits,
            ),
            (
                error_reply(500, "something_new", None),
                EvrenError::Unexpected { status: 500 },
            ),
            (
                error_reply(429, "something_new", Some("1")),
                EvrenError::Unexpected { status: 429 },
            ),
            (Reply::ConnectFail, EvrenError::Connection),
        ];
        for (reply, expected) in cases {
            let gateway = Gateway::new(vec![reply]);
            let client = client_for(&gateway);

            let error = client
                .chat_stream_with_retry(&request(), &RetryPolicy::default())
                .await
                .expect_err("must not retry");

            assert_eq!(error, ChatError::Api(expected));
            assert_eq!(gateway.requests(), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_policy_without_retries_sends_once() {
        let gateway = Gateway::new(vec![error_reply(429, "rate_limited", Some("1"))]);
        let client = client_for(&gateway);

        let error = client
            .chat_stream_with_retry(&request(), &RetryPolicy::none())
            .await
            .expect_err("must not retry");

        assert_eq!(error, ChatError::Api(rate_limited(after(1))));
        assert_eq!(gateway.requests(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_cut_off_part_way_is_never_resent() {
        let gateway = Gateway::new(vec![
            stream_reply(vec![Step::Chunk(content("yarım")), Step::Fail]),
            stream_reply(vec![
                Step::Chunk(content("ikinci")),
                Step::Chunk(sse("[DONE]")),
            ]),
        ]);
        let client = client_for(&gateway);

        let mut stream = client
            .chat_stream_with_retry(&request(), &RetryPolicy::default())
            .await
            .expect("the stream opens");
        let result = drain(&mut stream).await;

        assert_eq!(result, Err(ChatError::Interrupted));
        assert_eq!(stream.next_delta().await, Err(ChatError::Interrupted));
        assert_eq!(gateway.requests(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_that_ends_without_done_or_stalls_is_never_resent() {
        let gateway = Gateway::new(vec![
            stream_reply(vec![Step::Chunk(content("yarım"))]),
            stream_reply(vec![Step::Chunk(sse("[DONE]"))]),
        ]);
        let client = client_for(&gateway);
        let mut stream = client
            .chat_stream_with_retry(&request(), &RetryPolicy::default())
            .await
            .unwrap();
        assert_eq!(drain(&mut stream).await, Err(ChatError::Interrupted));
        assert_eq!(gateway.requests(), 1);

        let gateway = Gateway::new(vec![
            stream_reply(vec![Step::Chunk(content("yarım")), Step::Hang]),
            stream_reply(vec![Step::Chunk(sse("[DONE]"))]),
        ]);
        let client = client_for(&gateway);
        let mut stream = client
            .chat_stream_with_retry(&request(), &RetryPolicy::default())
            .await
            .unwrap();
        assert_eq!(drain(&mut stream).await, Err(ChatError::TimedOut));
        assert_eq!(gateway.requests(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn plain_chat_stream_still_never_retries() {
        let gateway = Gateway::new(vec![
            error_reply(429, "rate_limited", Some("1")),
            stream_reply(vec![Step::Chunk(sse("[DONE]"))]),
        ]);
        let client = client_for(&gateway);

        let error = client.chat_stream(&request()).await.expect_err("one try");

        assert_eq!(error, ChatError::Api(rate_limited(after(1))));
        assert_eq!(gateway.requests(), 1);
    }

    // --- request status ----------------------------------------------------

    fn id(value: &str) -> RequestId {
        RequestId::new(value).expect("valid request id")
    }

    async fn wiremock_client(server: &MockServer) -> EvrenClient {
        EvrenClient::for_test(
            Arc::new(ReqwestTransport::new()),
            &format!("{}/v1", server.uri()),
            ApiKey::new(SECRET).expect("valid test key"),
        )
    }

    #[tokio::test]
    async fn status_query_uses_one_safe_url_and_one_credential() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/requests/req_abc-123.x"))
            .and(header("authorization", format!("Bearer {SECRET}")))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "anything": "undocumented" })),
            )
            .expect(1)
            .mount(&server)
            .await;
        let client = wiremock_client(&server).await;

        let status = client
            .request_status(&id("req_abc-123.x"))
            .await
            .expect("status is returned");

        let body: Value = serde_json::from_str(status.raw_body()).unwrap();
        assert_eq!(body["anything"], "undocumented");
        assert!(!format!("{status:?}").contains("undocumented"));
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].headers.get_all("authorization").iter().count(),
            1
        );
        assert!(requests[0].headers.get("x-api-key").is_none());
        assert!(requests[0].url.query().is_none());
    }

    #[tokio::test]
    async fn status_query_errors_use_the_code_and_leak_nothing() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/requests/req-1"))
            .respond_with(
                ResponseTemplate::new(429)
                    .insert_header("retry-after", "7")
                    .set_body_json(json!({
                        "error": { "code": "rate_limited", "message": "leaky-secret-value" }
                    })),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/requests/req-404"))
            .respond_with(ResponseTemplate::new(404).set_body_string("leaky-secret-value"))
            .expect(1)
            .mount(&server)
            .await;
        let client = wiremock_client(&server).await;

        let limited = client.request_status(&id("req-1")).await.unwrap_err();
        assert_eq!(limited, rate_limited(after(7)));
        let missing = client.request_status(&id("req-404")).await.unwrap_err();
        assert_eq!(missing, EvrenError::Unexpected { status: 404 });

        for error in [limited, missing] {
            assert!(!format!("{error:?}{error}").contains("leaky-secret-value"));
        }
        // Exactly one attempt per query: the status call does not retry.
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn status_body_is_bounded_and_must_be_text() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/requests/big"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(vec![b'a'; MAX_STATUS_BODY_BYTES + 1]),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/requests/edge"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(vec![b'a'; MAX_STATUS_BODY_BYTES]),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/requests/binary"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0xff, 0xfe]))
            .mount(&server)
            .await;
        let client = wiremock_client(&server).await;

        assert_eq!(
            client.request_status(&id("big")).await.unwrap_err(),
            EvrenError::Unexpected { status: 200 }
        );
        assert_eq!(
            client
                .request_status(&id("edge"))
                .await
                .unwrap()
                .raw_body()
                .len(),
            MAX_STATUS_BODY_BYTES
        );
        assert_eq!(
            client.request_status(&id("binary")).await.unwrap_err(),
            EvrenError::Unexpected { status: 200 }
        );
    }

    #[tokio::test]
    async fn status_query_goes_through_the_allowlisted_transport() {
        // The production transport only talks to EVREN over HTTPS, so a local
        // plain-HTTP address is refused before any connection is made.
        let server = MockServer::start().await;
        let client = EvrenClient::for_test(
            Arc::new(PolicyTransport::new().expect("policy client builds")),
            &format!("{}/v1", server.uri()),
            ApiKey::new(SECRET).expect("valid test key"),
        );

        let error = client.request_status(&id("req-1")).await.unwrap_err();

        assert_eq!(error, EvrenError::Connection);
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn status_query_never_resends_after_execution_unknown() {
        let gateway = Gateway::new(vec![error_reply(503, "execution_unknown", None)]);
        let client = client_for(&gateway);

        let error = client.request_status(&id("req-1")).await.unwrap_err();

        assert_eq!(error, EvrenError::ExecutionUnknown);
        assert_eq!(gateway.requests(), 1);
        let seen = gateway.seen.lock().unwrap();
        assert_eq!(seen[0].method, Method::GET);
        assert_eq!(seen[0].url, format!("{BASE}/requests/req-1"));
    }

    // --- one real round trip -----------------------------------------------

    #[tokio::test]
    async fn real_http_round_trip_waits_for_retry_after() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(
                ResponseTemplate::new(429)
                    .insert_header("retry-after", "1")
                    .set_body_json(json!({ "error": { "code": "rate_limited" } })),
            )
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "text/event-stream")
                    .set_body_bytes(sse("[DONE]")),
            )
            .expect(1)
            .mount(&server)
            .await;
        let client = wiremock_client(&server).await;
        let started = std::time::Instant::now();

        let mut stream = client
            .chat_stream_with_retry(&request(), &RetryPolicy::default())
            .await
            .expect("second attempt succeeds");

        assert!(started.elapsed() >= secs(1));
        assert_eq!(drain(&mut stream).await, Ok(0));
        let posts = server.received_requests().await.unwrap();
        assert_eq!(posts.len(), 2);
    }
}
