use std::sync::atomic::Ordering;

use wiremock::MockServer;

use crate::bridge::tests::{app, json_of};

#[tokio::test]
async fn only_a_whole_key_is_found_and_nothing_of_the_clipboard_is_returned() {
    let server = MockServer::start().await;
    let app = app(&server);
    app.bridge.key_delete().await.unwrap();
    for content in [
        None,
        Some(""),
        Some("secret notes"),
        Some("evren_plt_platform"),
        Some("evren_llm_a evren_llm_b"),
        Some("anahtarım: evren_llm_abc"),
        Some("evren_llm_abc\nsecret"),
        Some("evren_llm_abc\0"),
    ] {
        *app.clipboard.lock().unwrap() = content.map(str::to_owned);
        let found = app.bridge.clipboard_key_find().await.unwrap();
        assert_eq!(
            json_of(found),
            serde_json::json!({"found": false}),
            "{content:?}"
        );
        let error = app.bridge.clipboard_key_save().await.unwrap_err();
        assert_eq!(error.code, "not_found", "{content:?}");
        assert!(!error.message.contains("secret"));
    }
    let long = format!("evren_llm_{}", "a".repeat(5000));
    *app.clipboard.lock().unwrap() = Some(long);
    assert!(!app.bridge.clipboard_key_find().await.unwrap().found);
    assert!(!app.bridge.status().await.unwrap().signed_in);

    *app.clipboard.lock().unwrap() = Some("  evren_llm_from-clipboard\r\n".to_owned());
    let found = app.bridge.clipboard_key_find().await.unwrap();
    assert_eq!(json_of(found), serde_json::json!({"found": true}));
    // Finding saves nothing: the user decides.
    assert!(!app.bridge.status().await.unwrap().signed_in);
    app.bridge.clipboard_key_save().await.unwrap();
    assert_eq!(app.saved_key().as_deref(), Some("evren_llm_from-clipboard"));
}

#[tokio::test]
async fn no_other_command_reads_the_clipboard() {
    let server = MockServer::start().await;
    let app = app(&server);
    app.bridge.status().await.unwrap();
    app.bridge
        .key_save(String::from("evren_llm_x").into())
        .await
        .unwrap();
    app.bridge.key_delete().await.unwrap();
    app.bridge
        .settings_set(Some(true), None, None)
        .await
        .unwrap();
    app.bridge.portal_open().await.unwrap();
    assert_eq!(app.clipboard_reads.load(Ordering::Relaxed), 0);
    app.bridge.clipboard_key_find().await.unwrap();
    assert_eq!(app.clipboard_reads.load(Ordering::Relaxed), 1);
}
