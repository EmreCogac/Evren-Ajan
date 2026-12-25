use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use wiremock::MockServer;

use super::*;
use crate::bridge::tests::{App, Folder as Temp, app, json_of};

/// A work folder next to the data folder, with a file and a subfolder.
fn work() -> Temp {
    let temp = Temp::new();
    fs::create_dir_all(temp.0.join("alt")).unwrap();
    fs::write(temp.0.join("alt").join("not.txt"), "x").unwrap();
    temp
}

fn listen(app: &App) -> Arc<Mutex<Vec<Value>>> {
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = Arc::clone(&seen);
    app.bridge.listen(Box::new(move |dropped| {
        sink.lock().unwrap().push(json_of(dropped))
    }));
    seen
}

fn last(seen: &Mutex<Vec<Value>>) -> Value {
    seen.lock().unwrap().last().cloned().unwrap()
}

/// A directory link: a junction on Windows, which needs no privilege.
fn link(target: &Path, at: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, at).unwrap();
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([at, target])
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[tokio::test]
async fn a_chosen_folder_is_shown_and_kept_when_the_next_one_is_refused() {
    let server = MockServer::start().await;
    let mut app = app(&server);
    assert_eq!(app.bridge.folder(), None);
    let work = work();
    let folder = app.bridge.folder_set(work.0.clone()).await.unwrap();
    assert_eq!(folder.name, work.0.file_name().unwrap().to_str().unwrap());
    assert!(folder.display.ends_with(&folder.name));
    assert!(!folder.display.starts_with(r"\\?\"));

    fs::create_dir_all(app.folder.0.join("skills")).unwrap();
    let home = Temp::new();
    fs::create_dir_all(home.0.join("user")).unwrap();
    app.bridge.host.home = Some(home.0.join("user"));
    let drive = work.0.ancestors().last().unwrap().to_owned();
    for path in [
        // The data folder, inside it, around it.
        app.folder.0.clone(),
        app.folder.0.join("skills"),
        app.folder.0.parent().unwrap().to_owned(),
        // The profile and what is above it.
        home.0.join("user"),
        home.0.clone(),
        drive,
        work.0.join("alt").join("not.txt"),
        PathBuf::from(r"\\server\share"),
    ] {
        let error = app.bridge.folder_set(path.clone()).await.unwrap_err();
        assert_eq!(error.code, "refused", "{}", path.display());
        assert!(!error.message.contains(app.folder.0.to_str().unwrap()));
        assert_eq!(app.bridge.folder().unwrap(), folder);
    }
    let error = app.bridge.folder_set(work.0.join("yok")).await.unwrap_err();
    assert_eq!(error.code, "refused");
    // A folder below the profile is fine.
    fs::create_dir_all(home.0.join("user").join("Belgeler")).unwrap();
    let below = home.0.join("user").join("Belgeler");
    assert_eq!(app.bridge.folder_set(below).await.unwrap().name, "Belgeler");

    app.bridge.data_dir = None;
    let error = app.bridge.folder_set(work.0.clone()).await.unwrap_err();
    assert_eq!(error.code, "refused");
}

#[tokio::test]
async fn a_link_to_a_forbidden_folder_is_refused() {
    let server = MockServer::start().await;
    let app = app(&server);
    fs::create_dir_all(&app.folder.0).unwrap();
    let work = work();
    link(&app.folder.0, &work.0.join("kisayol"));
    let error = app
        .bridge
        .folder_set(work.0.join("kisayol"))
        .await
        .unwrap_err();
    assert_eq!(error.code, "refused");
}

#[tokio::test]
async fn a_drop_changes_nothing_until_it_is_accepted() {
    let server = MockServer::start().await;
    let app = app(&server);
    let seen = listen(&app);
    let work = work();
    let file = work.0.join("alt").join("not.txt");
    assert_eq!(
        app.bridge.drop_accept().await.unwrap_err().code,
        "not_found"
    );

    app.bridge.dropped(std::slice::from_ref(&file));
    assert_eq!(
        last(&seen),
        json!({"kind": "file", "name": "not.txt", "inside": false})
    );
    assert_eq!(app.bridge.folder(), None);
    assert_eq!(app.bridge.drop_accept().await.unwrap().name, "alt");

    app.bridge.folder_set(work.0.clone()).await.unwrap();
    app.bridge.dropped(&[file]);
    assert_eq!(
        last(&seen),
        json!({"kind": "file", "name": "alt/not.txt", "inside": true})
    );
    // A file that is already inside leaves nothing to accept.
    assert_eq!(
        app.bridge.drop_accept().await.unwrap_err().code,
        "not_found"
    );

    app.bridge.dropped(std::slice::from_ref(&work.0));
    assert_eq!(last(&seen)["inside"], true);
    app.bridge.dropped(&[work.0.join("alt")]);
    assert_eq!(
        last(&seen),
        json!({"kind": "folder", "name": "alt", "inside": true})
    );
    assert_eq!(app.bridge.drop_accept().await.unwrap().name, "alt");

    app.bridge.dropped(&[]);
    assert_eq!(seen.lock().unwrap().len(), 4);
    for message in seen.lock().unwrap().iter() {
        // No name carries the folders above it.
        let parent = work
            .0
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap();
        assert!(!message.to_string().contains(parent), "{message}");
    }
}

#[tokio::test]
async fn hostile_drops_are_reported_and_never_opened() {
    let server = MockServer::start().await;
    let app = app(&server);
    let seen = listen(&app);
    let work = work();
    let outside = self::work();
    app.bridge.folder_set(work.0.clone()).await.unwrap();
    link(&outside.0, &work.0.join("kacis"));

    // Reached through a link inside the folder, so not inside.
    app.bridge
        .dropped(&[work.0.join("kacis").join("alt").join("not.txt")]);
    assert_eq!(last(&seen)["inside"], false);

    for path in [
        work.0.join("kacis"),
        work.0.join("yok"),
        PathBuf::from(r"\\server\share\dosya.txt"),
        PathBuf::from(r"\\?\UNC\server\share"),
        PathBuf::from("//server/share"),
    ] {
        app.bridge.dropped(std::slice::from_ref(&path));
        assert_eq!(last(&seen)["inside"], false, "{}", path.display());
        let error = app.bridge.drop_accept().await.unwrap_err();
        assert!(["refused", "not_found"].contains(&error.code));
        assert!(!error.message.contains("server"));
    }
    assert_eq!(shown(OsStr::new("a\u{202E}fdp.exe\n")), "a?fdp.exe?");
    assert!(!is_network(Path::new(r"\\?\C:\x")));
}
