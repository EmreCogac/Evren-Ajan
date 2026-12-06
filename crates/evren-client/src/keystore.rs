//! Stores the EVREN API key in the operating system's credential store.
//!
//! Backends are chosen explicitly per platform: Windows Credential Manager on
//! Windows and the Secret Service (GNOME Keyring, KWallet) on Linux. There is no
//! file, environment variable or network fallback: when no backend is usable the
//! caller gets a Turkish error and the key is never written anywhere else.

use std::{collections::HashMap, fmt, sync::Arc};

use keyring_core::{CredentialStore, Entry, Error as KeyringError};

use crate::auth::ApiKey;

const SERVICE: &str = "evren-ajan";
const USER: &str = "evren-llm-api-key";

/// Failures of the credential store, carrying no key material or platform detail.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyStoreError {
    /// No usable credential store exists on this system.
    BackendUnavailable,
    /// The credential store is locked or refused access.
    AccessDenied,
    /// The stored value could not be read back as a valid API key.
    CorruptEntry,
    /// Any other credential store failure.
    Failed,
}

impl fmt::Display for KeyStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::BackendUnavailable => {
                "Bu bilgisayarda güvenli anahtar saklama alanı kullanılamıyor (Windows'ta Kimlik Bilgisi Yöneticisi, Linux'ta GNOME Anahtarlığı veya KWallet). API anahtarın başka bir yere kaydedilmedi. Oturum açma ortamını kontrol et. Sorun sürerse BT birimine veya amirine bildir."
            }
            Self::AccessDenied => {
                "Anahtar saklama alanı kilitli veya erişime kapalı. Kilidini açıp tekrar dene. Sorun sürerse BT birimine veya amirine bildir."
            }
            Self::CorruptEntry => {
                "Kayıtlı API anahtarı okunamadı veya bozulmuş. Kayıtlı anahtarı silip yeniden gir."
            }
            Self::Failed => {
                "API anahtarı saklama alanında işlem tamamlanamadı. Tekrar dene. Sorun sürerse BT birimine veya amirine bildir."
            }
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for KeyStoreError {}

/// Saves, loads and deletes the single EVREN API key in a credential store.
pub struct KeyStore {
    store: Arc<CredentialStore>,
    modifiers: HashMap<&'static str, &'static str>,
}

impl KeyStore {
    /// Opens the operating system's credential store.
    ///
    /// Fails with [`KeyStoreError::BackendUnavailable`] when the platform has no
    /// supported store or it cannot be reached; it never falls back to a file.
    pub fn native() -> Result<Self, KeyStoreError> {
        native_backend()
    }

    pub(crate) fn from_store(
        store: keyring_core::Result<Arc<CredentialStore>>,
        modifiers: HashMap<&'static str, &'static str>,
    ) -> Result<Self, KeyStoreError> {
        let store = store.map_err(|_| KeyStoreError::BackendUnavailable)?;
        Ok(Self { store, modifiers })
    }

    /// Stores the key, replacing any previously saved one.
    pub fn save(&self, key: &ApiKey) -> Result<(), KeyStoreError> {
        self.entry()?
            .set_password(key.expose_secret())
            .map_err(map_error)
    }

    /// Reads the saved key, or `None` when none has been saved.
    pub fn load(&self) -> Result<Option<ApiKey>, KeyStoreError> {
        match self.entry()?.get_password() {
            Ok(value) => ApiKey::new(value)
                .map(Some)
                .map_err(|_| KeyStoreError::CorruptEntry),
            Err(KeyringError::NoEntry) => Ok(None),
            Err(error) => Err(map_error(error)),
        }
    }

    /// Deletes the saved key. Succeeds when none was saved.
    pub fn delete(&self) -> Result<(), KeyStoreError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(error) => Err(map_error(error)),
        }
    }

    fn entry(&self) -> Result<Entry, KeyStoreError> {
        let modifiers = as_borrowed(&self.modifiers);
        self.store
            .build(SERVICE, USER, (!modifiers.is_empty()).then_some(&modifiers))
            .map_err(map_error)
    }
}

impl fmt::Debug for KeyStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("KeyStore { .. }")
    }
}

fn as_borrowed<'a>(
    modifiers: &'a HashMap<&'static str, &'static str>,
) -> HashMap<&'a str, &'a str> {
    modifiers
        .iter()
        .map(|(key, value)| (*key, *value))
        .collect()
}

fn map_error(error: KeyringError) -> KeyStoreError {
    match error {
        KeyringError::NoStorageAccess(_) => KeyStoreError::AccessDenied,
        KeyringError::BadEncoding(_)
        | KeyringError::BadDataFormat(..)
        | KeyringError::BadStoreFormat(_) => KeyStoreError::CorruptEntry,
        KeyringError::NoDefaultStore => KeyStoreError::BackendUnavailable,
        _ => KeyStoreError::Failed,
    }
}

#[cfg(windows)]
fn native_backend() -> Result<KeyStore, KeyStoreError> {
    // `Local` keeps the credential on this machine; the default `Enterprise`
    // persistence may roam with the domain profile.
    KeyStore::from_store(
        windows_native_keyring_store::Store::new().map(|store| store as Arc<CredentialStore>),
        HashMap::from([("persistence", "Local")]),
    )
}

#[cfg(target_os = "linux")]
fn native_backend() -> Result<KeyStore, KeyStoreError> {
    // Libdbus also accepts remote transports and may try to start a service
    // when no session address is set. Use the existing local desktop bus only.
    if !std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .is_ok_and(|address| is_local_session_bus(&address))
    {
        return Err(KeyStoreError::BackendUnavailable);
    }

    let config = HashMap::from([("connect-timeout", "5")]);
    KeyStore::from_store(
        dbus_secret_service_keyring_store::Store::new_with_configuration(&config)
            .map(|store| store as Arc<CredentialStore>),
        HashMap::new(),
    )
}

#[cfg(any(target_os = "linux", test))]
fn is_local_session_bus(address: &str) -> bool {
    address.split(';').all(|candidate| {
        candidate.strip_prefix("unix:").is_some_and(|parameters| {
            parameters.split(',').any(|pair| {
                pair.strip_prefix("path=")
                    .or_else(|| pair.strip_prefix("abstract="))
                    .is_some_and(|value| !value.is_empty())
            })
        })
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
fn native_backend() -> Result<KeyStore, KeyStoreError> {
    Err(KeyStoreError::BackendUnavailable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyring_core::mock;

    const SECRET: &str = "evren_llm_test-secret_123";

    #[test]
    fn only_local_unix_session_bus_addresses_are_allowed() {
        for address in [
            "unix:path=/run/user/1000/bus",
            "unix:abstract=/tmp/dbus-test,guid=abc",
            "unix:path=/tmp/bus%3Bname;unix:abstract=bus",
        ] {
            assert!(is_local_session_bus(address));
        }
        for address in [
            "",
            "autolaunch:",
            "tcp:host=127.0.0.1,port=4242",
            "unix:path=/tmp/bus;autolaunch:",
            "unix:path=/tmp/bus;tcp:host=127.0.0.1,port=4242",
            "unix:",
            "unix:path=",
        ] {
            assert!(!is_local_session_bus(address));
        }
    }

    fn mock_store() -> (KeyStore, Arc<CredentialStore>) {
        let backend: Arc<CredentialStore> = mock::Store::new().expect("mock store");
        let keystore =
            KeyStore::from_store(Ok(backend.clone()), HashMap::new()).expect("mock keystore");
        (keystore, backend)
    }

    fn backend_entry(backend: &Arc<CredentialStore>) -> Entry {
        Entry::new_in_store(backend, SERVICE, USER).expect("backend entry")
    }

    fn inject(backend: &Arc<CredentialStore>, error: KeyringError) {
        let entry = backend_entry(backend);
        let credential: &mock::Cred = entry.as_any().downcast_ref().expect("mock credential");
        credential.set_error(error);
    }

    #[test]
    fn saves_loads_and_deletes_key() {
        let (keystore, _) = mock_store();
        let key = ApiKey::new(SECRET).expect("valid key");

        keystore.save(&key).expect("save");
        let loaded = keystore.load().expect("load").expect("saved key");
        assert_eq!(loaded.expose_secret(), SECRET);

        keystore.delete().expect("delete");
        assert!(keystore.load().expect("load after delete").is_none());
    }

    #[test]
    fn save_replaces_previous_key() {
        let (keystore, _) = mock_store();

        keystore
            .save(&ApiKey::new("evren_llm_first").expect("key"))
            .expect("save first");
        keystore
            .save(&ApiKey::new("evren_llm_second").expect("key"))
            .expect("save second");

        let loaded = keystore.load().expect("load").expect("saved key");
        assert_eq!(loaded.expose_secret(), "evren_llm_second");
    }

    #[test]
    fn missing_key_loads_as_none_and_deletes_cleanly() {
        let (keystore, _) = mock_store();

        assert!(keystore.load().expect("load").is_none());
        keystore.delete().expect("delete missing key");
    }

    #[test]
    fn stores_under_fixed_service_and_user() {
        let (keystore, backend) = mock_store();

        keystore
            .save(&ApiKey::new(SECRET).expect("valid key"))
            .expect("save");

        assert_eq!(backend_entry(&backend).get_password().expect("raw"), SECRET);
    }

    #[test]
    fn invalid_stored_value_is_a_corrupt_entry() {
        let (keystore, backend) = mock_store();
        backend_entry(&backend)
            .set_password("sk-not-an-evren-key")
            .expect("raw write");

        assert_eq!(keystore.load().unwrap_err(), KeyStoreError::CorruptEntry);
    }

    #[test]
    fn non_utf8_stored_value_is_a_corrupt_entry() {
        let (keystore, backend) = mock_store();
        backend_entry(&backend)
            .set_secret(&[0xff, 0xfe, 0xfd])
            .expect("raw write");

        assert_eq!(keystore.load().unwrap_err(), KeyStoreError::CorruptEntry);
    }

    #[test]
    fn missing_backend_is_reported_without_fallback() {
        let failure = KeyringError::PlatformFailure(SECRET.into());

        let error = KeyStore::from_store(Err(failure), HashMap::new()).unwrap_err();

        assert_eq!(error, KeyStoreError::BackendUnavailable);
        assert!(!error.to_string().contains(SECRET));
    }

    #[test]
    fn locked_store_maps_to_access_denied() {
        let (keystore, backend) = mock_store();
        let key = ApiKey::new(SECRET).expect("valid key");

        inject(&backend, KeyringError::NoStorageAccess("locked".into()));
        assert_eq!(
            keystore.save(&key).unwrap_err(),
            KeyStoreError::AccessDenied
        );
        inject(&backend, KeyringError::NoStorageAccess("locked".into()));
        assert_eq!(keystore.load().unwrap_err(), KeyStoreError::AccessDenied);
        inject(&backend, KeyringError::NoStorageAccess("locked".into()));
        assert_eq!(keystore.delete().unwrap_err(), KeyStoreError::AccessDenied);
    }

    #[test]
    fn other_failures_map_without_leaking_platform_detail() {
        let (keystore, backend) = mock_store();
        let key = ApiKey::new(SECRET).expect("valid key");

        inject(&backend, KeyringError::PlatformFailure(SECRET.into()));
        let error = keystore.save(&key).unwrap_err();

        assert_eq!(error, KeyStoreError::Failed);
        assert!(!error.to_string().contains(SECRET));
        assert!(!format!("{error:?}").contains(SECRET));
    }

    #[test]
    fn failed_operations_leave_the_stored_key_intact() {
        let (keystore, backend) = mock_store();
        keystore
            .save(&ApiKey::new(SECRET).expect("valid key"))
            .expect("save");

        inject(&backend, KeyringError::PlatformFailure("down".into()));
        assert_eq!(keystore.delete().unwrap_err(), KeyStoreError::Failed);

        assert!(keystore.load().expect("load").is_some());
    }

    #[test]
    fn debug_does_not_expose_secrets() {
        let (keystore, _) = mock_store();
        keystore
            .save(&ApiKey::new(SECRET).expect("valid key"))
            .expect("save");

        assert!(!format!("{keystore:?}").contains(SECRET));
    }

    #[test]
    fn error_messages_are_turkish() {
        for error in [
            KeyStoreError::BackendUnavailable,
            KeyStoreError::AccessDenied,
            KeyStoreError::CorruptEntry,
            KeyStoreError::Failed,
        ] {
            assert!(error.to_string().contains("anahtar") || error.to_string().contains("Anahtar"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_backend_builds_local_entries_without_touching_the_vault() {
        let keystore = KeyStore::native().expect("windows store");

        // Building an entry only validates names and modifiers; no credential is read or written.
        keystore.entry().expect("entry with Local persistence");
    }
}
