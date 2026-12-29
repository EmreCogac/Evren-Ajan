//! EVREN API client foundation.
//!
//! The client sends every request through [`crate::transport::PolicyTransport`]
//! so outbound traffic stays on the `evren-policy` allowlist. It currently
//! exposes the model listing, single model lookup, and quota endpoints; the
//! terms-of-use flow lives in [`crate::terms`].

use std::sync::Arc;

use evren_policy::config::{AdminPolicyError, NetworkConfig};
use evren_policy::http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue, RETRY_AFTER};
use evren_policy::http::{HeaderMap, Method};
use tokio::time::timeout;

use crate::auth::ApiKey;
use crate::chat::{self, ChatError, ChatRequest, ChatStream};
use crate::error::{EvrenError, RetryAfter};
use crate::keystore::ProxyCredentialStore;
use crate::models::{Model, parse_model, parse_models};
use crate::ocr::{self, ApprovedOcrImage, OcrText};
use crate::quota::{DAILY_REMAINING_TOKENS_HEADER, Quota, remaining_tokens};
use crate::retry::{
    self, BodyRead, REQUEST_TIMEOUT, RequestId, RequestStatus, RetryPolicy, read_limited,
};
use crate::transport::{PolicyTransport, Transport, TransportRequest, TransportResponse};

/// Base address of the OpenAI-compatible EVREN gateway, including `/v1`.
pub const DEFAULT_BASE_URL: &str = "https://evren-llmapi.ssyz.org.tr/v1";

const MAX_MODELS_BODY_BYTES: usize = 4 * 1024 * 1024;
/// The terms text may be 1 MiB and JSON escaping can make it several times longer.
const MAX_TERMS_BODY_BYTES: usize = 8 * 1024 * 1024;
const MAX_SMALL_BODY_BYTES: usize = 64 * 1024;

/// How much of the answer to `path` is read into memory.
fn body_limit(path: &str) -> usize {
    if path == "/terms/text" {
        MAX_TERMS_BODY_BYTES
    } else if path.starts_with("/models") {
        MAX_MODELS_BODY_BYTES
    } else {
        MAX_SMALL_BODY_BYTES
    }
}

/// Why no client could be built: the machine policy, when it is the reason.
fn setup_error(network: Result<NetworkConfig, AdminPolicyError>) -> EvrenError {
    match network {
        Err(problem) => EvrenError::Policy(problem),
        Ok(_) => EvrenError::Connection,
    }
}

/// An EVREN API client bound to one validated key and one base address.
pub struct EvrenClient {
    transport: Arc<dyn Transport>,
    base_url: String,
    api_key: ApiKey,
}

impl EvrenClient {
    /// Builds a client whose traffic passes through the policy allowlist. With
    /// an `https://` proxy in the machine policy it also uses the proxy
    /// credentials saved in [`ProxyCredentialStore`]; build a new client after
    /// changing them.
    pub fn new(api_key: ApiKey) -> Result<Self, EvrenError> {
        // Saved proxy credentials that cannot be read are simply not used.
        let transport = PolicyTransport::with_stored_proxy_credentials(|| {
            ProxyCredentialStore::native().ok()?.load().ok().flatten()
        })
        .map_err(|_| setup_error(NetworkConfig::load()))?;
        Ok(Self::with_transport(
            Arc::new(transport),
            DEFAULT_BASE_URL,
            api_key,
        ))
    }

    fn with_transport(transport: Arc<dyn Transport>, base_url: &str, api_key: ApiKey) -> Self {
        Self {
            transport,
            base_url: base_url.trim_end_matches('/').to_owned(),
            api_key,
        }
    }

    /// For tests in other crates: a client for a mock server on this machine.
    /// `None` for anything but `http://127.0.0.1:<port>`, so it cannot be used
    /// to send data anywhere else.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_loopback(base_url: &str, api_key: ApiKey) -> Option<Self> {
        let rest = base_url.strip_prefix("http://127.0.0.1:")?;
        let port = rest.split('/').next()?;
        port.parse::<u16>().ok()?;
        Some(Self::with_transport(
            Arc::new(crate::transport::loopback::ReqwestTransport::new()),
            base_url,
            api_key,
        ))
    }

    /// Builds a client with an injected transport. Only unit tests use this.
    #[cfg(test)]
    pub(crate) fn for_test(transport: Arc<dyn Transport>, base_url: &str, api_key: ApiKey) -> Self {
        Self::with_transport(transport, base_url, api_key)
    }

    /// `GET /v1/models`: lists every model the gateway reports.
    pub async fn list_models(&self) -> Result<Vec<Model>, EvrenError> {
        let response = self.get("/models").await?;
        let body = self.body_text(&response)?;
        parse_models(body).map_err(|_| EvrenError::Unexpected {
            status: response.status,
        })
    }

    /// `GET /v1/models/{id}`: looks up one model by id.
    ///
    /// The id is validated and percent-encoded so it always stays a single URL
    /// path segment; empty ids and path traversal are rejected before any
    /// request is built.
    pub async fn get_model(&self, id: &str) -> Result<Model, EvrenError> {
        let segment = encode_model_id(id)?;
        let response = self.get(&format!("/models/{segment}")).await?;
        let body = self.body_text(&response)?;
        parse_model(body).map_err(|_| EvrenError::Unexpected {
            status: response.status,
        })
    }

    /// `GET /v1/quota`: reports the remaining daily token quota.
    ///
    /// The response body shape is undocumented (see `docs/TASKS.md` Ö7), so
    /// this method does not model it. Only the value documented by
    /// `AGENTS.md` is surfaced: the `x-evren-daily-remaining-tokens` header.
    pub async fn get_quota(&self) -> Result<Quota, EvrenError> {
        let response = self.get("/quota").await?;
        Ok(Quota {
            remaining_tokens: remaining_tokens(
                response
                    .headers
                    .get(DAILY_REMAINING_TOKENS_HEADER)
                    .map(HeaderValue::as_bytes),
            ),
        })
    }

    /// `POST /v1/chat/completions` with `stream: true`.
    ///
    /// Returns once the server accepted the request; read the answer with
    /// [`ChatStream::next_delta`]. Failures before the first byte are
    /// classified from `error.code`. This never retries: a request whose
    /// outcome is unknown must not run twice.
    pub async fn chat_stream(&self, request: &ChatRequest) -> Result<ChatStream, ChatError> {
        let headers = self.auth_headers()?;
        chat::open_stream(
            self.transport.as_ref(),
            format!("{}/chat/completions", self.base_url),
            headers,
            request,
        )
        .await
    }

    /// Like [`Self::chat_stream`], but opening the stream is sent again when
    /// `policy` allows (`429`, `model_capacity_exhausted`, `service_busy`).
    ///
    /// Only the opening is retried, and only for failures the gateway
    /// reported before any answer began. `execution_unknown`, a failed
    /// connection and every other error are returned at once, and a stream
    /// that breaks after it opened is never restarted. See [`crate::retry`].
    pub async fn chat_stream_with_retry(
        &self,
        request: &ChatRequest,
        policy: &RetryPolicy,
    ) -> Result<ChatStream, ChatError> {
        retry::run(policy, chat_api_error, || self.chat_stream(request)).await
    }

    /// `POST /v1/ocr`: reads the text of one page the user agreed to send.
    /// One attempt only. See [`crate::ocr`].
    pub async fn ocr(&self, image: ApprovedOcrImage) -> Result<OcrText, EvrenError> {
        self.ocr_with_retry(image, &RetryPolicy::none()).await
    }

    /// Like [`Self::ocr`], resending only what [`crate::retry`] allows: a
    /// request the gateway turned away, never `execution_unknown` or a failed
    /// connection.
    pub async fn ocr_with_retry(
        &self,
        image: ApprovedOcrImage,
        policy: &RetryPolicy,
    ) -> Result<OcrText, EvrenError> {
        let headers = self.auth_headers()?;
        let url = format!("{}/ocr", self.base_url);
        let body = ocr::request_body(image);
        retry::run(
            policy,
            |error| Some(error),
            || {
                ocr::send(
                    self.transport.as_ref(),
                    url.clone(),
                    headers.clone(),
                    body.clone(),
                )
            },
        )
        .await
    }

    /// `GET /v1/requests/{id}`: asks the gateway about an earlier request,
    /// for example after `execution_unknown`.
    ///
    /// One attempt only; the answer is returned uninterpreted because its
    /// schema is undocumented. See [`crate::retry`] for the assumptions.
    pub async fn request_status(&self, id: &RequestId) -> Result<RequestStatus, EvrenError> {
        let headers = self.auth_headers()?;
        retry::fetch_status(
            self.transport.as_ref(),
            format!("{}/requests/{}", self.base_url, id.as_segment()),
            headers,
        )
        .await
    }

    pub(crate) async fn get(&self, path: &str) -> Result<TransportResponse, EvrenError> {
        self.request(Method::GET, path, None).await
    }

    /// Sends a JSON body. Callers own the body; it is never logged here.
    pub(crate) async fn post_json(
        &self,
        path: &str,
        body: Vec<u8>,
    ) -> Result<TransportResponse, EvrenError> {
        self.request(Method::POST, path, Some(body)).await
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<TransportResponse, EvrenError> {
        let mut headers = self.auth_headers()?;
        if body.is_some() {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        }
        let request = TransportRequest {
            method,
            url: format!("{}{path}", self.base_url),
            headers,
            body,
        };
        // Never sent again from here: it may already have run.
        let response = timeout(REQUEST_TIMEOUT, self.read_whole(request, body_limit(path)))
            .await
            .map_err(|_| EvrenError::Connection)??;

        if (200..300).contains(&response.status) {
            return Ok(response);
        }

        let retry_after = response
            .headers
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(RetryAfter::parse);
        let code = error_code(&response.body);
        Err(EvrenError::classify(
            response.status,
            code.as_deref(),
            retry_after,
        ))
    }

    /// Reads at most `limit` bytes. A longer successful answer is refused; a
    /// longer error answer keeps its status, which is all that is needed.
    async fn read_whole(
        &self,
        request: TransportRequest,
        limit: usize,
    ) -> Result<TransportResponse, EvrenError> {
        let mut response = self
            .transport
            .send_stream(request)
            .await
            .map_err(EvrenError::from)?;
        let status = response.status;
        let body = match read_limited(response.body.as_mut(), limit).await {
            BodyRead::Complete(body) => body,
            BodyRead::TooLarge(_) if (200..300).contains(&status) => {
                return Err(EvrenError::Unexpected { status });
            }
            BodyRead::TooLarge(start) => start,
            BodyRead::Failed => return Err(EvrenError::Connection),
        };
        Ok(TransportResponse {
            status,
            headers: response.headers,
            body,
        })
    }

    /// Builds the single identity header. Never adds `X-API-Key` alongside it.
    fn auth_headers(&self) -> Result<HeaderMap, EvrenError> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));

        let mut value = HeaderValue::from_str(&format!("Bearer {}", self.api_key.expose_secret()))
            .map_err(|_| EvrenError::Connection)?;
        value.set_sensitive(true);
        headers.insert(AUTHORIZATION, value);

        Ok(headers)
    }

    fn body_text<'a>(&self, response: &'a TransportResponse) -> Result<&'a str, EvrenError> {
        std::str::from_utf8(&response.body).map_err(|_| EvrenError::Unexpected {
            status: response.status,
        })
    }
}

fn chat_api_error(error: &ChatError) -> Option<&EvrenError> {
    match error {
        ChatError::Api(error) => Some(error),
        _ => None,
    }
}

/// Reads a gateway error code without retaining or exposing the body.
pub(crate) fn error_code(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    value
        .get("error")
        .and_then(|error| error.get("code"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// Encodes a model id as a single, safe URL path segment.
fn encode_model_id(id: &str) -> Result<String, EvrenError> {
    if id.is_empty()
        || id == "."
        || id == ".."
        || id.contains(['/', '\\'])
        || id.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err(EvrenError::InvalidModelId);
    }

    let mut encoded = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    Ok(encoded)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_untrusted_policy_is_not_reported_as_a_connection_problem() {
        let error = setup_error(Err(AdminPolicyError::Untrusted));
        assert_eq!(
            error.user_message(),
            AdminPolicyError::Untrusted.to_string()
        );
        assert_eq!(
            setup_error(Ok(NetworkConfig::default())),
            EvrenError::Connection
        );
    }

    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    #[test]
    fn the_test_client_only_reaches_this_machine() {
        let key = || ApiKey::new("evren_llm_test").unwrap();
        assert!(EvrenClient::for_loopback("http://127.0.0.1:8080/v1", key()).is_some());
        for url in [
            "http://127.0.0.1:80@example.com/v1",
            "http://example.com/v1",
            "https://127.0.0.1:1/v1",
            "http://127.0.0.1/v1",
        ] {
            assert!(EvrenClient::for_loopback(url, key()).is_none(), "{url}");
        }
    }
    use crate::chat::ChatMessage;
    use crate::transport::test_support::ReqwestTransport;
    use crate::transport::test_support::{ScriptedTransport, Step};
    use evren_policy::http::HttpError;
    use std::{sync::atomic::Ordering, time::Duration};

    const SECRET: &str = "evren_llm_test-secret_123";

    fn key() -> ApiKey {
        ApiKey::new(SECRET).expect("valid test key")
    }

    async fn client_for(server: &MockServer) -> EvrenClient {
        EvrenClient::for_test(
            Arc::new(ReqwestTransport::new()),
            &format!("{}/v1", server.uri()),
            key(),
        )
    }

    /// Stands for a proxy that answered `407` to every connection.
    struct ProxyRefuses;

    impl Transport for ProxyRefuses {
        fn send_stream<'a>(&'a self, _: TransportRequest) -> crate::transport::StreamFuture<'a> {
            Box::pin(async { Err(HttpError::ProxyAuthRequired.into()) })
        }
    }

    #[tokio::test]
    async fn a_proxy_refusal_is_reported_as_such_on_every_path() {
        let client = EvrenClient::for_test(Arc::new(ProxyRefuses), DEFAULT_BASE_URL, key());
        let expected = EvrenError::ProxyAuthRequired;

        assert_eq!(client.list_models().await.unwrap_err(), expected);
        assert_eq!(client.get_quota().await.unwrap_err(), expected);
        let id = RequestId::new("req-1").expect("id");
        assert_eq!(client.request_status(&id).await.unwrap_err(), expected);
        let request = ChatRequest::new("model", vec![ChatMessage::user("x")]);
        assert_eq!(
            client.chat_stream(&request).await.err(),
            Some(ChatError::Api(expected.clone()))
        );
        assert!(!expected.is_auto_retryable());
        let message = expected.user_message();
        assert_ne!(message, EvrenError::Connection.user_message());
        assert_ne!(
            message,
            EvrenError::Unexpected { status: 401 }.user_message()
        );
        assert!(message.contains("kullanıcı adı") && message.contains("BT birimine"));
    }

    fn scripted(status: u16, steps: Vec<Step>) -> (Arc<ScriptedTransport>, EvrenClient) {
        let transport = Arc::new(ScriptedTransport::new(status, steps));
        let client = EvrenClient::for_test(transport.clone(), DEFAULT_BASE_URL, key());
        (transport, client)
    }

    #[tokio::test]
    async fn a_body_above_the_cap_is_refused_without_its_content() {
        for (path, limit) in [
            ("/models", MAX_MODELS_BODY_BYTES),
            ("/quota", MAX_SMALL_BODY_BYTES),
            ("/terms/status", MAX_SMALL_BODY_BYTES),
            ("/terms/text", MAX_TERMS_BODY_BYTES),
        ] {
            let (_, client) = scripted(200, vec![Step::Chunk(vec![b'z'; limit])]);
            assert_eq!(client.get(path).await.expect("fits").body.len(), limit);

            let steps = vec![Step::Chunk(vec![b'z'; limit]), Step::Chunk(b"z".to_vec())];
            let (transport, client) = scripted(200, steps);
            let error = client.get(path).await.err().expect("too large");
            assert_eq!(error, EvrenError::Unexpected { status: 200 }, "{path}");
            assert!(!format!("{error:?} {}", error.user_message()).contains("zzz"));
            assert_eq!(transport.seen().len(), 1);
        }
    }

    #[tokio::test]
    async fn a_huge_error_body_keeps_its_status() {
        let steps = vec![Step::Chunk(vec![b'z'; MAX_SMALL_BODY_BYTES + 1])];
        let (_, client) = scripted(429, steps);
        assert_eq!(
            client.get_quota().await.unwrap_err(),
            EvrenError::RateLimited { retry_after: None }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_body_that_only_trickles_hits_the_total_time_limit() {
        // Each read is well inside the per-read limit.
        let steps = (0..1000)
            .flat_map(|_| {
                [
                    Step::Delay(Duration::from_secs(50)),
                    Step::Chunk(b"a".to_vec()),
                ]
            })
            .collect();
        let (transport, client) = scripted(200, steps);
        let started = tokio::time::Instant::now();

        let error = client
            .post_json("/terms/accept", b"{}".to_vec())
            .await
            .err()
            .expect("times out");

        assert_eq!(error, EvrenError::Connection);
        assert_eq!(started.elapsed(), REQUEST_TIMEOUT);
        assert_eq!(transport.seen().len(), 1);
        assert!(transport.body_dropped().load(Ordering::SeqCst));
    }

    #[tokio::test(start_paused = true)]
    async fn a_body_that_stops_is_a_connection_error() {
        let (_, client) = scripted(200, vec![Step::Chunk(b"{".to_vec()), Step::Hang]);
        assert_eq!(
            client.list_models().await.unwrap_err(),
            EvrenError::Connection
        );
    }

    #[tokio::test]
    async fn lists_models_with_single_identity_header() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .and(header("authorization", format!("Bearer {SECRET}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [
                    { "id": "model-a", "capabilities": { "tools": true } },
                    { "id": "model-b" }
                ]
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        let models = client.list_models().await.expect("models should parse");

        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "model-a");
        assert!(models[0].supports_tools());

        let requests = server.received_requests().await.expect("requests recorded");
        assert_eq!(requests.len(), 1);
        let auth = requests[0].headers.get_all("authorization").iter().count();
        assert_eq!(auth, 1);
        assert!(requests[0].headers.get("x-api-key").is_none());
    }

    #[tokio::test]
    async fn gets_one_model_by_id() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models/model-a"))
            .and(header("authorization", format!("Bearer {SECRET}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "model-a",
                "capabilities": { "tools": true }
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        let model = client
            .get_model("model-a")
            .await
            .expect("model should parse");

        assert_eq!(model.id, "model-a");
        assert!(model.supports_tools());
    }

    #[tokio::test]
    async fn reads_quota_from_the_documented_header() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/quota"))
            .and(header("authorization", format!("Bearer {SECRET}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("x-evren-daily-remaining-tokens", "321")
                    .set_body_json(json!({ "undocumented": "ignored" })),
            )
            .expect(1)
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        let quota = client.get_quota().await.expect("quota should succeed");

        assert_eq!(quota.remaining_tokens, Some(321));
    }

    #[tokio::test]
    async fn quota_is_none_when_the_header_is_missing() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/quota"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .expect(1)
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        let quota = client.get_quota().await.expect("quota should succeed");

        assert_eq!(quota.remaining_tokens, None);
    }

    #[tokio::test]
    async fn rejects_unsafe_model_ids_without_a_request() {
        let server = MockServer::start().await;
        let client = client_for(&server).await;

        for id in ["", ".", "..", "a/b", "a\\b", "bad\nid"] {
            assert_eq!(
                client.get_model(id).await.expect_err("id must be rejected"),
                EvrenError::InvalidModelId,
                "{id:?}"
            );
        }

        let requests = server.received_requests().await.expect("requests recorded");
        assert!(requests.is_empty());
    }

    #[test]
    fn encodes_model_ids_as_one_segment() {
        assert_eq!(encode_model_id("model-a").unwrap(), "model-a");
        assert_eq!(encode_model_id("a b").unwrap(), "a%20b");
        assert_eq!(encode_model_id("a%2Fb").unwrap(), "a%252Fb");
        assert_eq!(encode_model_id("a:b").unwrap(), "a%3Ab");
    }

    #[tokio::test]
    async fn classifies_gateway_errors_without_leaking_the_body() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(403).set_body_json(json!({
                "error": {
                    "code": "terms_not_accepted",
                    "message": "leaky-secret-value"
                }
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        let error = client.list_models().await.expect_err("must fail");

        assert_eq!(error, EvrenError::TermsNotAccepted);
        assert!(!format!("{error:?}").contains("leaky-secret-value"));
        assert!(!format!("{error}").contains("leaky-secret-value"));
    }

    #[test]
    fn only_nested_error_codes_are_classified() {
        assert_eq!(error_code(br#"{"code":"service_busy"}"#), None);
    }

    #[tokio::test]
    async fn classifies_retry_after_on_rate_limit() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(
                ResponseTemplate::new(429)
                    .insert_header("retry-after", "30")
                    .set_body_json(json!({ "error": { "code": "rate_limited" } })),
            )
            .expect(1)
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        let error = client.list_models().await.expect_err("must fail");

        assert!(error.is_auto_retryable());
        assert_eq!(
            error
                .retry_after()
                .map(|value| value.wait_duration(std::time::UNIX_EPOCH)),
            Some(std::time::Duration::from_secs(30))
        );
    }

    #[tokio::test]
    async fn malformed_success_body_is_an_unexpected_response() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
            .expect(1)
            .mount(&server)
            .await;

        let client = client_for(&server).await;
        let error = client.list_models().await.expect_err("must fail");

        assert_eq!(error, EvrenError::Unexpected { status: 200 });
        assert!(!format!("{error:?}").contains("not json"));
    }
}
