//! Stores the EVREN API key in the operating system's credential store.
//!
//! Backends are chosen explicitly per platform: Windows Credential Manager on
//! Windows and the Secret Service (GNOME Keyring, KWallet) on Linux. There is no
//! file, environment variable or network fallback: when no backend is usable the
//! caller gets a Turkish error and the key is never written anywhere else.

use std::{collections::HashMap, fmt, sync::Arc};

use keyring_core::{CredentialStore, Entry, Error as KeyringError};
use zeroize::{Zeroize, Zeroizing};

use crate::auth::ApiKey;

const SERVICE: &str = "evren-ajan";
const USER: &str = "evren-llm-api-key";
/// Prefix of the credential items holding local history keys, one per store;
/// none of them ever shares the API key item.
const HISTORY_USER_PREFIX: &str = "evren-history-key-v1";
const HISTORY_KEY_LEN: usize = 32;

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

/// A credential store plus the backend options every entry needs.
struct Vault {
    store: Arc<CredentialStore>,
    modifiers: HashMap<&'static str, &'static str>,
}

impl Vault {
    fn from_store(
        store: keyring_core::Result<Arc<CredentialStore>>,
        modifiers: HashMap<&'static str, &'static str>,
    ) -> Result<Self, KeyStoreError> {
        let store = store.map_err(|_| KeyStoreError::BackendUnavailable)?;
        Ok(Self { store, modifiers })
    }

    fn entry(&self, user: &str) -> Result<Entry, KeyStoreError> {
        let modifiers = as_borrowed(&self.modifiers);
        self.store
            .build(SERVICE, user, (!modifiers.is_empty()).then_some(&modifiers))
            .map_err(map_error)
    }
}

/// Saves, loads and deletes the single EVREN API key in a credential store.
pub struct KeyStore {
    vault: Vault,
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
        Vault::from_store(store, modifiers).map(|vault| Self { vault })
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
            Ok(value) => ApiKey::new(Zeroizing::new(value).as_str())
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
        self.vault.entry(USER)
    }
}

impl fmt::Debug for KeyStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("KeyStore { .. }")
    }
}

/// The 256-bit key that encrypts local session history.
///
/// `Debug` is redacted and the bytes are overwritten when the value is dropped.
pub struct HistoryKey([u8; HISTORY_KEY_LEN]);

impl HistoryKey {
    pub fn from_bytes(bytes: [u8; HISTORY_KEY_LEN]) -> Self {
        Self(bytes)
    }

    pub fn expose_bytes(&self) -> &[u8; HISTORY_KEY_LEN] {
        &self.0
    }

    fn to_hex(&self) -> Zeroizing<String> {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut text = Zeroizing::new(String::with_capacity(HISTORY_KEY_LEN * 2));
        for byte in &self.0 {
            text.push(char::from(DIGITS[usize::from(byte >> 4)]));
            text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
        }
        text
    }

    fn from_hex(text: &str) -> Option<Self> {
        fn digit(byte: u8) -> Option<u8> {
            match byte {
                b'0'..=b'9' => Some(byte - b'0'),
                b'a'..=b'f' => Some(byte - b'a' + 10),
                _ => None,
            }
        }

        let text = text.as_bytes();
        if text.len() != HISTORY_KEY_LEN * 2 {
            return None;
        }
        let mut bytes = [0u8; HISTORY_KEY_LEN];
        for (byte, pair) in bytes.iter_mut().zip(text.as_chunks::<2>().0) {
            *byte = digit(pair[0])? << 4 | digit(pair[1])?;
        }
        Some(Self(bytes))
    }
}

impl Drop for HistoryKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for HistoryKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("HistoryKey(..)")
    }
}

/// Saves, loads and deletes history encryption keys, each as its own credential
/// item separate from the EVREN API key, in the same local-only backends.
///
/// `store_id` names the history store a key belongs to. It is not a secret.
pub struct HistoryKeyStore {
    vault: Vault,
}

impl HistoryKeyStore {
    /// Opens the operating system's credential store; it never falls back to a file.
    pub fn native() -> Result<Self, KeyStoreError> {
        native_backend().map(|keystore| Self {
            vault: keystore.vault,
        })
    }

    /// Reads the saved key, or `None` when none has been saved.
    pub fn load(&self, store_id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        match self.entry(store_id)?.get_password() {
            Ok(value) => HistoryKey::from_hex(&Zeroizing::new(value))
                .map(Some)
                .ok_or(KeyStoreError::CorruptEntry),
            Err(KeyringError::NoEntry) => Ok(None),
            Err(error) => Err(map_error(error)),
        }
    }

    /// Stores the key, replacing any previously saved one.
    pub fn save(&self, store_id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        self.entry(store_id)?
            .set_password(&key.to_hex())
            .map_err(map_error)
    }

    /// Deletes the key, even a corrupt one. Succeeds when none was saved.
    pub fn delete(&self, store_id: &str) -> Result<(), KeyStoreError> {
        match self.entry(store_id)?.delete_credential() {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(error) => Err(map_error(error)),
        }
    }

    fn entry(&self, store_id: &str) -> Result<Entry, KeyStoreError> {
        self.vault
            .entry(&format!("{HISTORY_USER_PREFIX}.{store_id}"))
    }
}

impl fmt::Debug for HistoryKeyStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("HistoryKeyStore { .. }")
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

    fn history_store() -> (HistoryKeyStore, KeyStore, Arc<CredentialStore>) {
        let backend: Arc<CredentialStore> = mock::Store::new().expect("mock store");
        let history = HistoryKeyStore {
            vault: Vault::from_store(Ok(backend.clone()), HashMap::new()).expect("vault"),
        };
        let api = KeyStore::from_store(Ok(backend.clone()), HashMap::new()).expect("mock keystore");
        (history, api, backend)
    }

    const STORE: &str = "0123456789abcdef0123456789abcdef";
    const ITEM: &str = "evren-history-key-v1.0123456789abcdef0123456789abcdef";

    #[test]
    fn history_key_round_trips_in_its_own_item() {
        let (history, api, backend) = history_store();
        let key = HistoryKey::from_bytes([0xa5; 32]);

        assert!(history.load(STORE).expect("empty").is_none());
        history.save(STORE, &key).expect("save");

        assert_eq!(history.load(STORE).expect("load").expect("key").0, key.0);
        assert!(api.load().expect("api load").is_none());
        assert_eq!(
            Entry::new_in_store(&backend, SERVICE, ITEM)
                .expect("entry")
                .get_password()
                .expect("raw"),
            "a5".repeat(32)
        );
    }

    #[test]
    fn each_store_has_its_own_key_and_deleting_one_keeps_the_others() {
        let (history, _, _) = history_store();
        let other = "f".repeat(32);
        history
            .save(STORE, &HistoryKey::from_bytes([1; 32]))
            .expect("save");
        history
            .save(&other, &HistoryKey::from_bytes([2; 32]))
            .expect("save");

        history.delete(STORE).expect("delete");
        history.delete(STORE).expect("delete again");

        assert!(history.load(STORE).expect("load").is_none());
        assert_eq!(history.load(&other).expect("load").expect("key").0, [2; 32]);
    }

    #[test]
    fn history_key_does_not_touch_the_api_key() {
        let (history, api, _) = history_store();
        api.save(&ApiKey::new(SECRET).expect("valid key"))
            .expect("save api key");

        history
            .save(STORE, &HistoryKey::from_bytes([1; 32]))
            .expect("save history key");
        history.delete(STORE).expect("delete history key");

        let loaded = api.load().expect("load").expect("api key");
        assert_eq!(loaded.expose_secret(), SECRET);
    }

    #[test]
    fn malformed_history_key_is_a_corrupt_entry_that_can_be_deleted() {
        let (history, _, backend) = history_store();
        let raw = Entry::new_in_store(&backend, SERVICE, ITEM).expect("entry");
        for value in [
            "",
            "zz",
            &"A5".repeat(32),
            &"a5".repeat(31),
            &"a5".repeat(33),
        ] {
            raw.set_password(value).expect("raw write");
            assert_eq!(
                history.load(STORE).unwrap_err(),
                KeyStoreError::CorruptEntry
            );
        }

        history.delete(STORE).expect("delete");
        assert!(history.load(STORE).expect("load").is_none());
    }

    #[test]
    fn history_key_debug_is_redacted() {
        let (history, _, _) = history_store();
        let key = HistoryKey::from_bytes([0x5c; 32]);

        assert_eq!(format!("{key:?}"), "HistoryKey(..)");
        assert_eq!(format!("{history:?}"), "HistoryKeyStore { .. }");
    }

    #[cfg(windows)]
    #[test]
    fn windows_backend_builds_local_entries_without_touching_the_vault() {
        let keystore = KeyStore::native().expect("windows store");

        // Building an entry only validates names and modifiers; no credential is read or written.
        keystore.entry().expect("entry with Local persistence");
    }
}
