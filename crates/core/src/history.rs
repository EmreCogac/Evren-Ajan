//! Encrypted local session history.
//!
//! A library for callers that explicitly keep a conversation on this computer;
//! nothing here opens a default history or runs on its own. Each session is one
//! file in a directory the caller names. The directory also holds a random,
//! non-secret key id, so that every store has a key of its own:
//!
//! ```text
//! "EVRNHIST" | version u16 BE | nonce [24] | XChaCha20-Poly1305(JSON, tag 16)
//! ```
//!
//! The header and the session id are authenticated as associated data, so a
//! changed version, a renamed or swapped file, a flipped bit or a truncated
//! file all fail to open. Every write draws a fresh 192-bit nonce from the
//! operating system's CSPRNG. The 256-bit key lives in its own credential
//! store item (see [`HistoryKeyStore`]), never in a file, and never shares the
//! EVREN API key item or another store's key. Files are written to a temporary
//! name, flushed and renamed over the old one under an exclusive directory
//! lock, so a crash or a concurrent writer leaves either the old or the new
//! session, never a mix.
//!
//! Known limit: an older copy of a session file, put back by someone who can
//! already write to the directory, is accepted. Encryption does not detect a
//! rollback, so a deleted or replaced session can reappear that way.
//!
//! The history stays on this computer: there is no export, upload or sync, and
//! the key is bound to this machine's credential store. `Debug` output and
//! errors never carry message text, keys or paths.

use std::{fmt, fs, io, path::PathBuf};

#[cfg(test)]
use std::fs::File;

use evren_client::keystore::{HistoryKey, HistoryKeyStore, KeyStoreError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

#[cfg(test)]
use crate::sealed::{HEADER_LEN, hex};
use crate::{
    message::{Message, ToolCall},
    sealed::{self, Format, SealError, SealedDir},
};

const MAX_ID_LEN: usize = 64;

/// Largest serialized session accepted when saving or opening (32 MiB).
pub const MAX_SESSION_BYTES: usize = 32 * 1024 * 1024;
const FORMAT: Format = Format {
    magic: b"EVRNHIST",
    version: 1,
    max_plaintext: MAX_SESSION_BYTES,
};
#[cfg(test)]
const MAX_FILE_BYTES: usize = FORMAT.max_file_bytes();

const FILE_PREFIX: &str = "session-";
const FILE_SUFFIX: &str = ".evh";
const TEMP_PREFIX: &str = ".session-";
const KEY_ID_FILE: &str = ".key-id";

/// Why a history operation failed. Carries no content, key or path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryError {
    /// The session id is empty, too long or has characters outside `a-z 0-9 -`.
    InvalidSessionId,
    /// No history was saved under that session id.
    SessionNotFound,
    /// The session or its file is larger than [`MAX_SESSION_BYTES`] allows.
    TooLarge,
    /// The file is not a history file or its content is malformed.
    Unreadable,
    /// The file was written by a format version this program does not know.
    UnsupportedVersion,
    /// The file was changed, damaged or encrypted with a different key.
    AuthenticationFailed,
    /// History exists but its key is gone from the credential store.
    KeyMissing,
    /// The directory's key id is damaged.
    KeyIdDamaged,
    /// The operating system's credential store failed.
    KeyStore(KeyStoreError),
    /// The operating system could not provide random bytes.
    Random,
    /// The history directory or a file could not be read or written.
    Io(io::ErrorKind),
}

impl fmt::Display for HistoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidSessionId => {
                "Oturum adı geçersiz. Yalnızca küçük harf, rakam ve tire kullanılabilir."
            }
            Self::SessionNotFound => "Bu oturumun kayıtlı geçmişi bulunamadı.",
            Self::TooLarge => {
                "Oturum geçmişi izin verilen boyutu aşıyor, kaydedilmedi veya açılmadı."
            }
            Self::Unreadable => {
                "Geçmiş dosyası okunamadı; bozulmuş veya bu programa ait değil olabilir."
            }
            Self::UnsupportedVersion => {
                "Geçmiş dosyası daha yeni bir sürümle yazılmış. Programı güncelleyip tekrar dene."
            }
            Self::AuthenticationFailed => {
                "Geçmiş dosyası değiştirilmiş, bozulmuş veya başka bir anahtarla şifrelenmiş. Dosya açılmadı."
            }
            Self::KeyMissing => {
                "Geçmişi çözecek anahtar bu bilgisayarın anahtar saklama alanında yok. Kayıtlı geçmiş açılamaz; geçmişi sıfırlayarak yeniden başlayabilirsin."
            }
            Self::KeyIdDamaged => {
                "Geçmiş klasöründeki anahtar bilgisi bozulmuş. Kayıtlı geçmiş açılamaz; geçmişi sıfırlayarak yeniden başlayabilirsin."
            }
            // The key store's own messages speak of the API key.
            Self::KeyStore(KeyStoreError::CorruptEntry) => {
                "Geçmişin şifreleme anahtarı bozulmuş. Kayıtlı geçmiş açılamaz; geçmişi sıfırlayarak yeniden başlayabilirsin."
            }
            Self::KeyStore(KeyStoreError::Failed) => {
                "Geçmişin şifreleme anahtarı için saklama alanında işlem tamamlanamadı. Tekrar dene. Sorun sürerse BT birimine veya amirine bildir."
            }
            Self::KeyStore(error) => return fmt::Display::fmt(error, formatter),
            Self::Random => {
                "Bu bilgisayar güvenli rastgele veri üretemedi. Geçmiş kaydedilmedi. Sorun sürerse BT birimine veya amirine bildir."
            }
            Self::Io(_) => {
                "Geçmiş klasörüne erişilemedi. Klasörün var olduğunu ve yazma iznini kontrol et. Sorun sürerse BT birimine veya amirine bildir."
            }
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for HistoryError {}

impl From<KeyStoreError> for HistoryError {
    fn from(error: KeyStoreError) -> Self {
        Self::KeyStore(error)
    }
}

impl From<io::Error> for HistoryError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind())
    }
}

impl From<SealError> for HistoryError {
    fn from(error: SealError) -> Self {
        match error {
            SealError::TooLarge => Self::TooLarge,
            SealError::Unreadable => Self::Unreadable,
            SealError::UnsupportedVersion => Self::UnsupportedVersion,
            SealError::AuthenticationFailed => Self::AuthenticationFailed,
            SealError::KeyMissing => Self::KeyMissing,
            SealError::KeyIdDamaged => Self::KeyIdDamaged,
            SealError::KeyStore(error) => Self::KeyStore(error),
            SealError::Random => Self::Random,
            SealError::Io(kind) => Self::Io(kind),
        }
    }
}

/// A validated session identifier: 1 to 64 characters of `a-z`, `0-9` and `-`.
///
/// The restriction keeps ids safe as file names on every platform.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(id: impl Into<String>) -> Result<Self, HistoryError> {
        let id = id.into();
        let valid = !id.is_empty()
            && id.len() <= MAX_ID_LEN
            && id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if valid {
            Ok(Self(id))
        } else {
            Err(HistoryError::InvalidSessionId)
        }
    }

    /// A fresh random id (128 bits, hex) from the operating system's CSPRNG.
    pub fn generate() -> Result<Self, HistoryError> {
        Ok(Self(sealed::hex(&sealed::random::<16>()?)))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where history keys are kept, one per store. The native implementation is the
/// operating system's credential store; tests substitute an in-memory one.
pub trait KeyVault: Send + Sync {
    fn load(&self, store_id: &str) -> Result<Option<HistoryKey>, KeyStoreError>;
    fn save(&self, store_id: &str, key: &HistoryKey) -> Result<(), KeyStoreError>;
    fn delete(&self, store_id: &str) -> Result<(), KeyStoreError>;
}

impl KeyVault for HistoryKeyStore {
    fn load(&self, store_id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        HistoryKeyStore::load(self, store_id)
    }

    fn save(&self, store_id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        HistoryKeyStore::save(self, store_id, key)
    }

    fn delete(&self, store_id: &str) -> Result<(), KeyStoreError> {
        HistoryKeyStore::delete(self, store_id)
    }
}

/// Encrypted sessions in one directory.
pub struct HistoryStore {
    dir: SealedDir,
}

impl HistoryStore {
    /// Opens `dir` (created if missing) with the operating system's credential
    /// store as the key vault. Fails instead of falling back to a file when no
    /// credential store is usable. Reads no key and writes no session.
    pub fn open_native(dir: impl Into<PathBuf>) -> Result<Self, HistoryError> {
        Self::open(dir, HistoryKeyStore::native()?)
    }

    pub fn open(
        dir: impl Into<PathBuf>,
        vault: impl KeyVault + 'static,
    ) -> Result<Self, HistoryError> {
        Ok(Self {
            dir: SealedDir::create(dir.into(), Box::new(vault), KEY_ID_FILE, TEMP_PREFIX)?,
        })
    }

    /// Replaces the saved history of `id` with `messages`.
    ///
    /// The first save in an empty directory creates the key. When history
    /// already exists but the key is gone, it fails with
    /// [`HistoryError::KeyMissing`] rather than start over with a new key.
    pub fn save(&self, id: &SessionId, messages: &[Message]) -> Result<(), HistoryError> {
        let mut buffer = encode(messages)?;
        let _lock = self.dir.lock()?;
        // Leftovers are only ciphertext; failing to remove one must not lose this save.
        let _ = self.dir.remove_stale_temp_files();
        let key = self.dir.key_for_write(|| self.has_sessions())?;
        let file = FORMAT.seal(&key, &context(id), &mut buffer)?;
        self.dir.write_atomically(&self.session_path(id), &file)?;
        Ok(())
    }

    /// Opens and verifies the saved history of `id`.
    pub fn load(&self, id: &SessionId) -> Result<Vec<Message>, HistoryError> {
        let file = FORMAT
            .read(&self.session_path(id))?
            .ok_or(HistoryError::SessionNotFound)?;
        FORMAT.check_header(&file)?;
        let key = self.dir.existing_key()?;
        decode(&FORMAT.open(&key, &context(id), &file)?)
    }

    /// Ids of all saved sessions, sorted. Files are not opened.
    pub fn list(&self) -> Result<Vec<SessionId>, HistoryError> {
        let mut ids = Vec::new();
        for entry in fs::read_dir(self.dir.path())? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let name = entry.file_name();
            if let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_prefix(FILE_PREFIX))
                .and_then(|name| name.strip_suffix(FILE_SUFFIX))
                .and_then(|id| SessionId::new(id).ok())
            {
                ids.push(id);
            }
        }
        ids.sort();
        Ok(ids)
    }

    /// Deletes the saved history of `id`, including copies left by interrupted
    /// writes. Succeeds when none was saved.
    pub fn delete(&self, id: &SessionId) -> Result<(), HistoryError> {
        let _lock = self.dir.lock()?;
        sealed::remove_if_present(&self.session_path(id))?;
        self.dir.remove_stale_temp_files()?;
        self.dir.sync()?;
        Ok(())
    }

    /// Deletes every saved session and this store's key, so that saving works
    /// again after the key was lost or damaged. Nothing can be recovered.
    pub fn reset(&self) -> Result<(), HistoryError> {
        let _lock = self.dir.lock()?;
        for id in self.list()? {
            sealed::remove_if_present(&self.session_path(&id))?;
        }
        self.dir.remove_stale_temp_files()?;
        self.dir.delete_key()?;
        Ok(())
    }

    fn has_sessions(&self) -> Result<bool, SealError> {
        match self.list() {
            Ok(ids) => Ok(!ids.is_empty()),
            Err(HistoryError::Io(kind)) => Err(SealError::Io(kind)),
            Err(_) => Err(SealError::Unreadable),
        }
    }

    fn session_path(&self, id: &SessionId) -> PathBuf {
        self.dir
            .path()
            .join(format!("{FILE_PREFIX}{}{FILE_SUFFIX}", id.as_str()))
    }
}

impl fmt::Debug for HistoryStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("HistoryStore { .. }")
    }
}

/// Serializes the session with room reserved for the authentication tag.
fn encode(messages: &[Message]) -> Result<Zeroizing<Vec<u8>>, HistoryError> {
    #[derive(Serialize)]
    struct Document<'a> {
        messages: &'a [Message],
    }

    let mut buffer = Zeroizing::new(Vec::new());
    serde_json::to_writer(&mut *buffer, &Document { messages })
        .map_err(|_| HistoryError::Unreadable)?;
    if buffer.len() > MAX_SESSION_BYTES {
        return Err(HistoryError::TooLarge);
    }
    buffer.reserve_exact(sealed::TAG_LEN);
    Ok(buffer)
}

/// The session a file belongs to, bound to its ciphertext.
fn context(id: &SessionId) -> Vec<u8> {
    let mut data = vec![id.as_str().len() as u8];
    data.extend_from_slice(id.as_str().as_bytes());
    data
}

/// The stored form of [`Message`], matching its serialized shape.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredDocument {
    messages: Vec<StoredMessage>,
}

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "lowercase", deny_unknown_fields)]
enum StoredMessage {
    System {
        content: String,
    },
    User {
        content: String,
    },
    Assistant {
        content: Option<String>,
        #[serde(default)]
        tool_calls: Vec<StoredCall>,
    },
    Tool {
        tool_call_id: String,
        content: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredCall {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    function: StoredFunction,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredFunction {
    name: String,
    arguments: String,
}

fn decode(plaintext: &[u8]) -> Result<Vec<Message>, HistoryError> {
    let document: StoredDocument =
        serde_json::from_slice(plaintext).map_err(|_| HistoryError::Unreadable)?;
    document
        .messages
        .into_iter()
        .map(|message| {
            Ok(match message {
                StoredMessage::System { content } => Message::System { content },
                StoredMessage::User { content } => Message::User { content },
                StoredMessage::Assistant {
                    content,
                    tool_calls,
                } => Message::Assistant {
                    content,
                    tool_calls: tool_calls
                        .into_iter()
                        .map(|call| {
                            if call.kind != "function" {
                                return Err(HistoryError::Unreadable);
                            }
                            Ok(ToolCall {
                                id: call.id,
                                name: call.function.name,
                                arguments: serde_json::from_str::<Value>(&call.function.arguments)
                                    .map_err(|_| HistoryError::Unreadable)?,
                            })
                        })
                        .collect::<Result<_, _>>()?,
                },
                StoredMessage::Tool {
                    tool_call_id,
                    content,
                } => Message::Tool {
                    tool_call_id,
                    content,
                },
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use std::io;
    use std::{
        collections::{HashMap, HashSet},
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    use serde_json::json;

    use super::*;

    const SECRET_TEXT: &str = "SENTETIK-GIZLI-METIN-7731 çğıöşü";
    const TOOL_SECRET: &str = "SENTETIK-ARAC-CIKTISI-4410";

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "evren-history-test-{}-{}-{nanos}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file_names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// An in-memory vault that counts calls and can fail or stall on demand.
    #[derive(Default)]
    struct MemoryVault {
        keys: Mutex<HashMap<String, [u8; 32]>>,
        saves: AtomicUsize,
        fail: Mutex<Option<KeyStoreError>>,
        stall_when_empty: bool,
        drop_saves: bool,
    }

    impl MemoryVault {
        /// The only key in the vault, if there is exactly one.
        fn stored(&self) -> Option<[u8; 32]> {
            let keys = self.keys.lock().unwrap();
            (keys.len() == 1)
                .then(|| keys.values().next().copied())
                .flatten()
        }
    }

    impl KeyVault for Arc<MemoryVault> {
        fn load(&self, store_id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
            if let Some(error) = *self.fail.lock().unwrap() {
                return Err(error);
            }
            let found = self.keys.lock().unwrap().get(store_id).copied();
            if found.is_none() && self.stall_when_empty {
                // Widen the window in which a second writer could also see "no key".
                thread::sleep(Duration::from_millis(30));
            }
            Ok(found.map(HistoryKey::from_bytes))
        }

        fn save(&self, store_id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
            self.saves.fetch_add(1, Ordering::SeqCst);
            if !self.drop_saves {
                self.keys
                    .lock()
                    .unwrap()
                    .insert(store_id.to_string(), *key.expose_bytes());
            }
            Ok(())
        }

        fn delete(&self, store_id: &str) -> Result<(), KeyStoreError> {
            if let Some(error) = *self.fail.lock().unwrap() {
                return Err(error);
            }
            self.keys.lock().unwrap().remove(store_id);
            Ok(())
        }
    }

    fn store_in(dir: &TempDir, vault: &Arc<MemoryVault>) -> HistoryStore {
        HistoryStore::open(&dir.0, vault.clone()).unwrap()
    }

    fn id(text: &str) -> SessionId {
        SessionId::new(text).unwrap()
    }

    fn sample() -> Vec<Message> {
        vec![
            Message::system("sistem"),
            Message::user(SECRET_TEXT),
            Message::assistant_tool_calls(vec![ToolCall {
                id: "call-1".into(),
                name: "read_file".into(),
                arguments: json!({"path": "rapor.docx", "lines": [1, 2.5, null], "deep": {"a": true}}),
            }]),
            Message::tool_result("call-1", TOOL_SECRET),
            Message::assistant("bitti"),
        ]
    }

    fn session_file(dir: &TempDir, name: &str) -> PathBuf {
        dir.0.join(format!("session-{name}.evh"))
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack
            .windows(needle.len())
            .any(|window| window == needle)
    }

    #[test]
    fn round_trips_every_message_kind() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));

        store.save(&id("s1"), &sample()).unwrap();

        assert_eq!(store.load(&id("s1")).unwrap(), sample());
    }

    #[test]
    fn empty_session_round_trips() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));

        store.save(&id("empty"), &[]).unwrap();

        assert!(store.load(&id("empty")).unwrap().is_empty());
    }

    #[test]
    fn disk_holds_no_plaintext_and_no_key() {
        let dir = TempDir::new();
        let vault = Arc::new(MemoryVault::default());
        let store = store_in(&dir, &vault);

        store.save(&id("s1"), &sample()).unwrap();

        let key = vault.stored().expect("key was created");
        let key_hex = hex(&key);
        let mut scanned = 0;
        for name in dir.file_names() {
            let bytes = fs::read(dir.0.join(&name)).unwrap();
            scanned += 1;
            for needle in [
                SECRET_TEXT.as_bytes(),
                TOOL_SECRET.as_bytes(),
                "çğıöşü".as_bytes(),
                b"read_file",
                b"rapor.docx",
                b"\"role\"",
                b"messages",
                b"tool_calls",
                &key[..],
                key_hex.as_bytes(),
            ] {
                assert!(!contains(&bytes, needle), "{name} leaks {needle:?}");
            }
        }
        assert_eq!(
            scanned,
            3,
            "session, key id and lock file only: {:?}",
            dir.file_names()
        );
        let session = fs::read(session_file(&dir, "s1")).unwrap();
        assert_eq!(&session[..8], b"EVRNHIST");
        assert_eq!(&session[8..10], &1u16.to_be_bytes());
    }

    #[test]
    fn every_write_uses_a_fresh_nonce() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        let mut nonces = HashSet::new();
        let mut bodies = HashSet::new();

        for _ in 0..64 {
            store.save(&id("s1"), &sample()).unwrap();
            let file = fs::read(session_file(&dir, "s1")).unwrap();
            assert!(nonces.insert(file[10..HEADER_LEN].to_vec()), "nonce reused");
            assert!(
                bodies.insert(file[HEADER_LEN..].to_vec()),
                "ciphertext repeated"
            );
        }
    }

    #[test]
    fn key_is_created_once_and_reused_after_reopening() {
        let dir = TempDir::new();
        let vault = Arc::new(MemoryVault::default());

        store_in(&dir, &vault).save(&id("a"), &sample()).unwrap();
        let reopened = store_in(&dir, &vault);
        reopened.save(&id("b"), &sample()).unwrap();

        assert_eq!(vault.saves.load(Ordering::SeqCst), 1);
        assert_eq!(reopened.load(&id("a")).unwrap(), sample());
        assert_eq!(reopened.list().unwrap(), vec![id("a"), id("b")]);
    }

    #[test]
    fn concurrent_first_writers_create_exactly_one_key() {
        let dir = TempDir::new();
        let vault = Arc::new(MemoryVault {
            stall_when_empty: true,
            ..MemoryVault::default()
        });

        let writers: Vec<_> = (0..8)
            .map(|index| {
                let (path, vault) = (dir.0.clone(), vault.clone());
                thread::spawn(move || {
                    // Separate handles on the same directory, as separate processes would have.
                    let store = HistoryStore::open(path, vault).unwrap();
                    let messages = vec![Message::user(format!("{SECRET_TEXT} {index}"))];
                    store.save(&id(&format!("s{index}")), &messages).unwrap();
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }

        assert_eq!(vault.saves.load(Ordering::SeqCst), 1);
        let store = store_in(&dir, &vault);
        for index in 0..8 {
            let loaded = store.load(&id(&format!("s{index}"))).unwrap();
            assert_eq!(
                loaded,
                vec![Message::user(format!("{SECRET_TEXT} {index}"))]
            );
        }
    }

    #[test]
    fn concurrent_writes_of_one_session_never_mix_or_leak_temp_files() {
        let dir = TempDir::new();
        let vault = Arc::new(MemoryVault::default());
        store_in(&dir, &vault).save(&id("s1"), &sample()).unwrap();
        let candidates: Vec<Vec<Message>> = (0..4)
            .map(|index| vec![Message::user(format!("{SECRET_TEXT} {index}"))])
            .collect();

        let mut handles = Vec::new();
        for messages in &candidates {
            let (path, vault, messages) = (dir.0.clone(), vault.clone(), messages.clone());
            handles.push(thread::spawn(move || {
                let store = HistoryStore::open(path, vault).unwrap();
                for _ in 0..10 {
                    store.save(&id("s1"), &messages).unwrap();
                }
            }));
        }
        let reader = {
            let (path, vault) = (dir.0.clone(), vault.clone());
            let candidates = candidates.clone();
            thread::spawn(move || {
                let store = HistoryStore::open(path, vault).unwrap();
                for _ in 0..40 {
                    let loaded = store.load(&id("s1")).unwrap();
                    assert!(loaded == sample() || candidates.contains(&loaded));
                }
            })
        };
        for handle in handles {
            handle.join().unwrap();
        }
        reader.join().unwrap();

        let store = store_in(&dir, &vault);
        assert!(candidates.contains(&store.load(&id("s1")).unwrap()));
        assert_eq!(dir.file_names(), vec![".key-id", ".lock", "session-s1.evh"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_briefly_held_by_another_program_does_not_lose_a_save() {
        use crate::retry::testing::{Held, SHARE_NOTHING, SHARE_READ_WRITE};

        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        store.save(&id("s1"), &sample()).unwrap();

        for (name, share) in [
            ("session-s1.evh", SHARE_READ_WRITE),
            ("session-s1.evh", SHARE_NOTHING),
            (".key-id", SHARE_NOTHING),
            (".lock", SHARE_NOTHING),
        ] {
            let held = Held::release_on_first_pause(&dir.0.join(name), share);
            store.save(&id("s1"), &sample()).unwrap();
            assert!(held.released(), "{name} was never in the way");
        }

        let held = Held::release_on_first_pause(&session_file(&dir, "s1"), SHARE_NOTHING);
        assert_eq!(store.load(&id("s1")).unwrap(), sample());
        assert!(held.released());

        let held = Held::release_on_first_pause(&session_file(&dir, "s1"), SHARE_READ_WRITE);
        store.delete(&id("s1")).unwrap();
        assert!(held.released());
        assert_eq!(dir.file_names(), vec![".key-id", ".lock"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_stays_held_fails_the_save_and_keeps_the_old_history() {
        use crate::retry::testing::{Held, SHARE_READ_WRITE};

        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        store.save(&id("s1"), &sample()).unwrap();
        let held = Held::open(&session_file(&dir, "s1"), SHARE_READ_WRITE);

        let error = store.save(&id("s1"), &[]).unwrap_err();

        assert_eq!(error, HistoryError::Io(io::ErrorKind::PermissionDenied));
        drop(held);
        assert_eq!(store.load(&id("s1")).unwrap(), sample());
        assert_eq!(dir.file_names(), vec![".key-id", ".lock", "session-s1.evh"]);
    }

    #[test]
    fn wrong_key_is_rejected() {
        let dir = TempDir::new();
        store_in(&dir, &Arc::new(MemoryVault::default()))
            .save(&id("s1"), &sample())
            .unwrap();
        let store_id = fs::read_to_string(dir.0.join(".key-id")).unwrap();
        let other_vault = Arc::new(MemoryVault::default());
        other_vault.keys.lock().unwrap().insert(store_id, [2; 32]);

        let other = store_in(&dir, &other_vault);

        assert_eq!(
            other.load(&id("s1")).unwrap_err(),
            HistoryError::AuthenticationFailed
        );
    }

    #[test]
    fn any_changed_byte_is_rejected() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        store
            .save(&id("s1"), &[Message::user(SECRET_TEXT)])
            .unwrap();
        let path = session_file(&dir, "s1");
        let original = fs::read(&path).unwrap();

        for position in 0..original.len() {
            for mask in [0x01u8, 0x80] {
                let mut changed = original.clone();
                changed[position] ^= mask;
                fs::write(&path, &changed).unwrap();
                let error = store.load(&id("s1")).unwrap_err();
                assert!(
                    matches!(
                        error,
                        HistoryError::Unreadable
                            | HistoryError::UnsupportedVersion
                            | HistoryError::AuthenticationFailed
                    ),
                    "byte {position} mask {mask:#x}: {error:?}"
                );
            }
        }
        fs::write(&path, &original).unwrap();
        assert!(store.load(&id("s1")).is_ok());
    }

    #[test]
    fn truncated_extended_and_foreign_files_are_rejected() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        store.save(&id("s1"), &sample()).unwrap();
        let path = session_file(&dir, "s1");
        let original = fs::read(&path).unwrap();

        for length in 0..original.len() {
            fs::write(&path, &original[..length]).unwrap();
            assert!(store.load(&id("s1")).is_err(), "truncated to {length}");
        }
        let mut extended = original.clone();
        extended.push(0);
        fs::write(&path, &extended).unwrap();
        assert_eq!(
            store.load(&id("s1")).unwrap_err(),
            HistoryError::AuthenticationFailed
        );

        fs::write(
            &path,
            b"{\"messages\":[{\"role\":\"user\",\"content\":\"merhaba\"}]}",
        )
        .unwrap();
        assert_eq!(store.load(&id("s1")).unwrap_err(), HistoryError::Unreadable);
    }

    #[test]
    fn unknown_version_is_rejected_before_decrypting() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        store.save(&id("s1"), &sample()).unwrap();
        let path = session_file(&dir, "s1");
        let mut file = fs::read(&path).unwrap();
        file[9] = 2;
        fs::write(&path, &file).unwrap();

        assert_eq!(
            store.load(&id("s1")).unwrap_err(),
            HistoryError::UnsupportedVersion
        );
    }

    #[test]
    fn a_file_moved_to_another_session_name_is_rejected() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        store.save(&id("a"), &sample()).unwrap();
        store.save(&id("b"), &[Message::user("başka")]).unwrap();

        fs::copy(session_file(&dir, "a"), session_file(&dir, "b")).unwrap();

        assert_eq!(
            store.load(&id("b")).unwrap_err(),
            HistoryError::AuthenticationFailed
        );
        assert_eq!(store.load(&id("a")).unwrap(), sample());
    }

    #[test]
    fn oversized_files_are_rejected_without_being_read() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        let file = File::create(session_file(&dir, "big")).unwrap();
        file.set_len(MAX_FILE_BYTES as u64 + 1).unwrap();
        drop(file);

        assert_eq!(store.load(&id("big")).unwrap_err(), HistoryError::TooLarge);
    }

    #[test]
    fn oversized_session_is_not_saved_and_old_content_survives() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        store.save(&id("s1"), &sample()).unwrap();

        let huge = vec![Message::user("x".repeat(MAX_SESSION_BYTES))];
        assert_eq!(
            store.save(&id("s1"), &huge).unwrap_err(),
            HistoryError::TooLarge
        );

        assert_eq!(store.load(&id("s1")).unwrap(), sample());
        assert_eq!(dir.file_names(), vec![".key-id", ".lock", "session-s1.evh"]);
    }

    #[test]
    fn lost_key_never_triggers_a_silent_new_key() {
        let dir = TempDir::new();
        store_in(&dir, &Arc::new(MemoryVault::default()))
            .save(&id("s1"), &sample())
            .unwrap();
        let empty_vault = Arc::new(MemoryVault::default());
        let store = store_in(&dir, &empty_vault);

        assert_eq!(store.load(&id("s1")).unwrap_err(), HistoryError::KeyMissing);
        assert_eq!(
            store.save(&id("s2"), &sample()).unwrap_err(),
            HistoryError::KeyMissing
        );

        assert_eq!(empty_vault.saves.load(Ordering::SeqCst), 0);
        assert_eq!(store.list().unwrap(), vec![id("s1")]);
    }

    #[test]
    fn key_the_vault_did_not_keep_blocks_the_write() {
        let dir = TempDir::new();
        let vault = Arc::new(MemoryVault {
            drop_saves: true,
            ..MemoryVault::default()
        });

        let error = store_in(&dir, &vault)
            .save(&id("s1"), &sample())
            .unwrap_err();

        assert_eq!(error, HistoryError::KeyStore(KeyStoreError::Failed));
        assert_eq!(dir.file_names(), vec![".key-id", ".lock"]);
    }

    #[test]
    fn credential_store_failures_write_nothing() {
        let dir = TempDir::new();
        let vault = Arc::new(MemoryVault::default());
        *vault.fail.lock().unwrap() = Some(KeyStoreError::AccessDenied);
        let store = store_in(&dir, &vault);

        assert_eq!(
            store.save(&id("s1"), &sample()).unwrap_err(),
            HistoryError::KeyStore(KeyStoreError::AccessDenied)
        );
        assert!(store.list().unwrap().is_empty());
        assert_eq!(vault.saves.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn missing_session_and_idempotent_delete() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));

        assert_eq!(
            store.load(&id("none")).unwrap_err(),
            HistoryError::SessionNotFound
        );
        store.delete(&id("none")).unwrap();

        store.save(&id("s1"), &sample()).unwrap();
        store.delete(&id("s1")).unwrap();
        assert_eq!(
            store.load(&id("s1")).unwrap_err(),
            HistoryError::SessionNotFound
        );
    }

    #[test]
    fn crash_leftovers_are_ignored_and_cleaned_on_the_next_write() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        store.save(&id("s1"), &sample()).unwrap();
        let leftover = dir.0.join(".session-s1-00ff00ff00ff00ff.tmp");
        fs::write(&leftover, b"half a write").unwrap();
        fs::write(dir.0.join("notes.txt"), b"not ours").unwrap();

        assert_eq!(store.load(&id("s1")).unwrap(), sample());
        assert_eq!(store.list().unwrap(), vec![id("s1")]);

        store.save(&id("s1"), &[Message::user("yeni")]).unwrap();

        assert!(!leftover.exists());
        assert!(dir.0.join("notes.txt").exists());
        assert_eq!(store.load(&id("s1")).unwrap(), vec![Message::user("yeni")]);
    }

    #[test]
    fn failed_replace_keeps_the_directory_clean() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        // A directory squatting on the session's name makes the final rename fail.
        fs::create_dir(session_file(&dir, "s1")).unwrap();

        let error = store.save(&id("s1"), &sample()).unwrap_err();

        assert!(matches!(error, HistoryError::Io(_)), "{error:?}");
        assert_eq!(dir.file_names(), vec![".key-id", ".lock", "session-s1.evh"]);
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn session_ids_are_validated() {
        for bad in [
            "",
            "../x",
            "a/b",
            "a\\b",
            "A",
            "a b",
            "a.b",
            "con\0",
            "ş",
            &"a".repeat(65),
        ] {
            assert_eq!(
                SessionId::new(bad).unwrap_err(),
                HistoryError::InvalidSessionId,
                "{bad:?}"
            );
        }
        for good in ["a", "0", "oturum-1", &"a".repeat(64)] {
            assert!(SessionId::new(good).is_ok());
        }
    }

    #[test]
    fn generated_ids_are_valid_and_distinct() {
        let first = SessionId::generate().unwrap();
        let second = SessionId::generate().unwrap();

        assert_ne!(first, second);
        assert_eq!(first.as_str().len(), 32);
        assert!(SessionId::new(first.as_str()).is_ok());
    }

    #[test]
    fn debug_and_errors_do_not_leak_content_keys_or_paths() {
        let dir = TempDir::new();
        let vault = Arc::new(MemoryVault::default());
        let store = store_in(&dir, &vault);
        store.save(&id("s1"), &sample()).unwrap();
        let key_hex = hex(&vault.stored().unwrap());
        let path_text = dir.0.to_string_lossy().into_owned();

        let mut shown = vec![format!("{store:?}"), format!("{:?}", sample())];
        let errors = [
            HistoryError::InvalidSessionId,
            HistoryError::SessionNotFound,
            HistoryError::TooLarge,
            HistoryError::Unreadable,
            HistoryError::UnsupportedVersion,
            HistoryError::AuthenticationFailed,
            HistoryError::KeyMissing,
            HistoryError::KeyIdDamaged,
            HistoryError::KeyStore(KeyStoreError::CorruptEntry),
            HistoryError::KeyStore(KeyStoreError::Failed),
            HistoryError::Random,
            HistoryError::Io(io::ErrorKind::PermissionDenied),
        ];
        for error in errors {
            let message = error.to_string();
            assert!(message.ends_with('.'), "{message}");
            shown.push(format!("{error:?}"));
            shown.push(message);
        }
        fs::write(session_file(&dir, "s1"), b"damaged").unwrap();
        shown.push(format!("{:?}", store.load(&id("s1"))));

        for text in shown {
            for needle in [
                SECRET_TEXT,
                TOOL_SECRET,
                key_hex.as_str(),
                path_text.as_str(),
            ] {
                assert!(!text.contains(needle), "{text}");
            }
        }
    }

    #[test]
    fn stores_sharing_a_vault_get_separate_keys() {
        let vault = Arc::new(MemoryVault {
            stall_when_empty: true,
            ..MemoryVault::default()
        });
        let dirs = [TempDir::new(), TempDir::new()];

        let writers: Vec<_> = dirs
            .iter()
            .map(|dir| {
                let (path, vault) = (dir.0.clone(), vault.clone());
                thread::spawn(move || {
                    let store = HistoryStore::open(path, vault).unwrap();
                    store.save(&id("s1"), &sample()).unwrap();
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }

        for dir in &dirs {
            assert_eq!(store_in(dir, &vault).load(&id("s1")).unwrap(), sample());
        }
        let keys: HashSet<_> = vault.keys.lock().unwrap().values().copied().collect();
        assert_eq!(keys.len(), 2);
    }

    #[test]
    fn delete_also_removes_copies_left_by_interrupted_writes() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        store.save(&id("s1"), &sample()).unwrap();
        fs::write(dir.0.join(".session-00ff00ff00ff00ff.tmp"), b"half a write").unwrap();

        store.delete(&id("s1")).unwrap();

        assert_eq!(dir.file_names(), vec![".key-id", ".lock"]);
    }

    #[test]
    fn reset_recovers_from_a_lost_key_and_keeps_other_files() {
        let dir = TempDir::new();
        store_in(&dir, &Arc::new(MemoryVault::default()))
            .save(&id("s1"), &sample())
            .unwrap();
        fs::write(dir.0.join("notes.txt"), b"not ours").unwrap();
        let vault = Arc::new(MemoryVault::default());
        let store = store_in(&dir, &vault);
        assert_eq!(
            store.save(&id("s2"), &sample()).unwrap_err(),
            HistoryError::KeyMissing
        );

        store.reset().unwrap();

        assert_eq!(dir.file_names(), vec![".lock", "notes.txt"]);
        store.save(&id("s2"), &sample()).unwrap();
        assert_eq!(store.load(&id("s2")).unwrap(), sample());
    }

    #[test]
    fn reset_deletes_the_key_so_old_copies_stay_unreadable() {
        let dir = TempDir::new();
        let vault = Arc::new(MemoryVault::default());
        let store = store_in(&dir, &vault);
        store.save(&id("s1"), &sample()).unwrap();

        store.reset().unwrap();

        assert!(vault.keys.lock().unwrap().is_empty());
        assert_eq!(dir.file_names(), vec![".lock"]);
    }

    #[test]
    fn a_damaged_key_id_is_reported_and_can_be_reset() {
        let dir = TempDir::new();
        let store = store_in(&dir, &Arc::new(MemoryVault::default()));
        store.save(&id("s1"), &sample()).unwrap();

        for damaged in ["", "../..", &"A".repeat(32), &"a".repeat(33)] {
            fs::write(dir.0.join(".key-id"), damaged).unwrap();
            assert_eq!(
                store.load(&id("s1")).unwrap_err(),
                HistoryError::KeyIdDamaged,
                "{damaged:?}"
            );
            assert_eq!(
                store.save(&id("s1"), &sample()).unwrap_err(),
                HistoryError::KeyIdDamaged
            );
        }

        store.reset().unwrap();
        store.save(&id("s1"), &sample()).unwrap();
        assert_eq!(store.load(&id("s1")).unwrap(), sample());
    }

    #[test]
    fn history_key_errors_do_not_talk_about_the_api_key() {
        for error in [KeyStoreError::CorruptEntry, KeyStoreError::Failed] {
            let message = HistoryError::KeyStore(error).to_string();
            assert!(!message.contains("API"), "{message}");
        }
    }

    #[test]
    fn the_native_key_store_can_serve_as_a_vault() {
        fn assert_vault<T: KeyVault>() {}
        assert_vault::<HistoryKeyStore>();
    }

    /// Written by the code as it was before the sealing moved to `sealed`, with
    /// the key `[7; 32]` and the session name `old-session`.
    const OLD_SESSION_FILE: &str = concat!(
        "4556524e484953540001e5ffe065d861212fc24d16e1da57e9a3f131d39970d21c4265db374f18d3",
        "f9c83a09cc1f2917dadc8f6b80928967533df824ccef10bd66cae41e370bd3687540a0414dd2d5c8",
        "52b32af97a3d697a952e36405f07e04f886b611abf8883a7ae84dbd3c0b83131b32bc8fb98251ebc",
        "1d5c4edfe248a315af0762a7f843468665498e7cb89b0372f2daea1336160f3a904425a0efdfe706",
        "6fe9d431cc372a70852e870f9cb298f0d17057a1aec9c71e00c085094c0a1da95477321e6618a244",
        "85857863cf4bba2b89ba277a51cc52eadeb9a1f76088af7ba433d6cb86e7c08af959ece2941348bc",
        "ed9b0255ca9a8d4f5b6d6e33f032ba57f85626a4a39d776effeef9eb7f75685dd5e4f37e5c8fe7bf",
        "ae5f63818c4449953e031259fea801d22379e37cda3d3c66539ac1edfb01e6d6c34013a0e9a90090",
        "53aed01ca98640b1f36ffa6cd3b83f9910f5fe5ceb6f7ccf576a97ce00b8dacc32e1f214e6556069",
        "2554e3b0ed944f5a",
    );

    #[test]
    fn a_session_saved_by_the_earlier_format_still_opens() {
        let dir = TempDir::new();
        let vault = Arc::new(MemoryVault::default());
        let store_id = "0123456789abcdef0123456789abcdef";
        vault
            .keys
            .lock()
            .unwrap()
            .insert(store_id.to_string(), [7; 32]);
        fs::write(dir.0.join(".key-id"), store_id).unwrap();
        let bytes: Vec<u8> = (0..OLD_SESSION_FILE.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&OLD_SESSION_FILE[i..i + 2], 16).unwrap())
            .collect();
        fs::write(session_file(&dir, "old-session"), bytes).unwrap();

        let messages = store_in(&dir, &vault).load(&id("old-session")).unwrap();

        let expected = [
            Message::System {
                content: "sistem".into(),
            },
            Message::User {
                content: "SENTETIK eski kayıt çğıİöşü".into(),
            },
            Message::Assistant {
                content: None,
                tool_calls: vec![ToolCall {
                    id: "c1".into(),
                    name: "read_file".into(),
                    arguments: json!({"path": "a.txt"}),
                }],
            },
            Message::Tool {
                tool_call_id: "c1".into(),
                content: "icerik".into(),
            },
        ];
        assert_eq!(messages, expected);
    }
}
