use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use evren_core::memory::Section;
use serde_json::json;
use wiremock::MockServer;

use super::*;
use crate::bridge::tests::{App, app, json_of};

#[derive(Default, Clone)]
struct FakeVault(Arc<Mutex<HashMap<String, [u8; 32]>>>);

impl KeyVault for FakeVault {
    fn load(&self, store_id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        let keys = self.0.lock().unwrap();
        Ok(keys.get(store_id).copied().map(HistoryKey::from_bytes))
    }

    fn save(&self, store_id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        let mut keys = self.0.lock().unwrap();
        keys.insert(store_id.to_owned(), *key.expose_bytes());
        Ok(())
    }

    fn delete(&self, store_id: &str) -> Result<(), KeyStoreError> {
        self.0.lock().unwrap().remove(store_id);
        Ok(())
    }
}

/// An app with one saved record; returns its id.
fn remembering(server: &MockServer) -> (App, String) {
    let mut app = app(server);
    let vault = FakeVault::default();
    let kept = vault.clone();
    app.bridge.host.vault = Arc::new(move || Ok(Box::new(kept.clone())));
    let store = MemoryStore::open(app.folder.0.join(MEMORY_DIR), vault).unwrap();
    let record = store.add(Section::AboutMe, "eski not").unwrap();
    (app, record.id().as_str().to_owned())
}

#[tokio::test]
async fn records_are_listed_corrected_and_deleted_with_a_record_but_no_content() {
    let server = MockServer::start().await;
    let (app, id) = remembering(&server);
    let list = json_of(app.bridge.memory_list().await.unwrap());
    assert!(list[0]["modified"].as_u64().unwrap() > 1_000_000_000_000);
    let mut first = list[0].clone();
    first.as_object_mut().unwrap().remove("modified");
    assert_eq!(
        first,
        json!({"id": id, "section": Section::AboutMe.name(), "sectionTitle": "Hakkımda", "text": "eski not"})
    );

    let new = String::from("yeni not 0555 000 00 00");
    app.bridge
        .memory_replace(id.clone(), new.clone().into())
        .await
        .unwrap();
    assert_eq!(app.bridge.memory_list().await.unwrap()[0].text, new);
    app.bridge.memory_delete(id.clone()).await.unwrap();
    assert!(app.bridge.memory_list().await.unwrap().is_empty());
    app.bridge.memory_clear().await.unwrap();

    let audit = app.folder.audit();
    for tool in ["replace_memory", "delete_memory", "clear_memory"] {
        assert_eq!(audit.matches(tool).count(), 2, "{tool}");
    }
    assert!(!audit.contains("not ") && !audit.contains("yeni"));
}

#[tokio::test]
async fn text_that_may_not_be_remembered_is_refused_and_not_repeated() {
    let server = MockServer::start().await;
    let (app, id) = remembering(&server);
    for text in [
        "kimlik 10000000146",
        "TR330006100519786457841326",
        "anahtar evren_llm_abc",
        "e v r e n_l l m_abc",
        "",
        "   ",
        &"a".repeat(5000),
    ] {
        let error = app
            .bridge
            .memory_replace(id.clone(), String::from(text).into())
            .await
            .unwrap_err();
        assert_eq!(error.code, "refused", "{text:?}");
        assert!(!error.message.contains("10000000146") && !error.message.contains("TR33"));
    }
    assert_eq!(app.bridge.memory_list().await.unwrap()[0].text, "eski not");
}

#[tokio::test]
async fn switched_off_memory_can_be_read_and_emptied_but_not_edited() {
    let server = MockServer::start().await;
    let (mut app, id) = remembering(&server);
    for (locked, code) in [(false, "refused"), (true, "locked")] {
        app.bridge.rules.memory = Arc::new(move |_| evren_policy::config::SwitchState {
            enabled: false,
            locked,
            explanation: "kapalı",
        });
        let error = app
            .bridge
            .memory_replace(id.clone(), String::from("x").into())
            .await
            .unwrap_err();
        assert_eq!(error.code, code);
    }
    assert_eq!(app.bridge.memory_list().await.unwrap().len(), 1);
    app.bridge.memory_delete(id).await.unwrap();
    app.bridge.memory_clear().await.unwrap();
}

#[tokio::test]
async fn hostile_ids_a_lost_key_and_a_missing_audit_log_are_refused() {
    let server = MockServer::start().await;
    let (mut app, id) = remembering(&server);
    for hostile in ["", "../../secret", "0000000000000000", "ZZZ", r"C:\x"] {
        let error = app
            .bridge
            .memory_delete(hostile.to_owned())
            .await
            .unwrap_err();
        assert_eq!(error.code, "not_found", "{hostile}");
        assert!(!error.message.contains("secret"));
    }
    std::fs::remove_file(app.folder.0.join("audit.jsonl")).unwrap();
    std::fs::create_dir(app.folder.0.join("audit.jsonl")).unwrap();
    assert_eq!(
        app.bridge.memory_delete(id).await.unwrap_err().code,
        "unexpected"
    );
    assert_eq!(
        app.bridge.memory_clear().await.unwrap_err().code,
        "unexpected"
    );
    assert_eq!(app.bridge.memory_list().await.unwrap().len(), 1);

    app.bridge.host.vault = Arc::new(|| Ok(Box::new(FakeVault::default())));
    let error = app.bridge.memory_list().await.err().unwrap();
    assert!(!error.message.contains(app.folder.0.to_str().unwrap()));
    app.bridge.host.vault = Arc::new(|| Err(KeyStoreError::Failed));
    assert_eq!(
        app.bridge.memory_list().await.err().unwrap().code,
        "key_store"
    );
}
