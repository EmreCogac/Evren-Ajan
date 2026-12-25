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

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use evren_client::{
    client::EvrenClient,
    keystore::{HistoryKey, HistoryKeyStore, KeyStoreError},
};
use evren_masking::hide::{Added, HideError};
use evren_policy::{
    approval::Approver,
    audit::{AuditError, AuditLog, Outcome},
    config::{AdminPolicyError, PolicyConfig, SwitchState},
    settings::{SettingsError, UserSettings},
};
use serde_json::Value;
use thiserror::Error;

use crate::{
    agent::{Agent, AgentError, AgentEvent, Observer},
    evren::EvrenModel,
    history::{HistoryError, HistoryStore, KeyVault, SessionId},
    masked::{HideStatus, MaskedModel},
    mcp::{self, McpError},
    memory::{MemoryError, MemoryRecord, MemoryStore, RecordId, context::load_session_context},
    message::Message,
    paths::{PathError, Workspace},
    registry::{RegistryError, ToolRegistry},
    skills::{SkillSet, SkillTool, discover},
    tool::ToolError,
    tools::{
        self, FileContext,
        ocr::OcrTool,
        read::{ListFiles, ReadFile},
        write::{EditFile, WriteContext, WriteFile},
    },
};

const AUDIT_FILE: &str = "audit.jsonl";
const HISTORY_DIR: &str = "history";
const MEMORY_DIR: &str = "memory";
const SKILLS_DIR: &str = "skills";
/// What the audit log names when saved conversations are touched.
const HISTORY_TARGET: &str = "kayıtlı sohbetler";
const MEMORY_TARGET: &str = "hafıza";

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
}

/// What a file change is about to do, for the approval question. Cheap to
/// clone, and usable while the session is running.
#[derive(Clone)]
pub struct FilePreview(WriteContext);

impl FilePreview {
    /// See [`WriteContext::size_change`].
    pub fn size_change(&self, tool: &str, arguments: &Value) -> Option<(Option<usize>, usize)> {
        self.0.size_change(tool, arguments)
    }
}

/// The agent of one chat window: one folder, one model, any number of
/// conversations.
pub struct AgentSession<A> {
    agent: Agent<MaskedModel<EvrenModel>, A>,
    policy: PolicyConfig,
    settings: UserSettings,
    data_dir: PathBuf,
    keys: Keys,
    client: Arc<EvrenClient>,
    writes: WriteContext,
    audit: Arc<AuditLog>,
    skills: SkillSet,
    memory: Option<Arc<MemoryStore>>,
    /// Whether this conversation has the memory tools.
    memory_in_use: bool,
    saving: Option<Saving>,
    notices: Vec<String>,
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
    let root = canonical(workspace.root()).map_err(|_| SessionError::Folder(PathError::NotFound))?;
    if data.starts_with(&root) || root.starts_with(&data) {
        return Err(SessionError::Overlap);
    }
    Ok(workspace)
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
        } = config;
        if let Some(problem) = policy.admin_error() {
            return Err(problem.into());
        }
        let workspace = open_folder(&data_dir, &folder)?;
        let audit = Arc::new(AuditLog::open(&data_dir.join(AUDIT_FILE))?);
        let writes = WriteContext::new(FileContext::new(workspace, Arc::clone(&audit)));
        let skills = discover(&[data_dir.join(SKILLS_DIR)]);
        let model = MaskedModel::new(
            EvrenModel::new(Arc::clone(&client), model),
            policy.masking(settings.masking).enabled,
        );
        let agent = Agent::new(model, approver, ToolRegistry::new());
        let mut session = Self {
            agent,
            policy,
            settings,
            data_dir,
            keys,
            client,
            writes,
            audit,
            skills,
            memory: None,
            memory_in_use: false,
            saving: None,
            notices: Vec::new(),
        };
        session.begin(Vec::new()).await?;
        Ok(session)
    }

    /// Starts a conversation with `history`: forgets the placeholders, applies
    /// the switches as they are now and puts the memory notes in place.
    async fn begin(&mut self, history: Vec<Message>) -> Result<(), SessionError> {
        let memory = if self.memory().enabled {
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
        // Before the tools change, so that a failure keeps the old ones.
        let registry = self.registry(memory.as_ref())?;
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
        let masked = self.masking().enabled;
        let model = self.agent.model_mut();
        model.reset();
        model.set_enabled(masked);
        self.memory_in_use = memory.is_some();
        self.agent.set_registry(registry);
        self.agent.set_session_context(context);
        self.agent.restore(history);
        Ok(())
    }

    fn registry(
        &self,
        memory: Option<&Arc<MemoryStore>>,
    ) -> Result<ToolRegistry, SessionError> {
        let files = FileContext::new(
            self.writes.workspace().clone(),
            Arc::clone(&self.audit),
        );
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(ListFiles(files.clone())))?;
        registry.register(Box::new(ReadFile(files.clone())))?;
        registry.register(Box::new(WriteFile(self.writes.clone())))?;
        registry.register(Box::new(EditFile(self.writes.clone())))?;
        for tool in mcp::builtin_tools(self.writes.clone())? {
            registry.register(tool)?;
        }
        registry.register(Box::new(OcrTool::new(files, Arc::clone(&self.client))))?;
        if let Some(skill) = SkillTool::new(self.skills.clone(), Arc::clone(&self.audit)) {
            registry.register(Box::new(skill))?;
        }
        if let Some(store) = memory {
            tools::memory::register(&mut registry, Arc::clone(store), Arc::clone(&self.audit))?;
        }
        Ok(registry)
    }

    /// Things the user should be told, each once.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    pub fn model_id(&self) -> &str {
        self.agent.model().inner().model_id()
    }

    /// The daily quota left, as last reported by EVREN.
    pub fn remaining_tokens(&self) -> Option<u64> {
        self.agent.model().inner().remaining_tokens()
    }

    /// The names of the tools of this conversation.
    pub fn tool_names(&self) -> Vec<String> {
        self.agent.registry().names().map(str::to_owned).collect()
    }

    pub fn history(&self) -> &[Message] {
        self.agent.history()
    }

    pub fn file_preview(&self) -> FilePreview {
        FilePreview(self.writes.clone())
    }

    /// Answers one user message. While the conversation is being saved, it is
    /// saved as it grows.
    pub async fn run(
        &mut self,
        input: &str,
        observer: &mut impl Observer,
    ) -> Result<(), AgentError> {
        let saving = &self.saving;
        let mut saving_observer = |event: AgentEvent<'_>| {
            if let AgentEvent::History(history) = &event
                && let Some(saving) = saving
                && let Err(error) = saving.store.save(&saving.id, history)
            {
                observer.on_event(AgentEvent::SaveFailed(error));
            }
            observer.on_event(event);
        };
        self.agent.run(input, &mut saving_observer).await
    }

    /// Call it after a run was cancelled, so that the conversation stays valid
    /// and saved.
    pub fn interrupted(&mut self) -> Result<(), HistoryError> {
        self.agent.close_interrupted_calls();
        match &self.saving {
            Some(saving) => saving.store.save(&saving.id, self.agent.history()),
            None => Ok(()),
        }
    }

    /// Takes back the newest file change and returns its path, `None` when
    /// there is nothing to undo.
    pub fn undo(&self) -> Result<Option<String>, ToolError> {
        self.writes.undo()
    }

    /// Starts an empty, unsaved conversation. The hide list stays.
    pub async fn new_chat(&mut self) -> Result<(), SessionError> {
        self.saving = None;
        self.begin(Vec::new()).await
    }

    /// Starts saving this conversation, encrypted, on this computer.
    pub fn start_saving(&mut self) -> Result<(), SessionError> {
        self.saving = None;
        let saving = audited(&self.audit, || {
            let saving = Saving {
                store: self.history_store()?,
                id: SessionId::generate()?,
            };
            saving.store.save(&saving.id, self.agent.history())?;
            Ok(saving)
        })?;
        self.saving = Some(saving);
        Ok(())
    }

    /// Continues the newest saved conversation and returns how many messages it
    /// has. Saving goes on.
    pub async fn resume_latest(&mut self) -> Result<usize, SessionError> {
        let (store, id, history) = audited(&self.audit, || {
            let store = self.history_store()?;
            let Some(id) = self.newest(&store)? else {
                return Err(SessionError::NoSavedChat);
            };
            let history = store.load(&id)?;
            Ok((store, id, history))
        })?;
        let count = history.len();
        self.saving = None;
        self.begin(history).await?;
        self.saving = Some(Saving { store, id });
        Ok(count)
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
        Ok(HistoryStore::open(
            self.data_dir.join(HISTORY_DIR),
            self.keys.vault()?,
        )?)
    }

    fn newest(&self, store: &HistoryStore) -> Result<Option<SessionId>, SessionError> {
        let folder = self.data_dir.join(HISTORY_DIR);
        Ok(store.list()?.into_iter().max_by_key(|id| {
            fs::metadata(folder.join(format!("session-{}.evh", id.as_str())))
                .and_then(|metadata| metadata.modified())
                .ok()
        }))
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
            let registry = self.registry(None)?;
            self.agent.set_registry(registry);
            self.agent.set_session_context(None);
            self.memory_in_use = false;
            return Ok(Applied::Now);
        }
        self.apply_if_empty(!self.memory_active()).await
    }

    async fn apply_if_empty(&mut self, differs: bool) -> Result<Applied, SessionError> {
        if !differs {
            return Ok(Applied::Now);
        }
        if self.agent.history().is_empty() {
            self.begin(Vec::new()).await?;
            return Ok(Applied::Now);
        }
        Ok(Applied::NextChat)
    }

    fn save_choice(
        &mut self,
        action: &str,
        on: bool,
        change: impl FnOnce(&mut UserSettings),
    ) -> Result<(), SessionError> {
        let target = if on { "açık" } else { "kapalı" };
        self.audit.record(action, target, Outcome::Requested)?;
        let saved = UserSettings::update(&self.data_dir, change);
        let outcome = if saved.is_ok() {
            Outcome::Done
        } else {
            Outcome::Failed
        };
        let _ = self.audit.record(action, target, outcome);
        self.settings = saved?;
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
        })
    }

    /// Deletes every record and the memory key. Confirm with the user first.
    pub fn clear_memory(&mut self) -> Result<(), SessionError> {
        let store = self.open_memory()?;
        audited_as(&self.audit, "clear_memory", MEMORY_TARGET, || {
            Ok(store.clear_all()?)
        })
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
        let result = session
            .history_store()
            .and_then(|store| Ok(store.reset()?));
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
        }
        result
    }
}

impl<A: Approver + Sync> Drop for HistoryDeletion<'_, A> {
    fn drop(&mut self) {
        if !self.answered {
            let _ = self.session.audit.record(
                "delete_history",
                HISTORY_TARGET,
                Outcome::Denied,
            );
        }
    }
}

/// Runs something that starts saving or reading saved conversations, only once
/// it is on record.
fn audited<T>(
    audit: &AuditLog,
    action: impl FnOnce() -> Result<T, SessionError>,
) -> Result<T, SessionError> {
    audited_as(audit, "start_history", HISTORY_TARGET, action)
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
