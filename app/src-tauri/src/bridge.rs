//! What the interface may ask the core to do. Nothing here needs a window.
//!
//! No command takes a path or a host, the only address is the one `link_open`
//! checks, and the key only travels inwards.

mod chat;
mod clipboard;
mod folder;
mod host;
mod links;
mod memory;
mod mode;
mod model;
mod provider;
mod proxy;
mod screen;
mod settings;
mod skills;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use evren_client::auth::{ApiKey, ApiKeyError};
use evren_client::client::EvrenClient;
use evren_client::error::EvrenError;
use evren_client::keystore::KeyStoreError;
use evren_client::terms::{
    ConsentUnavailable, TermsConsent, TermsDecision, TermsError, TermsOutcome, TermsPrompt,
};
use evren_policy::audit::{ACCEPT_TERMS_TOOL, AuditLog, Outcome, terms_target};
use evren_policy::config::{AdminPolicyError, PolicyConfig};
use evren_policy::settings::{UserSettings, data_dir};

pub use chat::{
    ChatEnd, ChatEvent, Chats, DeletedChat, HideAdded, HideList, OpenedChat, Sink, Target,
};
pub use clipboard::KeyFound;
pub use folder::{Dropped, Folder};
use host::Host;
pub use host::Keys;
pub use memory::Record;
pub use model::ModelChoice;
pub use provider::{ProviderForm, ProviderHost, ProviderInfo};
pub use proxy::ProxyStatus;
pub use screen::{ScreenStatus, ScreenWindow};
use serde::Serialize;
pub use settings::Status;
pub use skills::{SkillList, SkillPreview};
use zeroize::Zeroizing;

/// The longest text taken for a key; real ones are far shorter.
const MAX_KEY_BYTES: usize = 4096;

/// The only way an error reaches the interface. `message` can be shown as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandError {
    pub code: &'static str,
    pub message: String,
}

impl CommandError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn unexpected() -> Self {
        Self::new(
            "unexpected",
            "Beklenmeyen bir sorun oldu. Biraz sonra tekrar dene.",
        )
    }

    fn terms_required(message: &str) -> Self {
        Self::new("terms_required", message)
    }
}

impl From<KeyStoreError> for CommandError {
    fn from(error: KeyStoreError) -> Self {
        Self::new("key_store", error.to_string())
    }
}

impl From<EvrenError> for CommandError {
    fn from(error: EvrenError) -> Self {
        let (code, message) = match error {
            EvrenError::Connection => (
                "offline",
                "EVREN'e erişilemiyor. Anahtarını kontrol et veya bağlantıyı test et. \
                 Sorun sürerse BT birimine veya amirine bildir.",
            ),
            // The gateway documents no `code` for a refused key, only the status.
            EvrenError::Unexpected { status: 401 } => (
                "key_rejected",
                "EVREN bu anahtarı kabul etmedi. Portaldan yeni bir anahtar alıp tekrar gir.",
            ),
            EvrenError::TermsNotAccepted => (
                "terms_required",
                "Devam etmek için EVREN kullanım şartlarını okuyup onaylaman gerekiyor.",
            ),
            EvrenError::InsufficientCredits => (
                "no_credit",
                "EVREN kredin yetmiyor. Kredi Merkezi'nden hesabını kontrol et.",
            ),
            EvrenError::RateLimited { .. }
            | EvrenError::ModelCapacityExhausted { .. }
            | EvrenError::ServiceBusy { .. } => {
                ("busy", "EVREN şu anda yoğun. Biraz bekleyip tekrar dene.")
            }
            EvrenError::ProxyAuthRequired => ("proxy_auth", error.user_message()),
            EvrenError::Policy(problem) => return Self::new("policy", problem.to_string()),
            EvrenError::ExecutionUnknown
            | EvrenError::Unexpected { .. }
            | EvrenError::InvalidModelId => return Self::unexpected(),
        };
        Self::new(code, message)
    }
}

impl From<TermsError> for CommandError {
    fn from(error: TermsError) -> Self {
        match error {
            TermsError::Request(inner) => inner.into(),
            TermsError::VersionChanged => Self::terms_required(CHANGED),
            other => Self::new("unexpected", other.to_string()),
        }
    }
}

const CHANGED: &str = "Kullanım şartları değişti. Onay gönderilmedi; yeni metni okuyup onayla.";

#[derive(Debug, Serialize)]
pub struct Terms {
    pub accepted: bool,
    pub version: u64,
    pub text: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ModelInfo {
    pub id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaInfo {
    pub remaining_tokens: Option<u64>,
}

type Connect = dyn Fn(ApiKey) -> Result<EvrenClient, EvrenError> + Send + Sync;

pub struct Bridge {
    host: Host,
    keys: Arc<dyn Keys>,
    connect: Arc<Connect>,
    /// Policy and the user's choices are read once, at start.
    policy: PolicyConfig,
    policy_problem: Option<AdminPolicyError>,
    rules: settings::Rules,
    choices: Mutex<UserSettings>,
    data_dir: Option<PathBuf>,
    folders: folder::Folders,
    previewed: Mutex<Option<skills::Previewed>>,
    /// The terms text last handed to the interface: the only one that can be accepted.
    shown: Mutex<Option<TermsPrompt>>,
    chat: chat::Chat,
    mode: mode::ModeSwitch,
    screen: screen::Handles,
}

/// Records what the terms flow showed and never accepts.
struct Read(Mutex<Option<TermsPrompt>>);

impl TermsConsent for Read {
    async fn request_consent(
        &self,
        prompt: &TermsPrompt,
    ) -> Result<Option<TermsDecision>, ConsentUnavailable> {
        *lock(&self.0) = Some(prompt.clone());
        Ok(None)
    }
}

/// Accepts only the very text the user was shown, and only once that is on record.
struct Accept<'a> {
    shown: &'a TermsPrompt,
    audit: &'a AuditLog,
    recorded: Mutex<bool>,
}

impl TermsConsent for Accept<'_> {
    async fn request_consent(
        &self,
        prompt: &TermsPrompt,
    ) -> Result<Option<TermsDecision>, ConsentUnavailable> {
        if prompt != self.shown {
            return Ok(None);
        }
        self.audit
            .record(
                ACCEPT_TERMS_TOOL,
                &terms_target(prompt.version()),
                Outcome::Requested,
            )
            .map_err(|_| ConsentUnavailable)?;
        *lock(&self.recorded) = true;
        Ok(Some(TermsDecision::Accept))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs a call that may block (keychain, policy file, disk) off the async threads.
async fn blocking<T: Send + 'static>(
    call: impl FnOnce() -> T + Send + 'static,
) -> Result<T, CommandError> {
    tauri::async_runtime::spawn_blocking(call)
        .await
        .map_err(|_| CommandError::unexpected())
}

impl Bridge {
    pub fn native() -> Self {
        let data_dir = data_dir();
        let settings = data_dir
            .as_deref()
            .map(UserSettings::load)
            .unwrap_or_default();
        let policy = PolicyConfig::load(None);
        Self::new(
            Arc::new(host::NativeKeys),
            Arc::new(EvrenClient::new),
            Host::native(),
            &policy,
            settings,
            data_dir,
        )
    }

    fn new(
        keys: Arc<dyn Keys>,
        connect: Arc<Connect>,
        host: Host,
        policy: &PolicyConfig,
        settings: UserSettings,
        data_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            host,
            keys,
            connect,
            policy: policy.clone(),
            policy_problem: policy.admin_error(),
            rules: settings::Rules::new(policy),
            choices: Mutex::new(settings),
            data_dir,
            folders: folder::Folders::default(),
            previewed: Mutex::new(None),
            shown: Mutex::new(None),
            chat: chat::Chat::default(),
            mode: mode::ModeSwitch::default(),
            screen: screen::Handles::default(),
        }
    }

    /// Checks the form of the key and keeps it. `terms` is the first call that
    /// shows whether EVREN accepts it.
    pub async fn key_save(&self, key: Zeroizing<String>) -> Result<(), CommandError> {
        self.store_key(parse_key(&key)?).await
    }

    async fn store_key(&self, key: ApiKey) -> Result<(), CommandError> {
        drop(lock(&self.shown).take());
        self.end_session().await;
        let keys = Arc::clone(&self.keys);
        Ok(blocking(move || keys.save(&key)).await??)
    }

    pub async fn key_delete(&self) -> Result<(), CommandError> {
        drop(lock(&self.shown).take());
        self.end_session().await;
        let keys = Arc::clone(&self.keys);
        Ok(blocking(move || keys.delete()).await??)
    }

    async fn client(&self) -> Result<EvrenClient, CommandError> {
        if let Some(problem) = self.policy_problem {
            return Err(EvrenError::Policy(problem).into());
        }
        let keys = Arc::clone(&self.keys);
        let connect = Arc::clone(&self.connect);
        blocking(move || {
            let key = keys.load()?.ok_or_else(|| {
                CommandError::new("not_signed_in", "Önce EVREN anahtarını girmelisin.")
            })?;
            Ok(connect(key)?)
        })
        .await?
    }

    pub async fn terms(&self) -> Result<Terms, CommandError> {
        let client = self.client().await?;
        let read = Read(Mutex::new(None));
        let result = client.run_terms_flow(&read).await;
        let prompt = lock(&read.0).take();
        match (result, prompt) {
            (Ok(TermsOutcome::AlreadyAccepted { version }), _) => Ok(Terms {
                accepted: true,
                version,
                text: None,
            }),
            (Err(TermsError::NoResponse), Some(prompt)) => {
                let terms = Terms {
                    accepted: false,
                    version: prompt.version(),
                    text: Some(prompt.text().to_owned()),
                };
                *lock(&self.shown) = Some(prompt);
                Ok(terms)
            }
            (Err(error), _) => Err(error.into()),
            (Ok(TermsOutcome::Accepted { .. }), _) => Err(CommandError::unexpected()),
        }
    }

    pub async fn terms_accept(&self, version: u64) -> Result<(), CommandError> {
        let shown = lock(&self.shown)
            .clone()
            .filter(|shown| shown.version() == version)
            .ok_or_else(|| {
                CommandError::terms_required("Onaylamadan önce güncel şart metnini okumalısın.")
            })?;
        let client = self.client().await?;
        let audit = self.open_audit().await?;
        let consent = Accept {
            shown: &shown,
            audit: &audit,
            recorded: Mutex::new(false),
        };
        let result = client.run_terms_flow(&consent).await;
        let recorded = *lock(&consent.recorded);
        if recorded {
            let outcome = if result.is_ok() {
                Outcome::Done
            } else {
                Outcome::Failed
            };
            let _ = audit.record(ACCEPT_TERMS_TOOL, &terms_target(version), outcome);
        }
        match result {
            Ok(
                TermsOutcome::Accepted { version: current }
                | TermsOutcome::AlreadyAccepted { version: current },
            ) if current == version => Ok(()),
            // The text differs from the one shown, so nothing was sent.
            Ok(_) | Err(TermsError::NoResponse) => Err(CommandError::terms_required(CHANGED)),
            Err(error) => Err(error.into()),
        }
    }

    async fn open_audit(&self) -> Result<AuditLog, CommandError> {
        let data_dir = self.data_dir.clone();
        blocking(move || {
            let data_dir = data_dir?;
            std::fs::create_dir_all(&data_dir).ok()?;
            AuditLog::open(&data_dir.join("audit.jsonl")).ok()
        })
        .await?
        .ok_or_else(|| {
            CommandError::new(
                "unexpected",
                "Onayın kaydı tutulamadığı için gönderilmedi. Sorun sürerse BT birimine bildir.",
            )
        })
    }

    /// The audit log for a change the user asked for; without it nothing changes.
    async fn change_audit(&self) -> Result<AuditLog, CommandError> {
        self.open_audit().await.map_err(|_| {
            CommandError::new(
                "unexpected",
                "İşlemin kaydı tutulamadığı için yapılmadı. Sorun sürerse BT birimine bildir.",
            )
        })
    }

    pub async fn models(&self) -> Result<Vec<ModelInfo>, CommandError> {
        let models = self.client().await?.list_models().await?;
        Ok(models
            .into_iter()
            .filter(|model| model.supports_tools())
            .map(|model| ModelInfo { id: model.id })
            .collect())
    }

    pub async fn quota(&self) -> Result<QuotaInfo, CommandError> {
        // The quota is EVREN's and says nothing about another provider.
        #[cfg(feature = "open-providers")]
        if matches!(self.chosen_provider().await, Ok(Some(_))) {
            return Ok(QuotaInfo {
                remaining_tokens: None,
            });
        }
        let quota = self.client().await?.get_quota().await?;
        Ok(QuotaInfo {
            remaining_tokens: quota.remaining_tokens,
        })
    }
}

fn parse_key(text: &str) -> Result<ApiKey, CommandError> {
    let invalid = || {
        CommandError::new(
            "invalid_key",
            "Bu bir EVREN anahtarına benzemiyor. evren_llm_ ile başlayan anahtarın tamamını yapıştır.",
        )
    };
    // Pasting often brings a space or a line break along.
    let text = text.trim();
    if text.len() > MAX_KEY_BYTES {
        return Err(invalid());
    }
    ApiKey::new(text).map_err(|error| match error {
        ApiKeyError::PlatformKeyNotAccepted => CommandError::new(
            "wrong_key_type",
            "Bu bir platform anahtarı (evren_plt_). Burada evren_llm_ ile başlayan anahtar gerekiyor.",
        ),
        ApiKeyError::Empty | ApiKeyError::InvalidPrefix | ApiKeyError::InvalidHeaderValue => {
            invalid()
        }
    })
}

#[cfg(test)]
mod tests;
