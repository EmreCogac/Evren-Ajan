//! `evren-ajan login`: read the key, let the user accept the terms, check the
//! key works and keep it in the operating system's credential store.

use std::sync::{Mutex, PoisonError};

use anyhow::{Context, anyhow, bail};
use evren_client::{
    auth::ApiKey,
    client::EvrenClient,
    keystore::{KeyStore, KeyStoreError},
    terms::{ConsentUnavailable, TermsConsent, TermsDecision, TermsOutcome, TermsPrompt},
};
use evren_policy::audit::{AuditLog, Outcome};

use crate::{
    chat::data_dir,
    console::{Console, Terminal, printable},
};

/// What the user types to accept. Anything else is a refusal.
pub const ACCEPT_WORD: &str = "ONAYLIYORUM";

const ACCEPT_TOOL: &str = "accept_terms";

/// Where the accepted key is kept.
pub trait SecretStore {
    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError>;
}

impl SecretStore for KeyStore {
    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        KeyStore::save(self, key)
    }
}

struct Consent<'a, C> {
    console: &'a C,
    audit: &'a AuditLog,
    /// The version the user agreed to, once that is on record.
    agreed: Mutex<Option<String>>,
}

impl<C: Console> TermsConsent for Consent<'_, C> {
    async fn request_consent(
        &self,
        prompt: &TermsPrompt,
    ) -> Result<Option<TermsDecision>, ConsentUnavailable> {
        let target = format!("sürüm {}", prompt.version());
        let record = |outcome| self.audit.record(ACCEPT_TOOL, &target, outcome);
        self.console.say("\n--- EVREN kullanım şartları ---\n");
        self.console.say(&printable(prompt.text()));
        self.console.say("\n--- Şartların sonu ---\n");
        let answer = self.console.ask(&format!(
            "Okudun ve kabul ediyorsan {ACCEPT_WORD} yaz. Kabul etmiyorsan boş bırakıp Enter'a bas: "
        ));
        let decision = answer.map(|answer| {
            if answer.trim() == ACCEPT_WORD {
                TermsDecision::Accept
            } else {
                TermsDecision::Decline
            }
        });
        match decision {
            // Nothing is sent unless the acceptance is on record.
            Some(TermsDecision::Accept) => {
                record(Outcome::Requested).map_err(|error| {
                    self.console.say(&error.to_string());
                    ConsentUnavailable
                })?;
                *self.agreed.lock().unwrap_or_else(PoisonError::into_inner) = Some(target.clone());
            }
            Some(TermsDecision::Decline) => {
                let _ = record(Outcome::Denied);
            }
            None => {
                let _ = record(Outcome::Unanswered);
            }
        }
        Ok(decision)
    }
}

/// Asks for the key and checks its form.
fn read_key(console: &impl Console) -> anyhow::Result<ApiKey> {
    console.say("EVREN portalından aldığın API anahtarını yapıştır (ekranda görünmez).");
    let text = console
        .ask_secret("API anahtarı: ")
        .filter(|text| !text.is_empty())
        .ok_or_else(|| anyhow!("Anahtar girilmedi."))?;
    ApiKey::new(&text).map_err(|error| anyhow!("{error}"))
}

pub async fn login(
    console: &impl Console,
    client: impl FnOnce(ApiKey) -> anyhow::Result<EvrenClient>,
    store: &impl SecretStore,
    audit: &AuditLog,
) -> anyhow::Result<()> {
    let key = read_key(console)?;
    // The key type cannot be cloned; the client gets its own copy.
    let client = client(ApiKey::new(key.expose_secret()).map_err(|error| anyhow!("{error}"))?)?;

    let consent = Consent {
        console,
        audit,
        agreed: Mutex::default(),
    };
    let outcome = client.run_terms_flow(&consent).await;
    if let Some(target) = consent
        .agreed
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
    {
        let result = if outcome.is_ok() {
            Outcome::Done
        } else {
            Outcome::Failed
        };
        let _ = audit.record(ACCEPT_TOOL, &target, result);
    }
    let outcome = outcome?;
    if matches!(outcome, TermsOutcome::Accepted { .. }) {
        console.say("Onayın EVREN'e iletildi.");
    }

    let models = client
        .list_models()
        .await
        .map_err(|error| anyhow!("{}", error.user_message()))?;
    if !models.iter().any(|model| model.supports_tools()) {
        bail!("Bu anahtarla kullanılabilecek, araç destekli bir model görünmüyor.");
    }

    store.save(&key)?;
    console.say("Giriş tamam. Anahtarın bu bilgisayarın güvenli alanında saklandı.");
    console.say("Sohbete başlamak için: evren-ajan chat");
    Ok(())
}

pub fn run_native() -> anyhow::Result<()> {
    // Fail before asking for the key if it could not be kept.
    let store = KeyStore::native()?;
    let data = data_dir()?;
    std::fs::create_dir_all(&data).context("Program klasörü oluşturulamadı.")?;
    let audit = AuditLog::open(&data.join("audit.jsonl"))?;
    let runtime = tokio::runtime::Runtime::new().context("Program başlatılamadı.")?;
    runtime.block_on(login(
        &Terminal,
        |key| EvrenClient::new(key).map_err(|error| anyhow!("{}", error.user_message())),
        &store,
        &audit,
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    use super::*;
    use crate::console::testing::Script;

    const KEY: &str = "evren_llm_test-key";

    #[derive(Default)]
    struct MemoryStore(Mutex<Vec<String>>);

    impl SecretStore for MemoryStore {
        fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
            self.0.lock().unwrap().push(key.expose_secret().to_owned());
            Ok(())
        }
    }

    async fn gateway() -> MockServer {
        let server = MockServer::start().await;
        let reply = |body| ResponseTemplate::new(200).set_body_json(body);
        Mock::given(method("GET"))
            .and(path("/v1/terms/status"))
            .respond_with(reply(json!({"current_version": 3, "accepted": false})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/terms/text"))
            .respond_with(reply(json!({"version": 3, "content": "Deneme şartları"})))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/terms/accept"))
            .respond_with(reply(json!({"accepted_version": 3})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(reply(json!({
                "data": [{"id": "m", "capabilities": {"tools": true}}]
            })))
            .mount(&server)
            .await;
        server
    }

    async fn run(answers: &[&str]) -> (anyhow::Result<()>, Script, MemoryStore, usize, String) {
        let server = gateway().await;
        let script = Script::new(answers);
        let store = MemoryStore::default();
        let url = format!("{}/v1", server.uri());
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let log = std::env::temp_dir().join(format!(
            "evren-login-test-{}-{}.jsonl",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_file(&log);
        let log = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(log.file_name().unwrap());
        let log = std::path::PathBuf::from(log.to_string_lossy().trim_start_matches(r"\\?\"));
        let audit = AuditLog::open(&log).unwrap();
        let result = login(
            &script,
            |key| Ok(EvrenClient::for_loopback(&url, key).expect("loopback mock")),
            &store,
            &audit,
        )
        .await;
        let audited = std::fs::read_to_string(&log).unwrap();
        let _ = std::fs::remove_file(&log);
        let accepts = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == "/v1/terms/accept")
            .count();
        (result, script, store, accepts, audited)
    }

    #[tokio::test]
    async fn accepting_the_terms_saves_the_key_without_showing_it() {
        let (result, script, store, accepts, audited) = run(&[KEY, ACCEPT_WORD]).await;
        result.unwrap();
        assert_eq!(accepts, 1);
        assert_eq!(*store.0.lock().unwrap(), [KEY]);
        let shown = script.shown();
        assert!(shown.contains("Deneme şartları"));
        assert!(!shown.contains(KEY));
        assert!(audited.contains("accept_terms") && audited.contains("\"done\""));
        assert!(!audited.contains(KEY) && !audited.contains("Deneme"));
    }

    #[tokio::test]
    async fn anything_but_the_accept_word_sends_nothing_and_keeps_nothing() {
        for answer in ["", "evet", "onaylıyorum", "e"] {
            let (result, _, store, accepts, audited) = run(&[KEY, answer]).await;
            assert!(audited.contains("\"denied\""), "{audited}");
            assert!(result.is_err(), "{answer}");
            assert_eq!(accepts, 0, "{answer}");
            assert!(store.0.lock().unwrap().is_empty());
        }
        // No answer at all is not an acceptance either.
        let (result, _, _, accepts, _) = run(&[KEY]).await;
        assert!(result.is_err());
        assert_eq!(accepts, 0);
    }

    #[tokio::test]
    async fn the_wrong_kind_of_key_is_explained_and_not_echoed() {
        let (result, _, store, ..) = run(&["evren_plt_gizli"]).await;
        let message = result.unwrap_err().to_string();
        assert!(message.contains("evren_"), "{message}");
        assert!(!message.contains("gizli"));
        assert!(store.0.lock().unwrap().is_empty());
    }
}
