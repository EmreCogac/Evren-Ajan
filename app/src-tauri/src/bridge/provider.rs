//! The one other provider of Open Mode: add, test, delete. The key only travels
//! inwards. In a build without `open-providers` every command refuses.

use serde::Serialize;
use zeroize::Zeroizing;

use super::{Bridge, CommandError};

#[cfg(feature = "open-providers")]
mod open;
#[cfg(feature = "open-providers")]
pub(super) use open::Chosen;

/// What the page knows of the saved provider. Never the key.
#[cfg_attr(not(feature = "open-providers"), allow(dead_code))]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub kind: &'static str,
    pub address: String,
    pub host: String,
    pub lookalike: bool,
    pub model: String,
    pub has_key: bool,
}

/// The server a typed address leads to, for the user to confirm.
#[cfg_attr(not(feature = "open-providers"), allow(dead_code))]
#[derive(Debug, Serialize)]
pub struct ProviderHost {
    pub host: String,
    pub lookalike: bool,
}

/// What the user typed.
#[cfg_attr(not(feature = "open-providers"), allow(dead_code))]
pub struct ProviderForm {
    pub kind: String,
    pub address: String,
    /// Empty or absent means the key saved for this very address.
    pub key: Option<Zeroizing<String>>,
    /// The host name the user confirmed.
    pub host: String,
}

#[cfg(not(feature = "open-providers"))]
impl Bridge {
    pub async fn provider_get(&self) -> Result<Option<ProviderInfo>, CommandError> {
        Err(super::mode::no_open_mode())
    }

    pub fn provider_preview(&self, _address: &str) -> Result<ProviderHost, CommandError> {
        Err(super::mode::no_open_mode())
    }

    pub async fn provider_test(&self, _form: ProviderForm) -> Result<Vec<String>, CommandError> {
        Err(super::mode::no_open_mode())
    }

    pub async fn provider_save(
        &self,
        _form: ProviderForm,
        _model: String,
    ) -> Result<(), CommandError> {
        Err(super::mode::no_open_mode())
    }

    pub async fn provider_delete(&self) -> Result<(), CommandError> {
        Err(super::mode::no_open_mode())
    }
}

#[cfg(test)]
mod tests;
