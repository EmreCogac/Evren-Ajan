use wiremock::MockServer;

use super::*;
use crate::bridge::tests::app;

#[tokio::test]
async fn only_plain_web_addresses_reach_the_browser() {
    let server = MockServer::start().await;
    let app = app(&server);
    for address in [
        "",
        "evren.ssyz.org.tr",
        "file:///etc/passwd",
        "file://server/share/a.exe",
        "javascript:alert(1)",
        "data:text/html,x",
        "ms-settings:privacy",
        "mailto:a@example.com",
        "https://user@example.com/",
        "https://user:secret@example.com/",
        "https://",
        "https://exa mple.com/",
        " https://example.com/",
        "https://example.com/\n",
        "https://exam\tple.com/",
        "https://example.com/\0",
        "https://example.com/\u{85}",
        r"C:\Windows\System32\calc.exe",
        r"\\server\share",
    ] {
        let error = app.bridge.link_open(address).await.unwrap_err();
        assert_eq!(error.code, "refused", "{address:?}");
        assert!(!address.len().gt(&8) || !error.message.contains(address));
    }
    let long = format!("https://example.com/{}", "a".repeat(MAX_ADDRESS_BYTES));
    assert_eq!(
        app.bridge.link_open(&long).await.unwrap_err().code,
        "refused"
    );
    assert!(lock(&app.opened).is_empty());

    app.bridge
        .link_open("HTTPS://Example.com/a?b=\"&c|d#e")
        .await
        .unwrap();
    app.bridge.link_open("http://example.com").await.unwrap();
    app.bridge.portal_open().await.unwrap();
    assert_eq!(
        *lock(&app.opened),
        [
            "https://example.com/a?b=%22&c|d#e",
            "http://example.com/",
            "https://evren.ssyz.org.tr",
        ]
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap()
}

#[tokio::test]
async fn a_browser_that_does_not_start_is_reported_without_the_address() {
    let server = MockServer::start().await;
    let mut app = app(&server);
    app.bridge.host.open = Arc::new(|_| Err(std::io::Error::other("C:\\secret\\path")));
    let error = app
        .bridge
        .link_open("https://example.com/x")
        .await
        .unwrap_err();
    assert_eq!(error.code, "unexpected");
    assert!(!error.message.contains("secret") && !error.message.contains("example"));
}
