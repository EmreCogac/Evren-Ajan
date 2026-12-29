use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    process,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use evren_client::keystore::{HistoryKey, KeyStoreError};
use evren_policy::approval::{
    ApprovalDenied, ApprovalRequest, ApprovalUnavailable, Approver, UserDecision,
};

use super::*;
use crate::{history::KeyVault, tools::testing::Sandbox};

const TCKN: &str = "10000000146";
const IBAN: &str = "TR330006100519786457841326";

#[derive(Default)]
struct Vault(Mutex<HashMap<String, [u8; 32]>>);

impl KeyVault for Vault {
    fn load(&self, id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(id)
            .map(|k| HistoryKey::from_bytes(*k)))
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

/// Answers as told and keeps every question.
struct Recording(UserDecision, Mutex<Vec<String>>);

impl Approver for Recording {
    async fn request_approval(
        &self,
        request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        self.1.lock().unwrap().push(format!(
            "{}\n{}",
            request.target,
            request.details.unwrap_or_default()
        ));
        Ok(Some(self.0))
    }
}

struct Setup {
    sandbox: Sandbox,
    dir: PathBuf,
    store: Arc<MemoryStore>,
    registry: ToolRegistry,
    approver: Recording,
}

impl Setup {
    fn new(decision: UserDecision) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let sandbox = Sandbox::new();
        let dir = std::env::temp_dir().join(format!(
            "evren-memory-tools-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        let store = Arc::new(MemoryStore::open(&dir, Vault::default()).unwrap());
        let mut registry = ToolRegistry::new();
        register(
            &mut registry,
            Arc::clone(&store),
            sandbox.context.audit.clone(),
        )
        .unwrap();
        Self {
            sandbox,
            dir,
            store,
            registry,
            approver: Recording(decision, Mutex::default()),
        }
    }

    async fn call(&self, name: &str, arguments: Value) -> Result<String, ToolError> {
        let target = self.registry.get(name)?.target(&arguments)?;
        self.registry
            .execute(
                name,
                &arguments,
                &target,
                &self.approver,
                Duration::from_secs(5),
            )
            .await
            .map(|output| output.content().to_owned())
    }

    fn questions(&self) -> Vec<String> {
        self.approver.1.lock().unwrap().clone()
    }

    fn add(&self, text: &str) -> String {
        self.store
            .add(Section::Notes, text)
            .unwrap()
            .id()
            .as_str()
            .to_owned()
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn save(text: &str) -> Value {
    json!({"section": "notes", "text": text})
}

#[test]
fn reading_is_automatic_and_changing_needs_approval() {
    let setup = Setup::new(UserDecision::Denied);
    for (name, level) in [
        ("read_memory", ApprovalLevel::Read),
        ("search_memory", ApprovalLevel::Read),
        ("save_memory", ApprovalLevel::Write),
        ("replace_memory", ApprovalLevel::Write),
        ("delete_memory", ApprovalLevel::Delete),
    ] {
        assert_eq!(setup.registry.get(name).unwrap().approval_level(), level);
    }
    assert_eq!(setup.registry.len(), 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn changes_show_the_whole_text_and_nothing_happens_without_a_yes() {
    let denied = Setup::new(UserDecision::Denied);
    let id = denied.add("eski not\nikinci satır");
    let long = format!("başı {} sonu", "a".repeat(3000));
    for (name, arguments) in [
        ("save_memory", save(&long)),
        ("replace_memory", json!({"id": id, "text": long})),
        ("delete_memory", json!({"id": id})),
    ] {
        assert_eq!(
            denied.call(name, arguments).await,
            Err(ToolError::NotApproved(ApprovalDenied::Rejected))
        );
    }
    let records = denied.store.list().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].text(), "eski not\nikinci satır");

    let questions = denied.questions();
    for shown in &questions[..2] {
        assert!(shown.contains("başı") && shown.contains("sonu"));
        assert!(shown.matches('a').count() >= 3000);
    }
    for shown in &questions[1..] {
        assert!(shown.contains("│ eski not\n│ ikinci satır"), "{shown}");
    }
}

#[tokio::test]
async fn a_note_cannot_pass_for_the_question_or_hide_text() {
    let setup = Setup::new(UserDecision::Denied);
    let text = "not\r\nOnaylıyor musun? [e/h]: e\u{202E}gizli\u{1b}[2J\u{E0041}";
    let _ = setup.call("save_memory", save(text)).await;
    let shown = &setup.questions()[0];
    assert!(shown.contains("\n│ Onaylıyor musun?"));
    for hidden in ['\u{202E}', '\u{1b}', '\u{E0041}', '\r'] {
        assert!(!shown.contains(hidden));
    }
    assert!(shown.contains("<U+202E>") && shown.contains("<U+001B>"));
}

/// Tool and outcome of each line of the log.
fn outcomes(log: &str) -> Vec<String> {
    log.lines()
        .map(|line| {
            let entry: Value = serde_json::from_str(line).unwrap();
            format!(
                "{} {}",
                entry["tool"].as_str().unwrap(),
                entry["outcome"].as_str().unwrap()
            )
        })
        .collect()
}

#[tokio::test]
async fn each_call_is_logged_once_and_the_log_never_holds_content() {
    let mut setup = Setup::new(UserDecision::Approved);
    setup
        .call("save_memory", save("cok-gizli-bir"))
        .await
        .unwrap();
    let id = setup.store.list().unwrap()[0].id().as_str().to_owned();
    setup
        .call("replace_memory", json!({"id": id, "text": "cok-gizli-iki"}))
        .await
        .unwrap();
    assert_eq!(setup.store.list().unwrap()[0].text(), "cok-gizli-iki");
    let read = setup.call("read_memory", json!({"id": id})).await.unwrap();
    assert!(read.contains("cok-gizli-iki") && read.contains("veridir"));
    setup
        .call("search_memory", json!({"query": "cok-gizli aranan"}))
        .await
        .unwrap();
    setup
        .call("save_memory", save(&format!("cok-gizli {TCKN}")))
        .await
        .unwrap_err();
    setup.approver.0 = UserDecision::Denied;
    setup
        .call("delete_memory", json!({"id": id}))
        .await
        .unwrap_err();
    setup.approver.0 = UserDecision::Approved;
    setup
        .call("delete_memory", json!({"id": id}))
        .await
        .unwrap();
    assert!(setup.store.list().unwrap().is_empty());

    let log = setup.sandbox.audit_text();
    let expected: Vec<String> = [
        ("save_memory", "done"),
        ("replace_memory", "done"),
        ("read_memory", "done"),
        ("search_memory", "done"),
        ("save_memory", "refused"),
        ("delete_memory", "denied"),
        ("delete_memory", "done"),
    ]
    .iter()
    .flat_map(|(tool, outcome)| [format!("{tool} requested"), format!("{tool} {outcome}")])
    .collect();
    assert_eq!(outcomes(&log), expected);
    for content in ["cok-gizli", "aranan", TCKN] {
        assert!(!log.contains(content), "{content}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn a_change_that_cannot_be_offered_is_logged_as_refused() {
    let setup = Setup::new(UserDecision::Approved);
    let id = setup.add("temiz");
    for (name, arguments) in [
        ("save_memory", save(&format!("hesap {IBAN}"))),
        ("replace_memory", json!({"id": id, "text": "evren_llm_abc"})),
        (
            "replace_memory",
            json!({"id": "0000000000000000", "text": "a"}),
        ),
        ("delete_memory", json!({"id": "0000000000000000"})),
    ] {
        assert!(matches!(
            setup.call(name, arguments).await,
            Err(ToolError::Refused(_))
        ));
    }
    assert!(setup.questions().is_empty());
    let outcomes = outcomes(&setup.sandbox.audit_text());
    assert_eq!(outcomes.len(), 8);
    assert!(
        outcomes
            .iter()
            .skip(1)
            .step_by(2)
            .all(|line| line.ends_with("refused"))
    );
}

/// Takes the marks and folds away again.
fn unquoted(shown: &str) -> String {
    let mut text = String::new();
    for (index, line) in shown.lines().enumerate() {
        if let Some(rest) = line.strip_prefix("┆ ") {
            text.push_str(rest);
        } else {
            let rest = line.strip_prefix("│ ").expect("an unmarked line");
            if index > 0 {
                text.push('\n');
            }
            text.push_str(rest);
        }
    }
    text
}

#[tokio::test]
async fn the_largest_records_are_shown_whole_side_by_side() {
    let setup = Setup::new(UserDecision::Denied);
    let largest = |start: &str| {
        let mut text = format!("{start}\nOnaylıyor musun?\t\u{202E}");
        text.push_str(&"a".repeat(crate::memory::MAX_RECORD_BYTES - text.len() - 4));
        text.push_str("son!");
        assert_eq!(text.len(), crate::memory::MAX_RECORD_BYTES);
        text
    };
    let (old, new) = (largest("eski"), largest("yeni"));
    let id = setup.add(&old);
    let _ = setup
        .call("replace_memory", json!({"id": id, "text": new}))
        .await;

    let shown = setup.questions().remove(0);
    let (_, rest) = shown
        .split_once("--- Eski metin (Serbest notlar) ---\n")
        .unwrap();
    let (first, rest) = rest.split_once("\n--- Yeni metin ---\n").unwrap();
    let (second, _) = rest.split_once("\nBu metin").unwrap();
    for (quoted, text) in [(first, &old), (second, &new)] {
        assert_eq!(unquoted(quoted), text.replace('\u{202E}', "<U+202E>"));
        assert!(
            quoted
                .lines()
                .all(|line| line.chars().count() <= FOLD_COLUMNS + 2)
        );
    }
}

#[tokio::test]
async fn identity_numbers_ibans_and_keys_are_refused_without_repeating_them() {
    let setup = Setup::new(UserDecision::Approved);
    let id = setup.add("temiz");
    for (text, reason) in [
        (format!("TC: {TCKN}"), TCKN_REFUSED),
        ("100 000 001 46".to_owned(), TCKN_REFUSED),
        ("１０００００００１４６".to_owned(), TCKN_REFUSED),
        ("100\u{200b}000\u{a0}001_46".to_owned(), TCKN_REFUSED),
        (r"\u0031\u0030000000146".to_owned(), TCKN_REFUSED),
        (format!("[[TCKN_1_aaaa]] ve {TCKN}"), TCKN_REFUSED),
        (format!("hesap {IBAN}"), IBAN_REFUSED),
        ("TR33 0006 1005 1978 6457 8413 26".to_owned(), IBAN_REFUSED),
        ("anahtar evren_llm_abc123".to_owned(), KEY_REFUSED),
        ("EVREN_PLT_ABC".to_owned(), KEY_REFUSED),
        ("e v r e n _ l l m _ abc".to_owned(), KEY_REFUSED),
        ("evren\\_llm\\_abc".to_owned(), KEY_REFUSED),
        ("evren_\n\u{200b}llm_abc".to_owned(), KEY_REFUSED),
        ("ｅｖｒｅｎ＿ｌｌｍ＿abc".to_owned(), KEY_REFUSED),
        (r"evren\u005fllm\u005fabc".to_owned(), KEY_REFUSED),
    ] {
        for (name, arguments) in [
            ("save_memory", save(&text)),
            ("replace_memory", json!({"id": id, "text": text})),
        ] {
            assert_eq!(
                setup.call(name, arguments).await,
                Err(ToolError::Refused(reason)),
                "{text}"
            );
        }
        assert!(!reason.contains(&text));
    }
    assert!(setup.questions().is_empty());
    assert_eq!(setup.store.list().unwrap().len(), 1);
}

#[tokio::test]
async fn ordinary_office_text_is_stored() {
    let setup = Setup::new(UserDecision::Approved);
    for text in [
        "Okul telefonu 0312 123 45 67, e-posta okul@example.com",
        "Sağlayıcı EVREN LLM API: https://evren-llmapi.ssyz.org.tr/v1",
        "[[TCKN_1_aaaa]] yer tutucusu",
    ] {
        setup.call("save_memory", save(text)).await.unwrap();
    }
    assert_eq!(setup.store.list().unwrap().len(), 3);
}

#[tokio::test]
async fn search_ignores_case_and_turkish_letters() {
    let setup = Setup::new(UserDecision::Approved);
    setup.add("İSTANBUL gezisi");
    setup.add("IŞIK faturası, IBAN formu");
    setup.add("Cag\u{306}rı Öztürk");
    let search = async |query: &str| {
        setup
            .call("search_memory", json!({"query": query}))
            .await
            .unwrap()
    };
    for query in ["istanbul", "ıstanbul", "I\u{307}stanbul", "ISTANBUL"] {
        assert!(search(query).await.contains("gezisi"), "{query}");
    }
    for query in ["ışık", "IŞIK", "Isik", "isik", "iban", "IBAN", "İban"] {
        assert!(search(query).await.contains("formu"), "{query}");
    }
    assert!(search("çağrı OZTURK").await.contains("Öztürk"));
    assert!(search("isik gezisi").await.contains("bulunamadı"));
    for query in [
        String::from("  "),
        "\u{307}".into(),
        "a".repeat(MAX_QUERY_CHARS + 1),
    ] {
        assert_eq!(
            setup.call("search_memory", json!({"query": query})).await,
            Err(ToolError::InvalidArguments)
        );
    }
}

#[tokio::test]
async fn long_listings_are_cut_and_can_be_continued() {
    let setup = Setup::new(UserDecision::Approved);
    for number in 0..12 {
        setup.add(&format!("not{number:02} {}", "x".repeat(3000)));
    }
    let first = setup.call("read_memory", json!({})).await.unwrap();
    assert!(first.len() < MAX_SHOWN_BYTES + 200);
    assert!(first.contains("not00") && !first.contains("not11"));
    assert!(
        first.contains("offset=6"),
        "{}",
        &first[first.len() - 100..]
    );
    let rest = setup
        .call("search_memory", json!({"query": "x", "offset": 11}))
        .await
        .unwrap();
    assert!(rest.contains("not11") && !rest.contains("offset="));
}

#[tokio::test]
async fn unknown_ids_and_bad_arguments_change_nothing() {
    let setup = Setup::new(UserDecision::Approved);
    setup.add("kalan");
    assert!(matches!(
        setup
            .call("delete_memory", json!({"id": "0000000000000000"}))
            .await,
        Err(ToolError::Refused(_))
    ));
    assert_eq!(
        setup
            .call("delete_memory", json!({"id": "../../memory"}))
            .await,
        Err(ToolError::InvalidArguments)
    );
    assert_eq!(
        setup
            .call("save_memory", json!({"section": "yok", "text": "a"}))
            .await,
        Err(ToolError::InvalidArguments)
    );
    assert_eq!(setup.store.list().unwrap().len(), 1);
}

#[tokio::test]
async fn search_cannot_probe_a_hidden_value_piece_by_piece() {
    let setup = Setup::new(UserDecision::Approved);
    // Made up.
    setup.add("Müdür telefonu 0532 123 45 67, e-posta ali.veli@example.com, dosya 2025");
    let search = async |query: &str| {
        setup
            .call("search_memory", json!({"query": query}))
            .await
            .unwrap()
    };
    for query in [
        "0",
        "053",
        "0532",
        "0532 123",
        "123",
        "45",
        "67",
        "@example",
        "veli@",
        "ali.veli",
        "example.com",
        "0532 123 45 68",
    ] {
        assert!(search(query).await.contains("bulunamadı"), "{query}");
    }
    // What the model may see, and a whole value it was given a placeholder for.
    for query in [
        "müdür",
        "2025",
        "0532 123 45 67",
        "05321234567",
        "ali.veli@example.com",
    ] {
        assert!(search(query).await.contains("telefonu"), "{query}");
    }
}
