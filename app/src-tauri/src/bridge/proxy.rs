//! The user name and password of the institution's proxy. They only travel
//! inwards: the interface learns whether some are needed and saved, never more.

use std::sync::Arc;

use evren_client::error::EvrenError;
use evren_client::keystore::{KeyStoreError, ProxyStoreError};
use evren_policy::audit::Outcome;
use serde::Serialize;
use zeroize::Zeroizing;

use super::{Bridge, CommandError, blocking};

#[derive(Debug, Serialize)]
pub struct ProxyStatus {
    pub needed: bool,
    pub saved: bool,
}

impl From<ProxyStoreError> for CommandError {
    fn from(error: ProxyStoreError) -> Self {
        let code = match error {
            ProxyStoreError::Invalid => "refused",
            _ => "key_store",
        };
        Self::new(code, error.to_string())
    }
}

impl Bridge {
    pub async fn proxy_status(&self) -> Result<ProxyStatus, CommandError> {
        let proxy = Arc::clone(&self.host.proxy);
        blocking(move || {
            let needed = proxy.needed();
            let saved = match proxy.is_saved() {
                Ok(saved) => saved,
                // Shown as saved, so that it can be deleted.
                Err(
                    ProxyStoreError::CorruptEntry
                    | ProxyStoreError::Store(KeyStoreError::CorruptEntry),
                ) => true,
                Err(_) if !needed => false,
                Err(error) => return Err(error.into()),
            };
            Ok(ProxyStatus { needed, saved })
        })
        .await?
    }

    pub async fn proxy_save(
        &self,
        username: Zeroizing<String>,
        password: Zeroizing<String>,
    ) -> Result<(), CommandError> {
        if let Some(problem) = self.policy_problem {
            return Err(EvrenError::Policy(problem).into());
        }
        let proxy = Arc::clone(&self.host.proxy);
        let asked = Arc::clone(&proxy);
        if !blocking(move || asked.needed()).await? {
            return Err(CommandError::new(
                "refused",
                "Bu bilgisayarda parola gönderilebilecek güvenli (https) bir vekil sunucu \
                 ayarlı değil. Bilgiler kaydedilmedi.",
            ));
        }
        self.change_proxy("save_proxy_credentials", move || {
            proxy.save(&username, &password)
        })
        .await
    }

    pub async fn proxy_delete(&self) -> Result<(), CommandError> {
        let proxy = Arc::clone(&self.host.proxy);
        self.change_proxy("delete_proxy_credentials", move || proxy.delete())
            .await
    }

    /// Records the change, makes it and hands the next request a new client.
    async fn change_proxy(
        &self,
        action: &'static str,
        change: impl FnOnce() -> Result<(), ProxyStoreError> + Send + 'static,
    ) -> Result<(), CommandError> {
        // Held throughout, so no message goes out with the old client.
        let mut slot = self.quiet().await?;
        let audit = self.change_audit().await?;
        blocking(move || {
            const TARGET: &str = "vekil sunucu bilgileri";
            audit
                .record(action, TARGET, Outcome::Requested)
                .map_err(|_| CommandError::unexpected())?;
            let changed = change();
            let outcome = if changed.is_ok() {
                Outcome::Done
            } else {
                Outcome::Failed
            };
            let _ = audit.record(action, TARGET, outcome);
            changed.map_err(CommandError::from)
        })
        .await??;
        self.replace_client(&mut slot).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
