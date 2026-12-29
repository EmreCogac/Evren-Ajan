//! The parts of the computer the bridge touches, replaced by fakes in tests.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use evren_client::auth::ApiKey;
use evren_client::keystore::{HistoryKey, HistoryKeyStore, KeyStore, KeyStoreError};
use evren_core::history::KeyVault;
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
    pub open: Arc<OpenAddress>,
    pub clipboard: Arc<ReadClipboard>,
    /// The user's profile folder, which is too wide to work in.
    pub home: Option<PathBuf>,
}

impl Host {
    pub(super) fn native() -> Self {
        Self {
            home: std::env::home_dir(),
            vault: Arc::new(|| Ok(Box::new(HistoryKeyStore::native()?) as Box<dyn KeyVault>)),
            open: Arc::new(|address| open::that_detached(address)),
            clipboard: Arc::new(|| {
                let text = arboard::Clipboard::new().ok()?.get_text().ok()?;
                Some(Zeroizing::new(text))
            }),
        }
    }
}
