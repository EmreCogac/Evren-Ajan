//! Guards over the real configuration. A failure here means the change widens
//! what the app can do: that needs a security review, not a quick test update.

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
                   connect-src ipc: http://ipc.localhost; base-uri 'none'; \
                   form-action 'none'; frame-ancestors 'none'";

const COMMANDS: [&str; 56] = [
    "app_info",
    "status",
    "settings_set",
    "open_mode_on",
    "open_mode_off",
    "provider_get",
    "provider_preview",
    "provider_test",
    "provider_save",
    "provider_delete",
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
    "model_choice",
    "model_set",
    "chat_new",
    "chat_send",
    "chat_stop",
    "approval_answer",
    "undo_peek",
    "undo",
    "chat_list",
    "chat_open",
    "chat_delete",
    "chat_forget",
    "hide_list",
    "hide_add",
    "hide_remove",
    "proxy_status",
    "proxy_save",
    "proxy_delete",
    "screen_status",
    "screen_set",
    "screen_windows",
    "screen_add",
    "screen_pick",
    "screen_remove",
];

fn read(path: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn read_json(path: &str) -> Value {
    serde_json::from_str(&read(path)).unwrap()
}

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<_> = value
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

fn names_in(folder: &str) -> Vec<String> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(folder);
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort_unstable();
    names
}

#[test]
fn there_is_only_one_configuration_file() {
    // Platform files such as `tauri.linux.conf.json` are merged into the main one.
    let configs: Vec<_> = names_in(".")
        .into_iter()
        .filter(|name| name.to_lowercase().starts_with("tauri"))
        .collect();
    assert_eq!(configs, ["tauri.conf.json"]);
}

#[test]
fn security_settings_are_strict() {
    let config = read_json("tauri.conf.json");
    assert_eq!(
        keys(&config),
        [
            "app",
            "build",
            "bundle",
            "identifier",
            "productName",
            "version"
        ],
        "a `plugins` section is not allowed"
    );
    assert_eq!(config["build"], json!({ "frontendDist": "../dist" }));
    assert_eq!(
        keys(&config["app"]),
        ["security", "windows", "withGlobalTauri"]
    );
    assert_eq!(config["app"]["withGlobalTauri"], false);
    assert_eq!(
        config["app"]["security"],
        json!({
            "csp": CSP,
            "freezePrototype": true,
            "assetProtocol": { "enable": false },
            "capabilities": ["main"],
        })
    );
}

#[test]
fn the_single_window_is_created_by_the_guarded_code() {
    let config = read_json("tauri.conf.json");
    let windows = config["app"]["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(
        keys(&windows[0]),
        [
            "create",
            "height",
            "incognito",
            "label",
            "minHeight",
            "minWidth",
            "title",
            "width"
        ],
        "no remote `url`, proxy, browser arguments or devtools"
    );
    assert_eq!(windows[0]["label"], "main");
    assert_eq!(windows[0]["create"], false);
    assert_eq!(windows[0]["incognito"], true);

    let source = read("src/lib.rs");
    for guard in [
        ".on_navigation(is_app_page)",
        "NewWindowResponse::Deny",
        ".on_download(",
        "if open_windows(app).is_err()",
    ] {
        assert!(source.contains(guard), "{guard}");
    }
    assert!(!source.contains(".plugin("));
}

#[test]
fn the_window_may_only_call_the_listed_commands() {
    assert_eq!(names_in("capabilities"), ["main.json"]);
    let capability = read_json("capabilities/main.json");
    assert_eq!(
        keys(&capability),
        ["description", "identifier", "permissions", "windows"],
        "no `remote` or `webviews`"
    );
    assert_eq!(capability["windows"], json!(["main"]));
    let permissions: Vec<_> = COMMANDS
        .iter()
        .map(|command| format!("allow-{}", command.replace('_', "-")))
        .collect();
    assert_eq!(capability["permissions"], json!(permissions));

    // The build script and the handler name exactly the same commands.
    let names = |text: &str, open: &str| -> Vec<String> {
        let list = text.split_once(open).expect(open).1;
        let list = list.split_once(']').unwrap().0;
        list.split(',')
            .map(|name| name.trim().trim_matches('"').to_owned())
            .filter(|name| !name.is_empty())
            .collect()
    };
    let build = read("build.rs");
    let source = read("src/lib.rs");
    assert_eq!(names(&build, "commands(&["), COMMANDS);
    assert_eq!(names(&source, "generate_handler!["), COMMANDS);
    assert_eq!(source.matches("#[tauri::command]").count(), COMMANDS.len());
    assert_eq!(source.matches("generate_handler!").count(), 1);
}

#[test]
fn every_command_the_page_calls_is_registered() {
    let bridge = read("../src/bridge.ts");
    let called: Vec<_> = bridge
        .split("invoke")
        .skip(1)
        // `invoke("name"` or `invoke<Type>("name"`, not the import.
        .filter(|rest| rest.starts_with(['(', '<']))
        .filter_map(|rest| rest.split_once("(\"")?.1.split_once('"'))
        .map(|(name, _)| name)
        .collect();
    assert!(called.len() > 30, "{called:?}");
    for name in called {
        assert!(COMMANDS.contains(&name), "{name} is not registered");
    }
}

#[test]
fn the_warning_text_and_the_core_agree_on_its_version() {
    let texts = read("../src/i18n/tr.ts").replace('\r', "");
    let block = texts.split_once("\n  openMode: {").expect("openMode").1;
    let block = block.split_once("\n  },").unwrap().0;
    let version = format!(
        "\n    version: {},",
        evren_policy::config::OPEN_WARNING_VERSION
    );
    assert!(block.contains(&version), "{version}");
}

#[test]
fn no_command_takes_a_path_or_a_host() {
    let source = read("src/lib.rs").replace('\r', "");
    for command in source.split("#[tauri::command]").skip(1) {
        let signature = command.split_once('{').unwrap().0;
        let parameters = signature.split_once('(').unwrap().1;
        let parameters = parameters.split_once(')').unwrap().0;
        // The only type with a comma of its own.
        let others = parameters.replace("bridge: State<'_, Bridge>", "");
        for parameter in others.split(',').map(str::trim) {
            // `url` belongs to `link_open` alone; the bridge checks the address.
            let allowed = [
                "",
                "key: String",
                // A record's id and its new text, never a location.
                "id: String",
                // A model's name from EVREN's list, or none for automatic.
                "id: Option<String>",
                "text: String",
                // A skill's name, never a location.
                "name: String",
                "version: u64",
                "masking: Option<bool>",
                "memory: Option<bool>",
                "history: Option<bool>",
                // The screen helper's switch.
                "on: bool",
                // The answer to a question Rust asked.
                "id: u64",
                "allow: bool",
                // A word the user wants hidden from the model.
                "entry: String",
                // The proxy's, which only travel inwards.
                "username: String",
                "password: String",
            ];
            let handles = [
                "window: WebviewWindow",
                "channel: Channel<Dropped>",
                "channel: Channel<ChatEvent>",
            ];
            let link = parameter == "url: String" && signature.contains("fn link_open(");
            // What the user types for Open Mode's one provider. These three alone
            // take a server's address; the core accepts it only in Open Mode, and
            // a public build refuses it.
            let typed = [
                "kind: String",
                "address: String",
                "key: Option<String>",
                "host: String",
                "model: String",
            ];
            let provider = ["provider_preview", "provider_test", "provider_save"]
                .iter()
                .any(|name| signature.contains(&format!("fn {name}(")))
                && typed.contains(&parameter);
            assert!(
                link || provider || handles.contains(&parameter) || allowed.contains(&parameter),
                "{parameter}"
            );
        }
    }
}

#[test]
fn the_installer_never_downloads_webview2() {
    let config = read_json("tauri.conf.json");
    let mode = config["bundle"]["windows"]["webviewInstallMode"]["type"]
        .as_str()
        .expect("the default mode downloads at install time, so it must be set");
    assert!(["skip", "offlineInstaller", "fixedRuntime"].contains(&mode));
}

#[test]
fn rust_dependencies_are_the_expected_ones() {
    let manifest = read("Cargo.toml");
    let mut section = "";
    let mut dependencies = Vec::new();
    for line in manifest.lines() {
        if line.starts_with('[') {
            section = line;
            assert!(
                !line.contains("target.") && !line.contains("dependencies."),
                "{line}"
            );
        } else if section.ends_with("dependencies]")
            && !line.starts_with([' ', '#', ']'])
            && let Some((name, _)) = line.split_once('=')
        {
            dependencies.push(name.trim());
        }
    }
    assert_eq!(
        dependencies,
        [
            "arboard",
            "evren-client",
            "evren-core",
            "evren-policy",
            // Optional: only an open build has it.
            "evren-providers",
            "evren-screen",
            "open",
            "rfd",
            "serde",
            "tauri",
            "tokio",
            "zeroize",
            "tauri-build",
            "evren-client",
            // For tests only: its `test-util`, so that a test can write documents.
            "evren-core",
            "evren-policy",
            "serde_json",
            "tokio",
            "wiremock"
        ]
    );
    // No `devtools` feature, no `dynamic-acl`, no tray, no protocol extras.
    let features = r#"tauri = { version = "2.13", default-features = false, features = [
    "common-controls-v6",
    "custom-protocol",
    "wry",
    "x11",
] }"#;
    assert!(manifest.replace('\r', "").contains(features));
    // The one feature turns "Açık Mod" on, in the core and here. It is not a default.
    let manifest = manifest.replace('\r', "");
    let (_, own) = manifest.split_once("[features]\n").expect("[features]");
    let own: Vec<&str> = own
        .lines()
        .take_while(|line| !line.starts_with('['))
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    assert_eq!(
        own,
        [r#"open-providers = ["evren-core/open-providers", "dep:evren-providers"]"#]
    );
}

#[test]
fn no_tauri_plugin_is_locked() {
    for lock in ["../../Cargo.lock", "../package-lock.json"] {
        let text = read(lock);
        assert!(!text.contains("tauri-plugin-"), "{lock}");
        assert!(!text.contains("@tauri-apps/plugin-"), "{lock}");
    }
}

#[test]
fn npm_packages_are_few_and_exact() {
    let package = read_json("../package.json");
    assert_eq!(
        package["dependencies"],
        json!({ "@tauri-apps/api": "2.13.0" })
    );
    assert_eq!(
        package["devDependencies"],
        json!({ "esbuild": "0.28.2", "typescript": "7.1.2" })
    );
    assert!(read("../.npmrc").contains("ignore-scripts=true"));
}
