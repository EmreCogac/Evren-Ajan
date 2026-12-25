//! `POST /v1/ocr`: the text of one scanned page image.
//!
//! # Consent
//!
//! An image cannot pass through the masking layer, so everything on the page,
//! personal data included, leaves the computer as it is. The client therefore
//! only accepts an [`ApprovedOcrImage`]. The one way to make it is
//! [`OcrImage::approve`], which asks the local user through the policy
//! [`Approver`]. The approval is bound to those exact bytes and is used up by
//! one call.
//!
//! # Wire format
//!
//! The request is `{"model", "image": "data:<type>;base64,..."}` and the answer
//! `{"model", "text"}`. This is not taken from official EVREN documentation: it
//! is what two unofficial clients send and read (the `evren-sdk` package on
//! PyPI and `drdoof2019/EvrenLLM-Kullanim` on GitHub). It has not been checked
//! against the live gateway by this project. The whole assumption is kept in
//! [`request_body`] and [`response_text`].

use std::{fmt, time::Duration};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use evren_policy::approval::{
    ApprovalDenied, ApprovalLevel, ApprovalRequest, Approver, check_approval,
};
use evren_policy::http::header::{CONTENT_TYPE, HeaderValue, RETRY_AFTER};
use evren_policy::http::{HeaderMap, Method};
use serde_json::{Value, json};
use thiserror::Error;

use crate::client::error_code;
use crate::error::{EvrenError, RetryAfter};
use crate::quota::{DAILY_REMAINING_TOKENS_HEADER, remaining_tokens};
use crate::retry::{BodyRead, read_limited};
use crate::transport::{Transport, TransportRequest};

/// The only model used. `deepseek-ocr-2` is listed by the gateway too, but was
/// reported to return unusable text.
const OCR_MODEL: &str = "dots-ocr";

/// Largest image sent. The gateway's own limit is not documented.
pub const MAX_OCR_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// Largest response body read; one page of text is far below this.
pub const MAX_OCR_RESPONSE_BYTES: usize = 1024 * 1024;

/// Why an image was not accepted. It never carries image bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum OcrImageError {
    #[error("Bu görüntü biçimi okunamıyor. Sayfayı PNG ya da JPEG olarak ver.")]
    UnsupportedFormat,
    #[error("Görüntü çok büyük (en fazla 10 MB). Sayfayı daha düşük çözünürlükle tara.")]
    TooLarge,
}

/// One page image that passed the format and size checks.
pub struct OcrImage {
    bytes: Vec<u8>,
    media_type: &'static str,
}

impl OcrImage {
    /// The format is decided from the leading bytes, never from a name or a
    /// claimed type, so a URL or any other text is refused.
    pub fn new(bytes: Vec<u8>) -> Result<Self, OcrImageError> {
        let media_type = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            "image/jpeg"
        } else {
            return Err(OcrImageError::UnsupportedFormat);
        };
        if bytes.len() > MAX_OCR_IMAGE_BYTES {
            return Err(OcrImageError::TooLarge);
        }
        Ok(Self { bytes, media_type })
    }

    /// Asks the user whether this image may be sent to EVREN.
    ///
    /// `target` is shown to the user (for example a file name and page number).
    /// The prompt must say that the page is sent unmasked.
    pub async fn approve(
        self,
        approver: &impl Approver,
        target: &str,
        response_timeout: Duration,
    ) -> Result<ApprovedOcrImage, ApprovalDenied> {
        let request = ApprovalRequest {
            level: ApprovalLevel::Command,
            tool: "ocr",
            target,
            details: None,
        };
        check_approval(request, approver, response_timeout).await?;
        Ok(ApprovedOcrImage(self))
    }
}

impl fmt::Debug for OcrImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OcrImage")
            .field("media_type", &self.media_type)
            .field("bytes", &self.bytes.len())
            .finish()
    }
}

/// An image the user agreed to send, once. Not `Clone` on purpose.
#[derive(Debug)]
pub struct ApprovedOcrImage(OcrImage);

/// The recognised text. It is untrusted document content and may hold personal
/// data: mask it before it goes to a model.
#[derive(PartialEq, Eq)]
pub struct OcrText {
    pub text: String,
    pub remaining_tokens: Option<u64>,
}

impl fmt::Debug for OcrText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OcrText")
            .field("text_bytes", &self.text.len())
            .field("remaining_tokens", &self.remaining_tokens)
            .finish()
    }
}

pub(crate) fn request_body(image: ApprovedOcrImage) -> Vec<u8> {
    let OcrImage { bytes, media_type } = image.0;
    let data_uri = format!("data:{media_type};base64,{}", STANDARD.encode(bytes));
    json!({ "model": OCR_MODEL, "image": data_uri })
        .to_string()
        .into_bytes()
}

/// An empty string is a valid answer (a blank page); a missing or non-string
/// `text` is not.
fn response_text(body: &[u8]) -> Option<String> {
    match serde_json::from_slice::<Value>(body)
        .ok()?
        .get_mut("text")?
        .take()
    {
        Value::String(text) => Some(text),
        _ => None,
    }
}

/// One attempt. Errors are classified from `error.code`.
pub(crate) async fn send(
    transport: &dyn Transport,
    url: String,
    mut headers: HeaderMap,
    body: Vec<u8>,
) -> Result<OcrText, EvrenError> {
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let mut response = transport
        .send_stream(TransportRequest {
            method: Method::POST,
            url,
            headers,
            body: Some(body),
        })
        .await
        .map_err(|_| EvrenError::Connection)?;
    let status = response.status;
    let body = read_limited(response.body.as_mut(), MAX_OCR_RESPONSE_BYTES).await;

    if !(200..300).contains(&status) {
        let retry_after = response
            .headers
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(RetryAfter::parse);
        let code = match &body {
            BodyRead::Complete(bytes) => error_code(bytes),
            BodyRead::TooLarge(_) | BodyRead::Failed => None,
        };
        return Err(EvrenError::classify(status, code.as_deref(), retry_after));
    }

    let text = match body {
        BodyRead::Complete(bytes) => response_text(&bytes),
        BodyRead::TooLarge(_) => None,
        BodyRead::Failed => return Err(EvrenError::Connection),
    };
    Ok(OcrText {
        text: text.ok_or(EvrenError::Unexpected { status })?,
        remaining_tokens: remaining_tokens(
            response
                .headers
                .get(DAILY_REMAINING_TOKENS_HEADER)
                .map(HeaderValue::as_bytes),
        ),
    })
}

#[cfg(test)]
mod tests {
    use std::future::Future;

    use evren_policy::approval::{ApprovalUnavailable, UserDecision};
    use wiremock::matchers::{body_json, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::auth::ApiKey;
    use crate::client::EvrenClient;
    use crate::retry::RetryPolicy;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake-pixels";
    const WAIT: Duration = Duration::from_secs(5);

    struct Answer(Option<UserDecision>);

    impl Approver for Answer {
        fn request_approval(
            &self,
            request: ApprovalRequest<'_>,
        ) -> impl Future<Output = Result<Option<UserDecision>, ApprovalUnavailable>> + Send
        {
            assert_eq!(request.level, ApprovalLevel::Command);
            assert_eq!(request.tool, "ocr");
            assert_eq!(request.target, "tarama.pdf, sayfa 1");
            let answer = self.0;
            async move { Ok(answer) }
        }
    }

    async fn approve(
        bytes: &[u8],
        answer: Option<UserDecision>,
    ) -> Result<ApprovedOcrImage, ApprovalDenied> {
        OcrImage::new(bytes.to_vec())
            .unwrap()
            .approve(&Answer(answer), "tarama.pdf, sayfa 1", WAIT)
            .await
    }

    async fn approved() -> ApprovedOcrImage {
        approve(PNG, Some(UserDecision::Approved)).await.unwrap()
    }

    fn client(server: &MockServer) -> EvrenClient {
        EvrenClient::for_loopback(
            &format!("{}/v1", server.uri()),
            ApiKey::new("evren_llm_test").unwrap(),
        )
        .unwrap()
    }

    async fn server_answering(response: ResponseTemplate, times: u64) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/ocr"))
            .respond_with(response)
            .expect(times)
            .mount(&server)
            .await;
        server
    }

    #[test]
    fn only_png_and_jpeg_magic_bytes_are_accepted() {
        assert_eq!(OcrImage::new(PNG.to_vec()).unwrap().media_type, "image/png");
        assert_eq!(
            OcrImage::new(b"\xff\xd8\xff\xe0x".to_vec())
                .unwrap()
                .media_type,
            "image/jpeg"
        );
        for bytes in [
            &b""[..],
            b"\x89PNG",
            b"\xff\xd8",
            b"GIF89a....",
            b"RIFF....WEBP",
            b"%PDF-1.7",
            b"https://example.com/page.png",
            b"data:image/png;base64,AAAA",
            b" \x89PNG\r\n\x1a\n",
        ] {
            assert_eq!(
                OcrImage::new(bytes.to_vec()).unwrap_err(),
                OcrImageError::UnsupportedFormat
            );
        }
    }

    #[test]
    fn the_size_limit_is_exact() {
        let mut bytes = PNG.to_vec();
        bytes.resize(MAX_OCR_IMAGE_BYTES, 0);
        assert!(OcrImage::new(bytes.clone()).is_ok());
        bytes.push(0);
        assert_eq!(OcrImage::new(bytes).unwrap_err(), OcrImageError::TooLarge);
    }

    #[tokio::test]
    async fn no_approval_means_no_approved_image() {
        assert_eq!(
            approve(PNG, Some(UserDecision::Denied)).await.unwrap_err(),
            ApprovalDenied::Rejected
        );
        assert_eq!(
            approve(PNG, None).await.unwrap_err(),
            ApprovalDenied::NoResponse
        );
    }

    #[tokio::test]
    async fn sends_a_data_uri_and_returns_text_and_quota() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/ocr"))
            .and(header("authorization", "Bearer evren_llm_test"))
            .and(header("content-type", "application/json"))
            .and(body_json(json!({
                "model": "dots-ocr",
                "image": format!("data:image/png;base64,{}", STANDARD.encode(PNG)),
            })))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header(DAILY_REMAINING_TOKENS_HEADER, "42")
                    .set_body_json(json!({ "model": "dots-ocr", "text": "TOPLAM 120 TL" })),
            )
            .expect(1)
            .mount(&server)
            .await;

        let result = client(&server).ocr(approved().await).await.unwrap();

        assert_eq!(result.text, "TOPLAM 120 TL");
        assert_eq!(result.remaining_tokens, Some(42));
        assert!(!format!("{result:?}").contains("TOPLAM"));
    }

    #[tokio::test]
    async fn a_blank_page_is_empty_text_without_quota() {
        let server = server_answering(
            ResponseTemplate::new(200).set_body_json(json!({ "text": "" })),
            1,
        )
        .await;
        let result = client(&server).ocr(approved().await).await.unwrap();
        assert_eq!(result.text, "");
        assert_eq!(result.remaining_tokens, None);
    }

    #[tokio::test]
    async fn other_response_shapes_fail_without_echoing_them() {
        for body in [
            r#"{"output":"gizli-metin"}"#,
            r#"{"text":null}"#,
            r#"{"text":["gizli-metin"]}"#,
            r#"["gizli-metin"]"#,
            r#""gizli-metin""#,
            "gizli-metin",
            "",
        ] {
            let server =
                server_answering(ResponseTemplate::new(200).set_body_string(body), 1).await;
            let error = client(&server).ocr(approved().await).await.unwrap_err();
            assert_eq!(error, EvrenError::Unexpected { status: 200 }, "{body}");
            assert!(!format!("{error:?} {error}").contains("gizli"));
        }
    }

    #[tokio::test]
    async fn an_oversized_response_is_refused() {
        let text = "a".repeat(MAX_OCR_RESPONSE_BYTES);
        let server = server_answering(
            ResponseTemplate::new(200).set_body_json(json!({ "text": text })),
            1,
        )
        .await;
        assert_eq!(
            client(&server).ocr(approved().await).await.unwrap_err(),
            EvrenError::Unexpected { status: 200 }
        );
    }

    #[tokio::test]
    async fn errors_are_decided_by_code_and_never_resent_unless_safe() {
        let delay = Some(RetryAfter::Delay(Duration::from_secs(3600)));
        for (status, code, expected) in [
            (
                429,
                "rate_limited",
                EvrenError::RateLimited { retry_after: delay },
            ),
            (
                503,
                "model_capacity_exhausted",
                EvrenError::ModelCapacityExhausted { retry_after: delay },
            ),
            (
                503,
                "service_busy",
                EvrenError::ServiceBusy { retry_after: delay },
            ),
            (503, "execution_unknown", EvrenError::ExecutionUnknown),
            (403, "terms_not_accepted", EvrenError::TermsNotAccepted),
            (402, "insufficient_credits", EvrenError::InsufficientCredits),
            (
                502,
                "upstream_error",
                EvrenError::Unexpected { status: 502 },
            ),
        ] {
            // A Retry-After above the policy's limit also stops the retryable ones.
            let server = server_answering(
                ResponseTemplate::new(status)
                    .insert_header("retry-after", "3600")
                    .set_body_json(json!({ "error": { "code": code, "message": "gizli-metin" } })),
                1,
            )
            .await;
            let error = client(&server)
                .ocr_with_retry(approved().await, &RetryPolicy::default())
                .await
                .unwrap_err();
            assert_eq!(error, expected, "{code}");
            assert!(!format!("{error:?} {error}").contains("gizli"));
        }
    }

    #[tokio::test]
    async fn a_busy_gateway_is_retried_with_the_same_image() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(503)
                    .insert_header("retry-after", "1")
                    .set_body_json(json!({ "error": { "code": "service_busy" } })),
            )
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "text": "ok" })))
            .mount(&server)
            .await;

        let result = client(&server)
            .ocr_with_retry(approved().await, &RetryPolicy::default())
            .await
            .unwrap();

        assert_eq!(result.text, "ok");
        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].body, requests[1].body);
    }

    #[test]
    fn debug_never_shows_image_bytes() {
        let image = OcrImage::new(PNG.to_vec()).unwrap();
        let before = format!("{image:?}");
        let shown = format!("{before} {:?}", ApprovedOcrImage(image));
        assert!(!shown.contains("fake") && !shown.contains("137, 80"));
    }
}
