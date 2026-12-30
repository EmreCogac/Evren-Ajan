//! The one place where an agent and everything that protects it is put
//! together, so the command line and the desktop app cannot set it up
//! differently.
//!
//! [`AgentSession::start`] takes what only the caller knows (the policy, the
//! user's choices, two folders, the client, the model and who approves) and
//! decides the rest itself: the tools with their approval levels, masking, the
//! audit log, memory and the session context. There is no way to leave one of
//! them out. The agent is private: every change of conversation goes through
//! this type, so masking is always reset and the context always set.
//!
//! A new folder needs a new session; pass the same [`HiddenWords`] to it, so
//! that the user's list is not silently lost.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use evren_client::{
    chat::ChatError,
    client::EvrenClient,
    keystore::{HistoryKey, HistoryKeyStore, KeyStoreError},
};
use evren_masking::hide::{Added, HideError};
use evren_policy::{
    approval::Approver,
    audit::{AuditError, AuditLog, Outcome},
    config::{AdminPolicyError, PolicyConfig, SwitchState},
    screen::ScreenControl,
    settings::{SettingsError, UserSettings},
};
use thiserror::Error;

use crate::{
    agent::{Agent, AgentError, AgentEvent, Observer},
    evren::EvrenModel,
    history::{ChatList, HistoryError, HistoryStore, KeyVault, SavedChat, SessionId, Stamp},
    masked::{HiddenWords, HideStatus, MaskedModel},
    mcp::{self, McpError},
    memory::{
        MemoryError, MemoryRecord, MemoryStore, RecordId,
        context::{load_session_context, session_context},
    },
    message::Message,
    model::SessionModel,
    paths::{PathError, Workspace},
    registry::{RegistryError, ToolRegistry},
    skills::{SkillSet, SkillTool, discover},
    tool::ToolError,
    tools::{
        self, FileContext,
        ocr::OcrTool,
        read::{ListFiles, ReadFile},
        screen::{self, ScreenRead},
        write::{EditFile, WriteContext, WriteFile},
    },
};

#[cfg(feature = "open-providers")]
mod open;

const AUDIT_FILE: &str = "audit.jsonl";
const HISTORY_DIR: &str = "history";
const MEMORY_DIR: &str = "memory";
const SKILLS_DIR: &str = "skills";
/// What the audit log names when saved conversations are touched.
const HISTORY_TARGET: &str = "kayıtlı sohbetler";
const MEMORY_TARGET: &str = "hafıza";
/// Said once when a conversation had to be saved apart from the file it came from.
const SAVED_APART: &str = "Bu sohbet başka bir pencerede de değiştirildi. Bu penceredeki konuşma ayrı bir sohbet olarak kaydedildi.";
/// What every memory tool's name ends with.
const MEMORY_TOOL_SUFFIX: &str = "_memory";

/// Where the keys that encrypt history and memory are kept.
#[derive(Clone)]
pub enum Keys {
    /// The operating system's credential store.
    Native,
    /// Another store, such as an in-memory one in tests.
    Vault(Arc<dyn KeyVault>),
}

impl Keys {
    fn vault(&self) -> Result<Shared, KeyStoreError> {
        Ok(Shared(match self {
            Self::Native => Arc::new(HistoryKeyStore::native()?),
            Self::Vault(vault) => Arc::clone(vault),
        }))
    }
}

struct Shared(Arc<dyn KeyVault>);

impl KeyVault for Shared {
    fn load(&self, store_id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        self.0.load(store_id)
    }

    fn save(&self, store_id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        self.0.save(store_id, key)
    }

    fn delete(&self, store_id: &str) -> Result<(), KeyStoreError> {
        self.0.delete(store_id)
    }
}

/// Everything a session needs from its caller.
pub struct SessionConfig<A> {
    /// Read once at program start.
    pub policy: PolicyConfig,
    /// Read once at program start.
    pub settings: UserSettings,
    /// The program's own records; absolute, apart from `folder`.
    pub data_dir: PathBuf,
    /// The folder the agent may work in.
    pub folder: PathBuf,
    pub client: Arc<EvrenClient>,
    pub model: String,
    pub approver: A,
    pub keys: Keys,
    /// The user's words to hide. Keep one for the program run.
    pub hidden: HiddenWords,
}

/// Why a session operation could not be done. Carries no content.
#[derive(Debug, Error)]
pub enum SessionError {
    #[error(transparent)]
    Policy(#[from] AdminPolicyError),
    #[error("Program klasörü açılamadı. Diskte yer ve yazma izni olduğunu kontrol et.")]
    DataDir,
    #[error(transparent)]
    Folder(#[from] PathError),
    #[error(
        "Bu klasör programın kendi kayıtlarını da içeriyor. Daha dar bir klasör seç (örneğin Belgeler içinde bir klasör)."
    )]
    Overlap,
    #[error(transparent)]
    Audit(#[from] AuditError),
    #[error("Araçlar hazırlanamadı.")]
    Tools,
    #[error("Kaydedilmiş bir sohbet yok.")]
    NoSavedChat,
    #[error(transparent)]
    History(#[from] HistoryError),
    #[error(transparent)]
    Memory(#[from] MemoryError),
    #[error("{0}")]
    Locked(&'static str),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(
        "Bu sohbette gizlenen adlar gizleme listesine sığmıyor, bu yüzden sohbet açılmadı. Listeden birkaç sözcük çıkarıp tekrar dene."
    )]
    HiddenNames,
}

impl From<McpError> for SessionError {
    fn from(_: McpError) -> Self {
        Self::Tools
    }
}

impl From<RegistryError> for SessionError {
    fn from(_: RegistryError) -> Self {
        Self::Tools
    }
}

impl From<KeyStoreError> for SessionError {
    fn from(error: KeyStoreError) -> Self {
        Self::History(error.into())
    }
}

/// When a changed switch takes effect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Applied {
    Now,
    NextChat,
}

struct Saving {
    store: HistoryStore,
    id: SessionId,
    /// What the file looked like when it was last read or written here; `None`
    /// before the first write.
    stamp: Option<Stamp>,
    /// The folder the conversation was made in.
    folder: Option<String>,
    /// Opened from a file that kept no hidden names, and none added since.
    old_format: bool,
    /// The hide list as it was when the file was last read or written.
    names: Vec<String>,
}

impl Saving {
    /// Whether the list changed in a way the file should take over. An old
    /// file waits for a name the user adds: rewriting it with only the names
    /// left over from other chats would end its reminder.
    fn names_changed(&self, names: &[String]) -> bool {
        if self.old_format {
            names.iter().any(|name| !self.names.contains(name))
        } else {
            self.names != names
        }
    }

    /// Writes the conversation; an empty one makes no file. `true` when it had
    /// to go into a new file because another window wrote the old one.
    fn write(
        &mut self,
        history: &[Message],
        hidden: &HiddenWords,
        masked: bool,
    ) -> Result<bool, HistoryError> {
        if !history
            .iter()
            .any(|message| matches!(message, Message::User { .. }))
        {
            return Ok(false);
        }
        let names = hidden.entries();
        let old_format = self.old_format && !self.names_changed(&names);
        let stored = (!old_format).then_some(names.as_slice());
        let save = |id: &SessionId, stamp| {
            let folder = self.folder.as_deref();
            self.store
                .save_chat(id, history, stored, masked, folder, stamp)
        };
        let mut apart = false;
        let stamp = match save(&self.id, self.stamp) {
            Err(HistoryError::ChangedElsewhere) => {
                let id = SessionId::generate()?;
                let stamp = save(&id, None)?;
                self.id = id;
                apart = true;
                stamp
            }
            result => result?,
        };
        self.stamp = Some(stamp);
        self.old_format = old_format;
        self.names = names;
        Ok(apart)
    }
}

/// Writes the conversation if it is being saved. One that was deleted in the
/// meantime is not brought back.
fn persist(
    saving: &mut Option<Saving>,
    set_aside: &mut bool,
    notices: &mut Vec<String>,
    history: &[Message],
    hidden: &HiddenWords,
    masked: bool,
) -> Result<(), HistoryError> {
    let Some(current) = saving else {
        return Ok(());
    };
    match current.write(history, hidden, masked) {
        Ok(apart) => {
            if apart {
                notices.push(SAVED_APART.to_owned());
            }
            Ok(())
        }
        Err(error) => {
            if error == HistoryError::Gone {
                *saving = None;
                *set_aside = true;
            }
            Err(error)
        }
    }
}

/// What opening a saved conversation found.
#[derive(Debug, Eq, PartialEq)]
pub struct Opened {
    /// How many messages it has.
    pub count: usize,
    /// The name of the folder it was made in, if that is not this session's.
    pub other_folder: Option<String>,
    /// It was saved without the hidden names, so the user has to add them again.
    pub old_format: bool,
}

/// The agent of one chat window: one folder, one model, any number of
/// conversations.
pub struct AgentSession<A> {
    agent: Agent<MaskedModel<SessionModel>, A>,
    policy: PolicyConfig,
    settings: UserSettings,
    data_dir: PathBuf,
    keys: Keys,
    writes: WriteContext,
    audit: Arc<AuditLog>,
    skills: SkillSet,
    memory: Option<Arc<MemoryStore>>,
    /// Whether this conversation has the memory tools.
    memory_in_use: bool,
    /// Whether this conversation has the screen tools.
    screen_in_use: bool,
    saving: Option<Saving>,
    /// This conversation was deleted from the history and stays unsaved.
    set_aside: bool,
    hidden: HiddenWords,
    notices: Vec<String>,
}

fn is_screen_tool(name: &str) -> bool {
    name == screen::NAME || name == screen::act::NAME
}

/// The Turkish name of a tool, for the screen. Every registered tool has one.
pub fn tool_title(tool: &str) -> &str {
    match tool {
        "list_files" => "Klasör listeleme",
        "read_file" => "Dosya okuma",
        "write_file" => "Dosya yazma",
        "edit_file" => "Dosya düzenleme",
        "ocr" => "Resimden yazı okuma",
        "skill" => "İş kalıbı yükleme",
        "table_create" => "Yeni çizelge oluşturma",
        "table_read" => "Çizelge okuma",
        "table_write_cells" => "Çizelgede hücre yazma",
        "table_add_column" => "Çizelgeye sütun ekleme",
        "table_format" => "Çizelge biçimlendirme",
        "table_add_sheet" => "Sayfa ekleme",
        "table_rename_sheet" => "Sayfa adını değiştirme",
        "table_delete_sheet" => "Sayfa silme",
        "word_read" => "Word belgesi okuma",
        "word_create" => "Word belgesi oluşturma",
        "word_edit" => "Word belgesi düzenleme",
        "pdf_read" => "PDF okuma",
        "screen_read" => "Pencere okuma",
        "screen_act" => "Pencerede tıklama ve yazma",
        "read_memory" => "Hafıza okuma",
        "search_memory" => "Hafızada arama",
        "save_memory" => "Hafızaya kaydetme",
        "replace_memory" => "Hafıza kaydını değiştirme",
        "delete_memory" => "Hafıza kaydını silme",
        other => other,
    }
}

/// Whether the agent may work in `folder`, so that a caller can say no before
/// it connects anywhere. [`AgentSession::start`] checks it again.
pub fn check_folder(data_dir: &Path, folder: &Path) -> Result<(), SessionError> {
    open_folder(data_dir, folder).map(drop)
}

/// Opens the working folder, refusing one that holds the program's records, or
/// lies inside them: the agent could read or change its audit log, settings,
/// skills and memory there.
fn open_folder(data_dir: &Path, folder: &Path) -> Result<Workspace, SessionError> {
    if !data_dir.is_absolute() {
        return Err(SessionError::DataDir);
    }
    fs::create_dir_all(data_dir).map_err(|_| SessionError::DataDir)?;
    let workspace = Workspace::open(folder)?;
    // Both in the same spelling, links resolved.
    let canonical = |path: &Path| -> io::Result<PathBuf> { fs::canonicalize(path) };
    let data = canonical(data_dir).map_err(|_| SessionError::DataDir)?;
    let root =
        canonical(workspace.root()).map_err(|_| SessionError::Folder(PathError::NotFound))?;
    // A linked folder of records can lie somewhere else than the data folder.
    let linked = [SKILLS_DIR, HISTORY_DIR, MEMORY_DIR]
        .into_iter()
        .filter_map(|name| canonical(&data.join(name)).ok());
    if root.starts_with(&data)
        || linked
            .chain([data.clone()])
            .any(|records| records.starts_with(&root) || root.starts_with(&records))
    {
        return Err(SessionError::Overlap);
    }
    Ok(workspace)
}

/// Every tool of a session except the memory tools, which come and go with the
/// user's choice.
fn tools(
    writes: &WriteContext,
    audit: &Arc<AuditLog>,
    skills: &SkillSet,
    client: &Arc<EvrenClient>,
    hidden: &HiddenWords,
) -> Result<ToolRegistry, SessionError> {
    let files = FileContext::new(writes.workspace().clone(), Arc::clone(audit));
    let mut registry = ToolRegistry::new();
    registry.register(Box::new(ListFiles(files.clone())))?;
    registry.register(Box::new(ReadFile(files.clone())))?;
    registry.register(Box::new(WriteFile(writes.clone())))?;
    registry.register(Box::new(EditFile(writes.clone())))?;
    for tool in mcp::builtin_tools(writes.clone())? {
        registry.register(tool)?;
    }
    registry.register(Box::new(OcrTool::new(files, Arc::clone(client))))?;
    if let Some(skill) = SkillTool::new(skills.clone(), Arc::clone(audit)) {
        registry.register(Box::new(skill.hiding(hidden.clone())))?;
    }
    Ok(registry)
}

impl<A: Approver + Sync> AgentSession<A> {
    /// Sets everything up and starts the first conversation. Nothing is sent to
    /// EVREN.
    pub async fn start(config: SessionConfig<A>) -> Result<Self, SessionError> {
        let SessionConfig {
            policy,
            settings,
            data_dir,
            folder,
            client,
            model,
            approver,
            keys,
            hidden,
        } = config;
        if let Some(problem) = policy.admin_error() {
            return Err(problem.into());
        }
        let workspace = open_folder(&data_dir, &folder)?;
        let audit = Arc::new(AuditLog::open(&data_dir.join(AUDIT_FILE))?);
        let writes = WriteContext::new(FileContext::new(workspace, Arc::clone(&audit)));
        let skills = discover(&[data_dir.join(SKILLS_DIR)]);
        #[cfg(feature = "open-providers")]
        open::mark_build();
        let model = MaskedModel::new(
            SessionModel::Evren(EvrenModel::new(Arc::clone(&client), model)),
            policy.masking(settings.masking).enabled,
        )
        .with_hidden_words(hidden.clone())
        .with_skills(skills.clone());
        let registry = tools(&writes, &audit, &skills, &client, &hidden)?;
        let agent = Agent::new(model, approver, registry);
        let mut session = Self {
            agent,
            policy,
            settings,
            data_dir,
            keys,
            writes,
            audit,
            skills,
            memory: None,
            memory_in_use: false,
            screen_in_use: false,
            saving: None,
            set_aside: false,
            hidden,
            notices: Vec::new(),
        };
        session.begin(Vec::new(), false).await?;
        Ok(session)
    }

    /// Starts a conversation with `history`: forgets the placeholders, applies
    /// the switches as they are now and puts the memory notes in place. One
    /// that was masked before stays masked, whatever the switch says now.
    async fn begin(
        &mut self,
        history: Vec<Message>,
        masked_before: bool,
    ) -> Result<(), SessionError> {
        let memory = if self.memory_wanted() {
            match self.open_memory() {
                Ok(store) => Some(store),
                Err(error) => {
                    self.notices
                        .push(format!("Hafıza bu sohbette kullanılamıyor: {error}"));
                    None
                }
            }
        } else {
            None
        };
        // `None` when the switch is off, this system cannot read windows, or the
        // conversation is not with EVREN: window text goes nowhere else.
        let screen = if self.with_provider() {
            None
        } else {
            ScreenRead::system(
                ScreenControl::new(self.policy.clone(), self.data_dir.clone()),
                Arc::clone(&self.audit),
            )
        };
        self.screen_in_use = screen.is_some();
        // The other tools are set up once, so their definitions never change.
        let audit = Arc::clone(&self.audit);
        self.agent.change_tools(|registry| {
            registry.retain(|name| !name.ends_with(MEMORY_TOOL_SUFFIX) && !is_screen_tool(name));
            if let Some(screen) = screen {
                let act = screen.act_tool();
                registry.register(Box::new(screen))?;
                registry.register(Box::new(act))?;
            }
            match &memory {
                Some(store) => tools::memory::register(registry, Arc::clone(store), audit),
                None => Ok(()),
            }
        })?;
        let context = match &memory {
            Some(store) => match load_session_context(Arc::clone(store)).await {
                Ok(context) => context,
                Err(error) => {
                    self.notices
                        .push(format!("Hafıza notları okunamadı: {error}"));
                    None
                }
            },
            None => None,
        };
        let masked = masked_before || self.masking().enabled;
        let model = self.agent.model_mut();
        model.reset();
        model.set_enabled(masked);
        self.memory_in_use = memory.is_some();
        self.agent.set_session_context(context);
        self.agent.restore(history);
        Ok(())
    }

    /// Things the user should be told, each once.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    pub fn model_id(&self) -> &str {
        self.agent.model().inner().model_id()
    }

    fn evren(&self) -> Option<&EvrenModel> {
        self.agent.model().inner().evren()
    }

    /// Whether this conversation is with another provider than EVREN.
    pub fn with_provider(&self) -> bool {
        self.evren().is_none()
    }

    /// Whether the memory tools belong to a conversation like this one: the
    /// switch is on and it is with EVREN.
    pub fn memory_wanted(&self) -> bool {
        self.memory().enabled && !self.with_provider()
    }

    /// Saved conversations stay with EVREN: none of the other provider's is
    /// saved, and none of the saved ones is opened to it.
    fn keep_saved_with_evren(&self) -> Result<(), SessionError> {
        #[cfg(feature = "open-providers")]
        if self.with_provider() {
            return Err(SessionError::Locked(
                evren_providers::strings::NOT_SAVED_HERE,
            ));
        }
        Ok(())
    }

    /// Asks another model from the next request on. The conversation, its
    /// placeholders and the tools stay.
    pub fn set_model(&mut self, model: impl Into<String>) {
        if let Some(evren) = self.agent.model_mut().inner_mut().evren_mut() {
            evren.set_model_id(model);
        }
    }

    /// Sends every request from now on through `client`, for example after the
    /// proxy credentials changed. The conversation and the tools stay.
    pub fn set_client(&mut self, client: Arc<EvrenClient>) -> Result<(), SessionError> {
        // Another provider's session has no `ocr` tool and gets none here.
        if self.evren().is_none() {
            return Ok(());
        }
        let files = FileContext::new(self.writes.workspace().clone(), Arc::clone(&self.audit));
        let ocr = OcrTool::new(files, Arc::clone(&client));
        // Tools are sent in name order, so the definitions stay the same.
        self.agent.change_tools(|registry| {
            registry.retain(|name| name != "ocr");
            registry.register(Box::new(ocr))
        })?;
        if let Some(evren) = self.agent.model_mut().inner_mut().evren_mut() {
            evren.set_client(client);
        }
        Ok(())
    }

    /// Whether this conversation is being saved.
    pub fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// The daily quota left, as last reported by EVREN.
    pub fn remaining_tokens(&self) -> Option<u64> {
        self.evren()?.remaining_tokens()
    }

    /// Why the model request of the latest run failed.
    pub fn take_model_failure(&self) -> Option<ChatError> {
        self.evren()?.take_failure()
    }

    /// Takes over choices that were saved elsewhere, under the same rules as
    /// [`Self::set_masking`] and [`Self::set_memory`]: more protection works at
    /// once, less only from an empty or the next conversation.
    pub async fn apply_settings(&mut self, settings: UserSettings) -> Result<(), SessionError> {
        let history_was_on = self.history_switch().enabled;
        self.settings = settings;
        self.follow_history(history_was_on);
        if self.masking().enabled {
            self.agent.model_mut().set_enabled(true);
        }
        if !self.memory().enabled {
            self.drop_memory();
        }
        let screen_wanted = !self.with_provider()
            && evren_screen::AVAILABLE
            && self.policy.screen(self.settings.screen).enabled;
        if !screen_wanted && self.screen_in_use {
            self.agent
                .change_tools(|registry| registry.retain(|name| !is_screen_tool(name)));
            self.screen_in_use = false;
        }
        let differs = self.masking_active() != self.masking().enabled
            || self.memory_active() != self.memory_wanted()
            || self.screen_in_use != screen_wanted;
        if differs && self.agent.history().is_empty() {
            self.begin(Vec::new(), false).await?;
        }
        Ok(())
    }

    fn drop_memory(&mut self) {
        self.agent.change_tools(|registry| {
            registry.retain(|name| !name.ends_with(MEMORY_TOOL_SUFFIX));
        });
        self.agent.set_session_context(None);
        self.memory_in_use = false;
    }

    /// The names of the tools of this conversation.
    pub fn tool_names(&self) -> Vec<String> {
        self.agent.registry().names().map(str::to_owned).collect()
    }

    pub fn history(&self) -> &[Message] {
        self.agent.history()
    }

    /// Answers one user message. While the conversation is being saved, it is
    /// saved as it grows.
    pub async fn run(
        &mut self,
        input: &str,
        observer: &mut impl Observer,
    ) -> Result<(), AgentError> {
        if self.saves_by_itself()
            && let Err(error) = self.begin_saving()
        {
            observer.on_event(AgentEvent::SaveFailed(history_cause(error)));
        }
        let Self {
            agent,
            saving,
            set_aside,
            notices,
            hidden,
            ..
        } = self;
        // It cannot change while the agent runs.
        let masked = agent.model().enabled();
        // Once is enough for one answer.
        let mut told = false;
        let mut saving_observer = |event: AgentEvent<'_>| {
            if let AgentEvent::History(history) = &event
                && let Err(error) = persist(saving, set_aside, notices, history, hidden, masked)
                && !told
            {
                told = true;
                observer.on_event(AgentEvent::SaveFailed(error));
            }
            observer.on_event(event);
        };
        agent.run(input, &mut saving_observer).await
    }

    /// Call it after a run was cancelled, so that the conversation stays valid
    /// and saved.
    pub fn interrupted(&mut self) -> Result<(), HistoryError> {
        self.agent.close_interrupted_calls();
        self.persist()
    }

    fn persist(&mut self) -> Result<(), HistoryError> {
        let masked = self.masking_active();
        persist(
            &mut self.saving,
            &mut self.set_aside,
            &mut self.notices,
            self.agent.history(),
            &self.hidden,
            masked,
        )
    }

    /// Writes the saved conversation again if the hide list changed since, so
    /// that opening it later hides the same names.
    pub fn keep_hidden_names(&mut self) {
        let names = self.hidden.entries();
        let changed = self.saving.as_mut().is_some_and(|saving| {
            // A name removed and added again counts as added.
            if saving.old_format {
                saving.names.retain(|name| names.contains(name));
            }
            saving.stamp.is_some() && saving.names_changed(&names)
        });
        if changed && let Err(error) = self.persist() {
            self.notices.push(format!("Sohbet kaydedilemedi: {error}"));
        }
    }

    /// Whether conversations are saved without being asked for.
    pub fn history_switch(&self) -> SwitchState {
        self.policy.history(self.settings.history)
    }

    fn saves_by_itself(&self) -> bool {
        self.history_switch().enabled && !self.with_provider() && !self.set_aside
    }

    /// Takes over a switched history: on saves this conversation too, off stops
    /// saving and deletes nothing.
    fn follow_history(&mut self, was_on: bool) {
        let on = self.history_switch().enabled;
        if was_on && !on {
            self.saving = None;
        }
        if was_on || !on {
            return;
        }
        self.set_aside = false;
        if self.with_provider() || self.agent.history().is_empty() {
            return;
        }
        let saved = self
            .begin_saving()
            .map_err(history_cause)
            .and_then(|()| self.persist());
        if let Err(error) = saved {
            self.notices.push(format!("Sohbet kaydedilemedi: {error}"));
        }
    }

    /// Gives this conversation a file, written with its next change.
    fn begin_saving(&mut self) -> Result<(), SessionError> {
        if self.saving.is_some() {
            return Ok(());
        }
        let saving = audited_as(&self.audit, "start_history", HISTORY_TARGET, || {
            Ok(Saving {
                store: self.history_store()?,
                id: SessionId::generate()?,
                stamp: None,
                folder: Some(self.folder_name_stored()),
                old_format: false,
                names: Vec::new(),
            })
        })?;
        self.saving = Some(saving);
        Ok(())
    }

    fn folder_name_stored(&self) -> String {
        self.writes
            .workspace()
            .root()
            .to_string_lossy()
            .into_owned()
    }

    fn history_not_forbidden(&self) -> Result<(), SessionError> {
        let state = self.history_switch();
        if state.locked && !state.enabled {
            return Err(SessionError::Locked(state.explanation));
        }
        Ok(())
    }

    /// The file [`Self::undo`] would change, without changing it.
    pub fn newest_change(&self) -> Option<String> {
        self.writes.newest()
    }

    /// Takes back the newest file change and returns its path, `None` when
    /// there is nothing to undo.
    pub fn undo(&self) -> Result<Option<String>, ToolError> {
        self.writes.undo()
    }

    /// Starts an empty conversation. The hide list and the undo history stay.
    /// On an error the old conversation goes on as it was.
    pub async fn new_chat(&mut self) -> Result<(), SessionError> {
        self.keep_hidden_names();
        self.begin(Vec::new(), false).await?;
        self.saving = None;
        self.set_aside = false;
        Ok(())
    }

    /// Saves this conversation from now on, encrypted, on this computer, also
    /// with the history switched off. Does nothing when it is saved already.
    pub fn start_saving(&mut self) -> Result<(), SessionError> {
        self.keep_saved_with_evren()?;
        self.history_not_forbidden()?;
        self.set_aside = false;
        if self.saving.is_some() {
            return Ok(());
        }
        self.begin_saving()?;
        if let Err(error) = self.persist() {
            self.saving = None;
            return Err(error.into());
        }
        Ok(())
    }

    /// The id of this conversation in the history, once it is there.
    pub fn current_chat(&self) -> Option<&SessionId> {
        let saving = self.saving.as_ref()?;
        saving.stamp.map(|_| &saving.id)
    }

    /// Continues the newest saved conversation. Saving goes on.
    pub async fn resume_latest(&mut self) -> Result<Opened, SessionError> {
        self.keep_saved_with_evren()?;
        self.history_not_forbidden()?;
        self.keep_hidden_names();
        let store = self.history_store()?;
        for id in self.newest_first(&store)? {
            let chat = store.load_chat(&id)?;
            // Saving switched on before the first message left an empty one.
            if !chat.messages.is_empty() {
                return self.open_chat(&id).await;
            }
        }
        Err(SessionError::NoSavedChat)
    }

    /// Continues one saved conversation in the same file. The names that were
    /// hidden in it are hidden again before anything can be sent. The working
    /// folder stays as it is.
    pub async fn open_chat(&mut self, id: &SessionId) -> Result<Opened, SessionError> {
        self.keep_saved_with_evren()?;
        self.history_not_forbidden()?;
        self.keep_hidden_names();
        let (store, chat) = audited_as(&self.audit, "open_history", id.as_str(), || {
            let store = self.history_store()?;
            if !store.contains(id) {
                return Err(SessionError::NoSavedChat);
            }
            let chat = store.load_chat(id)?;
            Ok((store, chat))
        })?;
        let SavedChat {
            messages,
            hidden,
            masked,
            folder,
            stamp,
        } = chat;
        if messages.is_empty() {
            return Err(SessionError::NoSavedChat);
        }
        let old_format = hidden.is_none();
        self.hidden
            .add_all(&hidden.unwrap_or_default())
            .map_err(|_| SessionError::HiddenNames)?;
        let opened = Opened {
            count: messages.len(),
            other_folder: folder
                .as_deref()
                .filter(|folder| *folder != self.folder_name_stored())
                .map(crate::history::folder_name),
            old_format,
        };
        self.begin(messages, masked).await?;
        self.set_aside = false;
        self.saving = Some(Saving {
            store,
            id: id.clone(),
            stamp: Some(stamp),
            folder,
            old_format,
            // Opening alone changes nothing in the file.
            names: self.hidden.entries(),
        });
        Ok(opened)
    }

    /// Deletes one saved conversation. `true` when it was this one, which is
    /// then replaced by an empty one.
    pub async fn delete_chat(&mut self, id: &SessionId) -> Result<bool, SessionError> {
        let current = self.current_chat() == Some(id);
        remove_chat(&self.data_dir, &self.keys, &self.audit, id)?;
        if current {
            self.saving = None;
            self.new_chat().await?;
        }
        Ok(current)
    }

    /// Records that the user asked to delete all saved conversations. Nothing
    /// is deleted until [`HistoryDeletion::confirm`]; dropping it records that
    /// the user said no.
    pub fn delete_saved_chats(&mut self) -> Result<HistoryDeletion<'_, A>, SessionError> {
        self.audit
            .record("delete_history", HISTORY_TARGET, Outcome::Requested)?;
        Ok(HistoryDeletion {
            session: self,
            answered: false,
        })
    }

    fn history_store(&self) -> Result<HistoryStore, SessionError> {
        open_history(&self.data_dir, &self.keys)
    }

    fn newest_first(&self, store: &HistoryStore) -> Result<Vec<SessionId>, SessionError> {
        let folder = self.data_dir.join(HISTORY_DIR);
        let mut ids = store.list()?;
        ids.sort_by_cached_key(|id| {
            std::cmp::Reverse(
                fs::metadata(folder.join(format!("session-{}.evh", id.as_str())))
                    .and_then(|metadata| metadata.modified())
                    .ok(),
            )
        });
        Ok(ids)
    }

    /// Masking as the policy and the user's choice have it now. A change to
    /// "off" reaches the next conversation, see [`Self::masking_active`].
    pub fn masking(&self) -> SwitchState {
        self.policy.masking(self.settings.masking)
    }

    /// Whether this conversation is masked.
    pub fn masking_active(&self) -> bool {
        self.agent.model().enabled()
    }

    pub fn memory(&self) -> SwitchState {
        self.policy.memory(self.settings.memory)
    }

    pub fn memory_active(&self) -> bool {
        self.memory_in_use
    }

    /// Saves the user's choice. Turning masking on works at once; turning it
    /// off only from the next conversation, or at once when nothing was said.
    pub async fn set_masking(&mut self, on: bool) -> Result<Applied, SessionError> {
        let state = self.masking();
        if state.locked {
            return Err(SessionError::Locked(state.explanation));
        }
        self.save_choice("set_masking", on, |settings| settings.masking = Some(on))?;
        if on {
            self.agent.model_mut().set_enabled(true);
            return Ok(Applied::Now);
        }
        self.apply_if_empty(self.masking_active()).await
    }

    /// Saves the user's choice. Turning memory off works at once; turning it on
    /// only from the next conversation, or at once when nothing was said.
    pub async fn set_memory(&mut self, on: bool) -> Result<Applied, SessionError> {
        let state = self.memory();
        if state.locked {
            return Err(SessionError::Locked(state.explanation));
        }
        self.save_choice("set_memory", on, |settings| settings.memory = Some(on))?;
        if !on {
            self.drop_memory();
            return Ok(Applied::Now);
        }
        self.apply_if_empty(!self.memory_active() && !self.with_provider())
            .await
    }

    async fn apply_if_empty(&mut self, differs: bool) -> Result<Applied, SessionError> {
        if !differs {
            return Ok(Applied::Now);
        }
        if self.agent.history().is_empty() {
            self.begin(Vec::new(), false).await?;
            return Ok(Applied::Now);
        }
        Ok(Applied::NextChat)
    }

    fn save_choice(
        &mut self,
        action: &str,
        on: bool,
        change: impl Fn(&mut UserSettings),
    ) -> Result<(), SessionError> {
        let target = if on { "açık" } else { "kapalı" };
        self.audit.record(action, target, Outcome::Requested)?;
        let saved = UserSettings::update(&self.data_dir, &change);
        let outcome = if saved.is_ok() {
            Outcome::Done
        } else {
            Outcome::Failed
        };
        let _ = self.audit.record(action, target, outcome);
        saved?;
        // Only what was chosen here: the other switch stays as read at start.
        change(&mut self.settings);
        Ok(())
    }

    /// Hides `entry` from the next request on, in every conversation of this
    /// run. It is never saved.
    pub fn hide(&self, entry: &str) -> Result<Added, HideError> {
        self.agent.model().hide(entry)
    }

    pub fn unhide(&self, entry: &str) -> bool {
        self.agent.model().unhide(entry)
    }

    /// The list, only for showing it to the user.
    pub fn hidden_entries(&self) -> Vec<String> {
        self.agent.model().hidden_entries()
    }

    pub fn hide_status(&self) -> HideStatus {
        self.agent.model().hide_status()
    }

    fn open_memory(&mut self) -> Result<Arc<MemoryStore>, MemoryError> {
        if let Some(store) = &self.memory {
            return Ok(Arc::clone(store));
        }
        let store = Arc::new(MemoryStore::open(
            self.data_dir.join(MEMORY_DIR),
            self.keys.vault()?,
        )?);
        self.memory = Some(Arc::clone(&store));
        Ok(store)
    }

    /// Every memory record, for the user to see. Works with memory switched off.
    pub fn memory_records(&mut self) -> Result<Vec<MemoryRecord>, SessionError> {
        Ok(self.open_memory()?.list()?)
    }

    /// Deletes one record the user chose.
    pub fn delete_memory(&mut self, id: &RecordId) -> Result<(), SessionError> {
        let store = self.open_memory()?;
        audited_as(&self.audit, "delete_memory", id.as_str(), || {
            Ok(store.delete(id)?)
        })?;
        self.refresh_memory_notes();
        Ok(())
    }

    /// Deletes every record and the memory key. Confirm with the user first.
    pub fn clear_memory(&mut self) -> Result<(), SessionError> {
        let store = self.open_memory()?;
        audited_as(&self.audit, "clear_memory", MEMORY_TARGET, || {
            Ok(store.clear_all()?)
        })?;
        self.refresh_memory_notes();
        Ok(())
    }

    /// Reads the memory notes of this conversation again, so that what was
    /// deleted or corrected is not sent any more. [`Self::delete_memory`] and
    /// [`Self::clear_memory`] do it themselves; call it after changing records
    /// another way.
    pub fn refresh_memory_notes(&mut self) {
        if !self.memory_in_use {
            return;
        }
        let records = self.memory.as_ref().map(|store| store.list());
        let context = match records {
            Some(Ok(records)) => session_context(&records),
            // Better no notes than deleted ones.
            _ => None,
        };
        self.agent.set_session_context(context);
    }

    /// The built-in skills and those in the user's folder, with what could not
    /// be loaded.
    pub fn skills(&self) -> &SkillSet {
        &self.skills
    }

    /// Where the user puts their own skills. It is in the program's folder,
    /// never in the working folder.
    pub fn user_skills_dir(&self) -> PathBuf {
        self.data_dir.join(SKILLS_DIR)
    }
}

/// A pending "delete all saved conversations".
pub struct HistoryDeletion<'a, A: Approver + Sync> {
    session: &'a mut AgentSession<A>,
    answered: bool,
}

impl<A: Approver + Sync> HistoryDeletion<'_, A> {
    /// Call it only after the user clearly said yes.
    pub fn confirm(mut self) -> Result<(), SessionError> {
        self.answered = true;
        let session = &mut *self.session;
        let result = session.history_store().and_then(|store| Ok(store.reset()?));
        let outcome = if result.is_ok() {
            Outcome::Done
        } else {
            Outcome::Failed
        };
        let _ = session
            .audit
            .record("delete_history", HISTORY_TARGET, outcome);
        // Saving on would bring the conversation straight back.
        if result.is_ok() {
            session.saving = None;
            session.set_aside = true;
        }
        result
    }
}

impl<A: Approver + Sync> Drop for HistoryDeletion<'_, A> {
    fn drop(&mut self) {
        if !self.answered {
            let _ = self
                .session
                .audit
                .record("delete_history", HISTORY_TARGET, Outcome::Denied);
        }
    }
}

fn open_history(data_dir: &Path, keys: &Keys) -> Result<HistoryStore, SessionError> {
    Ok(HistoryStore::open(
        data_dir.join(HISTORY_DIR),
        keys.vault()?,
    )?)
}

/// What the saved conversations show in a list. Not recorded: nothing of a
/// conversation is read into one. The caller applies the policy.
pub fn list_chats(data_dir: &Path, keys: &Keys) -> Result<ChatList, SessionError> {
    Ok(open_history(data_dir, keys)?.summaries()?)
}

/// Deletes one saved conversation, on record. Works without its key and with
/// the history forbidden.
pub fn remove_chat(
    data_dir: &Path,
    keys: &Keys,
    audit: &AuditLog,
    id: &SessionId,
) -> Result<(), SessionError> {
    audited_as(audit, "delete_history", id.as_str(), || {
        let store = open_history(data_dir, keys)?;
        let there = store.contains(id);
        store.delete(id)?;
        if there {
            Ok(())
        } else {
            Err(SessionError::NoSavedChat)
        }
    })
}

fn history_cause(error: SessionError) -> HistoryError {
    match error {
        SessionError::History(error) => error,
        // The audit log could not be written.
        _ => HistoryError::Io(io::ErrorKind::Other),
    }
}

fn audited_as<T>(
    audit: &AuditLog,
    tool: &str,
    target: &str,
    action: impl FnOnce() -> Result<T, SessionError>,
) -> Result<T, SessionError> {
    audit.record(tool, target, Outcome::Requested)?;
    let result = action();
    let outcome = if result.is_ok() {
        Outcome::Done
    } else {
        Outcome::Failed
    };
    let _ = audit.record(tool, target, outcome);
    result
}

#[cfg(test)]
mod tests;
