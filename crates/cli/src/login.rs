//! `evren-ajan login`: read the key, let the user accept the terms, check the
//! key works and keep it in the operating system's credential store.

use anyhow::{Context, anyhow, bail};
use evren_client::{
    auth::ApiKey,
    client::EvrenClient,
    keystore::{KeyStore, KeyStoreError},
    terms::{ConsentUnavailable, TermsConsent, TermsDecision, TermsOutcome, TermsPrompt},
};

use crate::console::{Console, Terminal, printable};

/// What the user types to accept. Anything else is a refusal.
pub const ACCEPT_WORD: &str = "ONAYLIYORUM";

/// Where the accepted key is kept.
pub trait SecretStore {
    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError>;
}

impl SecretStore for KeyStore {
    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        KeyStore::save(self, key)
    }
}

struct Consent<'a, C>(&'a C);

impl<C: Console> TermsConsent for Consent<'_, C> {
    async fn request_consent(
        &self,
        prompt: &TermsPrompt,
    ) -> Result<Option<TermsDecision>, ConsentUnavailable> {
        self.0.say("\n--- EVREN kullanım şartları ---\n");
        self.0.say(&printable(prompt.text()));
        self.0.say("\n--- Şartların sonu ---\n");
        let answer = self.0.ask(&format!(
            "Okudun ve kabul ediyorsan {ACCEPT_WORD} yaz. Kabul etmiyorsan boş bırakıp Enter'a bas: "
        ));
        Ok(answer.map(|answer| {
            if answer.trim() == ACCEPT_WORD {
                TermsDecision::Accept
            } else {
                TermsDecision::Decline
            }
        }))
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
) -> anyhow::Result<()> {
    let key = read_key(console)?;
    // The key type cannot be cloned; the client gets its own copy.
    let client = client(ApiKey::new(key.expose_secret()).map_err(|error| anyhow!("{error}"))?)?;

    let outcome = client.run_terms_flow(&Consent(console)).await?;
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
    let runtime = tokio::runtime::Runtime::new().context("Program başlatılamadı.")?;
    runtime.block_on(login(
        &Terminal,
        |key| EvrenClient::new(key).map_err(|error| anyhow!("{}", error.user_message())),
        &store,
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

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

    async fn run(answers: &[&str]) -> (anyhow::Result<()>, Script, MemoryStore, usize) {
        let server = gateway().await;
        let script = Script::new(answers);
        let store = MemoryStore::default();
        let url = format!("{}/v1", server.uri());
        let result = login(
            &script,
            |key| Ok(EvrenClient::for_loopback(&url, key).expect("loopback mock")),
            &store,
        )
        .await;
        let accepts = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path() == "/v1/terms/accept")
            .count();
        (result, script, store, accepts)
    }

    #[tokio::test]
    async fn accepting_the_terms_saves_the_key_without_showing_it() {
        let (result, script, store, accepts) = run(&[KEY, ACCEPT_WORD]).await;
        result.unwrap();
        assert_eq!(accepts, 1);
        assert_eq!(*store.0.lock().unwrap(), [KEY]);
        let shown = script.shown();
        assert!(shown.contains("Deneme şartları"));
        assert!(!shown.contains(KEY));
    }

    #[tokio::test]
    async fn anything_but_the_accept_word_sends_nothing_and_keeps_nothing() {
        for answer in ["", "evet", "onaylıyorum", "e"] {
            let (result, _, store, accepts) = run(&[KEY, answer]).await;
            assert!(result.is_err(), "{answer}");
            assert_eq!(accepts, 0, "{answer}");
            assert!(store.0.lock().unwrap().is_empty());
        }
        // No answer at all is not an acceptance either.
        let (result, _, _, accepts) = run(&[KEY]).await;
        assert!(result.is_err());
        assert_eq!(accepts, 0);
    }

    #[tokio::test]
    async fn the_wrong_kind_of_key_is_explained_and_not_echoed() {
        let (result, _, store, _) = run(&["evren_plt_gizli"]).await;
        let message = result.unwrap_err().to_string();
        assert!(message.contains("evren_"), "{message}");
        assert!(!message.contains("gizli"));
        assert!(store.0.lock().unwrap().is_empty());
    }
}
