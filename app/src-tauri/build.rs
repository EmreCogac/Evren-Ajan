fn main() {
    // Naming the commands here makes each one need an explicit permission.
    let attributes =
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(&[
            "app_info",
            "status",
            "settings_set",
            "link_open",
            "portal_open",
            "clipboard_key_find",
            "clipboard_key_save",
            "folder",
            "folder_pick",
            "drops",
            "drop_accept",
            "memory_list",
            "memory_replace",
            "memory_delete",
            "memory_clear",
            "skills",
            "skill_pick",
            "skill_add",
            "skill_remove",
            "key_save",
            "key_delete",
            "terms",
            "terms_accept",
            "models",
            "quota",
            "model_set",
            "chat_new",
            "chat_send",
            "chat_stop",
            "approval_answer",
            "undo_peek",
            "undo",
            "chat_keep",
            "chat_continue",
            "chat_forget",
            "hide_list",
            "hide_add",
            "hide_remove",
        ]));
    if let Err(error) = tauri_build::try_build(attributes) {
        panic!("tauri build failed: {error:#}");
    }
}
