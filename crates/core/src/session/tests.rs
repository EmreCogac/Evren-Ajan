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
use crate::memory::{MemoryStore, Section};
use serde_json::Value;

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
            hidden: HiddenWords::default(),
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
    assert_eq!(session.resume_latest().await.unwrap().count, 2);
    say(&mut session, "devam").await;

    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3);
    for body in &sent {
        assert!(!body.contains(TCKN) && !body.contains("Zerrin"), "{body}");
        assert_eq!(tools_of(body), tools_of(&sent[0]));
    }
}

/// The catalogue is part of the tool definitions, which masking does not pass.
#[tokio::test]
async fn a_hidden_word_leaves_the_tool_definitions_from_the_next_request_on() {
    let (folders, server) = (Folders::new(), gateway().await);
    let skill = folders.0.join("data").join(SKILLS_DIR).join("veli-listesi");
    fs::create_dir_all(&skill).unwrap();
    fs::write(
        skill.join("SKILL.md"),
        "---\nname: veli-listesi\ndescription: Zerrin Hanım'ın listesi\n---\n\nx\n",
    )
    .unwrap();
    let mut session = folders.start(&server).await;
    say(&mut session, "bir").await;
    session.hide("Zerrin").unwrap();
    say(&mut session, "iki").await;
    session.new_chat().await.unwrap();
    say(&mut session, "uc").await;
    session.set_masking(false).await.unwrap();
    session.new_chat().await.unwrap();
    say(&mut session, "dort").await;

    let sent = bodies(&server).await;
    assert!(sent[0].contains("Zerrin"));
    for body in &sent[1..3] {
        assert!(
            body.contains("veli-listesi") && !body.contains("Zerrin"),
            "{body}"
        );
    }
    assert_eq!(tools_of(&sent[1]), tools_of(&sent[2]));
    // Switched off, the list hides nothing anywhere.
    assert_eq!(tools_of(&sent[3]), tools_of(&sent[0]));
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
    // A records folder that is really somewhere inside the working folder.
    #[cfg(unix)]
    {
        fs::remove_dir(data.join("skills")).unwrap();
        fs::create_dir(folders.0.join("ws").join("s")).unwrap();
        std::os::unix::fs::symlink(folders.0.join("ws").join("s"), data.join("skills")).unwrap();
        assert!(matches!(
            check_folder(&data, &folders.0.join("ws")),
            Err(SessionError::Overlap)
        ));
    }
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

#[tokio::test]
async fn every_tool_has_a_turkish_title() {
    let (folders, server) = (Folders::new(), gateway().await);
    screen_switch(&folders, true);
    let mut session = folders.start(&server).await;
    session.set_memory(true).await.unwrap();
    let names = session.tool_names();
    assert!(names.len() >= 22, "{names:?}");
    assert_eq!(has_screen_tool(&session), evren_screen::AVAILABLE);
    assert_eq!(tool_title("screen_read"), "Pencere okuma");
    assert_eq!(tool_title("screen_act"), "Pencerede tıklama ve yazma");
    for name in names {
        assert_ne!(tool_title(&name), name, "{name}");
    }
}

fn screen_switch(folders: &Folders, on: bool) -> UserSettings {
    let data_dir = folders.0.join("data");
    UserSettings::update(&data_dir, |settings| settings.screen = Some(on)).unwrap();
    UserSettings::load(&data_dir)
}

/// Reading and acting come and go together.
fn has_screen_tool(session: &AgentSession<Refuse>) -> bool {
    let names = session.tool_names();
    let has = |wanted: &str| names.iter().any(|name| name == wanted);
    assert_eq!(has("screen_read"), has("screen_act"));
    has("screen_read")
}

#[tokio::test]
async fn the_screen_tool_exists_only_while_the_switch_is_on() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = folders.start(&server).await;
    assert!(!has_screen_tool(&session));

    let on = screen_switch(&folders, true);
    session.apply_settings(on).await.unwrap();
    assert_eq!(has_screen_tool(&session), evren_screen::AVAILABLE);

    say(&mut session, "Merhaba").await;
    let off = screen_switch(&folders, false);
    session.apply_settings(off).await.unwrap();
    assert!(!has_screen_tool(&session));
}

/// The list outlives a session, can be filled before there is one, and a
/// changed model keeps the conversation and its placeholders.
#[tokio::test]
async fn the_hide_list_and_a_changed_model_keep_everything_hidden() {
    let (folders, server) = (Folders::new(), gateway().await);
    let hidden = HiddenWords::default();
    hidden.add("Zerrin").unwrap();
    for _ in 0..2 {
        let policy = PolicyConfig::for_tests(None, false);
        let mut config = folders.config(&server, policy);
        config.hidden = hidden.clone();
        let mut session = AgentSession::start(config).await.unwrap();
        assert_eq!(session.hidden_entries(), ["Zerrin"]);
        say(&mut session, &format!("Zerrin {TCKN}")).await;
        session.set_model("baska-model");
        say(&mut session, "devam").await;
        assert_eq!(session.history().len(), 4);
    }
    let sent = bodies(&server).await;
    for body in &sent {
        assert!(!body.contains(TCKN) && !body.contains("Zerrin"), "{body}");
    }
    let body: Value = serde_json::from_str(&sent[1]).unwrap();
    assert_eq!(body["model"], "baska-model");
}

#[tokio::test]
async fn saving_is_started_once_reported_when_it_fails_and_forgotten_completely() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = folders.start(&server).await;
    say(&mut session, "merhaba").await;
    session.start_saving().unwrap();
    session.start_saving().unwrap();
    let history = folders.0.join("data").join(HISTORY_DIR);
    let saved = || {
        fs::read_dir(&history)
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_string_lossy().ends_with(".evh")
            })
            .count()
    };
    assert!(session.is_saving());
    assert_eq!(saved(), 1);

    // The key is gone: every further save says so.
    folders.1.0.lock().unwrap().clear();
    let mut failed = false;
    session
        .run("devam", &mut |event: AgentEvent<'_>| {
            failed |= matches!(event, AgentEvent::SaveFailed(_));
        })
        .await
        .unwrap();
    assert!(failed);
    assert!(session.interrupted().is_err());

    session.delete_saved_chats().unwrap().confirm().unwrap();
    assert!(!session.is_saving());
    assert_eq!(saved(), 0);
    say(&mut session, "bir daha").await;
    assert_eq!(saved(), 0);
    assert!(matches!(
        session.resume_latest().await,
        Err(SessionError::NoSavedChat)
    ));
}

#[tokio::test]
async fn a_deleted_memory_record_is_not_sent_again() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = folders.start(&server).await;
    let store = MemoryStore::open(
        folders.0.join("data").join(MEMORY_DIR),
        Shared(Arc::clone(&folders.1) as Arc<dyn KeyVault>),
    )
    .unwrap();
    let first = store.add(Section::ALL[0], "Birinci not").unwrap();
    store.add(Section::ALL[0], "Ikinci not").unwrap();
    session.set_memory(true).await.unwrap();
    say(&mut session, "bir").await;
    session.delete_memory(first.id()).unwrap();
    say(&mut session, "iki").await;
    session.clear_memory().unwrap();
    say(&mut session, "uc").await;

    let sent = bodies(&server).await;
    assert!(sent[0].contains("Birinci not"));
    assert!(!sent[1].contains("Birinci not") && sent[1].contains("Ikinci not"));
    assert!(!sent[2].contains("Ikinci not"));
}

/// The desktop app runs these on a multi-threaded runtime.
#[tokio::test]
async fn session_futures_can_move_between_threads() {
    fn movable<T: Send>(value: T) -> T {
        value
    }
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = movable(folders.start(&server).await);
    movable(session.run("x", &mut |_: AgentEvent<'_>| {}))
        .await
        .unwrap();
    movable(session.new_chat()).await.unwrap();
    movable(session.set_masking(true)).await.unwrap();
}

#[test]
fn many_sessions_can_set_up_their_office_tools_at_once() {
    let folders = Folders::new();
    let audit = Arc::new(AuditLog::open(&folders.0.join("data").join(AUDIT_FILE)).unwrap());
    let workspace = Workspace::open(folders.0.join("ws")).unwrap();
    let writes = WriteContext::new(FileContext::new(workspace, audit));
    std::thread::scope(|scope| {
        let started: Vec<_> = (0..16)
            .map(|_| scope.spawn(|| mcp::builtin_tools(writes.clone()).map(drop)))
            .collect();
        for thread in started {
            thread.join().unwrap().unwrap();
        }
    });
}

#[tokio::test]
async fn the_next_undo_can_be_seen_without_undoing_it() {
    let (folders, server) = (Folders::new(), gateway().await);
    let mut session = folders.start(&server).await;
    assert_eq!(session.newest_change(), None);
    session.writes.lock().write("a.txt", b"yeni").unwrap();
    session.new_chat().await.unwrap();
    for _ in 0..2 {
        assert_eq!(session.newest_change().as_deref(), Some("a.txt"));
    }
    let file = folders.0.join("ws").join("a.txt");
    assert_eq!(fs::read(&file).unwrap(), b"yeni");
    assert_eq!(session.undo().unwrap().as_deref(), Some("a.txt"));
    assert!(!file.exists());
    assert_eq!(session.newest_change(), None);
}

#[cfg(all(feature = "open-providers", feature = "test-util"))]
mod open;

mod closing;

mod chats;
