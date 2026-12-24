//! `evren-ajan chat`: a streamed conversation with the agent in one folder.

use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, anyhow, bail};
use evren_client::{
    client::EvrenClient,
    keystore::{KeyStore, KeyStoreError},
    models::Model,
};
use evren_core::{
    agent::{Agent, AgentEvent},
    evren::EvrenModel,
    history::{HistoryError, HistoryStore, SessionId},
    message::Message,
    paths::Workspace,
    registry::ToolRegistry,
    tools::{
        FileContext,
        read::{ListFiles, ReadFile},
        write::{EditFile, WriteContext, WriteFile},
    },
};
use evren_policy::{
    approval::{ApprovalRequest, ApprovalUnavailable, Approver, UserDecision},
    audit::AuditLog,
};
use serde_json::Value;

use crate::console::{Console, Terminal, printable};

const PREVIEW_LINES: usize = 30;
const PREVIEW_CHARS: usize = 2000;
const HELP: &str = "\
/geri    ajanın son dosya değişikliğini geri alır
/yeni    yeni bir sohbet başlatır
/kaydet  bu sohbeti şifreli olarak bu bilgisayara kaydetmeye başlar
/devam   son kaydedilen sohbeti açar
/sil     bu bilgisayarda kayıtlı bütün sohbetleri siler
/yardım  bu listeyi gösterir
/çık     programdan çıkar
Yanıt gelirken durdurmak için Ctrl+C.";

/// Lines typed by the user.
pub trait Input: Send + Sync {
    /// `None` when there will be no more input.
    fn line(&self) -> impl Future<Output = Option<String>> + Send;

    /// Drops what was typed before a question appeared, so an earlier key
    /// press can never answer it.
    fn discard_pending(&self);
}

/// Standard input, read on its own thread so waiting can be interrupted.
pub struct StdinLines {
    lines: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<String>>,
}

impl StdinLines {
    pub fn start() -> Self {
        let (sender, lines) = tokio::sync::mpsc::unbounded_channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            loop {
                line.clear();
                match std::io::stdin().read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if sender.send(line.trim().to_owned()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Self {
            lines: tokio::sync::Mutex::new(lines),
        }
    }
}

impl Input for StdinLines {
    async fn line(&self) -> Option<String> {
        self.lines.lock().await.recv().await
    }

    fn discard_pending(&self) {
        if let Ok(mut lines) = self.lines.try_lock() {
            while lines.try_recv().is_ok() {}
        }
    }
}

/// Asks in the terminal before anything is changed.
struct Ask<C, I> {
    console: Arc<C>,
    input: Arc<I>,
}

impl<C: Console, I: Input> Approver for Ask<C, I> {
    async fn request_approval(
        &self,
        request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        self.input.discard_pending();
        self.console.show(&format!(
            "Onaylıyor musun? {} → {} [e/h]: ",
            action_name(request.tool),
            printable(request.target)
        ));
        Ok(self.input.line().await.map(|answer| {
            if is_yes(&answer) {
                UserDecision::Approved
            } else {
                UserDecision::Denied
            }
        }))
    }
}

/// Only a clear yes counts.
pub(crate) fn is_yes(answer: &str) -> bool {
    matches!(answer, "e" | "E" | "evet" | "Evet" | "EVET")
}

fn action_name(tool: &str) -> &str {
    match tool {
        "list_files" => "Klasör listeleme",
        "read_file" => "Dosya okuma",
        "write_file" => "Dosya yazma",
        "edit_file" => "Dosya düzenleme",
        other => other,
    }
}

fn clipped(text: &str) -> String {
    let text = printable(text);
    let mut shown: String = text
        .lines()
        .take(PREVIEW_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    if let Some((end, _)) = shown.char_indices().nth(PREVIEW_CHARS) {
        shown.truncate(end);
    }
    if shown.len() < text.trim_end().len() {
        shown.push_str("\n… (devamı var)");
    }
    shown
}

/// What a write is about to put in the file, shown before the question.
fn preview(tool: &str, arguments: &Value) -> Option<String> {
    let text = |name: &str| arguments.get(name).and_then(Value::as_str).map(clipped);
    match tool {
        "write_file" => Some(format!("--- Yazılacak içerik ---\n{}", text("content")?)),
        "edit_file" => Some(format!(
            "--- Eski ---\n{}\n--- Yeni ---\n{}",
            text("old_text")?,
            text("new_text")?
        )),
        _ => None,
    }
}

fn show_event(console: &impl Console, event: AgentEvent<'_>) {
    match event {
        AgentEvent::Text(text) => console.show(&printable(text)),
        AgentEvent::ToolStarted {
            name,
            target,
            arguments,
        } => {
            console.say(&format!("\n[{}: {}]", action_name(name), printable(target)));
            if let Some(preview) = preview(name, arguments) {
                console.say(&preview);
            }
        }
        AgentEvent::ToolFinished {
            result: Err(error), ..
        } => console.say(&format!("[Yapılamadı: {error}]")),
        AgentEvent::CutOff => console.say("\n[Yanıt uzunluk sınırında kesildi.]"),
        AgentEvent::ToolFinished { .. } | AgentEvent::Reasoning(_) | AgentEvent::History(_) => {}
    }
}

pub struct Settings {
    /// The folder the agent may work in.
    pub folder: PathBuf,
    /// Where the audit log and saved conversations are kept.
    pub data_dir: PathBuf,
}

/// Opens the folder, refusing one that holds the program's own records: the
/// agent could read or overwrite its audit log there.
fn open_workspace(settings: &Settings) -> anyhow::Result<Workspace> {
    std::fs::create_dir_all(&settings.data_dir).context("Program klasörü oluşturulamadı.")?;
    let workspace = Workspace::open(&settings.folder).map_err(|error| anyhow!("{error}"))?;
    let data = std::fs::canonicalize(&settings.data_dir).context("Program klasörü açılamadı.")?;
    if data.starts_with(workspace.root()) || workspace.root().starts_with(&data) {
        bail!(
            "Bu klasör programın kendi kayıtlarını da içeriyor. Daha dar bir klasör seç (örneğin Belgeler içinde bir klasör)."
        );
    }
    Ok(workspace)
}

/// Lets the user pick among the models that can use tools.
async fn choose_model(
    console: &impl Console,
    input: &impl Input,
    models: &[Model],
) -> anyhow::Result<String> {
    let usable: Vec<&Model> = models.iter().filter(|m| m.supports_tools()).collect();
    let Some(first) = usable.first() else {
        bail!("Bu anahtarla kullanılabilecek, araç destekli bir model görünmüyor.");
    };
    if usable.len() == 1 {
        return Ok(first.id.clone());
    }
    console.say("Modeller:");
    for (index, model) in usable.iter().enumerate() {
        console.say(&format!("  {}. {}", index + 1, printable(&model.id)));
    }
    console.show("Numara yaz (Enter: 1): ");
    let answer = input.line().await.unwrap_or_default();
    let chosen = answer
        .parse::<usize>()
        .ok()
        .and_then(|number| usable.get(number.checked_sub(1)?))
        .unwrap_or(first);
    Ok(chosen.id.clone())
}

/// The conversation being saved, once the user asked for that.
struct Saved {
    store: HistoryStore,
    session: SessionId,
}

fn save(console: &impl Console, saved: &Option<Saved>, history: &[Message]) {
    if let Some(saved) = saved
        && let Err(error) = saved.store.save(&saved.session, history)
    {
        console.say(&format!("\n[Sohbet kaydedilemedi: {error}]"));
    }
}

fn store_history(saved: &Option<Saved>, history: &[Message]) -> anyhow::Result<()> {
    if let Some(saved) = saved {
        saved.store.save(&saved.session, history)?;
    }
    Ok(())
}

fn open_history(settings: &Settings) -> anyhow::Result<HistoryStore> {
    Ok(HistoryStore::open_native(
        settings.data_dir.join("history"),
    )?)
}

fn history_problem(console: &impl Console, error: &anyhow::Error) {
    console.say(&error.to_string());
    if matches!(
        error.downcast_ref::<HistoryError>(),
        Some(
            HistoryError::KeyMissing
                | HistoryError::KeyIdDamaged
                | HistoryError::KeyStore(KeyStoreError::CorruptEntry)
                | HistoryError::AuthenticationFailed
                | HistoryError::Unreadable
        )
    ) {
        console.say("Kayıtlı sohbetleri silip yeniden başlamak için /sil yazabilirsin.");
    }
}

/// Removes every saved conversation, only after a clear yes. Returns whether
/// they are gone.
async fn delete_history(console: &impl Console, input: &impl Input, settings: &Settings) -> bool {
    input.discard_pending();
    console.show("Kayıtlı bütün sohbetler kalıcı olarak silinecek. Emin misin? [e/h]: ");
    if !input.line().await.is_some_and(|answer| is_yes(&answer)) {
        console.say("Silinmedi.");
        return false;
    }
    match open_history(settings).and_then(|store| Ok(store.reset()?)) {
        Ok(()) => {
            console.say("Kayıtlı sohbetler silindi.");
            true
        }
        Err(error) => {
            console.say(&error.to_string());
            false
        }
    }
}

/// The saved session written most recently.
fn newest_session(settings: &Settings, store: &HistoryStore) -> anyhow::Result<Option<SessionId>> {
    let folder = settings.data_dir.join("history");
    Ok(store.list()?.into_iter().max_by_key(|id| {
        std::fs::metadata(folder.join(format!("session-{}.evh", id.as_str())))
            .and_then(|metadata| metadata.modified())
            .ok()
    }))
}

pub async fn chat<C, I>(
    console: Arc<C>,
    input: Arc<I>,
    client: EvrenClient,
    settings: Settings,
) -> anyhow::Result<()>
where
    C: Console + 'static,
    I: Input + 'static,
{
    let workspace = open_workspace(&settings)?;
    let models = client
        .list_models()
        .await
        .map_err(|error| anyhow!("{}", error.user_message()))?;
    let model = choose_model(console.as_ref(), input.as_ref(), &models).await?;

    let audit = AuditLog::open(&settings.data_dir.join("audit.jsonl"))?;
    let files = FileContext::new(workspace, Arc::new(audit));
    let writes = WriteContext::new(files.clone());
    let mut registry = ToolRegistry::new();
    registry.register(Box::new(ListFiles(files.clone())))?;
    registry.register(Box::new(ReadFile(files.clone())))?;
    registry.register(Box::new(WriteFile(writes.clone())))?;
    registry.register(Box::new(EditFile(writes.clone())))?;

    let approver = Ask {
        console: Arc::clone(&console),
        input: Arc::clone(&input),
    };
    let mut agent = Agent::new(EvrenModel::new(client, &model), approver, registry);
    let mut saved: Option<Saved> = None;

    console.say(&format!(
        "Güvenli Mod · model: {} · yardım için /yardım",
        printable(&model)
    ));
    loop {
        console.show("\nSen: ");
        let line = tokio::select! {
            line = input.line() => line,
            _ = tokio::signal::ctrl_c() => None,
        };
        let Some(line) = line else { break };
        match line.as_str() {
            "" => continue,
            "/çık" | "/cik" | "/exit" => break,
            "/yardım" | "/yardim" => console.say(HELP),
            "/yeni" => {
                agent.restore(Vec::new());
                saved = None;
                console.say("Yeni sohbet. Kaydetmek istersen /kaydet yaz.");
            }
            "/geri" => match writes.undo() {
                Ok(Some(path)) => console.say(&format!("Geri alındı: {}", printable(&path))),
                Ok(None) => console.say("Geri alınacak bir değişiklik yok."),
                Err(error) => console.say(&error.to_string()),
            },
            "/kaydet" => match open_history(&settings)
                .and_then(|store| Ok((store, SessionId::generate()?)))
            {
                Ok((store, session)) => {
                    saved = Some(Saved { store, session });
                    match store_history(&saved, agent.history()) {
                        Ok(()) => console
                            .say("Bu sohbet artık şifreli olarak bu bilgisayara kaydediliyor."),
                        Err(error) => {
                            saved = None;
                            history_problem(console.as_ref(), &error);
                        }
                    }
                }
                Err(error) => history_problem(console.as_ref(), &error),
            },
            "/devam" => {
                let loaded = open_history(&settings).and_then(|store| {
                    let Some(session) = newest_session(&settings, &store)? else {
                        bail!("Kaydedilmiş bir sohbet yok.");
                    };
                    let history = store.load(&session)?;
                    Ok((store, session, history))
                });
                match loaded {
                    Ok((store, session, history)) => {
                        console.say(&format!("{} mesajlık sohbet açıldı.", history.len()));
                        agent.restore(history);
                        saved = Some(Saved { store, session });
                    }
                    Err(error) => history_problem(console.as_ref(), &error),
                }
            }
            "/sil" => {
                if delete_history(console.as_ref(), input.as_ref(), &settings).await {
                    // Saving on would bring the conversation straight back.
                    saved = None;
                }
            }
            command if command.starts_with('/') => {
                console.say("Bilinmeyen komut. /yardım yazabilirsin.");
            }
            question => {
                let stopped = Mutex::new(false);
                let observer_console = Arc::clone(&console);
                let mut observer = |event: AgentEvent<'_>| match event {
                    AgentEvent::History(history) => {
                        save(observer_console.as_ref(), &saved, history);
                    }
                    other => show_event(observer_console.as_ref(), other),
                };
                let result = tokio::select! {
                    result = agent.run(question, &mut observer) => Some(result),
                    _ = tokio::signal::ctrl_c() => {
                        *stopped.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
                        None
                    }
                };
                match result {
                    Some(Ok(())) => console.say(""),
                    Some(Err(error)) => console.say(&format!("\n{error}")),
                    None => {
                        agent.close_interrupted_calls();
                        save(console.as_ref(), &saved, agent.history());
                        console.say("\nDurduruldu.");
                    }
                }
                if let Some(remaining) = agent.model().remaining_tokens() {
                    console.say(&format!("(Bugün kalan kota: {remaining} token)"));
                }
            }
        }
    }
    console.say("Görüşmek üzere.");
    Ok(())
}

/// The folder for the program's records, per user.
fn data_dir() -> anyhow::Result<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|home| home.join(".local").join("share")))
    };
    Ok(base
        .ok_or_else(|| anyhow!("Kullanıcı veri klasörü bulunamadı."))?
        .join("evren-ajan"))
}

pub fn run_native(folder: Option<&Path>) -> anyhow::Result<()> {
    let Some(key) = KeyStore::native()?.load()? else {
        bail!("Önce giriş yapmalısın: evren-ajan login");
    };
    let client = EvrenClient::new(key).map_err(|error| anyhow!("{}", error.user_message()))?;
    let folder = match folder {
        Some(folder) => folder.to_owned(),
        None => {
            let answer = Terminal
                .ask("Ajanın çalışacağı klasörün yolunu yaz: ")
                .filter(|answer| !answer.is_empty())
                .ok_or_else(|| anyhow!("Klasör seçilmedi."))?;
            PathBuf::from(answer.trim_matches('"'))
        }
    };
    let settings = Settings {
        folder,
        data_dir: data_dir()?,
    };
    let runtime = tokio::runtime::Runtime::new().context("Program başlatılamadı.")?;
    let result = runtime.block_on(async {
        chat(
            Arc::new(Terminal),
            Arc::new(StdinLines::start()),
            client,
            settings,
        )
        .await
    });
    // The input thread may still be blocked on a read.
    runtime.shutdown_timeout(Duration::from_secs(1));
    result
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        fs,
        sync::atomic::{AtomicU32, Ordering},
    };

    use evren_client::auth::ApiKey;
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    use super::*;
    use crate::console::testing::Script;

    struct Typed(Mutex<VecDeque<String>>);

    impl Input for Typed {
        async fn line(&self) -> Option<String> {
            self.0.lock().unwrap().pop_front()
        }

        fn discard_pending(&self) {}
    }

    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let base = std::env::temp_dir().join(format!(
                "evren-chat-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&base);
            fs::create_dir_all(base.join("ws")).unwrap();
            fs::create_dir_all(base.join("data")).unwrap();
            let base = fs::canonicalize(base).unwrap();
            Self(PathBuf::from(
                base.to_string_lossy().trim_start_matches(r"\\?\"),
            ))
        }

        fn settings(&self) -> Settings {
            Settings {
                folder: self.0.join("ws"),
                data_dir: self.0.join("data"),
            }
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn stream(delta: Value, finish: &str) -> ResponseTemplate {
        let chunk = json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]});
        let end = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]});
        ResponseTemplate::new(200)
            .insert_header("x-evren-daily-remaining-tokens", "4321")
            .set_body_raw(
                format!("data: {chunk}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
                "text/event-stream",
            )
    }

    async fn gateway() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
                {"id": "metin-only"},
                {"id": "arac-modeli", "capabilities": {"tools": true}}
            ]})))
            .mount(&server)
            .await;
        let arguments = json!({"path": "not.txt", "old_text": "70", "new_text": "85"}).to_string();
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(stream(
                json!({"tool_calls": [{"index": 0, "id": "c1", "type": "function",
                    "function": {"name": "edit_file", "arguments": arguments}}]}),
                "tool_calls",
            ))
            .up_to_n_times(1)
            .with_priority(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(stream(json!({"content": "Bitti\u{1b}[2J."}), "stop"))
            .mount(&server)
            .await;
        server
    }

    async fn run(sandbox: &Sandbox, typed: &[&str]) -> (String, MockServer) {
        let server = gateway().await;
        let script = Arc::new(Script::new(&[]));
        let input = Arc::new(Typed(Mutex::new(
            typed.iter().map(|&line| line.to_owned()).collect(),
        )));
        let client = EvrenClient::for_loopback(
            &format!("{}/v1", server.uri()),
            ApiKey::new("evren_llm_test").unwrap(),
        )
        .unwrap();
        chat(Arc::clone(&script), input, client, sandbox.settings())
            .await
            .unwrap();
        (script.shown(), server)
    }

    #[tokio::test]
    async fn edits_after_approval_shows_quota_and_can_undo() {
        let sandbox = Sandbox::new();
        let file = sandbox.0.join("ws").join("not.txt");
        fs::write(&file, "Ali: 70\n").unwrap();

        let (shown, server) = run(&sandbox, &["notu 85 yap", "e"]).await;
        assert_eq!(fs::read_to_string(&file).unwrap(), "Ali: 85\n");
        assert!(shown.contains("arac-modeli") && !shown.contains("metin-only"));
        assert!(shown.contains("--- Yeni ---\n85"), "{shown}");
        assert!(shown.contains("4321"));
        assert!(!shown.contains('\u{1b}'));
        let sent = server.received_requests().await.unwrap();
        let body = String::from_utf8_lossy(&sent.last().unwrap().body).into_owned();
        assert!(body.contains("Dosya güncellendi."), "{body}");

        fs::write(&file, "Ali: 70\n").unwrap();
        let (shown, _server) = run(&sandbox, &["notu 85 yap", "e", "/geri", "/çık"]).await;
        assert!(shown.contains("Geri alındı: not.txt"), "{shown}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "Ali: 70\n");
    }

    #[tokio::test]
    async fn anything_but_yes_leaves_the_file_alone() {
        for answer in ["h", "", "tamam", "yes"] {
            let sandbox = Sandbox::new();
            let file = sandbox.0.join("ws").join("not.txt");
            fs::write(&file, "Ali: 70\n").unwrap();
            let (shown, _server) = run(&sandbox, &["notu 85 yap", answer]).await;
            assert_eq!(fs::read_to_string(&file).unwrap(), "Ali: 70\n", "{answer}");
            assert!(shown.contains("onay verilmedi"), "{shown}");
        }
    }

    #[tokio::test]
    async fn saved_conversations_are_deleted_only_after_a_clear_yes() {
        for typed in [&["/sil", "h"][..], &["/sil", ""], &["/sil"]] {
            let sandbox = Sandbox::new();
            let (shown, _server) = run(&sandbox, typed).await;
            assert!(shown.contains("Emin misin?"), "{shown}");
            assert!(shown.contains("Silinmedi."), "{shown}");
        }
    }

    #[test]
    fn a_lost_history_key_points_to_the_delete_command() {
        let script = Script::new(&[]);
        history_problem(&script, &HistoryError::KeyMissing.into());
        assert!(script.shown().contains("/sil"));
    }

    #[test]
    fn a_folder_holding_the_program_records_is_refused() {
        let sandbox = Sandbox::new();
        for folder in [sandbox.0.clone(), sandbox.0.join("data")] {
            let settings = Settings {
                folder,
                data_dir: sandbox.0.join("data"),
            };
            assert!(open_workspace(&settings).is_err());
        }
        assert!(open_workspace(&sandbox.settings()).is_ok());
    }

    #[test]
    fn long_previews_are_cut() {
        let long = "satır\n".repeat(100);
        let shown = preview("write_file", &json!({"content": long})).unwrap();
        assert!(shown.contains("devamı var"));
        assert!(shown.lines().count() < 40);
        assert_eq!(preview("read_file", &json!({"path": "a"})), None);
    }
}
