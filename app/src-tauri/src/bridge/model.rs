//! Which EVREN model answers: the user's saved pick, or "automatic".

use std::sync::atomic::Ordering;

use evren_client::client::EvrenClient;
use evren_client::error::EvrenError;
use evren_client::models::{Model, automatic_model};
use evren_policy::audit::Outcome;
use evren_policy::settings::{ModelId, UserSettings};
use serde::Serialize;

use super::chat::refused;
use super::{Bridge, CommandError, ModelInfo, blocking, lock};

pub(super) const GONE: &str = "Seçtiğin model artık kullanılamıyor; Otomatik'e döndüm.";
pub(super) const GONE_AFTER_SEND: &str = "Seçtiğin model artık kullanılamıyor; Otomatik'e döndüm. \
     Mesajını yeniden gönderebilirsin.";

#[derive(Debug, Serialize)]
pub struct ModelChoice {
    pub chosen: Option<String>,
    pub automatic: Option<String>,
    /// Empty if the list could not be read.
    pub models: Vec<ModelInfo>,
}

impl Bridge {
    /// The models that can be picked, as EVREN lists them now.
    async fn usable_models(&self, client: &EvrenClient) -> Result<Vec<Model>, EvrenError> {
        let mut models = client.list_models().await?;
        models.retain(|model| model.supports_tools() && ModelId::new(&model.id).is_some());
        lock(&self.chat.gone).take_if(|gone| models.iter().any(|model| model.id == *gone));
        lock(&self.chat.known).clone_from(&models);
        Ok(models)
    }

    /// Does not fail when EVREN cannot be asked: the saved pick is still shown,
    /// and sending says what is wrong.
    pub async fn model_choice(&self) -> Result<ModelChoice, CommandError> {
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let settings = self.saved_settings(data_dir).await?;
        let models = match self.client().await {
            Ok(client) => self.usable_models(&client).await.unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        Ok(ModelChoice {
            chosen: settings.model.map(|model| model.as_str().to_owned()),
            automatic: automatic_model(&models).map(str::to_owned),
            models: models
                .into_iter()
                .map(|model| ModelInfo { id: model.id })
                .collect(),
        })
    }

    /// `None` is automatic. Counts from the next message, also while an answer
    /// is being written.
    pub async fn model_set(&self, id: Option<String>) -> Result<(), CommandError> {
        let model = match id {
            None => None,
            Some(id) => {
                let refusal = || refused("Bu model seçilemiyor.");
                let model = ModelId::new(&id).ok_or_else(refusal)?;
                let listed = |models: &[Model]| models.iter().any(|model| model.id == id);
                if !listed(&lock(&self.chat.known)) {
                    let client = self.client().await?;
                    if !listed(&self.usable_models(&client).await?) {
                        return Err(refusal());
                    }
                }
                Some(model)
            }
        };
        self.save_model(move |settings| settings.model = model)
            .await
    }

    async fn save_model(
        &self,
        change: impl FnOnce(&mut UserSettings) + Send + 'static,
    ) -> Result<(), CommandError> {
        const ACTION: &str = "set_model";
        const TARGET: &str = "model";
        let audit = self.change_audit().await?;
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let saved = blocking(move || {
            audit
                .record(ACTION, TARGET, Outcome::Requested)
                .map_err(|_| CommandError::unexpected())?;
            let saved = UserSettings::update(&data_dir, change);
            let outcome = if saved.is_ok() {
                Outcome::Done
            } else {
                Outcome::Failed
            };
            let _ = audit.record(ACTION, TARGET, outcome);
            saved.map_err(|error| CommandError::new("unexpected", error.to_string()))
        })
        .await??;
        *lock(&self.choices) = saved;
        Ok(())
    }

    /// Goes back to automatic if `used` is still the saved pick; `false` if
    /// there was nothing to undo or it could not be saved.
    async fn forget_model(&self, used: &str) -> bool {
        let is_used =
            |settings: &UserSettings| settings.model.is_some_and(|model| model.as_str() == used);
        if !is_used(&lock(&self.choices)) {
            return false;
        }
        let wanted = used.to_owned();
        let saved = self
            .save_model(move |settings| {
                if settings.model.is_some_and(|model| model.as_str() == wanted) {
                    settings.model = None;
                }
            })
            .await
            .is_ok();
        if !saved {
            *lock(&self.chat.gone) = Some(used.to_owned());
        }
        saved
    }

    pub(super) async fn model_for_new_session(
        &self,
        client: &EvrenClient,
        saved: Option<ModelId>,
    ) -> Result<String, CommandError> {
        let usable = match self.usable_models(client).await {
            Ok(usable) => usable,
            // Without the list a saved pick still works.
            Err(error) => {
                return saved
                    .map(|model| model.as_str().to_owned())
                    .ok_or_else(|| error.into());
            }
        };
        if let Some(chosen) = saved
            && usable.iter().any(|model| model.id == chosen.as_str())
        {
            return Ok(chosen.as_str().to_owned());
        }
        let automatic = automatic_model(&usable)
            .ok_or_else(|| refused("Araç kullanabilen bir model bulunamadı."))?
            .to_owned();
        if let Some(gone) = saved
            && self.forget_model(gone.as_str()).await
        {
            self.chat.model_gone.store(true, Ordering::SeqCst);
        }
        Ok(automatic)
    }

    /// The automatic model for a conversation that is already open; `None`
    /// leaves it with the one it has.
    pub(super) async fn automatic_now(&self) -> Option<String> {
        let known = automatic_model(&lock(&self.chat.known)).map(str::to_owned);
        if known.is_some() {
            return known;
        }
        let client = self.client().await.ok()?;
        let usable = self.usable_models(&client).await.ok()?;
        automatic_model(&usable).map(str::to_owned)
    }

    /// Whether a refused request was about the saved pick, which is then given
    /// up. EVREN names no code for this and a proxy or filter can answer the
    /// same way, so the model must also be gone from a fresh list.
    pub(super) async fn model_refused(&self, used: &str, status: u16) -> bool {
        if !matches!(status, 400 | 403 | 404) {
            return false;
        }
        // What is remembered may be out of date.
        lock(&self.chat.known).clear();
        let Ok(client) = self.client().await else {
            return false;
        };
        match self.usable_models(&client).await {
            Ok(usable) if !usable.iter().any(|model| model.id == used) => {}
            _ => return false,
        }
        self.forget_model(used).await
    }
}
