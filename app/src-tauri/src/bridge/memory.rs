//! What the agent remembers about the user, to see, correct and delete.

use std::sync::Arc;
use std::time::UNIX_EPOCH;

use evren_client::keystore::{HistoryKey, KeyStoreError};
use evren_core::history::KeyVault;
use evren_core::memory::{MemoryError, MemoryStore, RecordId, content};
use evren_policy::audit::{AuditLog, Outcome};
use serde::Serialize;
use zeroize::Zeroizing;

use super::{Bridge, CommandError, blocking};

/// The folder in the data folder that the command line uses as well.
const MEMORY_DIR: &str = "memory";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: String,
    pub section: &'static str,
    pub section_title: &'static str,
    pub text: String,
    /// Milliseconds since 1970.
    pub modified: u64,
}

struct Vault(Box<dyn KeyVault>);

impl KeyVault for Vault {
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

impl From<MemoryError> for CommandError {
    fn from(error: MemoryError) -> Self {
        let code = match error {
            MemoryError::InvalidRecordId | MemoryError::RecordNotFound => "not_found",
            MemoryError::EmptyText
            | MemoryError::RecordTooLarge
            | MemoryError::TooManyRecords
            | MemoryError::MemoryFull => "refused",
            MemoryError::KeyStore(_) => "key_store",
            _ => "unexpected",
        };
        Self::new(code, error.to_string())
    }
}

/// Records that `tool` was asked for, runs it and records how it went.
fn audited<T>(
    audit: &AuditLog,
    tool: &str,
    target: &str,
    action: impl FnOnce() -> Result<T, MemoryError>,
) -> Result<T, CommandError> {
    audit
        .record(tool, target, Outcome::Requested)
        .map_err(|_| CommandError::unexpected())?;
    let result = action();
    let outcome = if result.is_ok() {
        Outcome::Done
    } else {
        Outcome::Failed
    };
    let _ = audit.record(tool, target, outcome);
    Ok(result?)
}

impl Bridge {
    /// Runs `call` on the store, off the async threads.
    async fn with_memory<T: Send + 'static>(
        &self,
        call: impl FnOnce(&MemoryStore) -> Result<T, CommandError> + Send + 'static,
    ) -> Result<T, CommandError> {
        let data_dir = self.data_dir.clone().ok_or_else(CommandError::unexpected)?;
        let vault = Arc::clone(&self.host.vault);
        blocking(move || {
            let store = MemoryStore::open(data_dir.join(MEMORY_DIR), Vault(vault()?))?;
            call(&store)
        })
        .await?
    }

    /// Also works with memory switched off, so nothing is kept out of sight.
    pub async fn memory_list(&self) -> Result<Vec<Record>, CommandError> {
        self.with_memory(|store| {
            let records = store.list()?;
            Ok(records
                .iter()
                .map(|record| Record {
                    id: record.id().as_str().to_owned(),
                    section: record.section().name(),
                    section_title: record.section().title(),
                    text: record.text().to_owned(),
                    modified: record
                        .modified()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |time| time.as_millis() as u64),
                })
                .collect())
        })
        .await
    }

    pub async fn memory_replace(
        &self,
        id: String,
        text: Zeroizing<String>,
    ) -> Result<(), CommandError> {
        let state = self.memory_state();
        if !state.enabled {
            let code = if state.locked { "locked" } else { "refused" };
            return Err(CommandError::new(code, state.explanation));
        }
        let id = RecordId::new(id)?;
        content::check_storable(&text).map_err(|reason| CommandError::new("refused", reason))?;
        let audit = self.change_audit().await?;
        self.with_memory(move |store| {
            audited(&audit, "replace_memory", id.as_str(), || {
                store.replace(&id, &text).map(drop)
            })
        })
        .await
    }

    pub async fn memory_delete(&self, id: String) -> Result<(), CommandError> {
        let id = RecordId::new(id)?;
        let audit = self.change_audit().await?;
        self.with_memory(move |store| {
            audited(&audit, "delete_memory", id.as_str(), || store.delete(&id))
        })
        .await
    }

    pub async fn memory_clear(&self) -> Result<(), CommandError> {
        let audit = self.change_audit().await?;
        self.with_memory(move |store| {
            audited(&audit, "clear_memory", "hafıza", || store.clear_all())
        })
        .await
    }
}

#[cfg(test)]
mod tests;
