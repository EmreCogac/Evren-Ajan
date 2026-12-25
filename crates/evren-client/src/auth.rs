use std::{fmt, str::FromStr};

use zeroize::Zeroize;

const LLM_KEY_PREFIX: &str = "evren_llm_";
const PLATFORM_KEY_PREFIX: &str = "evren_plt_";

/// An EVREN LLM API key validated for use as an HTTP header value.
pub struct ApiKey(String);

/// Reasons an API key was rejected before it could be used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApiKeyError {
    Empty,
    PlatformKeyNotAccepted,
    InvalidPrefix,
    InvalidHeaderValue,
}

impl ApiKey {
    /// Validates an EVREN LLM key without logging or retaining any invalid input.
    pub fn new(value: impl AsRef<str>) -> Result<Self, ApiKeyError> {
        let value = value.as_ref();

        if value.is_empty() {
            return Err(ApiKeyError::Empty);
        }
        if value.starts_with(PLATFORM_KEY_PREFIX) {
            return Err(ApiKeyError::PlatformKeyNotAccepted);
        }
        if !value.starts_with(LLM_KEY_PREFIX) {
            return Err(ApiKeyError::InvalidPrefix);
        }
        if value[LLM_KEY_PREFIX.len()..].is_empty()
            || !value.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
        {
            return Err(ApiKeyError::InvalidHeaderValue);
        }

        Ok(Self(value.to_owned()))
    }

    /// Returns the validated raw key for the single request-building boundary.
    ///
    /// Callers must never log, display, persist, or include this value in errors.
    pub fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl Drop for ApiKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl FromStr for ApiKey {
    type Err = ApiKeyError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

impl TryFrom<&str> for ApiKey {
    type Error = ApiKeyError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ApiKey([REDACTED])")
    }
}

impl fmt::Display for ApiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[gizli API anahtarı]")
    }
}

impl fmt::Display for ApiKeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::Empty => "API anahtarı boş olamaz.",
            Self::PlatformKeyNotAccepted => {
                "EVREN platform anahtarları bu geçitte kabul edilmiyor. evren_llm_ anahtarı kullanın."
            }
            Self::InvalidPrefix => "API anahtarı evren_llm_ önekiyle başlamalıdır.",
            Self::InvalidHeaderValue => {
                "API anahtarı boş olmayan ve HTTP başlığında güvenle kullanılabilen karakterlerden oluşmalıdır."
            }
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for ApiKeyError {}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "evren_llm_test-secret_123";

    #[test]
    fn accepts_llm_key_and_exposes_it_only_explicitly() {
        let key = ApiKey::new(SECRET).expect("valid key");

        assert_eq!(key.expose_secret(), SECRET);
        assert_eq!(format!("{key:?}"), "ApiKey([REDACTED])");
        assert_eq!(key.to_string(), "[gizli API anahtarı]");
    }

    #[test]
    fn rejects_empty_key() {
        assert!(matches!(ApiKey::new(""), Err(ApiKeyError::Empty)));
    }

    #[test]
    fn rejects_platform_key_without_disclosing_it() {
        let error = ApiKey::new("evren_plt_platform-secret").expect_err("platform key");

        assert_eq!(error, ApiKeyError::PlatformKeyNotAccepted);
        assert!(!error.to_string().contains("platform-secret"));
    }

    #[test]
    fn rejects_other_prefixes() {
        assert!(matches!(
            ApiKey::new("sk-test-secret"),
            Err(ApiKeyError::InvalidPrefix)
        ));
    }

    #[test]
    fn rejects_missing_suffix_and_unsafe_header_values() {
        assert!(matches!(
            ApiKey::new(LLM_KEY_PREFIX),
            Err(ApiKeyError::InvalidHeaderValue)
        ));
        assert!(matches!(
            ApiKey::new("evren_llm_test\r\nX-Leak: value"),
            Err(ApiKeyError::InvalidHeaderValue)
        ));
    }
}
