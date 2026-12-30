use std::{
    collections::{HashMap, VecDeque},
    fs,
    sync::{
        Mutex,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
};

use super::input::read_lines;
use evren_client::{
    auth::ApiKey,
    keystore::{HistoryKey, KeyStoreError},
};
use evren_core::{
    history::{HistoryError, KeyVault},
    session::SessionError,
};
use serde_json::{Value, json};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

use super::*;
use crate::console::testing::Script;

pub(super) struct Typed(pub(super) Mutex<VecDeque<String>>);

impl Input for Typed {
    async fn line(&self) -> Option<String> {
        self.0.lock().unwrap().pop_front()
    }

    fn discard_pending(&self) {}
}

/// Keys kept in memory: tests never touch the real credential store.
#[derive(Default)]
pub(super) struct MemoryVault(Mutex<HashMap<String, [u8; 32]>>);

impl KeyVault for MemoryVault {
    fn load(&self, id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(id)
            .copied()
            .map(HistoryKey::from_bytes))
    }

    fn save(&self, id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        self.0
            .lock()
            .unwrap()
            .insert(id.to_owned(), *key.expose_bytes());
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<(), KeyStoreError> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

/// A working folder and the program's folder next to it, with a key store that
/// lasts as long as they do.
pub(super) struct Sandbox(pub(super) PathBuf, pub(super) Arc<MemoryVault>);

impl Sandbox {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let base = std::env::temp_dir().join(format!(
            "evren-chat-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("ws")).unwrap();
        fs::create_dir_all(base.join("data")).unwrap();
        let base = fs::canonicalize(base).unwrap();
        let base = PathBuf::from(base.to_string_lossy().trim_start_matches(r"\\?\"));
        Self(base, Arc::default())
    }

    pub(super) fn settings(&self) -> Settings {
        let data_dir = self.0.join("data");
        Settings {
            folder: self.0.join("ws"),
            policy: PolicyConfig::for_tests(None, false),
            choices: UserSettings::load(&data_dir),
            data_dir,
            keys: Keys::Vault(Arc::clone(&self.1) as Arc<dyn KeyVault>),
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn stream(delta: Value, finish: &str) -> ResponseTemplate {
    let chunk = json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]});
    let end = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]});
    ResponseTemplate::new(200)
        .insert_header("x-evren-daily-remaining-tokens", "4321")
        .set_body_raw(
            format!("data: {chunk}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
            "text/event-stream",
        )
}

async fn gateway() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
            {"id": "metin-only"},
            {"id": "arac-modeli", "capabilities": {"tools": true}}
        ]})))
        .mount(&server)
        .await;
    let arguments = json!({"path": "not.txt", "old_text": "70", "new_text": "85"}).to_string();
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(stream(
            json!({"tool_calls": [{"index": 0, "id": "c1", "type": "function",
                "function": {"name": "edit_file", "arguments": arguments}}]}),
            "tool_calls",
        ))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(stream(json!({"content": "Bitti\u{1b}[2J."}), "stop"))
        .mount(&server)
        .await;
    server
}

async fn run(sandbox: &Sandbox, typed: &[&str]) -> (String, MockServer) {
    let server = gateway().await;
    let script = Arc::new(Script::new(&[]));
    let input = Arc::new(Typed(Mutex::new(
        typed.iter().map(|&line| line.to_owned()).collect(),
    )));
    let client = EvrenClient::for_loopback(
        &format!("{}/v1", server.uri()),
        ApiKey::new("evren_llm_test").unwrap(),
    )
    .unwrap();
    chat(Arc::clone(&script), input, client, sandbox.settings())
        .await
        .unwrap();
    (script.shown(), server)
}

#[tokio::test]
async fn edits_after_approval_shows_quota_and_can_undo() {
    let sandbox = Sandbox::new();
    let file = sandbox.0.join("ws").join("not.txt");
    fs::write(&file, "Ali: 70\n").unwrap();

    let (shown, server) = run(&sandbox, &["notu 85 yap", "", "e"]).await;
    assert_eq!(fs::read_to_string(&file).unwrap(), "Ali: 85\n");
    assert!(shown.contains("arac-modeli") && !shown.contains("metin-only"));
    assert!(shown.contains("--- Yeni ---\n│ │ 85"), "{shown}");
    assert!(shown.contains("4321"));
    assert!(!shown.contains('\u{1b}'));
    let sent = server.received_requests().await.unwrap();
    let body = String::from_utf8_lossy(&sent.last().unwrap().body).into_owned();
    assert!(body.contains("Dosya güncellendi."), "{body}");

    fs::write(&file, "Ali: 70\n").unwrap();
    let (shown, _server) = run(&sandbox, &["notu 85 yap", "", "e", "/geri", "/çık"]).await;
    assert!(shown.contains("Geri alındı: not.txt"), "{shown}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "Ali: 70\n");
}

#[tokio::test]
async fn anything_but_yes_leaves_the_file_alone() {
    for answer in ["h", "", "tamam", "yes"] {
        let sandbox = Sandbox::new();
        let file = sandbox.0.join("ws").join("not.txt");
        fs::write(&file, "Ali: 70\n").unwrap();
        let (shown, _server) = run(&sandbox, &["notu 85 yap", "", answer]).await;
        assert_eq!(fs::read_to_string(&file).unwrap(), "Ali: 70\n", "{answer}");
        assert!(shown.contains("onay verilmedi"), "{shown}");
    }
}

#[tokio::test]
async fn saved_conversations_are_deleted_only_after_a_clear_yes() {
    for typed in [
        &["/sil", "h"][..],
        &["/sil", "", "h"],
        &["/sil", "", ""],
        &["/sil", "e"],
        &["/sil"],
    ] {
        let sandbox = Sandbox::new();
        let (shown, _server) = run(&sandbox, typed).await;
        assert!(shown.contains("kalıcı olarak silinecek"), "{shown}");
        assert!(shown.contains("Silinmedi."), "{shown}");
    }
}

#[test]
fn a_lost_history_key_points_to_the_delete_command() {
    let script = Script::new(&[]);
    commands::history_problem(&script, &SessionError::History(HistoryError::KeyMissing));
    assert!(script.shown().contains("/sil"));
}

#[test]
fn a_folder_holding_the_program_records_or_inside_them_is_refused() {
    let sandbox = Sandbox::new();
    let data = sandbox.0.join("data");
    fs::create_dir_all(data.join("skills")).unwrap();
    for folder in [sandbox.0.clone(), data.clone(), data.join("skills")] {
        assert!(matches!(
            check_folder(&data, &folder),
            Err(SessionError::Overlap)
        ));
    }
    check_folder(&data, &sandbox.0.join("ws")).unwrap();
}

fn audit_lines(sandbox: &Sandbox) -> Vec<String> {
    fs::read_to_string(sandbox.0.join("data").join("audit.jsonl"))
        .unwrap()
        .lines()
        .map(|line| {
            let entry: Value = serde_json::from_str(line).unwrap();
            format!(
                "{} {} {}",
                entry["tool"].as_str().unwrap(),
                entry["target"].as_str().unwrap(),
                entry["outcome"].as_str().unwrap()
            )
        })
        .collect()
}

#[tokio::test]
async fn queued_lines_are_dropped_before_a_question() {
    let (sender, lines) = tokio::sync::mpsc::unbounded_channel();
    let input = StdinLines {
        lines: tokio::sync::Mutex::new(lines),
    };
    sender.send("e".to_owned()).unwrap();
    input.discard_pending();
    sender.send("h".to_owned()).unwrap();
    assert_eq!(input.line().await.as_deref(), Some("h"));
}

#[tokio::test]
async fn the_question_says_whether_a_file_is_replaced() {
    let sandbox = Sandbox::new();
    let file = sandbox.0.join("ws").join("not.txt");
    fs::write(&file, "Ali: 70\n").unwrap();
    let (shown, _server) = run(&sandbox, &["notu 85 yap", "", "h"]).await;
    assert!(
        shown.contains("üzerine yazılacak: 8 bayt → 8 bayt"),
        "{shown}"
    );
    assert!(
        shown.contains("not.txt (var olan dosyanın üzerine"),
        "{shown}"
    );
}

#[tokio::test]
async fn denied_undone_and_history_actions_are_on_record() {
    let sandbox = Sandbox::new();
    let file = sandbox.0.join("ws").join("not.txt");
    fs::write(&file, "Ali: 70\n").unwrap();
    run(&sandbox, &["notu 85 yap", "", "h"]).await;
    run(&sandbox, &["notu 85 yap", "", "e", "/geri", "/sil", "h"]).await;
    // "e" typed ahead of the question is not a yes.
    run(&sandbox, &["/sil", "e", ""]).await;
    assert_eq!(
        audit_lines(&sandbox),
        [
            "edit_file not.txt requested",
            "edit_file not.txt denied",
            "edit_file not.txt requested",
            "edit_file not.txt done",
            "undo not.txt requested",
            "undo not.txt done",
            "delete_history kayıtlı sohbetler requested",
            "delete_history kayıtlı sohbetler denied",
            "delete_history kayıtlı sohbetler requested",
            "delete_history kayıtlı sohbetler denied",
        ]
    );
}

#[tokio::test]
async fn unaccepted_terms_point_to_login_and_are_never_accepted() {
    let sandbox = Sandbox::new();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
            {"id": "m", "capabilities": {"tools": true}}
        ]})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({"error": {"code": "terms_not_accepted"}})),
        )
        .mount(&server)
        .await;
    let script = Arc::new(Script::new(&[]));
    let input = Arc::new(Typed(Mutex::new(["merhaba".to_owned()].into())));
    let client = EvrenClient::for_loopback(
        &format!("{}/v1", server.uri()),
        ApiKey::new("evren_llm_test").unwrap(),
    )
    .unwrap();
    chat(Arc::clone(&script), input, client, sandbox.settings())
        .await
        .unwrap();
    assert!(
        script.shown().contains("evren-ajan login"),
        "{}",
        script.shown()
    );
    let sent = server.received_requests().await.unwrap();
    assert!(!sent.iter().any(|r| r.url.path() == "/v1/terms/accept"));
}

#[test]
fn a_read_emptied_by_ctrl_c_does_not_end_the_input() {
    let interrupts = AtomicU64::new(0);
    let mut call = 0;
    let mut lines = Vec::new();
    read_lines(
        |line| {
            call += 1;
            match call {
                1 => {
                    interrupts.fetch_add(1, Ordering::SeqCst);
                    Ok(0)
                }
                2 => {
                    line.push_str("devam\n");
                    Ok(6)
                }
                _ => Ok(0),
            }
        },
        &interrupts,
        |line| {
            lines.push(line);
            true
        },
    );
    assert_eq!(lines, ["devam"]);
    assert_eq!(call, 3);
}

#[tokio::test]
async fn the_header_shows_the_mode_and_there_is_no_switch() {
    let sandbox = Sandbox::new();
    let server = gateway().await;
    let client = || {
        EvrenClient::for_loopback(
            &format!("{}/v1", server.uri()),
            ApiKey::new("evren_llm_test").unwrap(),
        )
        .unwrap()
    };
    // Consent saved by the app: only an open build on a permitting machine
    // shows it.
    let mut settings = sandbox.settings();
    settings.policy = PolicyConfig::permitting_open_for_tests(false);
    settings.choices.open_warning = Some(evren_policy::config::OPEN_WARNING_VERSION);
    let script = Arc::new(Script::new(&[]));
    let input = Arc::new(Typed(Mutex::new(Default::default())));
    chat(Arc::clone(&script), input, client(), settings)
        .await
        .unwrap();
    let shown = script.shown();
    let open = cfg!(feature = "open-providers");
    assert_eq!(shown.contains("Açık Mod"), open, "{shown}");
    assert_eq!(shown.contains("Güvenli Mod · "), !open, "{shown}");
}
