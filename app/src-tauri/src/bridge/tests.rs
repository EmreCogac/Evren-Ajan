use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use evren_policy::config::SwitchState;
use settings::Rules;

use evren_client::keystore::ProxyStoreError;

use super::*;

const KEY: &str = "evren_llm_test-key";

#[derive(Default)]
struct FakeKeys {
    saved: Mutex<Option<String>>,
    broken: Mutex<Option<KeyStoreError>>,
}

impl FakeKeys {
    fn check(&self) -> Result<(), KeyStoreError> {
        lock(&self.broken).map_or(Ok(()), Err)
    }
}

impl Keys for FakeKeys {
    fn load(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        self.check()?;
        Ok(lock(&self.saved)
            .as_deref()
            .map(|key| ApiKey::new(key).unwrap()))
    }

    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        self.check()?;
        *lock(&self.saved) = Some(key.expose_secret().to_owned());
        Ok(())
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        self.check()?;
        *lock(&self.saved) = None;
        Ok(())
    }
}

pub(super) struct Folder(pub PathBuf);

impl Folder {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "evren-app-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        // The audit log refuses the `\\?\` form that Windows returns.
        let temp = temp
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_owned();
        Self(PathBuf::from(temp).join(name))
    }

    pub(super) fn audit(&self) -> String {
        std::fs::read_to_string(self.0.join("audit.jsonl")).unwrap_or_default()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
pub(super) struct FakeProxy {
    not_needed: std::sync::atomic::AtomicBool,
    saved: Mutex<Option<(String, String)>>,
    pub broken: Mutex<Option<ProxyStoreError>>,
}

impl FakeProxy {
    pub(super) fn set_needed(&self, needed: bool) {
        self.not_needed.store(!needed, Ordering::Relaxed);
    }

    pub(super) fn saved(&self) -> Option<(String, String)> {
        lock(&self.saved).clone()
    }

    /// Makes the next calls fail.
    pub(super) fn fail(&self, error: ProxyStoreError) {
        *lock(&self.broken) = Some(error);
    }

    fn check(&self) -> Result<(), ProxyStoreError> {
        lock(&self.broken).map_or(Ok(()), Err)
    }
}

impl host::Proxy for FakeProxy {
    fn needed(&self) -> bool {
        !self.not_needed.load(Ordering::Relaxed)
    }

    fn is_saved(&self) -> Result<bool, ProxyStoreError> {
        self.check()?;
        Ok(lock(&self.saved).is_some())
    }

    fn save(&self, username: &str, password: &str) -> Result<(), ProxyStoreError> {
        self.check()?;
        // The rule of the real store.
        if username.contains(':') {
            return Err(ProxyStoreError::Invalid);
        }
        *lock(&self.saved) = Some((username.to_owned(), password.to_owned()));
        Ok(())
    }

    fn delete(&self) -> Result<(), ProxyStoreError> {
        self.check()?;
        *lock(&self.saved) = None;
        Ok(())
    }
}

impl App {
    pub(super) fn saved_key(&self) -> Option<String> {
        lock(&self.keys.saved).clone()
    }
}

fn switch(explanation: &'static str, choice: Option<bool>) -> SwitchState {
    SwitchState {
        enabled: choice.unwrap_or(true),
        locked: false,
        explanation,
    }
}

pub(super) struct App {
    pub bridge: Bridge,
    keys: Arc<FakeKeys>,
    pub folder: Folder,
    pub proxy: Arc<FakeProxy>,
    /// Every address handed to the browser.
    pub opened: Arc<Mutex<Vec<String>>>,
    /// What the fake clipboard holds, and how often it was read.
    pub clipboard: Arc<Mutex<Option<String>>>,
    pub clipboard_reads: Arc<AtomicU32>,
}

/// The provider's key item, with the address it belongs to.
#[cfg(feature = "open-providers")]
#[derive(Default)]
pub(super) struct FakeProviderKeys(pub Mutex<Option<(String, String)>>);

#[cfg(feature = "open-providers")]
impl host::ProviderKeys for FakeProviderKeys {
    fn load(&self, address: &str) -> Result<Option<Zeroizing<String>>, KeyStoreError> {
        Ok(lock(&self.0)
            .as_ref()
            .filter(|(saved, _)| saved == address)
            .map(|(_, key)| Zeroizing::new(key.clone())))
    }

    fn save(&self, address: &str, key: &str) -> Result<(), KeyStoreError> {
        *lock(&self.0) = Some((address.to_owned(), key.to_owned()));
        Ok(())
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        *lock(&self.0) = None;
        Ok(())
    }
}

fn host(opened: &Arc<Mutex<Vec<String>>>) -> Host {
    let opened = Arc::clone(opened);
    Host {
        proxy: Arc::new(FakeProxy::default()),
        clipboard: Arc::new(|| None),
        home: None,
        #[cfg(feature = "open-providers")]
        provider_keys: Arc::new(FakeProviderKeys::default()),
        #[cfg(feature = "open-providers")]
        open_connect: Arc::new(|_, _| Err(evren_policy::http::HttpError::ClientSetup)),
        desktop: Arc::new(screen::FakeDesktop::default()),
        screen_available: true,
        vault: Arc::new(|| Err(KeyStoreError::Failed)),
        open: Arc::new(move |address| {
            lock(&opened).push(address.to_owned());
            Ok(())
        }),
    }
}

/// A signed-in bridge that can only reach the mock gateway.
pub(super) fn app(server: &MockServer) -> App {
    let keys = Arc::new(FakeKeys::default());
    *lock(&keys.saved) = Some(KEY.to_owned());
    let folder = Folder::new();
    let url = format!("{}/v1", server.uri());
    let opened = Arc::default();
    let clipboard: Arc<Mutex<Option<String>>> = Arc::default();
    let clipboard_reads: Arc<AtomicU32> = Arc::default();
    let mut host = host(&opened);
    let proxy = Arc::new(FakeProxy::default());
    host.proxy = Arc::clone(&proxy) as Arc<dyn host::Proxy>;
    let (content, reads) = (Arc::clone(&clipboard), Arc::clone(&clipboard_reads));
    host.clipboard = Arc::new(move || {
        reads.fetch_add(1, Ordering::Relaxed);
        lock(&content).clone().map(Zeroizing::new)
    });
    let bridge = Bridge {
        host,
        keys: Arc::clone(&keys) as Arc<dyn Keys>,
        connect: Arc::new(move |key| {
            Ok(EvrenClient::for_loopback(&url, key).expect("loopback mock"))
        }),
        policy_problem: None,
        rules: Rules {
            masking: Arc::new(|choice| switch("maske", choice)),
            memory: Arc::new(|choice| switch("hafıza", choice)),
            history: Arc::new(|choice| PolicyConfig::for_tests(None, false).history(choice)),
        },
        choices: Mutex::new(UserSettings::default()),
        data_dir: Some(folder.0.clone()),
        folders: Default::default(),
        previewed: Mutex::new(None),
        shown: Mutex::new(None),
        policy: PolicyConfig::for_tests(None, false),
        chat: Default::default(),
        mode: Default::default(),
        screen: Default::default(),
    };
    App {
        bridge,
        keys,
        folder,
        proxy,
        opened,
        clipboard,
        clipboard_reads,
    }
}

async fn serve(server: &MockServer, verb: &str, route: &str, body: Value) {
    Mock::given(method(verb))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

/// A gateway with unaccepted terms in the given version.
async fn terms_gateway(server: &MockServer, version: u64, text: &str) {
    server.reset().await;
    serve(
        server,
        "GET",
        "/v1/terms/status",
        json!({"current_version": version, "accepted": false}),
    )
    .await;
    serve(
        server,
        "GET",
        "/v1/terms/text",
        json!({"version": version, "content": text}),
    )
    .await;
    serve(
        server,
        "POST",
        "/v1/terms/accept",
        json!({"accepted_version": version}),
    )
    .await;
}

async fn accepts(server: &MockServer) -> usize {
    let requests = server.received_requests().await.unwrap();
    requests
        .iter()
        .filter(|request| request.url.path() == "/v1/terms/accept")
        .count()
}

pub(super) fn json_of(value: impl Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

#[tokio::test]
async fn status_has_the_contract_shape_and_no_key() {
    let server = MockServer::start().await;
    let app = app(&server);
    let status = json_of(app.bridge.status().await.unwrap());
    assert_eq!(
        status,
        json!({
            "signedIn": true,
            "mode": "secure",
            "masking": {"enabled": true, "locked": false, "explanation": "maske"},
            "memory": {"enabled": true, "locked": false, "explanation": "hafıza"},
            "history": {
                "enabled": false,
                "locked": false,
                "explanation": "Sohbet geçmişi kapalı. İstersen açabilirsin.",
            },
            "policyProblem": null,
            "openMode": {
                "available": cfg!(feature = "open-providers"),
                "locked": true,
                "provider": false,
            },
        })
    );
    app.bridge.key_delete().await.unwrap();
    assert!(!app.bridge.status().await.unwrap().signed_in);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_policy_and_the_saved_choices_decide_the_switches() {
    // Whatever this machine's policy says, the bridge must pass it on unchanged.
    let policy = PolicyConfig::load(None);
    let settings = UserSettings {
        masking: Some(false),
        memory: Some(true),
        ..UserSettings::default()
    };
    let bridge = Bridge::new(
        Arc::new(FakeKeys::default()),
        Arc::new(EvrenClient::new),
        host(&Arc::default()),
        &policy,
        settings,
        None,
    );
    let status = bridge.status().await.unwrap();
    assert_eq!(status.masking.enabled, policy.masking(Some(false)).enabled);
    assert_eq!(status.memory.enabled, policy.memory(Some(true)).enabled);
}

#[tokio::test]
async fn saving_a_key_checks_its_form_and_returns_nothing_of_it() {
    let server = MockServer::start().await;
    let app = app(&server);
    app.bridge.key_delete().await.unwrap();
    let long = format!("evren_llm_{}", "a".repeat(MAX_KEY_BYTES));
    for (text, code) in [
        ("evren_plt_gizli", "wrong_key_type"),
        ("  evren_plt_gizli\n", "wrong_key_type"),
        ("", "invalid_key"),
        ("gizli", "invalid_key"),
        ("evren_llm_", "invalid_key"),
        ("evren_llm_gi zli", "invalid_key"),
        ("evren_llm_gizli\r\nX-API-Key: x", "invalid_key"),
        ("evren_llm_gizliş", "invalid_key"),
        (long.as_str(), "invalid_key"),
    ] {
        let error = app
            .bridge
            .key_save(Zeroizing::new(text.to_owned()))
            .await
            .unwrap_err();
        assert_eq!(error.code, code, "{text:?}");
        assert!(!format!("{error:?}").contains("gizli"), "{error:?}");
        assert!(lock(&app.keys.saved).is_none());
    }
    app.bridge
        .key_save(Zeroizing::new(format!(" {KEY}\n")))
        .await
        .unwrap();
    assert_eq!(lock(&app.keys.saved).as_deref(), Some(KEY));
}

#[tokio::test]
async fn a_broken_key_store_is_its_own_error() {
    let server = MockServer::start().await;
    let app = app(&server);
    for broken in [
        KeyStoreError::BackendUnavailable,
        KeyStoreError::AccessDenied,
        KeyStoreError::Failed,
    ] {
        *lock(&app.keys.broken) = Some(broken);
        for error in [
            app.bridge.status().await.unwrap_err(),
            app.bridge
                .key_save(Zeroizing::new(KEY.to_owned()))
                .await
                .unwrap_err(),
            app.bridge.key_delete().await.unwrap_err(),
            app.bridge.models().await.unwrap_err(),
        ] {
            assert_eq!(error.code, "key_store", "{broken:?}");
            assert_eq!(error.message, broken.to_string());
        }
    }
    *lock(&app.keys.broken) = Some(KeyStoreError::CorruptEntry);
    assert!(!app.bridge.status().await.unwrap().signed_in);
}

#[tokio::test]
async fn network_commands_need_a_key_and_a_usable_policy() {
    let server = MockServer::start().await;
    let mut app = app(&server);
    app.bridge.key_delete().await.unwrap();
    assert_eq!(app.bridge.terms().await.unwrap_err().code, "not_signed_in");
    assert_eq!(app.bridge.models().await.unwrap_err().code, "not_signed_in");
    assert_eq!(app.bridge.quota().await.unwrap_err().code, "not_signed_in");

    *lock(&app.keys.saved) = Some(KEY.to_owned());
    app.bridge.policy_problem = Some(AdminPolicyError::Untrusted);
    let status = app.bridge.status().await.unwrap();
    assert_eq!(
        status.policy_problem,
        Some(AdminPolicyError::Untrusted.to_string())
    );
    assert_eq!(app.bridge.terms().await.unwrap_err().code, "policy");
    assert_eq!(app.bridge.models().await.unwrap_err().code, "policy");
    assert_eq!(app.bridge.quota().await.unwrap_err().code, "policy");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn gateway_errors_get_the_shared_codes_without_server_text() {
    let cases = [
        (401, Some("invalid_api_key"), "key_rejected"),
        (401, None, "key_rejected"),
        (403, Some("terms_not_accepted"), "terms_required"),
        (402, Some("insufficient_credits"), "no_credit"),
        (429, Some("rate_limited"), "busy"),
        (503, Some("model_capacity_exhausted"), "busy"),
        (503, Some("service_busy"), "busy"),
        (503, Some("execution_unknown"), "unexpected"),
        (500, None, "unexpected"),
    ];
    for (status, code, expected) in cases {
        let server = MockServer::start().await;
        Mock::given(wiremock::matchers::any())
            .respond_with(ResponseTemplate::new(status).set_body_json(json!({
                "error": {"code": code, "message": "sunucu-metni"}
            })))
            .mount(&server)
            .await;
        let app = app(&server);
        for error in [
            app.bridge.terms().await.unwrap_err(),
            app.bridge.models().await.unwrap_err(),
            app.bridge.quota().await.unwrap_err(),
        ] {
            assert_eq!(error.code, expected, "{status} {code:?}");
            assert!(!error.message.contains("sunucu-metni"));
            assert!(!error.message.contains("evren-ajan login"));
            assert!(!error.message.contains(KEY));
        }
    }
}

#[tokio::test]
async fn no_connection_is_offline_and_a_refused_client_is_reported() {
    let server = MockServer::start().await;
    let mut app = app(&server);
    app.bridge.connect =
        Arc::new(|key| Ok(EvrenClient::for_loopback("http://127.0.0.1:1/v1", key).unwrap()));
    assert_eq!(app.bridge.models().await.unwrap_err().code, "offline");
    assert_eq!(app.bridge.terms().await.unwrap_err().code, "offline");
    app.bridge.connect = Arc::new(|_| Err(EvrenError::Policy(AdminPolicyError::Invalid)));
    assert_eq!(app.bridge.quota().await.unwrap_err().code, "policy");
}

#[tokio::test]
async fn models_lists_only_those_with_tools_and_quota_reads_the_header() {
    let server = MockServer::start().await;
    serve(
        &server,
        "GET",
        "/v1/models",
        json!({"data": [
            {"id": "a", "capabilities": {"tools": true}},
            {"id": "b", "capabilities": {"tools": false}},
            {"id": "c"},
        ]}),
    )
    .await;
    Mock::given(path("/v1/quota"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-evren-daily-remaining-tokens", "42")
                .set_body_json(json!({})),
        )
        .mount(&server)
        .await;
    let app = app(&server);
    assert_eq!(
        json_of(app.bridge.models().await.unwrap()),
        json!([{"id": "a"}])
    );
    assert_eq!(
        json_of(app.bridge.quota().await.unwrap()),
        json!({"remainingTokens": 42})
    );
}

#[tokio::test]
async fn accepting_sends_the_shown_version_once_and_records_it() {
    let server = MockServer::start().await;
    terms_gateway(&server, 3, "Deneme şartları").await;
    let app = app(&server);
    assert_eq!(
        json_of(app.bridge.terms().await.unwrap()),
        json!({"accepted": false, "version": 3, "text": "Deneme şartları"})
    );
    assert_eq!(accepts(&server).await, 0);
    app.bridge.terms_accept(3).await.unwrap();
    assert_eq!(accepts(&server).await, 1);
    let audit = app.folder.audit();
    assert!(audit.contains("accept_terms") && audit.contains("\"requested\""));
    assert!(audit.contains("\"done\""), "{audit}");
    assert!(!audit.contains("Deneme") && !audit.contains(KEY));
}

#[tokio::test]
async fn accepted_terms_come_without_text() {
    let server = MockServer::start().await;
    serve(
        &server,
        "GET",
        "/v1/terms/status",
        json!({"current_version": 7, "accepted": true}),
    )
    .await;
    let app = app(&server);
    assert_eq!(
        json_of(app.bridge.terms().await.unwrap()),
        json!({"accepted": true, "version": 7, "text": null})
    );
}

#[tokio::test]
async fn nothing_is_accepted_that_the_user_was_not_shown() {
    let server = MockServer::start().await;
    terms_gateway(&server, 3, "Eski metin").await;
    let app = app(&server);
    // Never shown.
    assert_eq!(
        app.bridge.terms_accept(3).await.unwrap_err().code,
        "terms_required"
    );
    app.bridge.terms().await.unwrap();
    // Another number than the one shown.
    for version in [0, 2, 4] {
        let error = app.bridge.terms_accept(version).await.unwrap_err();
        assert_eq!(error.code, "terms_required");
    }
    // The server moved on, or changed the text under the same number.
    for (version, text) in [(4, "Yeni metin"), (3, "Sessizce değişen metin")] {
        terms_gateway(&server, version, text).await;
        let error = app.bridge.terms_accept(3).await.unwrap_err();
        assert_eq!(error.code, "terms_required", "{version} {text}");
        assert_eq!(accepts(&server).await, 0);
    }
    assert!(app.folder.audit().is_empty());
}

#[tokio::test]
async fn a_new_key_forgets_what_was_shown() {
    let server = MockServer::start().await;
    terms_gateway(&server, 3, "Metin").await;
    let app = app(&server);
    app.bridge.terms().await.unwrap();
    app.bridge
        .key_save(Zeroizing::new("evren_llm_other".to_owned()))
        .await
        .unwrap();
    assert!(app.bridge.terms_accept(3).await.is_err());
    assert_eq!(accepts(&server).await, 0);
}

#[tokio::test]
async fn without_an_audit_record_nothing_is_sent() {
    let server = MockServer::start().await;
    terms_gateway(&server, 3, "Metin").await;
    let mut app = app(&server);
    app.bridge.terms().await.unwrap();
    app.bridge.data_dir = None;
    assert_eq!(
        app.bridge.terms_accept(3).await.unwrap_err().code,
        "unexpected"
    );
    assert_eq!(accepts(&server).await, 0);
}

#[tokio::test]
async fn an_unconfirmed_acceptance_is_an_error_on_record() {
    let server = MockServer::start().await;
    terms_gateway(&server, 3, "Metin").await;
    let app = app(&server);
    app.bridge.terms().await.unwrap();
    server.reset().await;
    serve(
        &server,
        "GET",
        "/v1/terms/status",
        json!({"current_version": 3, "accepted": false}),
    )
    .await;
    serve(
        &server,
        "GET",
        "/v1/terms/text",
        json!({"version": 3, "content": "Metin"}),
    )
    .await;
    serve(&server, "POST", "/v1/terms/accept", json!({})).await;
    assert_eq!(
        app.bridge.terms_accept(3).await.unwrap_err().code,
        "unexpected"
    );
    assert!(app.folder.audit().contains("\"failed\""));
}

#[tokio::test]
async fn a_choice_is_saved_shown_and_audited() {
    let server = MockServer::start().await;
    let app = app(&server);
    let status = app
        .bridge
        .settings_set(Some(false), None, None)
        .await
        .unwrap();
    assert!(!status.masking.enabled && status.memory.enabled);
    let status = app
        .bridge
        .settings_set(None, Some(false), None)
        .await
        .unwrap();
    assert!(!status.masking.enabled && !status.memory.enabled);
    assert!(!app.bridge.status().await.unwrap().masking.enabled);
    assert_eq!(
        UserSettings::load(&app.folder.0),
        UserSettings {
            masking: Some(false),
            memory: Some(false),
            ..UserSettings::default()
        }
    );
    let audit = app.folder.audit();
    assert_eq!(audit.matches("set_masking").count(), 2);
    assert_eq!(audit.matches("set_memory").count(), 2);

    // Nothing to change writes nothing.
    app.bridge.settings_set(None, None, None).await.unwrap();
    assert_eq!(app.folder.audit(), audit);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_locked_switch_refuses_the_whole_change() {
    let server = MockServer::start().await;
    let mut app = app(&server);
    app.bridge.rules.memory = Arc::new(|_| SwitchState {
        enabled: false,
        locked: true,
        explanation: "kilitli",
    });
    for memory in [true, false] {
        let error = app
            .bridge
            .settings_set(Some(false), Some(memory), None)
            .await
            .unwrap_err();
        assert_eq!((error.code, error.message.as_str()), ("locked", "kilitli"));
    }
    assert_eq!(UserSettings::load(&app.folder.0), UserSettings::default());
    assert_eq!(app.folder.audit(), "");
}

#[tokio::test]
async fn a_change_that_cannot_be_recorded_is_not_made() {
    let server = MockServer::start().await;
    let app = app(&server);
    std::fs::create_dir_all(app.folder.0.join("audit.jsonl")).unwrap();
    let error = app
        .bridge
        .settings_set(Some(false), None, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "unexpected");
    assert_eq!(UserSettings::load(&app.folder.0), UserSettings::default());
    assert!(app.bridge.status().await.unwrap().masking.enabled);
}
