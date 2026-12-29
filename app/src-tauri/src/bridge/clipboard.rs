//! Taking the key from the clipboard. The clipboard is read only inside these
//! two calls, the key never goes to the interface, and nothing else is kept.

use std::sync::Arc;

use evren_client::auth::ApiKey;
use serde::Serialize;

use super::{Bridge, CommandError, MAX_KEY_BYTES, blocking};

#[derive(Debug, Serialize)]
pub struct KeyFound {
    pub found: bool,
}

impl Bridge {
    /// The clipboard's content if all of it is one key.
    async fn clipboard_key(&self) -> Result<Option<ApiKey>, CommandError> {
        let read = Arc::clone(&self.host.clipboard);
        blocking(move || {
            let content = read()?;
            let text = content.trim();
            if text.len() > MAX_KEY_BYTES || text.contains(char::is_whitespace) {
                return None;
            }
            ApiKey::new(text).ok()
        })
        .await
    }

    pub async fn clipboard_key_find(&self) -> Result<KeyFound, CommandError> {
        Ok(KeyFound {
            found: self.clipboard_key().await?.is_some(),
        })
    }

    pub async fn clipboard_key_save(&self) -> Result<(), CommandError> {
        let key = self.clipboard_key().await?.ok_or_else(|| {
            CommandError::new(
                "not_found",
                "Panoda bir EVREN anahtarı yok. Anahtarı yeniden kopyala ya da kutuya yapıştır.",
            )
        })?;
        self.store_key(key).await
    }
}

#[cfg(test)]
mod tests;
