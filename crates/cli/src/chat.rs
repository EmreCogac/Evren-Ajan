//! `evren-ajan chat`: a streamed conversation with the agent in one folder.

use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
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
    audit::{AuditLog, Outcome},
};
use serde_json::Value;

use crate::console::{Console, Terminal, printable};

const PAGE_LINES: usize = 30;
const PAGE_CHARS: usize = 2000;
/// Columns of file content per preview line, so an 80 column terminal never
/// wraps one onto a line that lacks its mark.
const FOLD_COLUMNS: usize = 76;
/// What the audit log names when saved conversations are touched.
const HISTORY_TARGET: &str = "kayıtlı sohbetler";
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
    /// Needs a Tokio runtime, to hear about Ctrl+C.
    pub fn start() -> Self {
        let interrupts = Arc::new(AtomicU64::new(0));
        let heard = Arc::clone(&interrupts);
        tokio::spawn(async move {
            while tokio::signal::ctrl_c().await.is_ok() {
                heard.fetch_add(1, Ordering::SeqCst);
            }
        });
        let (sender, lines) = tokio::sync::mpsc::unbounded_channel();
        std::thread::spawn(move || {
            read_lines(
                |line| std::io::stdin().read_line(line),
                &interrupts,
                |line| sender.send(line).is_ok(),
            );
        });
        Self {
            lines: tokio::sync::Mutex::new(lines),
        }
    }
}

/// Passes on lines until the input ends. On Windows, Ctrl+C can make a read
/// return nothing, which looks like the end of the input but is not.
fn read_lines(
    mut read: impl FnMut(&mut String) -> std::io::Result<usize>,
    interrupts: &AtomicU64,
    mut send: impl FnMut(String) -> bool,
) {
    let mut line = String::new();
    loop {
        line.clear();
        let before = interrupts.load(Ordering::SeqCst);
        match read(&mut line) {
            Ok(0) => {
                // The signal may arrive just after the read returns.
                std::thread::sleep(Duration::from_millis(100));
                if interrupts.load(Ordering::SeqCst) == before {
                    break;
                }
            }
            Err(_) => break,
            Ok(_) => {
                if !send(line.trim().to_owned()) {
                    break;
                }
            }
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

/// What the next approval question is about, set when the tool starts.
#[derive(Default)]
struct Pending {
    /// Whether an existing file is replaced, for the question itself.
    note: Option<&'static str>,
    text: String,
}

/// Asks in the terminal before anything is changed.
struct Ask<C, I> {
    console: Arc<C>,
    input: Arc<I>,
    pending: Arc<Mutex<Pending>>,
}

impl<C: Console, I: Input> Ask<C, I> {
    async fn answer(&self, prompt: &str) -> Option<String> {
        self.input.discard_pending();
        self.console.show(prompt);
        self.input.line().await
    }

    /// Shows all of `text`, a page at a time, and waits for Enter even after
    /// the last one. That Enter also takes whatever was half typed before the
    /// question appeared, so it cannot end up as a yes. `None` when the input
    /// ended, `false` when the user gave up.
    async fn read_through(&self, text: &str) -> Option<bool> {
        let mut pages = pages(text).into_iter();
        let mut page = pages.next();
        while let Some(shown) = page {
            self.console.show(&shown);
            if !shown.is_empty() && !shown.ends_with('\n') {
                self.console.show("\n");
            }
            let rest = pages.as_slice().concat();
            if rest.is_empty() {
                break;
            }
            let prompt = format!(
                "… {} satır ({} karakter) daha var. Devam: Enter · tamamı: t · vazgeç: h: ",
                rest.lines().count(),
                rest.chars().count()
            );
            loop {
                match self.answer(&prompt).await?.as_str() {
                    "" => break,
                    "h" | "H" => return Some(false),
                    "t" | "T" => {
                        self.console.say(&rest);
                        pages.by_ref().for_each(drop);
                        break;
                    }
                    _ => {}
                }
            }
            page = pages.next();
        }
        let answer = self
            .answer("Onay sorusuna geçmek için Enter'a bas (vazgeçmek için h): ")
            .await?;
        Some(!matches!(answer.as_str(), "h" | "H"))
    }
}

impl<C: Console, I: Input> Approver for Ask<C, I> {
    async fn request_approval(
        &self,
        request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        let pending = std::mem::take(&mut *lock(&self.pending));
        let mut text = pending.text;
        if let Some(details) = request.details {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&folded(details));
        }
        match self.read_through(&text).await {
            None => return Ok(None),
            Some(false) => return Ok(Some(UserDecision::Denied)),
            Some(true) => {}
        }
        let question = format!(
            "Onaylıyor musun? {} → {}{} [e/h]: ",
            action_name(request.tool),
            printable(request.target),
            pending.note.unwrap_or_default()
        );
        Ok(self.answer(&question).await.map(|answer| {
            if is_yes(&answer) {
                UserDecision::Approved
            } else {
                UserDecision::Denied
            }
        }))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Splits `text` into screenfuls at line ends. Joined together they are
/// `text` again.
fn pages(text: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut page = String::new();
    let (mut lines, mut chars) = (0, 0);
    for line in text.split_inclusive('\n') {
        let length = line.chars().count();
        if lines > 0 && (lines == PAGE_LINES || chars + length > PAGE_CHARS) {
            pages.push(std::mem::take(&mut page));
            (lines, chars) = (0, 0);
        }
        page.push_str(line);
        chars += length;
        lines += 1;
    }
    pages.push(page);
    pages
}

/// Marks every line of file content, so that nothing in it can pass for a line
/// of this program. `│` starts a line of the text, `┆` continues a long one.
fn quoted(text: &str) -> String {
    let text = printable(text);
    let mut shown = String::with_capacity(text.len() + 8);
    for line in text.split('\n') {
        shown.push_str("\n│ ");
        let mut columns = 0;
        for c in line.chars() {
            let width = columns_of(c);
            if columns + width > FOLD_COLUMNS {
                shown.push_str("\n┆ ");
                columns = 0;
            }
            shown.push(c);
            columns += width;
        }
    }
    shown
}

/// A tool's description of its own change. Tools mark their quoted lines
/// themselves; a line that would not fit the terminal is continued with `┆`,
/// so that it cannot wrap into something that looks like a line of its own.
fn folded(text: &str) -> String {
    // Room for the mark a quoted line already carries.
    const WIDTH: usize = FOLD_COLUMNS + 4;
    let text = printable(text);
    let mut shown = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            shown.push('\n');
        }
        let mut columns = 0;
        for c in line.chars() {
            let width = columns_of(c);
            if columns + width > WIDTH {
                shown.push_str("\n┆ ");
                columns = 2;
            }
            shown.push(c);
            columns += width;
        }
    }
    shown
}

/// Tabs and East Asian or emoji characters take more room.
fn columns_of(c: char) -> usize {
    match c {
        '\t' => 8,
        '\u{1100}'.. => 2,
        _ => 1,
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

/// Everything a write is about to put in the file, shown before the question.
fn preview(writes: &WriteContext, tool: &str, arguments: &Value) -> Pending {
    let text = |name: &str| arguments.get(name).and_then(Value::as_str).map(quoted);
    let body = match tool {
        "write_file" => text("content").map(|content| format!("--- Yazılacak içerik ---{content}")),
        "edit_file" => text("old_text")
            .zip(text("new_text"))
            .map(|(old, new)| format!("--- Eski ---{old}\n--- Yeni ---{new}")),
        _ => None,
    };
    let Some(body) = body else {
        return Pending::default();
    };
    let (note, size) = match writes.size_change(tool, arguments) {
        Some((Some(old), new)) => (
            Some(" (var olan dosyanın üzerine yazılacak)"),
            format!("Var olan dosyanın üzerine yazılacak: {old} bayt → {new} bayt.\n"),
        ),
        Some((None, new)) => (
            Some(" (yeni dosya)"),
            format!("Yeni dosya oluşturulacak: {new} bayt.\n"),
        ),
        None => (Some(" (dosyanın şu anki durumu okunamadı)"), String::new()),
    };
    Pending {
        note,
        text: format!("{size}{body}"),
    }
}

fn show_event(console: &impl Console, event: AgentEvent<'_>) {
    match event {
        AgentEvent::Text(text) => console.show(&printable(text)),
        AgentEvent::ToolStarted { name, target, .. } => {
            let target = printable(target).replace('\n', "<U+000A>");
            console.say(&format!("\n[{}: {target}]", action_name(name)));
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
async fn delete_history(
    console: &impl Console,
    input: &impl Input,
    settings: &Settings,
    audit: &AuditLog,
) -> bool {
    if let Err(error) = audit.record("delete_history", HISTORY_TARGET, Outcome::Requested) {
        console.say(&error.to_string());
        return false;
    }
    let outcome = |outcome| {
        let _ = audit.record("delete_history", HISTORY_TARGET, outcome);
    };
    console.say("Kayıtlı bütün sohbetler kalıcı olarak silinecek.");
    // As before an approval: this Enter takes anything half typed.
    input.discard_pending();
    console.show("Onay sorusuna geçmek için Enter'a bas (vazgeçmek için h): ");
    let go_on = input
        .line()
        .await
        .is_some_and(|answer| !matches!(answer.as_str(), "h" | "H"));
    let confirmed = go_on && {
        input.discard_pending();
        console.show("Emin misin? [e/h]: ");
        input.line().await.is_some_and(|answer| is_yes(&answer))
    };
    if !confirmed {
        outcome(Outcome::Denied);
        console.say("Silinmedi.");
        return false;
    }
    match open_history(settings).and_then(|store| Ok(store.reset()?)) {
        Ok(()) => {
            outcome(Outcome::Done);
            console.say("Kayıtlı sohbetler silindi.");
            true
        }
        Err(error) => {
            outcome(Outcome::Failed);
            console.say(&error.to_string());
            false
        }
    }
}

/// Runs something that starts saving the conversation, only once it is on
/// record.
fn audited<T>(audit: &AuditLog, action: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T> {
    audit.record("start_history", HISTORY_TARGET, Outcome::Requested)?;
    let result = action();
    let outcome = if result.is_ok() {
        Outcome::Done
    } else {
        Outcome::Failed
    };
    let _ = audit.record("start_history", HISTORY_TARGET, outcome);
    result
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

    let audit = Arc::new(AuditLog::open(&settings.data_dir.join("audit.jsonl"))?);
    let files = FileContext::new(workspace, Arc::clone(&audit));
    let writes = WriteContext::new(files.clone());
    let mut registry = ToolRegistry::new();
    registry.register(Box::new(ListFiles(files.clone())))?;
    registry.register(Box::new(ReadFile(files.clone())))?;
    registry.register(Box::new(WriteFile(writes.clone())))?;
    registry.register(Box::new(EditFile(writes.clone())))?;

    let pending = Arc::new(Mutex::new(Pending::default()));
    let approver = Ask {
        console: Arc::clone(&console),
        input: Arc::clone(&input),
        pending: Arc::clone(&pending),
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
            "/kaydet" => {
                let started = audited(&audit, || {
                    let store = open_history(&settings)?;
                    let session = SessionId::generate()?;
                    let started = Some(Saved { store, session });
                    store_history(&started, agent.history())?;
                    Ok(started)
                });
                match started {
                    Ok(started) => {
                        saved = started;
                        console.say("Bu sohbet artık şifreli olarak bu bilgisayara kaydediliyor.");
                    }
                    Err(error) => {
                        saved = None;
                        history_problem(console.as_ref(), &error);
                    }
                }
            }
            "/devam" => {
                let loaded = audited(&audit, || {
                    let store = open_history(&settings)?;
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
                if delete_history(console.as_ref(), input.as_ref(), &settings, &audit).await {
                    // Saving on would bring the conversation straight back.
                    saved = None;
                }
            }
            command if command.starts_with('/') => {
                console.say("Bilinmeyen komut. /yardım yazabilirsin.");
            }
            question => {
                let observer_console = Arc::clone(&console);
                let mut observer = |event: AgentEvent<'_>| match event {
                    AgentEvent::History(history) => {
                        save(observer_console.as_ref(), &saved, history);
                    }
                    other => {
                        if let AgentEvent::ToolStarted {
                            name, arguments, ..
                        } = &other
                        {
                            *lock(&pending) = preview(&writes, name, arguments);
                        }
                        show_event(observer_console.as_ref(), other);
                    }
                };
                let result = tokio::select! {
                    result = agent.run(question, &mut observer) => Some(result),
                    _ = tokio::signal::ctrl_c() => None,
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
pub(crate) fn data_dir() -> anyhow::Result<PathBuf> {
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
    use std::{collections::VecDeque, fs, sync::atomic::AtomicU32};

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

        let (shown, server) = run(&sandbox, &["notu 85 yap", "", "e"]).await;
        assert_eq!(fs::read_to_string(&file).unwrap(), "Ali: 85\n");
        assert!(shown.contains("arac-modeli") && !shown.contains("metin-only"));
        assert!(shown.contains("--- Yeni ---\n│ 85"), "{shown}");
        assert!(shown.contains("4321"));
        assert!(!shown.contains('\u{1b}'));
        let sent = server.received_requests().await.unwrap();
        let body = String::from_utf8_lossy(&sent.last().unwrap().body).into_owned();
        assert!(body.contains("Dosya güncellendi."), "{body}");

        fs::write(&file, "Ali: 70\n").unwrap();
        let (shown, _server) = run(&sandbox, &["notu 85 yap", "", "e", "/geri", "/çık"]).await;
        assert!(shown.contains("Geri alındı: not.txt"), "{shown}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "Ali: 70\n");
    }

    #[tokio::test]
    async fn anything_but_yes_leaves_the_file_alone() {
        for answer in ["h", "", "tamam", "yes"] {
            let sandbox = Sandbox::new();
            let file = sandbox.0.join("ws").join("not.txt");
            fs::write(&file, "Ali: 70\n").unwrap();
            let (shown, _server) = run(&sandbox, &["notu 85 yap", "", answer]).await;
            assert_eq!(fs::read_to_string(&file).unwrap(), "Ali: 70\n", "{answer}");
            assert!(shown.contains("onay verilmedi"), "{shown}");
        }
    }

    #[tokio::test]
    async fn saved_conversations_are_deleted_only_after_a_clear_yes() {
        for typed in [
            &["/sil", "h"][..],
            &["/sil", "", "h"],
            &["/sil", "", ""],
            &["/sil", "e"],
            &["/sil"],
        ] {
            let sandbox = Sandbox::new();
            let (shown, _server) = run(&sandbox, typed).await;
            assert!(shown.contains("kalıcı olarak silinecek"), "{shown}");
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

    fn audit_lines(sandbox: &Sandbox) -> Vec<String> {
        fs::read_to_string(sandbox.0.join("data").join("audit.jsonl"))
            .unwrap()
            .lines()
            .map(|line| {
                let entry: Value = serde_json::from_str(line).unwrap();
                format!(
                    "{} {} {}",
                    entry["tool"].as_str().unwrap(),
                    entry["target"].as_str().unwrap(),
                    entry["outcome"].as_str().unwrap()
                )
            })
            .collect()
    }

    #[test]
    fn pages_hold_all_of_the_text() {
        let text = quoted(&format!("{}{}", "satır\n".repeat(100), "a".repeat(5000)));
        let shown = pages(&text);
        assert!(shown.len() > 3);
        assert_eq!(shown.concat(), text);
        assert!(shown.iter().all(|page| {
            page.lines().count() <= PAGE_LINES && page.chars().count() <= PAGE_CHARS
        }));
    }

    async fn ask(text: &str, typed: &[&str]) -> (Option<UserDecision>, String) {
        let console = Arc::new(Script::new(&[]));
        let approver = Ask {
            console: Arc::clone(&console),
            input: Arc::new(Typed(Mutex::new(
                typed.iter().map(|&line| line.to_owned()).collect(),
            ))),
            pending: Arc::new(Mutex::new(Pending {
                note: None,
                text: text.to_owned(),
            })),
        };
        let decision = approver
            .request_approval(ApprovalRequest {
                level: evren_policy::approval::ApprovalLevel::Write,
                tool: "write_file",
                target: "a.txt",
                details: None,
            })
            .await
            .unwrap();
        (decision, console.shown())
    }

    #[tokio::test]
    async fn no_question_comes_before_the_whole_text_was_offered() {
        let text = format!("{}SON-SATIR", "satır\n".repeat(70));
        // A yes typed early does not skip the pages.
        let (decision, shown) = ask(&text, &["e"]).await;
        assert_eq!(decision, None);
        assert!(!shown.contains("Onaylıyor musun?"), "{shown}");
        assert!(shown.contains("41 satır"), "{shown}");

        for typed in [&["", "", "", "e"][..], &["t", "", "e"]] {
            let (decision, shown) = ask(&text, typed).await;
            assert_eq!(decision, Some(UserDecision::Approved), "{typed:?}");
            let question = shown.find("Onaylıyor musun?").unwrap();
            assert!(shown.find("SON-SATIR").unwrap() < question);
        }
        assert_eq!(ask(&text, &["h"]).await.0, Some(UserDecision::Denied));
    }

    #[tokio::test]
    async fn a_tools_own_description_is_shown_whole_before_the_question() {
        let long = format!("│ {}", "a".repeat(76));
        let details = format!(
            "--- Eski ---\n{}{}Onaylıyor musun? [e/h]: \nSON-SATIR",
            format!("{long}\n").repeat(120),
            " ".repeat(300)
        );
        let console = Arc::new(Script::new(&[]));
        let approver = Ask {
            console: Arc::clone(&console),
            input: Arc::new(Typed(Mutex::new(["t", "", "e"].map(str::to_owned).into()))),
            pending: Arc::default(),
        };
        let decision = approver
            .request_approval(ApprovalRequest {
                level: evren_policy::approval::ApprovalLevel::Write,
                tool: "replace_memory",
                target: "hafıza kaydı",
                details: Some(&details),
            })
            .await
            .unwrap();
        assert_eq!(decision, Some(UserDecision::Approved));
        let shown = console.shown();
        let question = shown.rfind("Onaylıyor musun?").unwrap();
        assert!(shown.find("SON-SATIR").unwrap() < question);
        assert_eq!(shown.matches(&long).count(), 120);
        // The padded line cannot wrap into one that looks like the question.
        assert!(
            folded(&details).lines().all(|line| {
                line.chars().count() <= FOLD_COLUMNS + 4 || line.starts_with("│ ")
            })
        );
    }

    #[test]
    fn content_cannot_pass_for_a_line_of_the_program() {
        let forged = format!(
            "x\nYeni dosya oluşturulacak: 1 bayt.\r\n--- Yeni ---\r{}Onaylıyor musun? [e/h]: ",
            " ".repeat(200)
        );
        let shown = quoted(&forged);
        for line in shown.lines().skip(1) {
            assert!(line.starts_with("│ ") || line.starts_with("┆ "), "{line:?}");
            assert!(line.chars().count() <= FOLD_COLUMNS + 2, "{line:?}");
        }
        assert!(!shown.contains('\r'));
        let unfolded = shown.replace("\n┆ ", "").replace("\n│ ", "\n");
        assert_eq!(unfolded, format!("\n{}", printable(&forged)));
    }

    #[tokio::test]
    async fn queued_lines_are_dropped_before_a_question() {
        let (sender, lines) = tokio::sync::mpsc::unbounded_channel();
        let input = StdinLines {
            lines: tokio::sync::Mutex::new(lines),
        };
        sender.send("e".to_owned()).unwrap();
        input.discard_pending();
        sender.send("h".to_owned()).unwrap();
        assert_eq!(input.line().await.as_deref(), Some("h"));
    }

    #[tokio::test]
    async fn text_half_typed_before_the_question_is_not_a_yes() {
        // "e" was typed while the model answered; Enter now completes it.
        let (decision, _) = ask("x", &["e", ""]).await;
        assert_eq!(decision, Some(UserDecision::Denied));
    }

    #[tokio::test]
    async fn the_question_says_whether_a_file_is_replaced() {
        let sandbox = Sandbox::new();
        let file = sandbox.0.join("ws").join("not.txt");
        fs::write(&file, "Ali: 70\n").unwrap();
        let (shown, _server) = run(&sandbox, &["notu 85 yap", "", "h"]).await;
        assert!(
            shown.contains("üzerine yazılacak: 8 bayt → 8 bayt"),
            "{shown}"
        );
        assert!(
            shown.contains("not.txt (var olan dosyanın üzerine"),
            "{shown}"
        );

        let audit = AuditLog::open(&sandbox.0.join("data").join("audit.jsonl")).unwrap();
        let workspace = open_workspace(&sandbox.settings()).unwrap();
        let writes = WriteContext::new(FileContext::new(workspace, Arc::new(audit)));
        let pending = preview(
            &writes,
            "write_file",
            &json!({"path": "y.txt", "content": "ab"}),
        );
        assert!(
            pending
                .text
                .starts_with("Yeni dosya oluşturulacak: 2 bayt.")
        );
    }

    #[tokio::test]
    async fn denied_undone_and_history_actions_are_on_record() {
        let sandbox = Sandbox::new();
        let file = sandbox.0.join("ws").join("not.txt");
        fs::write(&file, "Ali: 70\n").unwrap();
        run(&sandbox, &["notu 85 yap", "", "h"]).await;
        run(&sandbox, &["notu 85 yap", "", "e", "/geri", "/sil", "h"]).await;
        // "e" typed ahead of the question is not a yes.
        run(&sandbox, &["/sil", "e", ""]).await;
        assert_eq!(
            audit_lines(&sandbox),
            [
                "edit_file not.txt requested",
                "edit_file not.txt denied",
                "edit_file not.txt requested",
                "edit_file not.txt done",
                "undo not.txt requested",
                "undo not.txt done",
                "delete_history kayıtlı sohbetler requested",
                "delete_history kayıtlı sohbetler denied",
                "delete_history kayıtlı sohbetler requested",
                "delete_history kayıtlı sohbetler denied",
            ]
        );
    }

    #[tokio::test]
    async fn unaccepted_terms_point_to_login_and_are_never_accepted() {
        let sandbox = Sandbox::new();
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
                {"id": "m", "capabilities": {"tools": true}}
            ]})))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(
                ResponseTemplate::new(403)
                    .set_body_json(json!({"error": {"code": "terms_not_accepted"}})),
            )
            .mount(&server)
            .await;
        let script = Arc::new(Script::new(&[]));
        let input = Arc::new(Typed(Mutex::new(["merhaba".to_owned()].into())));
        let client = EvrenClient::for_loopback(
            &format!("{}/v1", server.uri()),
            ApiKey::new("evren_llm_test").unwrap(),
        )
        .unwrap();
        chat(Arc::clone(&script), input, client, sandbox.settings())
            .await
            .unwrap();
        assert!(
            script.shown().contains("evren-ajan login"),
            "{}",
            script.shown()
        );
        let sent = server.received_requests().await.unwrap();
        assert!(!sent.iter().any(|r| r.url.path() == "/v1/terms/accept"));
    }

    #[test]
    fn a_read_emptied_by_ctrl_c_does_not_end_the_input() {
        let interrupts = AtomicU64::new(0);
        let mut call = 0;
        let mut lines = Vec::new();
        read_lines(
            |line| {
                call += 1;
                match call {
                    1 => {
                        interrupts.fetch_add(1, Ordering::SeqCst);
                        Ok(0)
                    }
                    2 => {
                        line.push_str("devam\n");
                        Ok(6)
                    }
                    _ => Ok(0),
                }
            },
            &interrupts,
            |line| {
                lines.push(line);
                true
            },
        );
        assert_eq!(lines, ["devam"]);
        assert_eq!(call, 3);
    }
}
