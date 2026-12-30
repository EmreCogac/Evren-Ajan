//! What other model providers ("Açık Mod") share. Built only with the
//! `open-providers` feature; no provider and no address is known here.
//!
//! [`openai`] and [`anthropic`] speak those two protocols with any server; the
//! address, key and model id come from the caller.
//!
//! A provider implements [`ProviderModel`]. It gets text that is already
//! masked and reaches the network only through
//! [`evren_policy::http::open::OpenHttpClient`].

#![forbid(unsafe_code)]

use std::{error::Error, fmt, future::Future, pin::Pin};

use evren_policy::http::{HttpError, open::ProviderAddress};
use serde_json::Value;
use zeroize::Zeroizing;

pub mod anthropic;
#[cfg(any(test, feature = "test-util"))]
pub mod mock;
mod net;
pub mod openai;
mod sse;
pub mod strings;

pub use connect::{connect, list_models, valid_model};
mod connect;

/// See [`strings`].
pub const BUILD_STRINGS: &[&str] = &[
    strings::MARKER,
    strings::MODE_CLOSED,
    strings::EVREN_ONLY,
    strings::BAD_ADDRESS,
    strings::BAD_KEY,
    strings::BLOCKED,
    strings::UNREACHABLE,
    strings::PROXY_LOGIN,
    strings::SETUP,
    strings::BAD_ANSWER,
    strings::REFUSED,
    strings::MODEL_NOT_FOUND,
    strings::NO_CREDIT,
    strings::TOO_MANY_REQUESTS,
    strings::TOO_LONG,
    strings::SERVER_TROUBLE,
    strings::INTERRUPTED,
    strings::NOT_SAVED_HERE,
    strings::NO_MEMORY_HERE,
    strings::KEY_NEEDED,
    strings::HOST_UNCONFIRMED,
    strings::BAD_MODEL,
    strings::NEEDS_OPEN,
    strings::SIDE_CHANGED,
    strings::ANSWERED_BY,
    strings::ANSWERED_BY_EVREN,
];

const MAX_KEY_BYTES: usize = 1024;

/// Why a provider could not be used. Carries no key, address or content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProviderError {
    Address,
    Key,
    Blocked,
    Unreachable,
    ProxyLogin,
    Setup,
    BadAnswer,
    ModelNotFound,
    NoCredit,
    TooManyRequests,
    /// The conversation does not fit the model.
    TooLong,
    ServerTrouble,
    /// The connection broke or stalled before the answer was complete.
    Interrupted,
    /// The provider answered with this HTTP status.
    Refused(u16),
}

impl ProviderError {
    pub const fn user_message(self) -> &'static str {
        match self {
            Self::Address => strings::BAD_ADDRESS,
            Self::Key => strings::BAD_KEY,
            Self::Blocked => strings::BLOCKED,
            Self::Unreachable => strings::UNREACHABLE,
            Self::ProxyLogin => strings::PROXY_LOGIN,
            Self::Setup => strings::SETUP,
            Self::BadAnswer => strings::BAD_ANSWER,
            Self::ModelNotFound => strings::MODEL_NOT_FOUND,
            Self::NoCredit => strings::NO_CREDIT,
            Self::TooManyRequests => strings::TOO_MANY_REQUESTS,
            Self::TooLong => strings::TOO_LONG,
            Self::ServerTrouble => strings::SERVER_TROUBLE,
            Self::Interrupted => strings::INTERRUPTED,
            Self::Refused(_) => strings::REFUSED,
        }
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.user_message())
    }
}

impl Error for ProviderError {}

/// The EVREN client's messages name EVREN, so they are not reused here.
impl From<HttpError> for ProviderError {
    fn from(error: HttpError) -> Self {
        match error {
            HttpError::DestinationDenied | HttpError::RequestDenied | HttpError::RedirectDenied => {
                Self::Blocked
            }
            HttpError::ClientSetup => Self::Setup,
            HttpError::Connection => Self::Unreachable,
            HttpError::ResponseRead => Self::BadAnswer,
            HttpError::ProxyAuthRequired => Self::ProxyLogin,
        }
    }
}

/// A provider's secret key. Debug output is redacted and the text is
/// overwritten when it is dropped.
#[derive(Clone)]
pub struct ProviderKey(Zeroizing<String>);

impl ProviderKey {
    /// Refuses an empty or oversized key, anything a header cannot carry, and
    /// EVREN keys.
    pub fn new(key: impl Into<String>) -> Result<Self, ProviderError> {
        let key = Zeroizing::new(key.into());
        let lower = Zeroizing::new(key.to_ascii_lowercase());
        if key.is_empty()
            || key.len() > MAX_KEY_BYTES
            || !key.bytes().all(|byte| byte.is_ascii_graphic())
            || lower.starts_with("evren_")
        {
            return Err(ProviderError::Key);
        }
        Ok(Self(key))
    }

    /// Only for the request header.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ProviderKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProviderKey(<redacted>)")
    }
}

/// Where a provider is and how to sign in there.
#[derive(Clone, Debug)]
pub struct Endpoint {
    pub address: ProviderAddress,
    pub key: ProviderKey,
}

impl Endpoint {
    pub fn new(address: &str, key: impl Into<String>) -> Result<Self, ProviderError> {
        Ok(Self {
            address: ProviderAddress::parse(address).map_err(|_| ProviderError::Address)?,
            key: ProviderKey::new(key)?,
        })
    }
}

#[derive(Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

/// One entry of the conversation, already masked. No Debug: it is user text.
#[derive(Clone, PartialEq)]
pub enum Message {
    System(String),
    User(String),
    Assistant {
        content: Option<String>,
        tool_calls: Vec<ToolCall>,
    },
    Tool {
        tool_call_id: String,
        content: String,
    },
}

/// A piece of the answer while it is still arriving.
#[derive(Clone, Copy)]
pub enum Delta<'a> {
    Text(&'a str),
    Reasoning(&'a str),
}

/// One finished model answer.
#[derive(Clone, Default)]
pub struct Answer {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    /// The answer stopped before it was complete.
    pub cut_off: bool,
}

pub type Completion<'a> = Pin<Box<dyn Future<Output = Result<Answer, ProviderError>> + Send + 'a>>;

/// One model of one provider.
pub trait ProviderModel: Send + Sync {
    fn model_id(&self) -> &str;

    /// The system message is the first entry of `messages`; `tools_json` holds
    /// the tool definitions.
    fn complete<'a>(
        &'a self,
        messages: &'a [Message],
        tools_json: &'a [u8],
        on_delta: &'a mut (dyn FnMut(Delta<'_>) + Send),
    ) -> Completion<'a>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_and_key_are_checked_and_never_shown() {
        let endpoint = Endpoint::new("https://provider.example/v1", "sk-secret-value").unwrap();
        let shown = format!("{endpoint:?}");
        assert!(!shown.contains("provider.example") && !shown.contains("secret-value"));
        assert_eq!(endpoint.key.expose(), "sk-secret-value");

        for key in [
            "",
            "two words",
            "line\nbreak",
            "anahtar-ç",
            "evren_llm_x",
            "EVREN_PLT_x",
            &"k".repeat(MAX_KEY_BYTES + 1),
        ] {
            assert_eq!(ProviderKey::new(key).err(), Some(ProviderError::Key));
        }
        let refused = Endpoint::new("http://provider.example", "k").err().unwrap();
        assert_eq!(refused, ProviderError::Address);
        assert!(!format!("{refused} {refused:?}").contains("provider.example"));
    }

    #[test]
    fn network_errors_become_messages_that_do_not_name_evren() {
        for error in [
            HttpError::DestinationDenied,
            HttpError::RequestDenied,
            HttpError::RedirectDenied,
            HttpError::ClientSetup,
            HttpError::Connection,
            HttpError::ResponseRead,
            HttpError::ProxyAuthRequired,
        ] {
            let message = ProviderError::from(error).user_message();
            assert!(!message.contains("EVREN"), "{message}");
            assert!(BUILD_STRINGS.contains(&message));
        }
    }
}
