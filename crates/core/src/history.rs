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

use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use chacha20poly1305::{AeadInOut, KeyInit, XChaCha20Poly1305, XNonce};
use evren_client::keystore::{HistoryKey, HistoryKeyStore, KeyStoreError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::{Zeroize, Zeroizing};

use crate::message::{Message, ToolCall};

const MAGIC: &[u8; 8] = b"EVRNHIST";
const VERSION: u16 = 1;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;
const HEADER_LEN: usize = MAGIC.len() + 2 + NONCE_LEN;
const MAX_ID_LEN: usize = 64;

/// Largest serialized session accepted when saving or opening (32 MiB).
pub const MAX_SESSION_BYTES: usize = 32 * 1024 * 1024;
const MAX_FILE_BYTES: usize = HEADER_LEN + MAX_SESSION_BYTES + TAG_LEN;

const FILE_PREFIX: &str = "session-";
const FILE_SUFFIX: &str = ".evh";
const TEMP_PREFIX: &str = ".session-";
const TEMP_SUFFIX: &str = ".tmp";
const LOCK_FILE: &str = ".lock";
const KEY_ID_FILE: &str = ".key-id";
const KEY_ID_LEN: usize = 32;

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
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|_| HistoryError::Random)?;
        Ok(Self(hex(&bytes)))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    text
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
    dir: PathBuf,
    vault: Box<dyn KeyVault>,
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
        let dir = dir.into();
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        Ok(Self {
            dir,
            vault: Box::new(vault),
        })
    }

    /// Replaces the saved history of `id` with `messages`.
    ///
    /// The first save in an empty directory creates the key. When history
    /// already exists but the key is gone, it fails with
    /// [`HistoryError::KeyMissing`] rather than start over with a new key.
    pub fn save(&self, id: &SessionId, messages: &[Message]) -> Result<(), HistoryError> {
        let mut buffer = encode(messages)?;
        let _lock = self.lock()?;
        // Leftovers are only ciphertext; failing to remove one must not lose this save.
        let _ = self.remove_stale_temp_files();
        let key = self.key_for_write()?;
        let file = seal(&key, id, &mut buffer)?;
        self.write_atomically(&self.session_path(id), &file)
    }

    /// Opens and verifies the saved history of `id`.
    pub fn load(&self, id: &SessionId) -> Result<Vec<Message>, HistoryError> {
        let file = read_limited(&self.session_path(id))?;
        check_header(&file)?;
        let store_id = self.key_id()?.ok_or(HistoryError::KeyMissing)?;
        let key = self
            .vault
            .load(&store_id)?
            .ok_or(HistoryError::KeyMissing)?;
        decode(&open(&key, id, &file)?)
    }

    /// Ids of all saved sessions, sorted. Files are not opened.
    pub fn list(&self) -> Result<Vec<SessionId>, HistoryError> {
        let mut ids = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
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
        let _lock = self.lock()?;
        remove_if_present(&self.session_path(id))?;
        self.remove_stale_temp_files()?;
        sync_dir(&self.dir)
    }

    /// Deletes every saved session and this store's key, so that saving works
    /// again after the key was lost or damaged. Nothing can be recovered.
    pub fn reset(&self) -> Result<(), HistoryError> {
        let _lock = self.lock()?;
        for id in self.list()? {
            remove_if_present(&self.session_path(&id))?;
        }
        self.remove_stale_temp_files()?;
        match self.key_id() {
            // A damaged id names no key that could be deleted.
            Ok(None) | Err(HistoryError::KeyIdDamaged) => {}
            Ok(Some(store_id)) => self.vault.delete(&store_id)?,
            Err(error) => return Err(error),
        }
        remove_if_present(&self.dir.join(KEY_ID_FILE))?;
        sync_dir(&self.dir)
    }

    /// The id under which this directory's key is stored, if one was assigned.
    fn key_id(&self) -> Result<Option<String>, HistoryError> {
        let file = match File::open(self.dir.join(KEY_ID_FILE)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(KEY_ID_LEN as u64 + 1).read_to_end(&mut bytes)?;
        let valid = bytes.len() == KEY_ID_LEN
            && bytes
                .iter()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        match String::from_utf8(bytes) {
            Ok(store_id) if valid => Ok(Some(store_id)),
            _ => Err(HistoryError::KeyIdDamaged),
        }
    }

    fn session_path(&self, id: &SessionId) -> PathBuf {
        self.dir
            .join(format!("{FILE_PREFIX}{}{FILE_SUFFIX}", id.as_str()))
    }

    /// Exclusive lock shared by every writer of this directory, in this
    /// process and others. Released when the returned file is dropped.
    fn lock(&self) -> Result<File, HistoryError> {
        let file = private_options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join(LOCK_FILE))?;
        file.lock()?;
        Ok(file)
    }

    /// Returns the key, creating it only in a directory with no history yet.
    /// Must run under the directory lock so two writers never create two keys.
    fn key_for_write(&self) -> Result<HistoryKey, HistoryError> {
        let existing = self.key_id()?;
        if let Some(store_id) = &existing
            && let Some(key) = self.vault.load(store_id)?
        {
            return Ok(key);
        }
        if !self.list()?.is_empty() {
            return Err(HistoryError::KeyMissing);
        }
        let store_id = match existing {
            Some(store_id) => store_id,
            None => {
                // Written before the key, so a crash here leaves no orphan key.
                let store_id = SessionId::generate()?.0;
                // Write nothing at all if the credential store cannot be used.
                self.vault.load(&store_id)?;
                self.write_atomically(&self.dir.join(KEY_ID_FILE), store_id.as_bytes())?;
                store_id
            }
        };
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| HistoryError::Random)?;
        let key = HistoryKey::from_bytes(bytes);
        bytes.zeroize();
        self.vault.save(&store_id, &key)?;
        // Never write data under a key the store did not keep.
        match self.vault.load(&store_id)? {
            Some(stored) if stored.expose_bytes() == key.expose_bytes() => Ok(key),
            _ => Err(KeyStoreError::Failed.into()),
        }
    }

    /// Removes temporary files left by a crashed writer. Only called under the
    /// lock, so no live writer owns any of them.
    fn remove_stale_temp_files(&self) -> Result<(), HistoryError> {
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let stale = entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(TEMP_PREFIX) && name.ends_with(TEMP_SUFFIX));
            if stale {
                remove_if_present(&entry.path())?;
            }
        }
        Ok(())
    }

    fn write_atomically(&self, target: &Path, bytes: &[u8]) -> Result<(), HistoryError> {
        let mut suffix = [0u8; 8];
        getrandom::fill(&mut suffix).map_err(|_| HistoryError::Random)?;
        let temp = self
            .dir
            .join(format!("{TEMP_PREFIX}{}{TEMP_SUFFIX}", hex(&suffix)));

        let result = write_synced(&temp, bytes)
            .and_then(|()| fs::rename(&temp, target))
            .and_then(|()| sync_dir(&self.dir).map_err(|_| io::ErrorKind::Other.into()));
        if let Err(error) = result {
            let _ = fs::remove_file(&temp);
            return Err(error.into());
        }
        Ok(())
    }
}

impl fmt::Debug for HistoryStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("HistoryStore { .. }")
    }
}

fn remove_if_present(path: &Path) -> Result<(), HistoryError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn private_options() -> OpenOptions {
    #[cfg(unix)]
    {
        let mut options = OpenOptions::new();
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
    }
    #[cfg(not(unix))]
    OpenOptions::new()
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = private_options().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Makes a rename or removal durable. Directories cannot be flushed on Windows.
fn sync_dir(dir: &Path) -> Result<(), HistoryError> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

fn read_limited(path: &Path) -> Result<Vec<u8>, HistoryError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(HistoryError::SessionNotFound);
        }
        Err(error) => return Err(error.into()),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(HistoryError::Unreadable);
    }
    if metadata.len() > MAX_FILE_BYTES as u64 {
        return Err(HistoryError::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(HistoryError::TooLarge);
    }
    Ok(bytes)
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
    buffer.reserve_exact(TAG_LEN);
    Ok(buffer)
}

/// Data bound to the ciphertext: format, version and the session it belongs to.
fn associated_data(id: &SessionId) -> Vec<u8> {
    let mut data = Vec::with_capacity(MAGIC.len() + 3 + id.as_str().len());
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(&VERSION.to_be_bytes());
    data.push(id.as_str().len() as u8);
    data.extend_from_slice(id.as_str().as_bytes());
    data
}

fn cipher(key: &HistoryKey) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.expose_bytes().into())
}

/// Encrypts `buffer` in place with a fresh random nonce and returns the file bytes.
fn seal(
    key: &HistoryKey,
    id: &SessionId,
    buffer: &mut Zeroizing<Vec<u8>>,
) -> Result<Vec<u8>, HistoryError> {
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|_| HistoryError::Random)?;
    cipher(key)
        .encrypt_in_place(&XNonce::from(nonce), &associated_data(id), &mut **buffer)
        .map_err(|_| HistoryError::Unreadable)?;

    let mut file = Vec::with_capacity(HEADER_LEN + buffer.len());
    file.extend_from_slice(MAGIC);
    file.extend_from_slice(&VERSION.to_be_bytes());
    file.extend_from_slice(&nonce);
    file.extend_from_slice(buffer);
    Ok(file)
}

fn check_header(file: &[u8]) -> Result<(), HistoryError> {
    if file.len() < HEADER_LEN + TAG_LEN || &file[..MAGIC.len()] != MAGIC {
        return Err(HistoryError::Unreadable);
    }
    let version = u16::from_be_bytes([file[MAGIC.len()], file[MAGIC.len() + 1]]);
    if version != VERSION {
        return Err(HistoryError::UnsupportedVersion);
    }
    Ok(())
}

fn open(key: &HistoryKey, id: &SessionId, file: &[u8]) -> Result<Zeroizing<Vec<u8>>, HistoryError> {
    check_header(file)?;
    let nonce: [u8; NONCE_LEN] = file[HEADER_LEN - NONCE_LEN..HEADER_LEN]
        .try_into()
        .map_err(|_| HistoryError::Unreadable)?;
    let mut plaintext = Zeroizing::new(file[HEADER_LEN..].to_vec());
    cipher(key)
        .decrypt_in_place(&XNonce::from(nonce), &associated_data(id), &mut *plaintext)
        .map_err(|_| HistoryError::AuthenticationFailed)?;
    if plaintext.len() > MAX_SESSION_BYTES {
        return Err(HistoryError::TooLarge);
    }
    Ok(plaintext)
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
}
