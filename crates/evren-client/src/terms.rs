//! EVREN terms-of-use flow: status, text, local user consent, accept.
//!
//! The flow is `GET /v1/terms/status` → `GET /v1/terms/text` → ask the local
//! user → `POST /v1/terms/accept {"version": n}`. It never accepts on the
//! user's behalf:
//!
//! - The only code path that sends the `accept` request is private to this
//!   module and needs a [`ConsentTicket`], which is built solely from an
//!   explicit [`TermsDecision::Accept`] returned by the [`TermsConsent`]
//!   implementation for the text the user was shown.
//! - A declined, unanswered, failed or cancelled (dropped) consent prompt
//!   never reaches the `accept` request.
//! - The version sent is the version the user read. If the version in the
//!   text differs from the status, or the status reports another version once
//!   the user has answered, the flow fails with
//!   [`TermsError::VersionChanged`] and sends nothing.
//!
//! # Response fields
//!
//! The [published gateway examples][gateway-examples] use `current_version`
//! and `accepted` for status, `version` and `content` for the terms text, and
//! `accepted_version` to confirm acceptance. The latter must match the
//! version the user approved. Response bodies are never stored in errors or logs.
//!
//! [gateway-examples]: https://github.com/zakcali/evren-chat/blob/main/evren-api-documentation.txt

use std::fmt;
use std::future::Future;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::client::EvrenClient;
use crate::error::EvrenError;

/// Upper bound for the terms text accepted from the gateway.
const MAX_TERMS_TEXT_BYTES: usize = 1 << 20;

/// What the local user answered for the terms text they were shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermsDecision {
    /// The user read the text and explicitly accepted it.
    Accept,
    /// The user declined.
    Decline,
}

/// The local consent interface failed to collect a response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("Onay ekranı açılamadı.")]
pub struct ConsentUnavailable;

/// The terms text shown to the user, with the version it belongs to.
///
/// `Debug` hides the text so it cannot end up in logs. Display-hostile
/// characters (terminal escapes, other control characters and bidirectional
/// overrides) are stripped so the text cannot disguise itself on screen; line
/// breaks and tabs are kept.
#[derive(Clone, PartialEq, Eq)]
pub struct TermsPrompt {
    version: u64,
    text: String,
}

impl TermsPrompt {
    /// Builds a prompt from a version and raw text.
    pub fn new(version: u64, text: &str) -> Self {
        let text = text
            .chars()
            .filter(|c| {
                matches!(c, '\n' | '\t')
                    || !(c.is_control()
                        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
            })
            .collect();
        Self { version, text }
    }

    /// The version the user is asked to accept.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The text to display to the user.
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl fmt::Debug for TermsPrompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TermsPrompt")
            .field("version", &self.version)
            .field("text", &"<hidden>")
            .finish()
    }
}

/// Collects the explicit, local answer of the user for one terms text.
///
/// Return `Ok(None)` if the prompt closes without a response. The flow treats
/// that, `Decline`, and any error as "not accepted" and sends nothing. The
/// flow may drop the returned future (for example on cancellation); discard
/// any late answer.
pub trait TermsConsent {
    fn request_consent(
        &self,
        prompt: &TermsPrompt,
    ) -> impl Future<Output = Result<Option<TermsDecision>, ConsentUnavailable>> + Send;
}

/// How the flow ended successfully.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermsOutcome {
    /// EVREN already reports the current terms as accepted; nothing was sent.
    AlreadyAccepted { version: u64 },
    /// The user accepted and EVREN acknowledged the accepted version.
    Accepted { version: u64 },
}

/// Why the terms flow did not complete. Messages are safe to show; none of
/// them contains response bodies, terms text or credentials.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TermsError {
    /// A request failed; the inner error says how (never shown to the user).
    #[error(
        "Kullanım şartları EVREN ile paylaşılamadı. Bağlantını kontrol et. Sorun sürerse BT birimine veya amirine bildir."
    )]
    Request(#[source] EvrenError),

    /// A reply did not have the expected shape. Nothing was accepted.
    #[error("EVREN'in kullanım şartları yanıtı anlaşılamadı. Onay verilmedi.")]
    InvalidResponse,

    /// The gateway did not confirm the version after the consent was sent.
    #[error(
        "EVREN, onaylanan sürümü doğrulamadı. Yeniden onaylamadan önce kullanım şartlarının durumunu kontrol et."
    )]
    AcceptanceUnconfirmed,

    /// The terms version changed before the answer could be applied.
    #[error(
        "Kullanım şartları sen okurken değişti. Onay gönderilmedi; yeni metni okuyup yeniden onaylaman gerekir."
    )]
    VersionChanged,

    /// The user declined.
    #[error("Kullanım şartları onaylanmadı. EVREN'e onay gönderilmedi.")]
    Declined,

    /// The prompt closed without an answer.
    #[error("Kullanım şartları için yanıt alınamadı. Onay gönderilmedi.")]
    NoResponse,

    /// The consent prompt could not be shown.
    #[error("Kullanım şartları gösterilemedi. Onay gönderilmedi.")]
    ConsentUnavailable(#[from] ConsentUnavailable),
}

impl From<EvrenError> for TermsError {
    fn from(error: EvrenError) -> Self {
        Self::Request(error)
    }
}

#[derive(Deserialize)]
struct StatusBody {
    current_version: u64,
    accepted: bool,
}

#[derive(Deserialize)]
struct TextBody {
    version: u64,
    content: String,
}

#[derive(Deserialize)]
struct AcceptanceBody {
    accepted_version: u64,
}

#[derive(Serialize)]
struct AcceptBody {
    version: u64,
}

/// Proof that the local user explicitly accepted one version. Only
/// [`EvrenClient::run_terms_flow`] can create it.
struct ConsentTicket {
    version: u64,
}

impl EvrenClient {
    /// Runs the terms flow against EVREN. See the module documentation.
    ///
    /// `consent` is the only way an `accept` request can be triggered, and
    /// only for the text it was shown.
    pub async fn run_terms_flow<C: TermsConsent>(
        &self,
        consent: &C,
    ) -> Result<TermsOutcome, TermsError> {
        let status = self.fetch_terms_status().await?;
        if status.accepted {
            return Ok(TermsOutcome::AlreadyAccepted {
                version: status.current_version,
            });
        }

        let prompt = self.fetch_terms_text().await?;
        if prompt.version() != status.current_version {
            return Err(TermsError::VersionChanged);
        }

        let ticket = match consent.request_consent(&prompt).await? {
            Some(TermsDecision::Accept) => ConsentTicket {
                version: prompt.version(),
            },
            Some(TermsDecision::Decline) => return Err(TermsError::Declined),
            None => return Err(TermsError::NoResponse),
        };

        // The user may have read for a long time; confirm the answer still
        // applies to the current version before sending it.
        let latest = self.fetch_terms_status().await?;
        if latest.current_version != ticket.version {
            return Err(TermsError::VersionChanged);
        }
        if latest.accepted {
            return Ok(TermsOutcome::AlreadyAccepted {
                version: latest.current_version,
            });
        }

        self.post_terms_acceptance(&ticket).await?;
        Ok(TermsOutcome::Accepted {
            version: ticket.version,
        })
    }

    async fn fetch_terms_status(&self) -> Result<StatusBody, TermsError> {
        let response = self.get("/terms/status").await?;
        serde_json::from_slice(&response.body).map_err(|_| TermsError::InvalidResponse)
    }

    async fn fetch_terms_text(&self) -> Result<TermsPrompt, TermsError> {
        let response = self.get("/terms/text").await?;
        let body: TextBody =
            serde_json::from_slice(&response.body).map_err(|_| TermsError::InvalidResponse)?;
        if body.content.len() > MAX_TERMS_TEXT_BYTES {
            return Err(TermsError::InvalidResponse);
        }
        let prompt = TermsPrompt::new(body.version, &body.content);
        if prompt.text().trim().is_empty() {
            return Err(TermsError::InvalidResponse);
        }
        Ok(prompt)
    }

    /// Sends the acceptance. Not retried: the caller decides what to do.
    async fn post_terms_acceptance(&self, ticket: &ConsentTicket) -> Result<(), TermsError> {
        let body = serde_json::to_vec(&AcceptBody {
            version: ticket.version,
        })
        .map_err(|_| TermsError::InvalidResponse)?;
        let response = self.post_json("/terms/accept", body).await?;
        let accepted: AcceptanceBody = serde_json::from_slice(&response.body)
            .map_err(|_| TermsError::AcceptanceUnconfirmed)?;
        if accepted.accepted_version != ticket.version {
            return Err(TermsError::AcceptanceUnconfirmed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use serde_json::{Value, json};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::auth::ApiKey;
    use crate::transport::test_support::ReqwestTransport;

    const SECRET: &str = "evren_llm_test-secret_123";
    const LEAK: &str = "leaky-terms-body";

    enum Reply {
        Accept,
        Decline,
        Silent,
        Unavailable,
        Never,
    }

    struct ScriptedConsent {
        reply: Reply,
        seen: Mutex<Vec<(u64, String)>>,
    }

    impl ScriptedConsent {
        fn new(reply: Reply) -> Self {
            Self {
                reply,
                seen: Mutex::new(Vec::new()),
            }
        }

        fn prompts(&self) -> Vec<(u64, String)> {
            self.seen.lock().unwrap().clone()
        }
    }

    impl TermsConsent for ScriptedConsent {
        async fn request_consent(
            &self,
            prompt: &TermsPrompt,
        ) -> Result<Option<TermsDecision>, ConsentUnavailable> {
            self.seen
                .lock()
                .unwrap()
                .push((prompt.version(), prompt.text().to_owned()));
            match self.reply {
                Reply::Accept => Ok(Some(TermsDecision::Accept)),
                Reply::Decline => Ok(Some(TermsDecision::Decline)),
                Reply::Silent => Ok(None),
                Reply::Unavailable => Err(ConsentUnavailable),
                Reply::Never => std::future::pending().await,
            }
        }
    }

    fn client_at(base: &str) -> EvrenClient {
        EvrenClient::for_test(
            Arc::new(ReqwestTransport::new()),
            &format!("{base}/v1"),
            ApiKey::new(SECRET).expect("valid test key"),
        )
    }

    async fn client_for(server: &MockServer) -> EvrenClient {
        client_at(&server.uri())
    }

    async fn mount_status(server: &MockServer, version: u64, accepted: bool, times: Option<u64>) {
        let mock = Mock::given(method("GET"))
            .and(path("/v1/terms/status"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "current_version": version, "accepted": accepted })),
            );
        match times {
            Some(n) => mock.up_to_n_times(n).mount(server).await,
            None => mock.mount(server).await,
        }
    }

    async fn mount_text(server: &MockServer, version: u64, text: &str) {
        Mock::given(method("GET"))
            .and(path("/v1/terms/text"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "version": version, "content": text })),
            )
            .mount(server)
            .await;
    }

    async fn mount_accept(server: &MockServer, response: ResponseTemplate) {
        Mock::given(method("POST"))
            .and(path("/v1/terms/accept"))
            .respond_with(response)
            .mount(server)
            .await;
    }

    async fn calls(server: &MockServer) -> Vec<String> {
        server
            .received_requests()
            .await
            .expect("requests recorded")
            .iter()
            .map(|request| format!("{} {}", request.method, request.url.path()))
            .collect()
    }

    fn assert_no_leak(error: &TermsError) {
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(LEAK), "{shown}");
        assert!(!shown.contains(SECRET), "{shown}");
        assert!(!shown.contains("Madde 1"), "{shown}");
    }

    #[tokio::test]
    async fn accepted_version_is_the_one_the_user_read() {
        let server = MockServer::start().await;
        mount_status(&server, 3, false, None).await;
        mount_text(&server, 3, "Madde 1: Örnek şartlar.").await;
        mount_accept(
            &server,
            ResponseTemplate::new(200).set_body_json(json!({
                "accepted_version": 3,
                "accepted_at": "2026-09-15T16:21:24.012042+00:00"
            })),
        )
        .await;
        let consent = ScriptedConsent::new(Reply::Accept);

        let outcome = client_for(&server)
            .await
            .run_terms_flow(&consent)
            .await
            .expect("flow should succeed");

        assert_eq!(outcome, TermsOutcome::Accepted { version: 3 });
        assert_eq!(
            consent.prompts(),
            vec![(3, "Madde 1: Örnek şartlar.".to_owned())]
        );
        assert_eq!(
            calls(&server).await,
            [
                "GET /v1/terms/status",
                "GET /v1/terms/text",
                "GET /v1/terms/status",
                "POST /v1/terms/accept",
            ]
        );

        let requests = server.received_requests().await.unwrap();
        let accept = requests.last().unwrap();
        let body: Value = serde_json::from_slice(&accept.body).unwrap();
        assert_eq!(body, json!({ "version": 3 }));
        for request in &requests {
            assert_eq!(request.headers.get_all("authorization").iter().count(), 1);
            assert!(request.headers.get("x-api-key").is_none());
        }
        assert_eq!(
            accept.headers.get("content-type").unwrap(),
            "application/json"
        );
    }

    #[tokio::test]
    async fn unexpected_acceptance_response_is_reported_without_retry() {
        let server = MockServer::start().await;
        mount_status(&server, 3, false, None).await;
        mount_text(&server, 3, "Example terms.").await;
        mount_accept(
            &server,
            ResponseTemplate::new(200).set_body_json(json!({
                "accepted_version": 4,
                "accepted_at": LEAK
            })),
        )
        .await;
        let consent = ScriptedConsent::new(Reply::Accept);

        let error = client_for(&server)
            .await
            .run_terms_flow(&consent)
            .await
            .unwrap_err();

        assert_eq!(error, TermsError::AcceptanceUnconfirmed);
        assert_no_leak(&error);
        assert_eq!(
            calls(&server).await,
            [
                "GET /v1/terms/status",
                "GET /v1/terms/text",
                "GET /v1/terms/status",
                "POST /v1/terms/accept",
            ]
        );
    }

    #[tokio::test]
    async fn already_accepted_sends_nothing_and_asks_nothing() {
        let server = MockServer::start().await;
        mount_status(&server, 3, true, None).await;
        let consent = ScriptedConsent::new(Reply::Accept);

        let outcome = client_for(&server)
            .await
            .run_terms_flow(&consent)
            .await
            .expect("flow should succeed");

        assert_eq!(outcome, TermsOutcome::AlreadyAccepted { version: 3 });
        assert!(consent.prompts().is_empty());
        assert_eq!(calls(&server).await, ["GET /v1/terms/status"]);
    }

    #[tokio::test]
    async fn declining_never_posts() {
        let server = MockServer::start().await;
        mount_status(&server, 3, false, None).await;
        mount_text(&server, 3, "Madde 1").await;
        mount_accept(&server, ResponseTemplate::new(200)).await;

        let error = client_for(&server)
            .await
            .run_terms_flow(&ScriptedConsent::new(Reply::Decline))
            .await
            .expect_err("must not accept");

        assert_eq!(error, TermsError::Declined);
        assert_eq!(
            calls(&server).await,
            ["GET /v1/terms/status", "GET /v1/terms/text"]
        );
    }

    #[tokio::test]
    async fn no_answer_or_failed_prompt_never_posts() {
        for (reply, expected) in [
            (Reply::Silent, TermsError::NoResponse),
            (
                Reply::Unavailable,
                TermsError::ConsentUnavailable(ConsentUnavailable),
            ),
        ] {
            let server = MockServer::start().await;
            mount_status(&server, 3, false, None).await;
            mount_text(&server, 3, "Madde 1").await;
            mount_accept(&server, ResponseTemplate::new(200)).await;

            let error = client_for(&server)
                .await
                .run_terms_flow(&ScriptedConsent::new(reply))
                .await
                .expect_err("must not accept");

            assert_eq!(error, expected);
            assert!(
                !calls(&server)
                    .await
                    .iter()
                    .any(|call| call.starts_with("POST"))
            );
        }
    }

    #[tokio::test]
    async fn cancelled_prompt_never_posts() {
        let server = MockServer::start().await;
        mount_status(&server, 3, false, None).await;
        mount_text(&server, 3, "Madde 1").await;
        mount_accept(&server, ResponseTemplate::new(200)).await;
        let consent = ScriptedConsent::new(Reply::Never);
        let client = client_for(&server).await;

        let result =
            tokio::time::timeout(Duration::from_millis(500), client.run_terms_flow(&consent)).await;

        assert!(result.is_err(), "the prompt never answers");
        assert_eq!(consent.prompts().len(), 1);
        assert!(
            !calls(&server)
                .await
                .iter()
                .any(|call| call.starts_with("POST"))
        );
    }

    #[tokio::test]
    async fn text_version_differing_from_status_is_a_safe_error() {
        let server = MockServer::start().await;
        mount_status(&server, 3, false, None).await;
        mount_text(&server, 4, "Madde 1").await;
        mount_accept(&server, ResponseTemplate::new(200)).await;
        let consent = ScriptedConsent::new(Reply::Accept);

        let error = client_for(&server)
            .await
            .run_terms_flow(&consent)
            .await
            .expect_err("must fail");

        assert_eq!(error, TermsError::VersionChanged);
        assert!(consent.prompts().is_empty());
        assert!(
            !calls(&server)
                .await
                .iter()
                .any(|call| call.starts_with("POST"))
        );
    }

    #[tokio::test]
    async fn version_changing_while_the_user_reads_is_a_safe_error() {
        let server = MockServer::start().await;
        mount_status(&server, 3, false, Some(1)).await;
        mount_status(&server, 4, false, None).await;
        mount_text(&server, 3, "Madde 1").await;
        mount_accept(&server, ResponseTemplate::new(200)).await;
        let consent = ScriptedConsent::new(Reply::Accept);

        let error = client_for(&server)
            .await
            .run_terms_flow(&consent)
            .await
            .expect_err("must fail");

        assert_eq!(error, TermsError::VersionChanged);
        assert_eq!(consent.prompts().len(), 1);
        assert!(
            !calls(&server)
                .await
                .iter()
                .any(|call| call.starts_with("POST"))
        );
    }

    #[tokio::test]
    async fn accepted_elsewhere_while_reading_is_not_posted_again() {
        let server = MockServer::start().await;
        mount_status(&server, 3, false, Some(1)).await;
        mount_status(&server, 3, true, None).await;
        mount_text(&server, 3, "Madde 1").await;
        mount_accept(&server, ResponseTemplate::new(200)).await;

        let outcome = client_for(&server)
            .await
            .run_terms_flow(&ScriptedConsent::new(Reply::Accept))
            .await
            .expect("flow should succeed");

        assert_eq!(outcome, TermsOutcome::AlreadyAccepted { version: 3 });
        assert!(
            !calls(&server)
                .await
                .iter()
                .any(|call| call.starts_with("POST"))
        );
    }

    #[tokio::test]
    async fn rejected_accept_is_reported_once_without_retry_or_leak() {
        let server = MockServer::start().await;
        mount_status(&server, 3, false, None).await;
        mount_text(&server, 3, "Madde 1").await;
        mount_accept(
            &server,
            ResponseTemplate::new(503).set_body_json(json!({
                "error": { "code": "service_busy", "message": LEAK }
            })),
        )
        .await;

        let error = client_for(&server)
            .await
            .run_terms_flow(&ScriptedConsent::new(Reply::Accept))
            .await
            .expect_err("must fail");

        assert_eq!(
            error,
            TermsError::Request(EvrenError::ServiceBusy { retry_after: None })
        );
        assert_no_leak(&error);
        let posts = calls(&server)
            .await
            .into_iter()
            .filter(|call| call.starts_with("POST"))
            .count();
        assert_eq!(posts, 1);
    }

    #[tokio::test]
    async fn unexpected_replies_fail_closed_without_leaking() {
        let bad_status = [
            ResponseTemplate::new(200).set_body_string(LEAK),
            ResponseTemplate::new(200).set_body_json(json!({ "accepted": false, "x": LEAK })),
            ResponseTemplate::new(200)
                .set_body_json(json!({ "current_version": "3", "accepted": false, "x": LEAK })),
        ];
        for status in bad_status {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/v1/terms/status"))
                .respond_with(status)
                .mount(&server)
                .await;
            let consent = ScriptedConsent::new(Reply::Accept);

            let error = client_for(&server)
                .await
                .run_terms_flow(&consent)
                .await
                .expect_err("must fail");

            assert_eq!(error, TermsError::InvalidResponse);
            assert_no_leak(&error);
            assert!(consent.prompts().is_empty());
        }

        let bad_text = [
            ResponseTemplate::new(200).set_body_string(LEAK),
            ResponseTemplate::new(200).set_body_json(json!({ "content": LEAK })),
            ResponseTemplate::new(200).set_body_json(json!({ "version": 3 })),
            ResponseTemplate::new(200).set_body_json(json!({ "version": 3, "content": "  \n" })),
            ResponseTemplate::new(200)
                .set_body_json(json!({ "version": 3, "content": "\u{1b}\u{202E}" })),
        ];
        for text in bad_text {
            let server = MockServer::start().await;
            mount_status(&server, 3, false, None).await;
            Mock::given(method("GET"))
                .and(path("/v1/terms/text"))
                .respond_with(text)
                .mount(&server)
                .await;
            mount_accept(&server, ResponseTemplate::new(200)).await;
            let consent = ScriptedConsent::new(Reply::Accept);

            let error = client_for(&server)
                .await
                .run_terms_flow(&consent)
                .await
                .expect_err("must fail");

            assert_eq!(error, TermsError::InvalidResponse);
            assert_no_leak(&error);
            assert!(consent.prompts().is_empty());
            assert!(
                !calls(&server)
                    .await
                    .iter()
                    .any(|call| call.starts_with("POST"))
            );
        }
    }

    #[tokio::test]
    async fn gateway_errors_are_classified_without_leaking() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/terms/status"))
            .respond_with(ResponseTemplate::new(402).set_body_json(json!({
                "error": { "code": "insufficient_credits", "message": LEAK }
            })))
            .mount(&server)
            .await;
        let consent = ScriptedConsent::new(Reply::Accept);

        let error = client_for(&server)
            .await
            .run_terms_flow(&consent)
            .await
            .expect_err("must fail");

        assert_eq!(error, TermsError::Request(EvrenError::InsufficientCredits));
        assert_no_leak(&error);
        assert!(consent.prompts().is_empty());
    }

    #[tokio::test]
    async fn unreachable_gateway_asks_nothing() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let consent = ScriptedConsent::new(Reply::Accept);

        let error = client_at(&base)
            .run_terms_flow(&consent)
            .await
            .expect_err("must fail");

        assert_eq!(error, TermsError::Request(EvrenError::Connection));
        assert!(consent.prompts().is_empty());
    }

    #[test]
    fn prompt_strips_display_hostile_characters_but_keeps_layout() {
        let prompt = TermsPrompt::new(1, "Madde 1\u{1b}[31m\r\n\tMadde 2\u{202E}x\u{2066}y\u{9b}z");

        assert_eq!(prompt.text(), "Madde 1[31m\n\tMadde 2xyz");
    }

    #[test]
    fn prompt_debug_hides_the_text() {
        let prompt = TermsPrompt::new(2, LEAK);

        let shown = format!("{prompt:?}");

        assert!(shown.contains("version: 2"));
        assert!(!shown.contains(LEAK));
    }

    #[test]
    fn error_messages_are_turkish_and_free_of_internals() {
        let errors = [
            TermsError::Request(EvrenError::Unexpected { status: 500 }),
            TermsError::InvalidResponse,
            TermsError::VersionChanged,
            TermsError::Declined,
            TermsError::NoResponse,
            TermsError::ConsentUnavailable(ConsentUnavailable),
        ];
        for error in errors {
            let shown = error.to_string();
            assert!(!shown.contains("500"), "{shown}");
            assert!(shown.ends_with('.'), "{shown}");
        }
    }
}
