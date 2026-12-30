//! Using a model other than EVREN's, only in a build made for it.

use evren_policy::{approval::Approver, config::PolicyConfig};
use evren_providers::{ProviderModel, strings};

use super::{AgentSession, SessionError, is_screen_tool};
use crate::model::SessionModel;

/// Keeps the provider strings in the program, so that CI can tell an open
/// build from a public one by looking at the file.
pub(super) fn mark_build() {
    std::hint::black_box(evren_providers::BUILD_STRINGS);
}

impl<A: Approver + Sync> AgentSession<A> {
    /// Takes over the mode as it is now. `false` means that this conversation
    /// is with another provider and may not go on: drop the session.
    #[must_use]
    pub fn apply_mode(&mut self, policy: PolicyConfig) -> bool {
        self.policy = policy;
        self.policy.open_mode().is_some() || self.evren().is_some()
    }

    /// Talks to `model` from a new, unsaved conversation on. Refused unless the
    /// resolved mode is Open. Nothing said to EVREN so far goes to `model`, and
    /// neither do the memory notes. Masking stays as it is. OCR and the quota
    /// belong to EVREN and are not available, the screen tools neither: what a
    /// window shows goes to EVREN only. Such a conversation is never saved. To
    /// return to EVREN, start a new session.
    pub async fn use_provider(
        &mut self,
        model: Box<dyn ProviderModel>,
    ) -> Result<(), SessionError> {
        if self.policy.open_mode().is_none() {
            return Err(SessionError::Locked(strings::MODE_CLOSED));
        }
        // First: if this fails, the old conversation stays with EVREN.
        self.new_chat().await?;
        self.agent.change_tools(|registry| {
            registry.retain(|name| name != "ocr" && !is_screen_tool(name))
        });
        self.screen_in_use = false;
        self.drop_memory();
        *self.agent.model_mut().inner_mut() = SessionModel::Other(model);
        self.notices.push(strings::EVREN_ONLY.to_owned());
        if self.memory().enabled {
            self.notices.push(strings::NO_MEMORY_HERE.to_owned());
        }
        Ok(())
    }
}
