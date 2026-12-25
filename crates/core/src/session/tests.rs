use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
};

use evren_client::auth::ApiKey;
use evren_policy::approval::{ApprovalRequest, ApprovalUnavailable, UserDecision};
use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

use super::*;

const TCKN: &str = "10000000146";
const MEMORY_TOOL: &str = "_memory";

#[derive(Default)]
struct Vault(Mutex<HashMap<String, [u8; 32]>>);

impl KeyVault for Vault {
    fn load(&self, id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        let keys = self.0.lock().unwrap();
        Ok(keys.get(id).copied().map(HistoryKey::from_bytes))
    }

    fn save(&self, id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        let mut keys = self.0.lock().unwrap();
        keys.insert(id.to_owned(), *key.expose_bytes());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), KeyStoreError> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

struct Refuse;

impl Approver for Refuse {
    async fn request_approval(
        &self,
        _: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        Ok(Some(UserDecision::Denied))
    }
}

struct Folders(PathBuf, Arc<Vault>);

impl Folders {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let base = std::env::temp_dir().join(format!(
            "evren-session-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("ws")).unwrap();
        fs::create_dir_all(base.join("data")).unwrap();
        Self(base, Arc::default())
    }

    fn config(&self, server: &MockServer, policy: PolicyConfig) -> SessionConfig<Refuse> {
        let data_dir = self.0.join("data");
        SessionConfig {
            policy,
            settings: UserSettings::load(&data_dir),
            data_dir,
            folder: self.0.join("ws"),
            client: Arc::new(
                EvrenClient::for_loopback(
                    &format!("{}/v1", server.uri()),
                    ApiKey::new("evren_llm_test").unwrap(),
                )
                .unwrap(),
            ),
            model: "m".to_owned(),
            approver: Refuse,
            keys: Keys::Vault(Arc::clone(&self.1) as Arc<dyn KeyVault>),
        }
    }

    async fn start(&self, server: &MockServer) -> AgentSession<Refuse> {
        let policy = PolicyConfig::for_tests(None, false);
        AgentSession::start(self.config(server, policy))
            .await
            .unwrap()
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

async fn gateway() -> MockServer {
    let server = MockServer::start().await;
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": "Tamam."},
        "finish_reason": null}]});
    let end = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]});
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            format!("data: {chunk}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
            "text/event-stream",
        ))
        .mount(&server)
        .await;
    server
}

async fn say(session: &mut AgentSession<Refuse>, text: &str) {
    session
        .run(text, &mut |_: AgentEvent<'_>| {})
        .await
        .unwrap();
}

async fn bodies(server: &MockServer) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    requests
        .iter()
        .map(|request| String::from_utf8_lossy(&request.body).into_owned())
        .collect()
}

fn tools_of(body: &str) -> String {
    serde_json::from_str::<Value>(body).unwrap()["tools"].to_string()
}

fn has_memory_tools(session: &AgentSession<Refuse>) -> bool {
    session
        .tool_names()
        .iter()
        .any(|name| name.ends_with(MEMORY_TOOL))
}

#[tokio::test]
async fn a_new_session_has_every_tool_masking_and_no_memory() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = folders.start(&server).await;
    let names = session.tool_names();
    for name in [
        "list_files",
        "read_file",
        "write_file",
        "edit_file",
        "skill",
    ] {
        assert!(names.iter().any(|n| n == name), "{name}: {names:?}");
    }
    for part in ["ocr", "pdf_", "table_", "word_"] {
        assert!(names.iter().any(|n| n.contains(part)), "{part}: {names:?}");
    }
    assert!(!has_memory_tools(&session));
    assert!(session.masking_active() && !session.memory_active());

    say(&mut session, &format!("Kimlik no {TCKN}")).await;
    let body = bodies(&server).await.remove(0);
    assert!(!body.contains(TCKN) && body.contains("TCKN"), "{body}");
}

#[tokio::test]
async fn hidden_words_stay_masked_across_chats_and_tools_stay_the_same() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = folders.start(&server).await;
    session.hide("Zerrin").unwrap();
    session.start_saving().unwrap();
    say(&mut session, &format!("Zerrin {TCKN}")).await;
    session.new_chat().await.unwrap();
    say(&mut session, &format!("Zerrin {TCKN}")).await;
    assert_eq!(session.resume_latest().await.unwrap(), 2);
    say(&mut session, "devam").await;

    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3);
    for body in &sent {
        assert!(!body.contains(TCKN) && !body.contains("Zerrin"), "{body}");
        assert_eq!(tools_of(body), tools_of(&sent[0]));
    }
}

#[tokio::test]
async fn an_unusable_policy_starts_nothing() {
    let (folders, server) = (Folders::new(), gateway().await);
    let config = folders.config(&server, PolicyConfig::unusable_for_tests());
    assert!(matches!(
        AgentSession::start(config).await,
        Err(SessionError::Policy(_))
    ));
    assert!(bodies(&server).await.is_empty());
}

#[tokio::test]
async fn program_records_and_working_folder_never_overlap() {
    let folders = Folders::new();
    let data = folders.0.join("data");
    fs::create_dir_all(data.join("skills")).unwrap();
    for folder in [folders.0.clone(), data.clone(), data.join("skills")] {
        assert!(
            matches!(check_folder(&data, &folder), Err(SessionError::Overlap)),
            "{folder:?}"
        );
    }
    check_folder(&data, &folders.0.join("ws")).unwrap();
    assert!(matches!(
        check_folder(Path::new("data"), &folders.0.join("ws")),
        Err(SessionError::DataDir)
    ));
}

#[tokio::test]
async fn locked_switches_cannot_be_changed() {
    let (folders, server) = (Folders::new(), gateway().await);
    let policy = PolicyConfig::for_tests(Some(true), true);
    let mut session = AgentSession::start(folders.config(&server, policy))
        .await
        .unwrap();
    assert!(matches!(
        session.set_masking(false).await,
        Err(SessionError::Locked(_))
    ));
    assert!(matches!(
        session.set_memory(true).await,
        Err(SessionError::Locked(_))
    ));
    assert!(session.masking_active() && !has_memory_tools(&session));
}

#[tokio::test]
async fn switches_apply_at_once_only_when_that_is_safe() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = folders.start(&server).await;
    assert_eq!(session.set_memory(true).await.unwrap(), Applied::Now);
    assert!(has_memory_tools(&session) && session.memory_active());
    say(&mut session, "merhaba").await;

    assert_eq!(session.set_memory(false).await.unwrap(), Applied::Now);
    assert!(!has_memory_tools(&session) && !session.memory_active());
    assert_eq!(session.set_memory(true).await.unwrap(), Applied::NextChat);
    assert!(!has_memory_tools(&session));

    assert_eq!(session.set_masking(false).await.unwrap(), Applied::NextChat);
    assert!(session.masking_active());
    session.new_chat().await.unwrap();
    assert!(!session.masking_active() && has_memory_tools(&session));
    assert_eq!(session.set_masking(true).await.unwrap(), Applied::Now);
    assert!(session.masking_active());

    // The choices are stored for the next start.
    let stored = UserSettings::load(&folders.0.join("data"));
    assert_eq!((stored.masking, stored.memory), (Some(true), Some(true)));
    let audit = fs::read_to_string(folders.0.join("data").join(AUDIT_FILE)).unwrap();
    assert!(audit.contains("set_masking") && audit.contains("set_memory"));
}
