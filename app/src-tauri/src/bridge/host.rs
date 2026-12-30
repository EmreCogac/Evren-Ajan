//! The parts of the computer the bridge touches, replaced by fakes in tests.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use evren_client::auth::ApiKey;
#[cfg(feature = "open-providers")]
use evren_client::keystore::ProviderKeyStore;
use evren_client::keystore::{
    HistoryKey, HistoryKeyStore, KeyStore, KeyStoreError, ProxyCredentialStore, ProxyStoreError,
    needs_proxy_credentials,
};
use evren_core::history::KeyVault;
#[cfg(feature = "open-providers")]
use evren_policy::{
    config::OpenMode,
    http::{
        HttpError,
        open::{OpenHttpClient, ProviderAddress},
    },
};
use evren_screen::Desktop;
use zeroize::Zeroizing;

/// The operating system's credential store, or a fake in tests.
pub trait Keys: Send + Sync {
    fn load(&self) -> Result<Option<ApiKey>, KeyStoreError>;
    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError>;
    fn delete(&self) -> Result<(), KeyStoreError>;
}

/// Opened for each use, so a keyring that was locked at start can still work.
pub(super) struct NativeKeys;

impl Keys for NativeKeys {
    fn load(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        KeyStore::native()?.load()
    }

    fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        KeyStore::native()?.save(key)
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        KeyStore::native()?.delete()
    }
}

/// The saved proxy user name and password, or a fake in tests.
pub trait Proxy: Send + Sync {
    /// Whether this computer has a proxy that takes them.
    fn needed(&self) -> bool;
    fn is_saved(&self) -> Result<bool, ProxyStoreError>;
    fn save(&self, username: &str, password: &str) -> Result<(), ProxyStoreError>;
    fn delete(&self) -> Result<(), ProxyStoreError>;
}

struct NativeProxy;

impl Proxy for NativeProxy {
    fn needed(&self) -> bool {
        needs_proxy_credentials()
    }

    fn is_saved(&self) -> Result<bool, ProxyStoreError> {
        ProxyCredentialStore::native()?.is_saved()
    }

    fn save(&self, username: &str, password: &str) -> Result<(), ProxyStoreError> {
        ProxyCredentialStore::native()?.save(username, password)
    }

    fn delete(&self) -> Result<(), ProxyStoreError> {
        ProxyCredentialStore::native()?.delete()
    }
}

/// The stored key of the other provider, or a fake in tests.
#[cfg(feature = "open-providers")]
pub trait ProviderKeys: Send + Sync {
    fn load(&self, address: &str) -> Result<Option<Zeroizing<String>>, KeyStoreError>;
    fn save(&self, address: &str, key: &str) -> Result<(), KeyStoreError>;
    fn delete(&self) -> Result<(), KeyStoreError>;
}

#[cfg(feature = "open-providers")]
struct NativeProviderKeys;

#[cfg(feature = "open-providers")]
impl ProviderKeys for NativeProviderKeys {
    fn load(&self, address: &str) -> Result<Option<Zeroizing<String>>, KeyStoreError> {
        ProviderKeyStore::native()?.load(address)
    }

    fn save(&self, address: &str, key: &str) -> Result<(), KeyStoreError> {
        ProviderKeyStore::native()?.save(address, key)
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        ProviderKeyStore::native()?.delete()
    }
}

/// Builds the client that can reach one provider address.
#[cfg(feature = "open-providers")]
pub(super) type OpenConnect =
    dyn Fn(OpenMode, ProviderAddress) -> Result<OpenHttpClient, HttpError> + Send + Sync;

/// Opens an address in the user's browser.
pub(super) type OpenAddress = dyn Fn(&str) -> io::Result<()> + Send + Sync;

/// The text on the clipboard, if there is any.
pub(super) type ReadClipboard = dyn Fn() -> Option<Zeroizing<String>> + Send + Sync;

/// Where the key of the encrypted memory is kept.
pub(super) type OpenVault = dyn Fn() -> Result<Box<dyn KeyVault>, KeyStoreError> + Send + Sync;

/// Opens the store at each use, like [`NativeKeys`].
pub(super) struct LazyVault(pub Arc<OpenVault>);

impl KeyVault for LazyVault {
    fn load(&self, store_id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        (self.0)()?.load(store_id)
    }

    fn save(&self, store_id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        (self.0)()?.save(store_id, key)
    }

    fn delete(&self, store_id: &str) -> Result<(), KeyStoreError> {
        (self.0)()?.delete(store_id)
    }
}

pub(super) struct Host {
    pub vault: Arc<OpenVault>,
    pub proxy: Arc<dyn Proxy>,
    pub open: Arc<OpenAddress>,
    pub clipboard: Arc<ReadClipboard>,
    /// The user's profile folder, which is too wide to work in.
    pub home: Option<PathBuf>,
    #[cfg(feature = "open-providers")]
    pub provider_keys: Arc<dyn ProviderKeys>,
    #[cfg(feature = "open-providers")]
    pub open_connect: Arc<OpenConnect>,
    /// The windows that are open, for choosing programs.
    pub desktop: Arc<dyn Desktop>,
    /// Whether windows can be read on this system.
    pub screen_available: bool,
}

impl Host {
    pub(super) fn native() -> Self {
        Self {
            home: std::env::home_dir(),
            desktop: Arc::from(evren_screen::system_desktop()),
            screen_available: evren_screen::AVAILABLE,
            proxy: Arc::new(NativeProxy),
            vault: Arc::new(|| Ok(Box::new(HistoryKeyStore::native()?) as Box<dyn KeyVault>)),
            open: Arc::new(|address| open::that_detached(address)),
            clipboard: Arc::new(|| {
                let text = arboard::Clipboard::new().ok()?.get_text().ok()?;
                Some(Zeroizing::new(text))
            }),
            #[cfg(feature = "open-providers")]
            provider_keys: Arc::new(NativeProviderKeys),
            #[cfg(feature = "open-providers")]
            open_connect: Arc::new(|proof, address| {
                OpenHttpClient::new(proof, address, || {
                    ProxyCredentialStore::native().ok()?.load().ok()?
                })
            }),
        }
    }
}
