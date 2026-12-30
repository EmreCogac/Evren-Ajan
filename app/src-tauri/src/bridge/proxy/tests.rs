use wiremock::MockServer;

use super::*;
use crate::bridge::lock;
use crate::bridge::tests::app;

const USER: &str = "kurum-kullanicisi";
const PASSWORD: &str = "cok-gizli-parola";

fn secret(text: &str) -> Zeroizing<String> {
    Zeroizing::new(text.to_owned())
}

#[tokio::test]
async fn status_is_two_booleans() {
    let app = app(&MockServer::start().await);
    let status = app.bridge.proxy_status().await.unwrap();
    assert_eq!(
        serde_json::to_string(&status).unwrap(),
        r#"{"needed":true,"saved":false}"#
    );

    app.bridge
        .proxy_save(secret(USER), secret(PASSWORD))
        .await
        .unwrap();
    let status = app.bridge.proxy_status().await.unwrap();
    assert!(status.needed && status.saved);

    // Still shown, so that it can be deleted, after the proxy is gone.
    app.proxy.set_needed(false);
    let status = app.bridge.proxy_status().await.unwrap();
    assert!(!status.needed && status.saved);
    app.bridge.proxy_delete().await.unwrap();
    assert!(app.proxy.saved().is_none());
}

#[tokio::test]
async fn saving_without_an_https_proxy_is_refused() {
    let app = app(&MockServer::start().await);
    app.proxy.set_needed(false);
    let error = app
        .bridge
        .proxy_save(secret(USER), secret(PASSWORD))
        .await
        .unwrap_err();
    assert_eq!(error.code, "refused");
    assert!(error.message.contains("https"), "{}", error.message);
    assert!(app.proxy.saved().is_none());
}

#[tokio::test]
async fn no_value_reaches_an_error_or_the_audit_log() {
    let app = app(&MockServer::start().await);
    app.bridge
        .proxy_save(secret(USER), secret(PASSWORD))
        .await
        .unwrap();
    app.bridge.proxy_delete().await.unwrap();
    // A colon in the user name cannot be sent.
    let bad = format!("{USER}:x");
    let error = app
        .bridge
        .proxy_save(secret(&bad), secret(PASSWORD))
        .await
        .unwrap_err();
    assert_eq!(error.code, "refused");
    app.proxy
        .fail(ProxyStoreError::Store(KeyStoreError::AccessDenied));
    let locked = app
        .bridge
        .proxy_save(secret(USER), secret(PASSWORD))
        .await
        .unwrap_err();
    assert_eq!(locked.code, "key_store");

    let audit = app.folder.audit();
    for action in ["save_proxy_credentials", "delete_proxy_credentials"] {
        assert!(audit.contains(action), "{audit}");
    }
    for text in [audit, format!("{error:?}{locked:?}")] {
        assert!(!text.contains(USER) && !text.contains(PASSWORD), "{text}");
    }
}

#[tokio::test]
async fn a_damaged_entry_counts_as_saved() {
    let app = app(&MockServer::start().await);
    app.proxy.fail(ProxyStoreError::CorruptEntry);
    assert!(app.bridge.proxy_status().await.unwrap().saved);
    assert_eq!(
        lock(&app.proxy.broken).take(),
        Some(ProxyStoreError::CorruptEntry)
    );
}
