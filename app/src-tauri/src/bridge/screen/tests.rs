use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use evren_policy::config::PolicyConfig;
use evren_policy::screen::Elevation;
use evren_policy::settings::UserSettings;
use evren_screen::{Desktop, Window};
use serde_json::json;
use wiremock::MockServer;

use super::*;
use crate::bridge::tests::{App, app, json_of};

const NOTEBOOK: &str = r"C:\Program Files\Okul\defter.exe";
const BROWSER: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
const TITLE: &str = "Gizli Öğrenci Listesi";

#[derive(Default)]
pub struct FakeDesktop(pub Mutex<Vec<Window>>);

impl Desktop for FakeDesktop {
    fn windows(&self) -> Vec<Window> {
        lock(&self.0).clone()
    }

    fn window(&self, id: i64) -> Option<Window> {
        self.windows().into_iter().find(|window| window.id == id)
    }
}

/// The program folders of the tests hold nothing that marks a browser.
pub fn no_engine(_folder: &str) -> Option<Vec<String>> {
    Some(Vec::new())
}

fn window(id: i64, program: &str, elevation: Elevation, title: &str) -> Window {
    Window {
        id,
        process: 7,
        program: PathBuf::from(program),
        elevation,
        title: title.to_owned(),
    }
}

async fn with_windows(server: &MockServer, windows: Vec<Window>) -> App {
    let mut app = app(server);
    app.bridge.host.desktop = Arc::new(FakeDesktop(Mutex::new(windows)));
    std::fs::create_dir_all(&app.folder.0).unwrap();
    app
}

async fn usual(server: &MockServer) -> App {
    with_windows(
        server,
        vec![
            window(1, BROWSER, Elevation::Normal, "Banka - Chrome"),
            window(2, NOTEBOOK, Elevation::Normal, TITLE),
            window(3, NOTEBOOK, Elevation::Normal, "İkinci pencere"),
        ],
    )
    .await
}

fn code<T>(result: Result<T, CommandError>) -> &'static str {
    result.err().map_or("ok", |error| error.code)
}

#[tokio::test]
async fn open_windows_are_offered_once_each_with_the_reason_for_a_refusal() {
    let server = MockServer::start().await;
    let app = usual(&server).await;
    let windows = app.bridge.screen_windows().await.unwrap();
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0].program, "defter.exe");
    assert_eq!(windows[0].title, TITLE);
    assert_eq!(windows[0].refusal, None);
    assert!(!windows[0].added);
    assert_eq!(windows[1].program, "chrome.exe");
    assert!(windows[1].refusal.as_deref().unwrap().contains("Tarayıcı"));
    // The same program keeps its handle.
    let again = app.bridge.screen_windows().await.unwrap();
    assert_eq!(again[0].id, windows[0].id);
}

#[tokio::test]
async fn one_elevated_window_refuses_the_whole_program() {
    let server = MockServer::start().await;
    let app = with_windows(
        &server,
        vec![
            window(1, NOTEBOOK, Elevation::Normal, "a"),
            window(2, NOTEBOOK, Elevation::Elevated, "b"),
        ],
    )
    .await;
    let windows = app.bridge.screen_windows().await.unwrap();
    assert!(windows[0].refusal.as_deref().unwrap().contains("yönetici"));
    let added = app.bridge.screen_add(windows[0].id).await;
    assert_eq!(code(added), "refused");
    assert!(
        app.bridge
            .screen_status()
            .await
            .unwrap()
            .programs
            .is_empty()
    );
}

#[tokio::test]
async fn a_chosen_program_is_listed_and_removed_and_no_title_is_recorded() {
    let server = MockServer::start().await;
    let app = usual(&server).await;
    let id = app.bridge.screen_windows().await.unwrap()[0].id;
    let status = app.bridge.screen_add(id).await.unwrap();
    assert_eq!(
        json_of(&status.programs),
        json!([{"id": id, "name": "defter.exe", "path": NOTEBOOK}])
    );
    assert!(app.bridge.screen_windows().await.unwrap()[0].added);
    let status = app.bridge.screen_remove(id).await.unwrap();
    assert!(status.programs.is_empty());

    let audit = app.folder.audit();
    assert!(audit.contains("screen_add") && audit.contains("screen_remove"));
    assert!(!audit.contains("Gizli"), "{audit}");
}

#[tokio::test]
async fn a_refused_program_and_an_unknown_handle_add_nothing() {
    let server = MockServer::start().await;
    let app = usual(&server).await;
    let browser = app.bridge.screen_windows().await.unwrap()[1].id;
    assert_eq!(code(app.bridge.screen_add(browser).await), "refused");
    for unknown in [0, 99, u64::MAX] {
        assert_eq!(code(app.bridge.screen_add(unknown).await), "not_found");
        assert_eq!(code(app.bridge.screen_remove(unknown).await), "not_found");
    }
    let outside = PathBuf::from(r"C:\Users\x\Downloads\defter.exe");
    assert_eq!(code(app.bridge.screen_add_path(outside).await), "refused");
    let status = app.bridge.screen_status().await.unwrap();
    assert!(status.programs.is_empty());
}

#[tokio::test]
async fn the_switch_is_saved_recorded_and_off_by_default() {
    let server = MockServer::start().await;
    let app = usual(&server).await;
    let status = app.bridge.screen_status().await.unwrap();
    assert!(status.available && !status.enabled && !status.locked);

    assert!(app.bridge.screen_set(true).await.unwrap().enabled);
    assert_eq!(UserSettings::load(&app.folder.0).screen, Some(true));
    // Another change of settings keeps it.
    app.bridge
        .settings_set(Some(true), None, None)
        .await
        .unwrap();
    assert!(app.bridge.screen_status().await.unwrap().enabled);

    assert!(!app.bridge.screen_set(false).await.unwrap().enabled);
    let audit = app.folder.audit();
    assert!(audit.contains("screen_on") && audit.contains("screen_off"));
}

#[tokio::test]
async fn an_administrator_can_lock_it() {
    let server = MockServer::start().await;
    let mut app = usual(&server).await;
    app.bridge.policy = PolicyConfig::screen_off_for_tests();
    let status = app.bridge.screen_status().await.unwrap();
    assert!(status.locked && !status.enabled);
    assert!(status.explanation.contains("yöneticin"));
    assert_eq!(code(app.bridge.screen_set(true).await), "locked");
    let id = app.bridge.screen_windows().await.unwrap()[0].id;
    assert_eq!(code(app.bridge.screen_add(id).await), "locked");
    assert!(
        app.bridge
            .screen_status()
            .await
            .unwrap()
            .programs
            .is_empty()
    );
}

#[tokio::test]
async fn where_windows_cannot_be_read_nothing_is_offered() {
    let server = MockServer::start().await;
    let mut app = usual(&server).await;
    app.bridge.host.screen_available = false;
    let status = app.bridge.screen_status().await.unwrap();
    assert!(!status.available && !status.enabled);
    assert_eq!(code(app.bridge.screen_set(true).await), "refused");
    assert_eq!(code(app.bridge.screen_windows().await), "refused");
    assert_eq!(code(app.bridge.screen_may_add()), "refused");
}
