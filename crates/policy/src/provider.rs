//! The one other provider the user added ("Açık Mod"), in `provider.toml` in
//! the app data directory: its kind, address and model. Its key is never here.
//! A file that is missing, damaged or not understood means no provider.

use std::{io, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    http::open::ProviderAddress,
    settings::{SettingsError, lock_for_reading, lock_for_writing, read_contents, replace_file},
};

const FILE_NAME: &str = "provider.toml";
const MAX_BYTES: u64 = 4 * 1024;
/// Together with the key this stays within one item of the credential store.
const MAX_ADDRESS_BYTES: usize = 200;
const MAX_MODEL_BYTES: usize = 256;

/// The protocol the provider speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    OpenAi,
    Anthropic,
}

impl ProviderKind {
    fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSettings {
    pub kind: ProviderKind,
    /// As [`ProviderAddress::as_str`] writes it; the key is bound to this text.
    pub address: String,
    pub model: String,
}

impl ProviderSettings {
    /// `None` unless the address and the model can be written and used.
    pub fn new(kind: ProviderKind, address: &ProviderAddress, model: &str) -> Option<Self> {
        let address = address.as_str();
        let model_is_plain = !model.is_empty()
            && model.len() <= MAX_MODEL_BYTES
            && !model
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '"' || c == '\\');
        (address.len() <= MAX_ADDRESS_BYTES && model_is_plain).then(|| Self {
            kind,
            address: address.to_owned(),
            model: model.to_owned(),
        })
    }

    pub fn load(data_dir: &Path) -> Option<Self> {
        if !data_dir.is_absolute() {
            return None;
        }
        let _locked = lock_for_reading(data_dir);
        let contents = read_contents(&data_dir.join(FILE_NAME), MAX_BYTES)?;
        let saved: Self = toml::from_str(&contents).ok()?;
        // Only what `save` would have written.
        let address = ProviderAddress::parse(&saved.address).ok()?;
        (Self::new(saved.kind, &address, &saved.model).as_ref() == Some(&saved)).then_some(saved)
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), SettingsError> {
        if !data_dir.is_absolute() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
        }
        let _locked = lock_for_writing(data_dir)?;
        let contents = format!(
            "kind = \"{}\"\naddress = \"{}\"\nmodel = \"{}\"\n",
            self.kind.name(),
            self.address,
            self.model
        );
        Ok(replace_file(data_dir, FILE_NAME, &contents)?)
    }

    /// Succeeds when there was none.
    pub fn delete(data_dir: &Path) -> Result<(), SettingsError> {
        if !data_dir.is_absolute() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
        }
        let _locked = lock_for_writing(data_dir)?;
        match std::fs::remove_file(data_dir.join(FILE_NAME)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_provider_comes_back_and_a_damaged_file_means_none() {
        let dir = std::env::temp_dir().join(format!("evren-provider-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(ProviderSettings::load(&dir), None);
        let address = ProviderAddress::parse("https://Provider.Example/v1/").unwrap();
        let saved = ProviderSettings::new(ProviderKind::Anthropic, &address, "model-1").unwrap();
        assert_eq!(saved.address, "https://provider.example/v1");
        saved.save(&dir).unwrap();
        assert_eq!(ProviderSettings::load(&dir), Some(saved.clone()));

        let path = dir.join(FILE_NAME);
        let good = std::fs::read_to_string(&path).unwrap();
        for damaged in [
            String::new(),
            "kind = \"openai\"".to_owned(),
            good.replace("anthropic", "other"),
            good.replace("https://", "http://"),
            good.replace("provider.example", "127.0.0.1"),
            good.replace("/v1", "/v1/"),
            good.replace("model-1", "two words"),
            format!("{good}key = \"x\"\n"),
            format!("{good}{}", "#".repeat(MAX_BYTES as usize)),
        ] {
            std::fs::write(&path, &damaged).unwrap();
            assert_eq!(ProviderSettings::load(&dir), None, "{damaged}");
        }

        ProviderSettings::delete(&dir).unwrap();
        ProviderSettings::delete(&dir).unwrap();
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_cannot_be_written_safely_is_not_a_provider() {
        let address = ProviderAddress::parse("https://provider.example").unwrap();
        for model in ["", "a b", "a\"b", "a\\b", "a\nb", &"m".repeat(257)] {
            let made = ProviderSettings::new(ProviderKind::OpenAi, &address, model);
            assert_eq!(made, None, "{model:?}");
        }
        let long = format!("https://provider.example/{}", "a".repeat(200));
        let long = ProviderAddress::parse(&long).unwrap();
        assert_eq!(
            ProviderSettings::new(ProviderKind::OpenAi, &long, "m"),
            None
        );
    }
}
