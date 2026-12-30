//! Switching between Secure Mode and Open Mode. What a choice amounts to is
//! decided in `evren_policy::config`; this only takes the consent and saves it.
//! In a build without `open-providers` both switches refuse.

use std::sync::atomic::{AtomicBool, Ordering};

use evren_policy::audit::Outcome;
use evren_policy::config::{Mode, OPEN_WARNING_VERSION, PolicyConfig};
use evren_policy::settings::UserSettings;
use serde::Serialize;

use super::{Bridge, CommandError, blocking, lock};

const ON: &str = "open_mode_on";
const OFF: &str = "open_mode_off";
const LOCKED: &str = "Açık Mod, kurumun BT birimi tarafından kapatılmış; bu bilgisayarda \
                      açılamaz. Değişiklik için BT birimine sor.";
const NOT_SAVED: &str = "Güvenli Mod'a döndün, ama seçimin kaydedilemedi. Programı yeniden \
                         açınca modu kontrol et.";

#[derive(Default)]
pub(super) struct ModeSwitch {
    /// The user went back: holds even if that could not be saved.
    left: AtomicBool,
    /// One change at a time, so a slow "on" cannot undo a later "off".
    pub(super) changing: tokio::sync::Mutex<()>,
}

#[derive(Debug, Serialize)]
pub struct OpenModeStatus {
    /// This build can switch at all.
    pub available: bool,
    /// The administrator does not permit it.
    pub locked: bool,
    /// Another provider is set up; until then everything goes to EVREN.
    pub provider: bool,
}

pub(super) fn no_open_mode() -> CommandError {
    CommandError::new("refused", "Bu sürümde Açık Mod yoktur.")
}

pub(super) fn available() -> Result<(), CommandError> {
    if cfg!(feature = "open-providers") {
        Ok(())
    } else {
        Err(no_open_mode())
    }
}

impl Bridge {
    /// The policy with the user's choice as it is now.
    pub(super) fn policy_now(&self) -> PolicyConfig {
        // Asked of this crate's feature too: in one build of the whole
        // workspace the policy crate has the feature without the app having it.
        let accepted = if !cfg!(feature = "open-providers") || self.mode.left.load(Ordering::SeqCst)
        {
            None
        } else {
            lock(&self.choices).open_warning
        };
        self.policy.with_user_choice(accepted)
    }

    pub(super) fn mode_name(&self) -> &'static str {
        match self.policy_now().mode() {
            Mode::Secure => "secure",
            Mode::Open => "open",
        }
    }

    pub(super) fn open_mode_status(&self) -> OpenModeStatus {
        OpenModeStatus {
            available: cfg!(feature = "open-providers"),
            locked: !self.policy.open_permitted(),
            provider: false,
        }
    }

    /// `version` is that of the warning the user has just agreed to.
    pub async fn open_mode_on(&self, version: u64) -> Result<(), CommandError> {
        available()?;
        let _one = self.mode.changing.lock().await;
        if !self.policy.open_permitted() {
            return Err(CommandError::new("locked", LOCKED));
        }
        if version != u64::from(OPEN_WARNING_VERSION) {
            return Err(CommandError::new(
                "refused",
                "Uyarı metni değişmiş. Programı kapatıp açtıktan sonra yeni metni oku.",
            ));
        }
        #[cfg_attr(not(feature = "open-providers"), allow(unused_mut, unused_variables))]
        let mut slot = self.quiet().await?;
        let audit = self.change_audit().await?;
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let saved = blocking(move || {
            let target = format!("uyarı sürümü {OPEN_WARNING_VERSION}");
            audit
                .record(ON, &target, Outcome::Requested)
                .map_err(|_| CommandError::unexpected())?;
            let saved = UserSettings::update(&data_dir, |settings| {
                settings.open_warning = Some(OPEN_WARNING_VERSION);
            });
            let outcome = if saved.is_ok() {
                Outcome::Done
            } else {
                Outcome::Failed
            };
            let _ = audit.record(ON, &target, outcome);
            saved.map_err(|error| CommandError::new("unexpected", error.to_string()))
        })
        .await??;
        *lock(&self.choices) = saved;
        self.mode.left.store(false, Ordering::SeqCst);
        // With a provider set up the next message goes there, so the EVREN
        // conversation ends here.
        #[cfg(feature = "open-providers")]
        if !matches!(self.chosen_provider().await, Ok(None)) {
            slot.end();
        }
        Ok(())
    }

    /// Back to Secure Mode, whatever the policy and the files say. It takes
    /// effect even when it cannot be recorded or saved; the answer is then
    /// what the user has to be told.
    pub async fn open_mode_off(&self) -> Result<Option<String>, CommandError> {
        available()?;
        let _one = self.mode.changing.lock().await;
        let mut slot = self.quiet().await?;
        self.mode.left.store(true, Ordering::SeqCst);
        lock(&self.choices).open_warning = None;
        self.follow_mode(&mut slot);
        drop(slot);
        // Going back is never blocked by a log that cannot be written.
        let audit = self.open_audit().await.ok();
        let data_dir = self.data_dir.clone();
        let saved = blocking(move || {
            let record = |outcome| {
                if let Some(audit) = &audit {
                    let _ = audit.record(OFF, "güvenli mod", outcome);
                }
            };
            record(Outcome::Requested);
            let saved = data_dir.and_then(|data_dir| {
                UserSettings::update(&data_dir, |settings| settings.open_warning = None).ok()
            });
            record(if saved.is_some() {
                Outcome::Done
            } else {
                Outcome::Failed
            });
            saved
        })
        .await?;
        Ok(match saved {
            Some(saved) => {
                *lock(&self.choices) = saved;
                None
            }
            None => Some(NOT_SAVED.to_owned()),
        })
    }
}

#[cfg(test)]
mod tests;
