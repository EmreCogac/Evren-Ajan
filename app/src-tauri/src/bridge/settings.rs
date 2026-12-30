//! The switches the user may change, and the status that shows them.

use std::sync::Arc;

use evren_client::keystore::KeyStoreError;
use evren_policy::audit::Outcome;
use evren_policy::config::{PolicyConfig, SwitchState};
use evren_policy::settings::UserSettings;
use serde::Serialize;

use super::{Bridge, CommandError, blocking, lock};

/// What the administrator and the user's choice make of each switch.
pub(super) struct Rules {
    pub masking: Arc<dyn Fn(Option<bool>) -> SwitchState + Send + Sync>,
    pub memory: Arc<dyn Fn(Option<bool>) -> SwitchState + Send + Sync>,
    pub history: Arc<dyn Fn(Option<bool>) -> SwitchState + Send + Sync>,
}

impl Rules {
    pub(super) fn new(policy: &PolicyConfig) -> Self {
        let for_masking = policy.clone();
        let for_history = policy.clone();
        let policy = policy.clone();
        Self {
            masking: Arc::new(move |choice| for_masking.masking(choice)),
            memory: Arc::new(move |choice| policy.memory(choice)),
            history: Arc::new(move |choice| for_history.history(choice)),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Switch {
    pub enabled: bool,
    pub locked: bool,
    pub explanation: &'static str,
    /// The change waits for the next conversation.
    #[serde(rename = "nextChat", skip_serializing_if = "std::ops::Not::not")]
    pub next_chat: bool,
}

impl From<SwitchState> for Switch {
    fn from(state: SwitchState) -> Self {
        Self {
            enabled: state.enabled,
            locked: state.locked,
            explanation: state.explanation,
            next_chat: false,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub signed_in: bool,
    pub mode: &'static str,
    pub masking: Switch,
    pub memory: Switch,
    pub history: Switch,
    pub policy_problem: Option<String>,
    pub open_mode: super::mode::OpenModeStatus,
}

impl Bridge {
    pub(super) fn masking_state(&self) -> SwitchState {
        (self.rules.masking)(lock(&self.choices).masking)
    }

    pub(super) fn memory_state(&self) -> SwitchState {
        (self.rules.memory)(lock(&self.choices).memory)
    }

    pub(super) fn history_state(&self) -> SwitchState {
        (self.rules.history)(lock(&self.choices).history)
    }

    pub async fn status(&self) -> Result<Status, CommandError> {
        let keys = Arc::clone(&self.keys);
        let signed_in = match blocking(move || keys.load().map(|key| key.is_some())).await? {
            Ok(signed_in) => signed_in,
            // Entering the key again replaces the damaged entry.
            Err(KeyStoreError::CorruptEntry) => false,
            Err(error) => return Err(error.into()),
        };
        let (masking_waits, memory_waits) = self.chat.pending();
        #[cfg_attr(not(feature = "open-providers"), allow(unused_mut))]
        let mut open_mode = self.open_mode_status();
        #[cfg(feature = "open-providers")]
        {
            open_mode.provider = matches!(self.chosen_provider().await, Ok(Some(_)));
        }
        Ok(Status {
            signed_in,
            mode: self.mode_name(),
            masking: Switch {
                next_chat: masking_waits,
                ..self.masking_state().into()
            },
            memory: Switch {
                next_chat: memory_waits,
                ..self.memory_state().into()
            },
            history: self.history_state().into(),
            policy_problem: self.policy_problem.map(|problem| problem.to_string()),
            open_mode,
        })
    }

    /// Saves the choices and hands them to the open conversation; nothing is
    /// saved if one of them is locked.
    pub async fn settings_set(
        &self,
        masking: Option<bool>,
        memory: Option<bool>,
        history: Option<bool>,
    ) -> Result<Status, CommandError> {
        for (wanted, state) in [
            (masking, self.masking_state()),
            (memory, self.memory_state()),
            (history, self.history_state()),
        ] {
            if wanted.is_some() && state.locked {
                return Err(CommandError::new("locked", state.explanation));
            }
        }
        if masking.is_some() || memory.is_some() || history.is_some() {
            self.chat.gate.while_idle(|| ())?;
            self.save_choices(masking, memory, history).await?;
            self.apply_to_session().await?;
        }
        self.status().await
    }

    async fn save_choices(
        &self,
        masking: Option<bool>,
        memory: Option<bool>,
        history: Option<bool>,
    ) -> Result<(), CommandError> {
        let audit = self.change_audit().await?;
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let saved = blocking(move || {
            let changes: Vec<_> = [
                ("set_masking", masking),
                ("set_memory", memory),
                ("set_history", history),
            ]
            .into_iter()
            .filter_map(|(action, on)| Some((action, if on? { "açık" } else { "kapalı" })))
            .collect();
            let record = |outcome: Outcome| {
                changes
                    .iter()
                    .try_for_each(|(action, target)| audit.record(action, target, outcome))
            };
            record(Outcome::Requested).map_err(|_| CommandError::unexpected())?;
            let saved = UserSettings::update(&data_dir, |settings| {
                settings.masking = masking.or(settings.masking);
                settings.memory = memory.or(settings.memory);
                settings.history = history.or(settings.history);
            });
            let _ = record(if saved.is_ok() {
                Outcome::Done
            } else {
                Outcome::Failed
            });
            saved.map_err(|error| CommandError::new("unexpected", error.to_string()))
        })
        .await??;
        *lock(&self.choices) = saved;
        Ok(())
    }
}
