use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;
use wiremock::MockServer;

use super::*;
use crate::bridge::tests::{App, Folder as Temp, app, json_of};

fn skill(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: Deneme\nallowed-tools: x\n---\n{body}\n")
}

/// A `SKILL.md` in a folder of its own, outside the data folder.
fn file(content: &str) -> (Temp, PathBuf) {
    let temp = Temp::new();
    fs::create_dir_all(&temp.0).unwrap();
    let path = temp.0.join("SKILL.md");
    fs::write(&path, content).unwrap();
    (temp, path)
}

fn installed(app: &App, name: &str) -> Option<String> {
    fs::read_to_string(app.folder.0.join("skills").join(name).join("SKILL.md")).ok()
}

async fn source_of(app: &App, name: &str) -> Option<&'static str> {
    let list = app.bridge.skills().await.unwrap();
    list.skills
        .iter()
        .find(|s| s.name == name)
        .map(|s| s.source)
}

#[tokio::test]
async fn a_skill_is_previewed_added_as_previewed_and_removed() {
    let server = MockServer::start().await;
    let app = app(&server);
    assert_eq!(source_of(&app, "tutanak").await, Some("builtIn"));
    let (_temp, path) = file(&skill("deneme", "Birinci"));
    let preview = app.bridge.skill_preview(path.clone()).await.unwrap();
    assert_eq!(
        json_of(preview),
        json!({"name": "deneme", "description": "Deneme", "body": "Birinci",
               "ignoredFields": ["allowed-tools"], "exists": false})
    );
    assert_eq!(installed(&app, "deneme"), None);

    fs::write(&path, skill("deneme", "Degistirildi")).unwrap();
    app.bridge.skill_add("deneme".into()).await.unwrap();
    assert_eq!(installed(&app, "deneme"), Some(skill("deneme", "Birinci")));
    assert_eq!(source_of(&app, "deneme").await, Some("user"));
    // One preview adds once.
    let again = app.bridge.skill_add("deneme".into()).await.unwrap_err();
    assert_eq!(again.code, "not_found");

    let preview = app.bridge.skill_preview(path).await.unwrap();
    assert!(preview.exists);
    app.bridge.skill_add("deneme".into()).await.unwrap();
    assert_eq!(
        installed(&app, "deneme"),
        Some(skill("deneme", "Degistirildi"))
    );

    app.bridge.skill_remove("deneme".into()).await.unwrap();
    assert!(!app.folder.0.join("skills").join("deneme").exists());
    let gone = app.bridge.skill_remove("deneme".into()).await.unwrap_err();
    assert_eq!(gone.code, "not_found");
    let audit = app.folder.audit();
    assert_eq!(audit.matches("add_skill").count(), 4);
    assert_eq!(audit.matches("remove_skill").count(), 2);
    assert!(!audit.contains("Birinci"));
}

#[tokio::test]
async fn nothing_is_replaced_silently_and_other_files_stay() {
    let server = MockServer::start().await;
    let app = app(&server);
    let (_temp, path) = file(&skill("deneme", "Yeni"));
    app.bridge.skill_preview(path.clone()).await.unwrap();
    let folder = app.folder.0.join("skills").join("deneme");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("SKILL.md"), "elle eklendi").unwrap();
    fs::write(folder.join("ek.txt"), "x").unwrap();
    let error = app.bridge.skill_add("deneme".into()).await.unwrap_err();
    assert_eq!(error.code, "refused");
    assert_eq!(installed(&app, "deneme").as_deref(), Some("elle eklendi"));
    app.bridge.skill_remove("deneme".into()).await.unwrap();
    assert!(folder.join("ek.txt").exists() && installed(&app, "deneme").is_none());
}

#[tokio::test]
async fn built_in_skills_and_hostile_names_and_files_are_refused() {
    let server = MockServer::start().await;
    let app = app(&server);
    let (_temp, path) = file(&skill("tutanak", "Sahte"));
    assert!(app.bridge.skill_preview(path).await.unwrap().exists);
    let error = app.bridge.skill_add("tutanak".into()).await.unwrap_err();
    assert_eq!(error.code, "refused");
    assert_eq!(installed(&app, "tutanak"), None);
    let error = app.bridge.skill_remove("tutanak".into()).await.unwrap_err();
    assert_eq!(error.code, "refused");

    for name in ["", "..", "../x", "a/b", r"C:\x", "con", "A"] {
        let error = app.bridge.skill_remove(name.into()).await.unwrap_err();
        assert_eq!(error.code, "not_found", "{name}");
    }

    let (_good, good) = file(&skill("deneme", "Govde"));
    for content in [
        skill("../kacis", "x"),
        skill("deneme", "gizli \u{202E} metin"),
        "secret text without front matter".to_owned(),
        skill("deneme", &"a".repeat(MAX_SKILL_BYTES)),
    ] {
        // A refused file also forgets the one seen before it.
        app.bridge.skill_preview(good.clone()).await.unwrap();
        let (_temp, path) = file(&content);
        let error = app.bridge.skill_preview(path).await.err().unwrap();
        assert_eq!(error.code, "refused");
        assert!(!error.message.contains("secret text"));
        let error = app.bridge.skill_add("deneme".into()).await.unwrap_err();
        assert_eq!(error.code, "not_found");
    }
    for path in [
        Path::new(r"\\server\share\SKILL.md"),
        &good.with_file_name("yok.md"),
    ] {
        let error = app
            .bridge
            .skill_preview(path.to_owned())
            .await
            .err()
            .unwrap();
        assert!(["refused", "not_found"].contains(&error.code));
        assert!(!error.message.contains("evren-app-test"));
    }
}

#[tokio::test]
async fn links_are_never_followed() {
    let server = MockServer::start().await;
    let app = app(&server);
    let outside = Temp::new();
    fs::create_dir_all(&outside.0).unwrap();
    fs::write(outside.0.join("SKILL.md"), skill("deneme", "Disarida")).unwrap();

    // A second name for a file elsewhere.
    let (temp, path) = file("x");
    let hard = temp.0.join("sert.md");
    fs::hard_link(&path, &hard).unwrap();
    assert!(app.bridge.skill_preview(hard).await.is_err());

    // The user's skill folder swapped for a link: nothing outside changes.
    let skills = app.folder.0.join("skills");
    fs::create_dir_all(&skills).unwrap();
    let link = skills.join("deneme");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside.0, &link).unwrap();
    #[cfg(windows)]
    assert!(
        std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &outside.0])
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    let (_new, new) = file(&skill("deneme", "Yeni"));
    app.bridge.skill_preview(new).await.unwrap();
    assert!(app.bridge.skill_add("deneme".into()).await.is_err());
    assert!(app.bridge.skill_remove("deneme".into()).await.is_err());
    assert_eq!(
        fs::read_to_string(outside.0.join("SKILL.md")).unwrap(),
        skill("deneme", "Disarida")
    );
}
