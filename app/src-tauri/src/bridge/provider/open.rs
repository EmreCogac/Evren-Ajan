use std::sync::Arc;

use evren_core::session::AgentSession;
use evren_policy::audit::{AuditLog, Outcome};
use evren_policy::config::OpenMode;
use evren_policy::http::open::{OpenHttpClient, ProviderAddress};
use evren_policy::provider::{ProviderKind, ProviderSettings};
use evren_providers::{ProviderError, ProviderKey, strings};
use zeroize::Zeroizing;

use super::super::chat::{Gate, session_error};
use super::super::mode::available;
use super::super::{Bridge, CommandError, blocking};
use super::{ProviderForm, ProviderHost, ProviderInfo};

const SAVE: &str = "provider_save";
const DELETE: &str = "provider_delete";
const TEST: &str = "provider_test";
const USE: &str = "provider_use";
/// Audit records never name the provider.
const TARGET: &str = "ek sağlayıcı";

/// A provider that is complete: its settings and the key saved for its address.
pub(in super::super) struct Chosen {
    pub settings: ProviderSettings,
    key: Zeroizing<String>,
}

fn refused(message: &str) -> CommandError {
    CommandError::new("refused", message)
}

fn failed(error: ProviderError) -> CommandError {
    refused(error.user_message())
}

fn kind_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::OpenAi => "openai",
        ProviderKind::Anthropic => "anthropic",
    }
}

fn parse_kind(name: &str) -> Result<ProviderKind, CommandError> {
    match name {
        "openai" => Ok(ProviderKind::OpenAi),
        "anthropic" => Ok(ProviderKind::Anthropic),
        _ => Err(CommandError::unexpected()),
    }
}

fn parse_address(text: &str) -> Result<ProviderAddress, CommandError> {
    ProviderAddress::parse(text.trim()).map_err(|_| refused(strings::BAD_ADDRESS))
}

fn outcome<T, E>(result: &Result<T, E>) -> Outcome {
    if result.is_ok() {
        Outcome::Done
    } else {
        Outcome::Failed
    }
}

fn requested(audit: &AuditLog, action: &str) -> Result<(), CommandError> {
    audit
        .record(action, TARGET, Outcome::Requested)
        .map_err(|_| CommandError::unexpected())
}

impl Bridge {
    fn open_proof(&self) -> Result<OpenMode, CommandError> {
        self.policy_now()
            .open_mode()
            .ok_or_else(|| CommandError::new("locked", strings::NEEDS_OPEN))
    }

    /// The provider a new conversation goes to: `None` outside Open Mode and
    /// while none is complete.
    pub(in super::super) async fn chosen_provider(&self) -> Result<Option<Chosen>, CommandError> {
        if self.policy_now().open_mode().is_none() {
            return Ok(None);
        }
        let Some(data_dir) = self.data_dir.clone() else {
            return Ok(None);
        };
        let keys = Arc::clone(&self.host.provider_keys);
        Ok(blocking(move || {
            let Some(settings) = ProviderSettings::load(&data_dir) else {
                return Ok(None);
            };
            keys.load(&settings.address)
                .map(|key| key.map(|key| Chosen { settings, key }))
        })
        .await??)
    }

    async fn open_client(
        &self,
        proof: OpenMode,
        address: ProviderAddress,
    ) -> Result<OpenHttpClient, CommandError> {
        let connect = Arc::clone(&self.host.open_connect);
        blocking(move || connect(proof, address))
            .await?
            .map_err(|error| failed(error.into()))
    }

    /// Hands a new session to the provider. EVREN is never used in its place.
    pub(in super::super) async fn hand_over(
        &self,
        session: &mut AgentSession<Gate>,
        chosen: &Chosen,
    ) -> Result<String, CommandError> {
        let proof = self.open_proof()?;
        let address = parse_address(&chosen.settings.address)?;
        let host = address.host();
        let client = self.open_client(proof, address).await?;
        let key = ProviderKey::new(chosen.key.as_str()).map_err(failed)?;
        let model =
            evren_providers::connect(chosen.settings.kind, client, key, &chosen.settings.model)
                .map_err(failed)?;
        let audit = self.change_audit().await?;
        requested(&audit, USE)?;
        let used = session.use_provider(model).await;
        let _ = audit.record(USE, TARGET, outcome(&used));
        used.map_err(session_error)?;
        Ok(format!("{} {host}", strings::ANSWERED_BY))
    }

    pub async fn provider_get(&self) -> Result<Option<ProviderInfo>, CommandError> {
        available()?;
        let Some(data_dir) = self.data_dir.clone() else {
            return Ok(None);
        };
        let keys = Arc::clone(&self.host.provider_keys);
        blocking(move || {
            let settings = ProviderSettings::load(&data_dir)?;
            let address = ProviderAddress::parse(&settings.address).ok()?;
            Some(ProviderInfo {
                kind: kind_name(settings.kind),
                host: address.host(),
                lookalike: address.is_lookalike(),
                // A store that cannot be read shows as a key to enter again.
                has_key: keys.load(&settings.address).is_ok_and(|key| key.is_some()),
                address: settings.address,
                model: settings.model,
            })
        })
        .await
    }

    pub fn provider_preview(&self, address: &str) -> Result<ProviderHost, CommandError> {
        available()?;
        let address = parse_address(address)?;
        Ok(ProviderHost {
            host: address.host(),
            lookalike: address.is_lookalike(),
        })
    }

    /// The address and the key to use for what was typed. A saved key is used
    /// only for the address it was saved for.
    async fn checked(
        &self,
        form: ProviderForm,
    ) -> Result<(ProviderKind, ProviderAddress, Zeroizing<String>), CommandError> {
        let kind = parse_kind(&form.kind)?;
        let address = parse_address(&form.address)?;
        if form.host != address.host() {
            return Err(refused(strings::HOST_UNCONFIRMED));
        }
        let typed = form
            .key
            .as_deref()
            .map(|key| Zeroizing::new(key.trim().to_owned()))
            .filter(|key| !key.is_empty());
        let key = match typed {
            Some(key) => key,
            None => {
                let keys = Arc::clone(&self.host.provider_keys);
                let bound = address.as_str().to_owned();
                blocking(move || keys.load(&bound))
                    .await??
                    .ok_or_else(|| refused(strings::KEY_NEEDED))?
            }
        };
        // Also refuses an EVREN key.
        ProviderKey::new(key.as_str()).map_err(failed)?;
        Ok((kind, address, key))
    }

    /// Asks the provider for its models. Sends the key and no text of the user.
    pub async fn provider_test(&self, form: ProviderForm) -> Result<Vec<String>, CommandError> {
        available()?;
        let proof = self.open_proof()?;
        let (kind, address, key) = self.checked(form).await?;
        let client = self.open_client(proof, address).await?;
        let key = ProviderKey::new(key.as_str()).map_err(failed)?;
        let audit = self.change_audit().await?;
        requested(&audit, TEST)?;
        let models = evren_providers::list_models(kind, &client, &key).await;
        let _ = audit.record(TEST, TARGET, outcome(&models));
        models.map_err(failed)
    }

    /// Saves the provider. The conversation under way ends.
    pub async fn provider_save(
        &self,
        form: ProviderForm,
        model: String,
    ) -> Result<(), CommandError> {
        available()?;
        let _one = self.mode.changing.lock().await;
        self.open_proof()?;
        let mut slot = self.quiet().await?;
        let (kind, address, key) = self.checked(form).await?;
        let model = model.trim();
        if !evren_providers::valid_model(model) || model.contains(['"', '\\']) {
            return Err(refused(strings::BAD_MODEL));
        }
        let settings = ProviderSettings::new(kind, &address, model)
            .ok_or_else(|| refused(strings::BAD_ADDRESS))?;
        let audit = self.change_audit().await?;
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let keys = Arc::clone(&self.host.provider_keys);
        blocking(move || {
            requested(&audit, SAVE)?;
            let saved = keys
                .save(&settings.address, &key)
                .map_err(CommandError::from)
                .and_then(|()| {
                    settings
                        .save(&data_dir)
                        .map_err(|error| CommandError::new("unexpected", error.to_string()))
                });
            let _ = audit.record(SAVE, TARGET, outcome(&saved));
            saved
        })
        .await??;
        slot.end();
        Ok(())
    }

    /// Removes the provider and its key. Allowed in either mode.
    pub async fn provider_delete(&self) -> Result<(), CommandError> {
        available()?;
        let _one = self.mode.changing.lock().await;
        let mut slot = self.quiet().await?;
        // Removing a key is not held up by a log that cannot be written.
        let audit = self.open_audit().await.ok();
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let keys = Arc::clone(&self.host.provider_keys);
        blocking(move || {
            let record = |outcome| {
                if let Some(audit) = &audit {
                    let _ = audit.record(DELETE, TARGET, outcome);
                }
            };
            record(Outcome::Requested);
            let settings = ProviderSettings::delete(&data_dir)
                .map_err(|error| CommandError::new("unexpected", error.to_string()));
            let key = keys.delete().map_err(CommandError::from);
            let deleted = settings.and(key);
            record(outcome(&deleted));
            deleted
        })
        .await??;
        slot.end_provider();
        Ok(())
    }
}
