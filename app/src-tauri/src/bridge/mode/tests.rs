use wiremock::MockServer;

use super::super::tests::{App, app, json_of};
use super::*;

/// An app on a machine whose administrator permits Open Mode, or locked it.
async fn permitted(server: &MockServer, locked: bool) -> App {
    let mut app = app(server);
    app.bridge.policy = PolicyConfig::permitting_open_for_tests(locked);
    std::fs::create_dir_all(&app.folder.0).unwrap();
    app
}

fn settings_file(app: &App) -> std::path::PathBuf {
    app.folder.0.join("settings.toml")
}

fn write_settings(app: &App, contents: &str) {
    UserSettings::update(&app.folder.0, |_| {}).unwrap();
    std::fs::write(settings_file(app), contents).unwrap();
}

/// What the next start would make of the saved file.
fn after_restart(app: &App) -> Mode {
    let saved = UserSettings::load(&app.folder.0);
    app.bridge
        .policy
        .with_user_choice(saved.open_warning)
        .mode()
}

#[cfg(not(feature = "open-providers"))]
#[tokio::test]
async fn a_public_build_has_no_switch_and_honours_no_setting() {
    let server = MockServer::start().await;
    let app = permitted(&server, false).await;
    write_settings(&app, &format!("open_warning = {OPEN_WARNING_VERSION}\n"));
    *lock(&app.bridge.choices) = UserSettings::load(&app.folder.0);
    assert_eq!(app.bridge.policy_now().mode(), Mode::Secure);
    let status = json_of(app.bridge.status().await.unwrap());
    assert_eq!(status["mode"], "secure");
    assert_eq!(status["openMode"]["available"], false);
    let on = app
        .bridge
        .open_mode_on(u64::from(OPEN_WARNING_VERSION))
        .await;
    assert_eq!(on.unwrap_err().code, "refused");
    assert_eq!(
        app.bridge.open_mode_off().await.unwrap_err().code,
        "refused"
    );
    assert_eq!(after_restart(&app), Mode::Secure);
    assert_eq!(app.folder.audit(), "");
}

#[cfg(feature = "open-providers")]
mod open_build {
    use super::*;

    const CURRENT: u64 = OPEN_WARNING_VERSION as u64;

    async fn mode(app: &App) -> serde_json::Value {
        json_of(app.bridge.status().await.unwrap())["mode"].clone()
    }

    #[tokio::test]
    async fn only_the_current_warning_opens_and_both_switches_are_recorded() {
        let server = MockServer::start().await;
        let app = permitted(&server, false).await;
        for stale in [0, CURRENT + 1, u64::MAX] {
            let error = app.bridge.open_mode_on(stale).await.unwrap_err();
            assert_eq!(error.code, "refused");
        }
        assert_eq!(mode(&app).await, "secure");
        assert!(!settings_file(&app).exists());

        app.bridge.open_mode_on(CURRENT).await.unwrap();
        assert_eq!(mode(&app).await, "open");
        assert_eq!(after_restart(&app), Mode::Open);

        assert_eq!(app.bridge.open_mode_off().await.unwrap(), None);
        assert_eq!(mode(&app).await, "secure");
        assert_eq!(after_restart(&app), Mode::Secure);

        let audit = app.folder.audit();
        for tool in [ON, OFF] {
            for outcome in ["requested", "done"] {
                let found = audit.lines().any(|line| {
                    line.contains(tool) && line.contains(&format!("\"outcome\":\"{outcome}\""))
                });
                assert!(found, "{tool} {outcome}: {audit}");
            }
        }
        // Nothing left the computer for any of it.
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_lock_a_missing_permission_or_a_damaged_file_means_secure_mode() {
        let server = MockServer::start().await;
        for policy in [
            PolicyConfig::permitting_open_for_tests(true),
            PolicyConfig::for_tests(None, false),
            PolicyConfig::unusable_for_tests(),
        ] {
            let mut app = permitted(&server, false).await;
            app.bridge.policy = policy;
            write_settings(&app, &format!("open_warning = {CURRENT}\n"));
            *lock(&app.bridge.choices) = UserSettings::load(&app.folder.0);
            assert_eq!(mode(&app).await, "secure");
            let error = app.bridge.open_mode_on(CURRENT).await.unwrap_err();
            assert_eq!(error.code, "locked");
            // Going back still works.
            assert_eq!(app.bridge.open_mode_off().await.unwrap(), None);
            assert_eq!(UserSettings::load(&app.folder.0).open_warning, None);
        }
        let app = permitted(&server, false).await;
        write_settings(&app, "open_warning = 1\nnonsense");
        *lock(&app.bridge.choices) = UserSettings::load(&app.folder.0);
        assert_eq!(mode(&app).await, "secure");
        assert_eq!(app.bridge.open_mode_off().await.unwrap(), None);
    }

    #[tokio::test]
    async fn going_back_holds_even_when_it_cannot_be_saved() {
        let server = MockServer::start().await;
        let app = permitted(&server, false).await;
        app.bridge.open_mode_on(CURRENT).await.unwrap();
        // A folder where the lock file belongs: nothing can be saved, and the
        // file on disk still holds the consent.
        std::fs::remove_file(app.folder.0.join("settings.lock")).unwrap();
        std::fs::create_dir(app.folder.0.join("settings.lock")).unwrap();
        let told = app.bridge.open_mode_off().await.unwrap();
        assert_eq!(told.as_deref(), Some(NOT_SAVED));
        assert_eq!(after_restart(&app), Mode::Open, "the file is unchanged");
        // Reading it again in this run must not bring Open Mode back.
        *lock(&app.bridge.choices) = UserSettings::load(&app.folder.0);
        assert_eq!(app.bridge.policy_now().mode(), Mode::Secure);
    }

    #[tokio::test]
    async fn an_unrecorded_switch_on_is_not_made() {
        let server = MockServer::start().await;
        let app = permitted(&server, false).await;
        std::fs::create_dir(app.folder.0.join("audit.jsonl")).unwrap();
        assert!(app.bridge.open_mode_on(CURRENT).await.is_err());
        assert_eq!(mode(&app).await, "secure");
        assert_eq!(UserSettings::load(&app.folder.0).open_warning, None);
    }
}
