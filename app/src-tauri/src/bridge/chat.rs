//! The conversation: one [`AgentSession`], at most one run at a time, and the
//! questions a run asks. Approvals are held here: the page can only answer a
//! question this side asked, once, and everything else means no.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use evren_client::chat::ChatError;
use evren_client::error::EvrenError;
use evren_client::models::Model;
use evren_core::agent::{AgentError, AgentEvent};
use evren_core::history::{HistoryError, HistoryStore, SessionId};
use evren_core::masked::HiddenWords;
use evren_core::message::Message;
use evren_core::session::{self, AgentSession, SessionConfig, SessionError, tool_title};
use evren_core::tool::ToolError;
use evren_core::tools::screen;
use evren_policy::approval::{
    ApprovalLevel, ApprovalRequest, ApprovalUnavailable, Approver, UserDecision,
};
use evren_policy::audit::Outcome;
#[cfg(feature = "open-providers")]
use evren_policy::provider::ProviderSettings;
use evren_policy::settings::UserSettings;
use serde::Serialize;
use tokio::sync::{MutexGuard, oneshot, watch};
use zeroize::Zeroizing;

use super::folder::path_error;
use super::host::LazyVault;
use super::model;
use super::{Bridge, CommandError, blocking, lock};

/// Longer than anyone types; a longer text belongs in a file.
const MAX_TEXT_BYTES: usize = 100_000;

/// Set on the steps of a screen tool, for the indicator.
#[derive(Clone, Serialize)]
pub struct ScreenUse {
    /// "read" or "act".
    pub kind: &'static str,
    /// `None` while the open windows are listed.
    pub program: Option<String>,
}

fn screen_use(tool: &str, target: &str) -> Option<ScreenUse> {
    let (kind, program) = if tool == screen::NAME {
        (
            "read",
            (target != screen::LIST_TARGET).then(|| target.to_owned()),
        )
    } else if tool == screen::act::NAME {
        // "program.exe: kind of action"; a file name holds no colon.
        ("act", target.split(':').next().map(str::to_owned))
    } else {
        return None;
    };
    Some(ScreenUse { kind, program })
}

#[derive(Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ChatEvent {
    Reasoning {
        text: String,
    },
    Text {
        text: String,
    },
    Tool {
        id: u64,
        title: String,
        target: String,
        state: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        screen: Option<ScreenUse>,
    },
    Approval {
        id: u64,
        title: String,
        target: String,
        level: &'static str,
        details: Option<String>,
    },
    Quota {
        remaining_tokens: u64,
    },
    Notice {
        text: String,
    },
    /// The saved model cannot be used any more; the choice is automatic again.
    ModelReset {
        text: String,
    },
}

/// Where the messages of one run go. `false` means nobody is listening.
pub type Sink = Arc<dyn Fn(ChatEvent) -> bool + Send + Sync>;

#[derive(Serialize)]
pub struct ChatEnd {
    pub ended: &'static str,
}

const DONE: ChatEnd = ChatEnd { ended: "done" };
const STOPPED: ChatEnd = ChatEnd { ended: "stopped" };

#[derive(Serialize)]
pub struct ChatLine {
    pub role: &'static str,
    pub text: String,
}

#[derive(Serialize)]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    pub folder: Option<String>,
    /// Milliseconds since 1970.
    pub updated: u64,
}

#[derive(Default, Serialize)]
pub struct Chats {
    /// Newest first.
    pub chats: Vec<ChatSummary>,
    /// The open conversation, if it is saved.
    pub current: Option<String>,
    pub unreadable: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenedChat {
    pub turns: Vec<ChatLine>,
    pub other_folder: Option<String>,
    pub old_format: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletedChat {
    pub was_current: bool,
}

/// The id comes from the page: checked before it can name a file.
fn chat_id(id: String) -> Result<SessionId, CommandError> {
    SessionId::new(id).map_err(|_| session_error(SessionError::NoSavedChat))
}

#[derive(Serialize)]
pub struct Target {
    pub target: String,
}

#[derive(Serialize)]
pub struct HideList {
    pub entries: Vec<String>,
    pub active: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HideAdded {
    pub not_hidden_alone: Vec<String>,
}

struct Run {
    serial: u64,
    stop: watch::Sender<bool>,
    sink: Sink,
    /// The id of the tool step under way; its question carries the same one.
    step: u64,
    /// A screen tool is between its start and its end.
    on_screen: bool,
    waiting: HashMap<u64, oneshot::Sender<bool>>,
}

impl Run {
    fn stopped(&self) -> bool {
        *self.stop.borrow()
    }
}

#[derive(Default)]
struct GateState {
    run: Option<Run>,
    /// Never reused, so a late answer cannot meet another question.
    ids: u64,
    serials: u64,
    /// The run that holds the session and so is the only one that may ask.
    active: u64,
}

/// The current run, shared by the commands and the agent's approver.
#[derive(Clone, Default)]
pub(super) struct Gate(Arc<Mutex<GateState>>);

/// Ends its run when the command that began it returns or is dropped.
struct RunGuard {
    gate: Gate,
    serial: u64,
}

impl RunGuard {
    fn activate(&self) {
        lock(&self.gate.0).active = self.serial;
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        let mut state = lock(&self.gate.0);
        if state
            .run
            .as_ref()
            .is_some_and(|run| run.serial == self.serial)
        {
            state.run = None;
        }
    }
}

fn busy_chat() -> CommandError {
    CommandError::new(
        "busy_chat",
        "Ajan şu anda bir işle uğraşıyor. Bitmesini bekle veya Durdur'a bas.",
    )
}

impl Gate {
    fn begin(&self, sink: Sink) -> Result<(RunGuard, watch::Receiver<bool>), CommandError> {
        let mut state = lock(&self.0);
        if state.run.as_ref().is_some_and(|run| !run.stopped()) {
            return Err(busy_chat());
        }
        state.serials += 1;
        let serial = state.serials;
        let (stop, stopped) = watch::channel(false);
        state.run = Some(Run {
            serial,
            stop,
            sink,
            step: 0,
            on_screen: false,
            waiting: HashMap::new(),
        });
        let guard = RunGuard {
            gate: self.clone(),
            serial,
        };
        Ok((guard, stopped))
    }

    pub(super) fn busy(&self) -> bool {
        lock(&self.0).run.as_ref().is_some_and(|run| !run.stopped())
    }

    /// Runs `change` only if no run is under way, and none can begin meanwhile.
    pub(super) fn while_idle<T>(&self, change: impl FnOnce() -> T) -> Result<T, CommandError> {
        let state = lock(&self.0);
        if state.run.as_ref().is_some_and(|run| !run.stopped()) {
            return Err(busy_chat());
        }
        Ok(change())
    }

    /// Ends the current run: every open question is answered with no.
    pub(super) fn stop(&self) {
        if let Some(run) = &mut lock(&self.0).run {
            run.stop.send_replace(true);
            run.waiting.clear();
        }
    }

    fn set_on_screen(&self, serial: u64, on: bool) {
        if let Some(run) = lock(&self.0).run.as_mut().filter(|r| r.serial == serial) {
            run.on_screen = on;
        }
    }

    /// Ends the current run if it is using the screen right now.
    pub(super) fn stop_if_on_screen(&self) {
        let on = lock(&self.0).run.as_ref().is_some_and(|run| run.on_screen);
        if on {
            self.stop();
        }
    }

    fn answer(&self, id: u64, allow: bool) -> Result<(), CommandError> {
        let waiting = lock(&self.0)
            .run
            .as_mut()
            .and_then(|run| run.waiting.remove(&id));
        waiting
            .and_then(|answer| answer.send(allow).ok())
            .ok_or_else(|| CommandError::new("not_found", "Bu onay sorusu artık geçerli değil."))
    }

    fn next_step(&self, serial: u64) -> u64 {
        let mut state = lock(&self.0);
        state.ids += 1;
        let id = state.ids;
        if let Some(run) = state.run.as_mut().filter(|run| run.serial == serial) {
            run.step = id;
        }
        id
    }

    fn emit(&self, serial: u64, event: ChatEvent) {
        let sink = lock(&self.0)
            .run
            .as_ref()
            .filter(|run| run.serial == serial && !run.stopped())
            .map(|run| Arc::clone(&run.sink));
        // Sent outside the lock.
        if sink.is_some_and(|sink| !sink(event)) {
            self.stop();
        }
    }
}

impl Approver for Gate {
    async fn request_approval(
        &self,
        request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        let (answer, sink, serial, id) = {
            let mut state = lock(&self.0);
            let active = state.active;
            let Some(run) = state
                .run
                .as_mut()
                .filter(|run| run.serial == active && !run.stopped())
            else {
                return Ok(Some(UserDecision::Denied));
            };
            let (sender, answer) = oneshot::channel();
            run.waiting.insert(run.step, sender);
            (answer, Arc::clone(&run.sink), run.serial, run.step)
        };
        let asked = sink(ChatEvent::Approval {
            id,
            title: tool_title(request.tool).to_owned(),
            target: request.target.to_owned(),
            level: match request.level {
                ApprovalLevel::Read | ApprovalLevel::Write => "write",
                ApprovalLevel::Delete => "delete",
                ApprovalLevel::Command => "command",
            },
            details: request.details.map(str::to_owned),
        });
        if !asked {
            self.stop();
            return Ok(Some(UserDecision::Denied));
        }
        let Ok(allow) = answer.await else {
            return Ok(None);
        };
        // A yes that a stop overtook is no longer a yes.
        let current = lock(&self.0)
            .run
            .as_ref()
            .is_some_and(|run| run.serial == serial && !run.stopped());
        Ok(Some(if allow && current {
            UserDecision::Approved
        } else {
            UserDecision::Denied
        }))
    }
}

type Session = AgentSession<Gate>;

#[derive(Default)]
pub(super) struct Slot {
    session: Option<Session>,
    /// [`Chat::epoch`] when the session was made.
    epoch: u64,
    /// What `chat_stop` still has to tell the user.
    stop_notice: Option<String>,
    /// The provider the session is with; `None` for EVREN.
    #[cfg(feature = "open-providers")]
    provider: Option<ProviderSettings>,
    /// Who answers, to be said with the first answer.
    #[cfg(feature = "open-providers")]
    answers: Option<String>,
}

#[cfg(feature = "open-providers")]
impl Slot {
    /// The conversation is over; the next one is made anew.
    pub(super) fn end(&mut self) {
        self.session = None;
        self.provider = None;
    }

    /// Ends the conversation only if it is with another provider.
    pub(super) fn end_provider(&mut self) {
        if self.provider.is_some() {
            self.end();
        }
    }
}

#[derive(Default)]
pub(super) struct Chat {
    pub(super) gate: Gate,
    slot: tokio::sync::Mutex<Slot>,
    hidden: HiddenWords,
    /// The tool-capable models EVREN listed last.
    pub(super) known: Mutex<Vec<Model>>,
    /// A new session found the saved model gone; the next message says so.
    pub(super) model_gone: AtomicBool,
    /// A model found gone while going back to automatic could not be saved.
    pub(super) gone: Mutex<Option<String>>,
    /// Raised when the folder or the key changes: an older session is dropped.
    epoch: AtomicU64,
    /// The page was loaded again, so the next use starts an empty conversation.
    fresh: AtomicBool,
    /// Whether masking and memory wait for the next conversation.
    pending: Mutex<(bool, bool)>,
}

impl Chat {
    pub(super) fn new_folder(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        *lock(&self.pending) = (false, false);
    }

    pub(super) fn pending(&self) -> (bool, bool) {
        *lock(&self.pending)
    }

    /// Drops a session made for another folder or key.
    fn current(&self, slot: &mut Slot) {
        if slot.epoch != self.epoch.load(Ordering::SeqCst) {
            slot.session = None;
        }
    }
}

async fn halted(stop: &mut watch::Receiver<bool>) {
    // An error means the run is gone, which also ends the work.
    let _ = stop.wait_for(|stopped| *stopped).await;
}

pub(super) fn refused(message: impl Into<String>) -> CommandError {
    CommandError::new("refused", message)
}

fn no_folder() -> CommandError {
    CommandError::new("no_folder", "Önce çalışılacak bir klasör seç.")
}

fn save_failed(error: HistoryError) -> String {
    format!("Sohbet kaydedilemedi: {error}")
}

pub(super) fn session_error(error: SessionError) -> CommandError {
    match error {
        SessionError::Policy(problem) => EvrenError::Policy(problem).into(),
        SessionError::Folder(problem) => path_error(problem),
        SessionError::NoSavedChat | SessionError::History(HistoryError::SessionNotFound) => {
            CommandError::new("not_found", error.to_string())
        }
        SessionError::Locked(explanation) => CommandError::new("locked", explanation),
        SessionError::History(HistoryError::KeyStore(problem)) => problem.into(),
        other => refused(other.to_string()),
    }
}

/// Decides by the kind of failure, never by its words.
fn run_error(error: &AgentError, failure: Option<ChatError>) -> CommandError {
    match failure {
        // Sending it again could run a tool twice, so it must not look retryable.
        Some(ChatError::Api(EvrenError::ExecutionUnknown)) => refused(error.to_string()),
        Some(ChatError::Api(problem)) => problem.into(),
        Some(ChatError::Interrupted | ChatError::TimedOut) => EvrenError::Connection.into(),
        _ => refused(error.to_string()),
    }
}

/// What a saved conversation showed: the questions and the answers.
fn lines(history: &[Message]) -> Vec<ChatLine> {
    let mut lines: Vec<ChatLine> = Vec::new();
    for message in history {
        let (role, text) = match message {
            Message::User { content } => ("user", content),
            Message::Assistant {
                content: Some(content),
                ..
            } if !content.is_empty() => ("assistant", content),
            _ => continue,
        };
        match lines.last_mut() {
            Some(last) if role == "assistant" && last.role == role => {
                last.text.push_str("\n\n");
                last.text.push_str(text);
            }
            _ => lines.push(ChatLine {
                role,
                text: text.clone(),
            }),
        }
    }
    lines
}

impl Bridge {
    pub async fn chat_send(
        &self,
        text: Zeroizing<String>,
        sink: Sink,
    ) -> Result<ChatEnd, CommandError> {
        if text.trim().is_empty() {
            return Err(refused("Önce bir mesaj yaz."));
        }
        if text.len() > MAX_TEXT_BYTES {
            return Err(refused(
                "Mesaj çok uzun. Daha kısa yaz ya da metni klasöre dosya olarak koy.",
            ));
        }
        if self.folder().is_none() {
            return Err(no_folder());
        }
        let (run, mut stop) = self.chat.gate.begin(Arc::clone(&sink))?;
        // A stopped run may still be letting go of the session.
        let mut slot = tokio::select! {
            biased;
            () = halted(&mut stop) => return Ok(STOPPED),
            slot = self.chat.slot.lock() => slot,
        };
        run.activate();
        // Connecting can take long, so it can be stopped.
        tokio::select! {
            biased;
            () = halted(&mut stop) => return Ok(STOPPED),
            ready = self.open_session(&mut slot) => ready?,
        }
        if self.chat.model_gone.swap(false, Ordering::SeqCst) {
            sink(ChatEvent::ModelReset {
                text: model::GONE.into(),
            });
        }
        #[cfg(feature = "open-providers")]
        if let Some(text) = slot.answers.take() {
            sink(ChatEvent::Notice { text });
        }
        let session = self.prepare(&mut slot).await?;
        for text in session.take_notices() {
            sink(ChatEvent::Notice { text });
        }

        let gate = self.chat.gate.clone();
        let serial = run.serial;
        let (mut id, mut title, mut target) = (0, String::new(), String::new());
        let mut screen = None;
        let mut observer = |event: AgentEvent<'_>| {
            let event = match event {
                AgentEvent::Text(text) => ChatEvent::Text { text: text.into() },
                AgentEvent::Reasoning(text) => ChatEvent::Reasoning { text: text.into() },
                AgentEvent::ToolStarted {
                    name, target: on, ..
                } => {
                    id = gate.next_step(serial);
                    title = tool_title(name).to_owned();
                    target = on.to_owned();
                    screen = screen_use(name, on);
                    gate.set_on_screen(serial, screen.is_some());
                    ChatEvent::Tool {
                        id,
                        title: title.clone(),
                        target: target.clone(),
                        state: "started",
                        screen: screen.clone(),
                    }
                }
                AgentEvent::ToolFinished { result, .. } => {
                    gate.set_on_screen(serial, false);
                    ChatEvent::Tool {
                        id,
                        title: title.clone(),
                        target: target.clone(),
                        state: match result {
                            Ok(()) => "done",
                            Err(ToolError::NotApproved(_)) => "denied",
                            Err(_) => "failed",
                        },
                        screen: screen.clone(),
                    }
                }
                AgentEvent::CutOff => ChatEvent::Notice {
                    text: "Cevap uzunluk sınırında yarım kaldı. \"devam et\" yazabilirsin.".into(),
                },
                AgentEvent::SaveFailed(error) => ChatEvent::Notice {
                    text: save_failed(error),
                },
                AgentEvent::History(_) => return,
            };
            gate.emit(serial, event);
        };
        let result = tokio::select! {
            biased;
            () = halted(&mut stop) => None,
            result = session.run(&text, &mut observer) => Some(result),
        };
        let Some(result) = result else {
            let problem = session.interrupted().err().map(save_failed);
            slot.stop_notice = problem;
            return Ok(STOPPED);
        };
        if let Some(remaining_tokens) = session.remaining_tokens() {
            sink(ChatEvent::Quota { remaining_tokens });
        }
        match result {
            Ok(()) => Ok(DONE),
            Err(error) => {
                let failure = session.take_model_failure();
                // Never sent again by itself; the user decides.
                if let Some(ChatError::Api(EvrenError::Unexpected { status })) = &failure
                    && !session.with_provider()
                    && self.model_refused(session.model_id(), *status).await
                {
                    return Err(CommandError::new("model_gone", model::GONE_AFTER_SEND));
                }
                Err(run_error(&error, failure))
            }
        }
    }

    /// Makes the session for the current folder, if there is none.
    async fn open_session(&self, slot: &mut Slot) -> Result<(), CommandError> {
        let epoch = self.chat.epoch.load(Ordering::SeqCst);
        self.chat.current(slot);
        #[cfg(feature = "open-providers")]
        self.same_side(slot).await?;
        if slot.session.is_some() {
            return Ok(());
        }
        let folder = self.work_root().ok_or_else(no_folder)?;
        let client = self.client().await?;
        #[cfg(feature = "open-providers")]
        let provider = self.chosen_provider().await?;
        #[cfg(feature = "open-providers")]
        let elsewhere = provider.is_some();
        #[cfg(not(feature = "open-providers"))]
        let elsewhere = false;
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let settings = self.saved_settings(data_dir.clone()).await?;
        // Another provider replaces it at once: EVREN is not asked.
        let model = if elsewhere {
            String::new()
        } else {
            self.model_for_new_session(&client, settings.model).await?
        };
        #[cfg_attr(not(feature = "open-providers"), allow(unused_mut))]
        let mut session = AgentSession::start(SessionConfig {
            policy: self.policy_now(),
            settings,
            data_dir,
            folder,
            client: Arc::new(client),
            model,
            approver: self.chat.gate.clone(),
            keys: self.session_keys(),
            hidden: self.chat.hidden.clone(),
        })
        .await
        .map_err(session_error)?;
        #[cfg(feature = "open-providers")]
        {
            slot.answers = match &provider {
                Some(chosen) => Some(self.hand_over(&mut session, chosen).await?),
                None => self
                    .policy_now()
                    .open_mode()
                    .map(|_| evren_providers::strings::ANSWERED_BY_EVREN.to_owned()),
            };
            slot.provider = provider.map(|chosen| chosen.settings);
        }
        slot.session = Some(session);
        slot.epoch = epoch;
        Ok(())
    }

    /// Ends an open conversation whose side is no longer the one a new one would
    /// take, for example because another window left Open Mode. The message is
    /// not sent anywhere then: the user is told and sends it again.
    #[cfg(feature = "open-providers")]
    async fn same_side(&self, slot: &mut Slot) -> Result<(), CommandError> {
        if slot.session.is_none() {
            return Ok(());
        }
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        self.saved_settings(data_dir).await?;
        self.follow_mode(slot);
        let now = self.chosen_provider().await?.map(|chosen| chosen.settings);
        if slot.provider != now {
            slot.end();
            return Err(refused(evren_providers::strings::SIDE_CHANGED));
        }
        Ok(())
    }

    /// Saved conversations are kept and opened with EVREN only.
    fn evren_only(session: &Session) -> Result<(), CommandError> {
        #[cfg(feature = "open-providers")]
        if session.with_provider() {
            return Err(refused(evren_providers::strings::NOT_SAVED_HERE));
        }
        #[cfg(not(feature = "open-providers"))]
        let _ = session;
        Ok(())
    }

    /// The user's choices as they are on disk now.
    pub(super) async fn saved_settings(
        &self,
        data_dir: std::path::PathBuf,
    ) -> Result<UserSettings, CommandError> {
        let settings = blocking(move || UserSettings::load(&data_dir)).await?;
        *lock(&self.choices) = settings;
        Ok(settings)
    }

    /// Brings an open session up to date before it is used.
    async fn prepare<'a>(&self, slot: &'a mut Slot) -> Result<&'a mut Session, CommandError> {
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let settings = self.saved_settings(data_dir).await?;
        let session = slot.session.as_mut().ok_or_else(no_folder)?;
        session
            .apply_settings(settings)
            .await
            .map_err(session_error)?;
        if self.chat.fresh.swap(false, Ordering::SeqCst) {
            session.new_chat().await.map_err(session_error)?;
        }
        if !session.with_provider() {
            let gone = lock(&self.chat.gone).clone();
            let model = match settings.model {
                Some(chosen) if gone.as_deref() != Some(chosen.as_str()) => {
                    Some(chosen.as_str().to_owned())
                }
                _ => self.automatic_now().await,
            };
            if let Some(model) = model {
                session.set_model(model);
            }
        }
        session.refresh_memory_notes();
        self.note_pending(session);
        Ok(session)
    }

    fn note_pending(&self, session: &Session) {
        *lock(&self.chat.pending) = (
            session.masking_active() != session.masking().enabled,
            session.memory_active() != session.memory_wanted(),
        );
    }

    /// Hands saved choices to the open conversation.
    pub(super) async fn apply_to_session(&self) -> Result<(), CommandError> {
        let mut slot = self.chat.slot.lock().await;
        self.apply_to_slot(&mut slot).await
    }

    pub(super) async fn apply_to_slot(&self, slot: &mut Slot) -> Result<(), CommandError> {
        let settings = *lock(&self.choices);
        self.chat.current(slot);
        if let Some(session) = &mut slot.session {
            session
                .apply_settings(settings)
                .await
                .map_err(session_error)?;
            self.note_pending(session);
        }
        Ok(())
    }

    /// Applies the choices unless a run holds the conversation; that run has
    /// been stopped, and the next message applies them anyway.
    pub(super) async fn apply_if_free(&self) -> Result<(), CommandError> {
        match self.chat.slot.try_lock() {
            Ok(mut slot) => self.apply_to_slot(&mut slot).await,
            Err(_) => Ok(()),
        }
    }

    /// Whether the open conversation has begun without the screen tools.
    pub(super) fn screen_tools_wait(&self) -> bool {
        let Ok(mut slot) = self.chat.slot.try_lock() else {
            return false;
        };
        self.chat.current(&mut slot);
        slot.session.as_ref().is_some_and(|session| {
            !session.history().is_empty()
                // With another provider they never come.
                && !session.with_provider()
                && !session.tool_names().iter().any(|name| name == screen::NAME)
        })
    }

    /// Gives an open conversation a client that knows of a change. Without
    /// one the conversation is dropped, as its client is out of date.
    pub(super) async fn replace_client(&self, slot: &mut Slot) {
        self.chat.current(slot);
        if slot.session.is_none() {
            return;
        }
        let client = self.client().await;
        // A provider's client holds the old proxy password too.
        #[cfg(feature = "open-providers")]
        slot.end_provider();
        let replaced = match (client, &mut slot.session) {
            (Ok(client), Some(session)) => session.set_client(Arc::new(client)).is_ok(),
            _ => false,
        };
        if !replaced {
            slot.session = None;
        }
    }

    /// Ends a conversation with another provider once the mode forbids it.
    pub(super) fn follow_mode(&self, slot: &mut Slot) {
        #[cfg(feature = "open-providers")]
        if let Some(session) = &mut slot.session
            && !session.apply_mode(self.policy_now())
        {
            slot.session = None;
        }
        #[cfg(not(feature = "open-providers"))]
        let _ = slot;
    }

    /// The session slot, for work that must not run beside a run.
    pub(super) async fn quiet(&self) -> Result<MutexGuard<'_, Slot>, CommandError> {
        if self.chat.gate.busy() {
            return Err(busy_chat());
        }
        Ok(self.chat.slot.lock().await)
    }

    /// Returns what the user still has to be told about the stopped run.
    pub async fn chat_stop(&self) -> Option<String> {
        self.chat.gate.stop();
        self.chat.slot.lock().await.stop_notice.take()
    }

    /// Whether closing now could cut off work.
    pub fn is_working(&self) -> bool {
        self.chat.gate.busy() || self.chat.slot.try_lock().is_err()
    }

    /// The page was loaded again: nobody owns the run or the conversation.
    pub fn page_reset(&self) {
        self.chat.gate.stop();
        self.chat.fresh.store(true, Ordering::SeqCst);
    }

    /// Before the key changes: the session holds a client with the old one.
    pub(super) async fn end_session(&self) {
        self.chat.epoch.fetch_add(1, Ordering::SeqCst);
        self.chat.gate.stop();
        let mut slot = self.chat.slot.lock().await;
        self.chat.current(&mut slot);
        // Another key may see other models.
        lock(&self.chat.known).clear();
        *lock(&self.chat.gone) = None;
        self.chat.model_gone.store(false, Ordering::SeqCst);
    }

    pub fn approval_answer(&self, id: u64, allow: bool) -> Result<(), CommandError> {
        self.chat.gate.answer(id, allow)
    }

    pub async fn chat_new(&self) -> Result<(), CommandError> {
        let mut slot = self.quiet().await?;
        self.chat.current(&mut slot);
        if let Some(session) = &mut slot.session {
            if session.newest_change().is_none() {
                session.keep_hidden_names();
                // A new session also picks up skills added since.
                slot.session = None;
            } else {
                session.new_chat().await.map_err(session_error)?;
            }
        }
        self.chat.fresh.store(false, Ordering::SeqCst);
        *lock(&self.chat.pending) = (false, false);
        Ok(())
    }

    /// Drops a session that has nothing to lose, so that the next one reads the
    /// skills again.
    pub(super) fn reload_if_unused(&self) {
        if let Ok(mut slot) = self.chat.slot.try_lock()
            && slot.session.as_ref().is_some_and(|session| {
                session.history().is_empty()
                    && session.newest_change().is_none()
                    && !session.is_saving()
            })
        {
            slot.session = None;
        }
    }

    fn session_keys(&self) -> session::Keys {
        session::Keys::Vault(Arc::new(LazyVault(Arc::clone(&self.host.vault))))
    }

    /// The saved conversations. Needs no folder, key or connection, and is not
    /// recorded.
    pub async fn chat_list(&self) -> Result<Chats, CommandError> {
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        self.saved_settings(data_dir.clone()).await?;
        if self.history_state().locked {
            return Ok(Chats::default());
        }
        let keys = self.session_keys();
        let list = blocking(move || session::list_chats(&data_dir, &keys))
            .await?
            .map_err(session_error)?;
        let mut current = None;
        // A reloaded page owns no conversation.
        if !self.chat.fresh.load(Ordering::SeqCst)
            && let Ok(mut slot) = self.chat.slot.try_lock()
        {
            self.chat.current(&mut slot);
            current = slot
                .session
                .as_ref()
                .and_then(|session| session.current_chat())
                .map(|id| id.as_str().to_owned());
        }
        Ok(Chats {
            chats: list
                .chats
                .into_iter()
                .map(|chat| ChatSummary {
                    id: chat.id.as_str().to_owned(),
                    title: chat.title,
                    folder: chat.folder,
                    updated: chat.updated,
                })
                .collect(),
            current,
            unreadable: list.unreadable,
        })
    }

    pub async fn chat_open(&self, id: String) -> Result<OpenedChat, CommandError> {
        let id = chat_id(id)?;
        let mut slot = self.quiet().await?;
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        self.saved_settings(data_dir).await?;
        let state = self.history_state();
        if !state.enabled {
            let code = if state.locked { "locked" } else { "refused" };
            return Err(CommandError::new(code, state.explanation));
        }
        self.open_session(&mut slot).await?;
        let session = self.prepare(&mut slot).await?;
        Self::evren_only(session)?;
        let opened = session.open_chat(&id).await.map_err(session_error)?;
        self.note_pending(session);
        Ok(OpenedChat {
            turns: lines(session.history()),
            other_folder: opened.other_folder,
            old_format: opened.old_format,
        })
    }

    /// Call it only after the user said yes.
    pub async fn chat_delete(&self, id: String) -> Result<DeletedChat, CommandError> {
        let id = chat_id(id)?;
        let mut slot = self.quiet().await?;
        self.chat.current(&mut slot);
        if let Some(session) = &mut slot.session {
            let was_current = session.delete_chat(&id).await.map_err(session_error)?;
            if was_current {
                self.note_pending(session);
            }
            return Ok(DeletedChat { was_current });
        }
        let audit = self.change_audit().await?;
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let keys = self.session_keys();
        blocking(move || session::remove_chat(&data_dir, &keys, &audit, &id))
            .await?
            .map_err(session_error)?;
        Ok(DeletedChat { was_current: false })
    }

    pub async fn chat_forget(&self) -> Result<(), CommandError> {
        let mut slot = self.quiet().await?;
        self.chat.current(&mut slot);
        if let Some(session) = &mut slot.session {
            return session
                .delete_saved_chats()
                .and_then(|deletion| deletion.confirm())
                .map_err(session_error);
        }
        let audit = self.change_audit().await?;
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let vault = LazyVault(Arc::clone(&self.host.vault));
        blocking(move || {
            const TOOL: &str = "delete_history";
            const TARGET: &str = "kayıtlı sohbetler";
            audit
                .record(TOOL, TARGET, Outcome::Requested)
                .map_err(|_| CommandError::unexpected())?;
            let deleted =
                HistoryStore::open(data_dir.join("history"), vault).and_then(|store| store.reset());
            let outcome = if deleted.is_ok() {
                Outcome::Done
            } else {
                Outcome::Failed
            };
            let _ = audit.record(TOOL, TARGET, outcome);
            deleted.map_err(|error| session_error(error.into()))
        })
        .await?
    }

    pub fn undo_peek(&self) -> Option<Target> {
        if self.chat.gate.busy() {
            return None;
        }
        let mut slot = self.chat.slot.try_lock().ok()?;
        self.chat.current(&mut slot);
        let target = slot.session.as_ref()?.newest_change()?;
        Some(Target { target })
    }

    pub async fn undo(&self) -> Result<Target, CommandError> {
        let mut slot = self.quiet().await?;
        self.chat.current(&mut slot);
        let undone = slot
            .session
            .as_ref()
            .map(|session| session.undo())
            .transpose()
            .map_err(|error| refused(error.to_string()))?;
        undone
            .flatten()
            .map(|target| Target { target })
            .ok_or_else(|| CommandError::new("not_found", "Geri alınacak bir değişiklik yok."))
    }

    pub fn hide_list(&self) -> HideList {
        HideList {
            entries: self.chat.hidden.entries(),
            // "Off" that still waits for the next conversation is on for now.
            active: self.masking_state().enabled || self.chat.pending().0,
        }
    }

    pub fn hide_add(&self, entry: &str) -> Result<HideAdded, CommandError> {
        let added = self
            .chat
            .hidden
            .add(entry)
            .map_err(|error| refused(error.to_string()))?;
        self.keep_hidden_names();
        Ok(HideAdded {
            not_hidden_alone: added.not_hidden_alone,
        })
    }

    pub fn hide_remove(&self, entry: &str) {
        self.chat.hidden.remove(entry);
        self.keep_hidden_names();
    }

    /// A running answer writes the list itself as it goes on.
    fn keep_hidden_names(&self) {
        if let Ok(mut slot) = self.chat.slot.try_lock()
            && let Some(session) = &mut slot.session
        {
            session.keep_hidden_names();
        }
    }
}

#[cfg(test)]
mod tests;
