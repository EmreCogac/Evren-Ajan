#![forbid(unsafe_code)]

mod bridge;
mod startup;

use bridge::{
    Bridge, CommandError, Dropped, Folder, KeyFound, ModelInfo, QuotaInfo, Record, SkillList,
    SkillPreview, Status, Terms,
};
use tauri::ipc::Channel;
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{App, Url, WebviewWindowBuilder};
use tauri::{DragDropEvent, Manager, State, WebviewWindow, WindowEvent};
use zeroize::Zeroizing;

#[derive(serde::Serialize)]
struct AppInfo {
    version: &'static str,
}

#[tauri::command]
fn app_info() -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
    }
}

#[tauri::command]
async fn status(bridge: State<'_, Bridge>) -> Result<Status, CommandError> {
    bridge.status().await
}

#[tauri::command]
async fn settings_set(
    bridge: State<'_, Bridge>,
    masking: Option<bool>,
    memory: Option<bool>,
) -> Result<Status, CommandError> {
    bridge.settings_set(masking, memory).await
}

#[tauri::command]
async fn link_open(bridge: State<'_, Bridge>, url: String) -> Result<(), CommandError> {
    bridge.link_open(&url).await
}

#[tauri::command]
async fn portal_open(bridge: State<'_, Bridge>) -> Result<(), CommandError> {
    bridge.portal_open().await
}

#[tauri::command]
async fn clipboard_key_find(bridge: State<'_, Bridge>) -> Result<KeyFound, CommandError> {
    bridge.clipboard_key_find().await
}

#[tauri::command]
async fn clipboard_key_save(bridge: State<'_, Bridge>) -> Result<(), CommandError> {
    bridge.clipboard_key_save().await
}

#[tauri::command]
async fn folder(bridge: State<'_, Bridge>) -> Result<Option<Folder>, CommandError> {
    Ok(bridge.folder())
}

#[tauri::command]
async fn folder_pick(
    window: WebviewWindow,
    bridge: State<'_, Bridge>,
) -> Result<Option<Folder>, CommandError> {
    let picked = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .pick_folder()
        .await;
    match picked {
        Some(folder) => bridge.folder_set(folder.path().to_owned()).await.map(Some),
        None => Ok(None),
    }
}

#[tauri::command]
async fn drops(bridge: State<'_, Bridge>, channel: Channel<Dropped>) -> Result<(), CommandError> {
    bridge.listen(Box::new(move |dropped| {
        // Fails only when the window is gone.
        let _ = channel.send(dropped);
    }));
    Ok(())
}

#[tauri::command]
async fn drop_accept(bridge: State<'_, Bridge>) -> Result<Folder, CommandError> {
    bridge.drop_accept().await
}

#[tauri::command]
async fn memory_list(bridge: State<'_, Bridge>) -> Result<Vec<Record>, CommandError> {
    bridge.memory_list().await
}

#[tauri::command]
async fn memory_replace(
    bridge: State<'_, Bridge>,
    id: String,
    text: String,
) -> Result<(), CommandError> {
    bridge.memory_replace(id, Zeroizing::new(text)).await
}

#[tauri::command]
async fn memory_delete(bridge: State<'_, Bridge>, id: String) -> Result<(), CommandError> {
    bridge.memory_delete(id).await
}

#[tauri::command]
async fn memory_clear(bridge: State<'_, Bridge>) -> Result<(), CommandError> {
    bridge.memory_clear().await
}

#[tauri::command]
async fn skills(bridge: State<'_, Bridge>) -> Result<SkillList, CommandError> {
    bridge.skills().await
}

#[tauri::command]
async fn skill_pick(
    window: WebviewWindow,
    bridge: State<'_, Bridge>,
) -> Result<Option<SkillPreview>, CommandError> {
    let picked = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .add_filter("Skill dosyası (SKILL.md)", &["md"])
        .pick_file()
        .await;
    match picked {
        Some(file) => bridge.skill_preview(file.path().to_owned()).await.map(Some),
        None => Ok(None),
    }
}

#[tauri::command]
async fn skill_add(bridge: State<'_, Bridge>, name: String) -> Result<(), CommandError> {
    bridge.skill_add(name).await
}

#[tauri::command]
async fn skill_remove(bridge: State<'_, Bridge>, name: String) -> Result<(), CommandError> {
    bridge.skill_remove(name).await
}

#[tauri::command]
async fn key_save(bridge: State<'_, Bridge>, key: String) -> Result<(), CommandError> {
    bridge.key_save(Zeroizing::new(key)).await
}

#[tauri::command]
async fn key_delete(bridge: State<'_, Bridge>) -> Result<(), CommandError> {
    bridge.key_delete().await
}

#[tauri::command]
async fn terms(bridge: State<'_, Bridge>) -> Result<Terms, CommandError> {
    bridge.terms().await
}

#[tauri::command]
async fn terms_accept(bridge: State<'_, Bridge>, version: u64) -> Result<(), CommandError> {
    bridge.terms_accept(version).await
}

#[tauri::command]
async fn models(bridge: State<'_, Bridge>) -> Result<Vec<ModelInfo>, CommandError> {
    bridge.models().await
}

#[tauri::command]
async fn quota(bridge: State<'_, Bridge>) -> Result<QuotaInfo, CommandError> {
    bridge.quota().await
}

/// The window may only ever show the bundled start page.
fn is_app_page(url: &Url) -> bool {
    let (scheme, host) = if cfg!(windows) {
        ("http", "tauri.localhost")
    } else {
        ("tauri", "localhost")
    };
    url.scheme() == scheme
        && url.host_str() == Some(host)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.path(), "" | "/" | "/index.html")
}

fn open_windows(app: &App) -> tauri::Result<()> {
    for window in &app.config().app.windows {
        WebviewWindowBuilder::from_config(app, window)?
            .on_navigation(is_app_page)
            .on_new_window(|_, _| NewWindowResponse::Deny)
            .on_download(|_, event| !matches!(event, DownloadEvent::Requested { .. }))
            .general_autofill_enabled(false)
            .build()?;
    }
    Ok(())
}

pub fn run() {
    // Fails when the WebView2 runtime is not installed.
    if tauri::webview_version().is_err() {
        startup::fail();
    }
    let result = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            app_info,
            status,
            settings_set,
            link_open,
            portal_open,
            clipboard_key_find,
            clipboard_key_save,
            folder,
            folder_pick,
            drops,
            drop_accept,
            memory_list,
            memory_replace,
            memory_delete,
            memory_clear,
            skills,
            skill_pick,
            skill_add,
            skill_remove,
            key_save,
            key_delete,
            terms,
            terms_accept,
            models,
            quota
        ])
        // The paths of a drop stay in Rust; the page is only told about them.
        .on_window_event(|window, event| {
            if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                let (app, paths) = (window.app_handle().clone(), paths.clone());
                tauri::async_runtime::spawn_blocking(move || {
                    app.state::<Bridge>().dropped(&paths);
                });
            }
        })
        .setup(|app| {
            app.manage(Bridge::native());
            // An error returned from here would panic without a word.
            if open_windows(app).is_err() {
                startup::fail();
            }
            Ok(())
        })
        .run(tauri::generate_context!());
    if result.is_err() {
        startup::fail();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(url: &str) -> bool {
        is_app_page(&Url::parse(url).unwrap())
    }

    #[test]
    fn only_the_bundled_page_can_be_opened() {
        let base = if cfg!(windows) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        };
        for path in ["", "/", "/index.html", "/index.html#section"] {
            assert!(allowed(&format!("{base}{path}")), "{path}");
        }
        for path in ["/other.html", "/main.js", ":8080/", ".evil.example/"] {
            assert!(!allowed(&format!("{base}{path}")), "{path}");
        }
        for url in [
            "https://example.com/",
            "http://example.com/index.html",
            "https://tauri.localhost/",
            "http://localhost/",
            "http://user@tauri.localhost/",
            "http://tauri.localhost@example.com/",
            "file:///etc/passwd",
            "data:text/html,<p>x</p>",
            "javascript:alert(1)",
            "about:blank",
        ] {
            assert!(!allowed(url), "{url}");
        }
    }

    #[test]
    fn app_info_reports_the_package_version() {
        assert_eq!(app_info().version, env!("CARGO_PKG_VERSION"));
    }
}
