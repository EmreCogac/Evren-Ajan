//! EVREN API client foundation.
//!
//! The client sends every request through [`crate::transport::PolicyTransport`]
//! so outbound traffic stays on the `evren-policy` allowlist. It currently
//! exposes the model listing, single model lookup, and quota endpoints.

use std::sync::Arc;

use evren_policy::http::header::{ACCEPT, AUTHORIZATION, HeaderValue, RETRY_AFTER};
use evren_policy::http::{HeaderMap, Method};

use crate::auth::ApiKey;
use crate::error::{EvrenError, RetryAfter};
use crate::models::{Model, parse_model, parse_models};
use crate::quota::{DAILY_REMAINING_TOKENS_HEADER, Quota, remaining_tokens};
use crate::transport::{PolicyTransport, Transport, TransportRequest, TransportResponse};

/// Base address of the OpenAI-compatible EVREN gateway, including `/v1`.
pub const DEFAULT_BASE_URL: &str = "https://evren-llmapi.ssyz.org.tr/v1";

/// An EVREN API client bound to one validated key and one base address.
pub struct EvrenClient {
    transport: Arc<dyn Transport>,
    base_url: String,
    api_key: ApiKey,
}

impl EvrenClient {
    /// Builds a client whose traffic passes through the policy allowlist.
    pub fn new(api_key: ApiKey) -> Result<Self, EvrenError> {
        let transport = PolicyTransport::new().map_err(|_| EvrenError::Connection)?;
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

    /// Builds a client with an injected transport. Only unit tests use this.
    #[cfg(test)]
    fn for_test(transport: Arc<dyn Transport>, base_url: &str, api_key: ApiKey) -> Self {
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

    async fn get(&self, path: &str) -> Result<TransportResponse, EvrenError> {
        let request = TransportRequest {
            method: Method::GET,
            url: format!("{}{path}", self.base_url),
            headers: self.auth_headers()?,
            body: None,
        };
        let response = self
            .transport
            .send(request)
            .await
            .map_err(|_| EvrenError::Connection)?;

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

/// Reads a gateway error code without retaining or exposing the body.
fn error_code(body: &[u8]) -> Option<String> {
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
    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::transport::{Transport, TransportFuture};

    const SECRET: &str = "evren_llm_test-secret_123";

    struct ReqwestTransport {
        client: reqwest::Client,
    }

    impl ReqwestTransport {
        fn new() -> Self {
            Self {
                client: reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .expect("local test client should build"),
            }
        }
    }

    impl Transport for ReqwestTransport {
        fn send<'a>(&'a self, request: TransportRequest) -> TransportFuture<'a> {
            Box::pin(async move {
                let mut builder = self
                    .client
                    .request(request.method, &request.url)
                    .headers(request.headers);
                if let Some(body) = request.body {
                    builder = builder.body(body);
                }
                let response = builder
                    .send()
                    .await
                    .map_err(|_| crate::transport::TransportError::Connection)?;
                let status = response.status().as_u16();
                let headers = response.headers().clone();
                let body = response
                    .bytes()
                    .await
                    .map_err(|_| crate::transport::TransportError::ResponseRead)?
                    .to_vec();
                Ok(TransportResponse {
                    status,
                    headers,
                    body,
                })
            })
        }
    }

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
