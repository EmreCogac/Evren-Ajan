//! Encrypted local memory: a small set of notes kept between sessions.
//!
//! A library only: nothing here opens a default memory, decides whether memory
//! is switched on, or talks to the model. The caller passes a directory in the
//! application's data folder, outside the workspace, so the file tools cannot
//! reach it. All records live in one file there:
//!
//! ```text
//! "EVRNMEMO" | version u16 BE | nonce [24] | XChaCha20-Poly1305(JSON, tag 16)
//! ```
//!
//! The cipher, atomic replacement and locking are those of
//! [`crate::history`]. The key is the memory's own, named by `.memory-key-id`,
//! so it differs from the history key even in a shared directory, and the magic
//! is authenticated, so neither kind of file opens as the other. Reads and
//! changes hold an exclusive directory lock, so two processes do not lose each
//! other's records.
//!
//! Known limit: an older copy of the memory file, put back by someone who can
//! already write to the directory, is accepted. Encryption does not detect a
//! rollback, so deleted or replaced records can reappear that way. Only
//! [`MemoryStore::clear_all`], which destroys the key, makes old copies
//! unreadable. It can destroy the key only while `.memory-key-id` is intact: if
//! that file was deleted or damaged, the old key stays in the credential store.
//!
//! `Debug` output and errors never carry record text, keys or paths.

pub mod content;
pub mod context;

use std::{
    fmt, io,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use evren_client::keystore::{HistoryKeyStore, KeyStoreError};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    history::KeyVault,
    sealed::{self, Format, SealError, SealedDir, TAG_LEN},
};

/// Largest text of one record, in UTF-8 bytes.
pub const MAX_RECORD_BYTES: usize = 4 * 1024;
/// Largest number of records.
pub const MAX_RECORDS: usize = 200;
/// Largest sum of all record texts, in UTF-8 bytes.
pub const MAX_TOTAL_BYTES: usize = 64 * 1024;

const FORMAT: Format = Format {
    magic: b"EVRNMEMO",
    version: 1,
    // Room for the worst-case JSON escaping (6 bytes per byte) and the record fields.
    max_plaintext: 6 * MAX_TOTAL_BYTES + 200 * MAX_RECORDS,
};
const MEMORY_FILE: &str = "memory.evm";
const KEY_ID_FILE: &str = ".memory-key-id";
const TEMP_PREFIX: &str = ".memory-";
const ID_LEN: usize = 16;

/// Why a memory operation failed. Carries no content, key or path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryError {
    /// The id is not 16 characters of `0-9 a-f`.
    InvalidRecordId,
    /// No record has that id.
    RecordNotFound,
    /// The text is empty or only whitespace.
    EmptyText,
    /// The text is longer than [`MAX_RECORD_BYTES`].
    RecordTooLarge,
    /// [`MAX_RECORDS`] records already exist.
    TooManyRecords,
    /// All texts together would exceed [`MAX_TOTAL_BYTES`].
    MemoryFull,
    /// The memory file is larger than the limits allow.
    TooLarge,
    /// The file is not a memory file or its content is malformed.
    Unreadable,
    /// The file was written by a format version this program does not know.
    UnsupportedVersion,
    /// The file was changed, damaged or encrypted with a different key.
    AuthenticationFailed,
    /// Memory exists but its key is gone from the credential store.
    KeyMissing,
    /// The directory's key id is damaged.
    KeyIdDamaged,
    /// The operating system's credential store failed.
    KeyStore(KeyStoreError),
    /// The operating system could not provide random bytes.
    Random,
    /// The memory directory or a file could not be read or written.
    Io(io::ErrorKind),
}

impl fmt::Display for MemoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidRecordId => "Hafıza kaydının numarası geçersiz.",
            Self::RecordNotFound => "Bu numarayla bir hafıza kaydı bulunamadı.",
            Self::EmptyText => "Hafızaya boş bir kayıt eklenemez.",
            Self::RecordTooLarge => "Bu kayıt çok uzun. Daha kısa yazıp tekrar dene.",
            Self::TooManyRecords => {
                "Hafızadaki kayıt sayısı sınıra ulaştı. Yeni kayıt için gereksiz kayıtları sil."
            }
            Self::MemoryFull => "Hafıza doldu. Yeni bilgi için bazı kayıtları sil veya kısalt.",
            Self::TooLarge => "Hafıza dosyası izin verilen boyutu aşıyor, açılmadı.",
            Self::Unreadable => {
                "Hafıza dosyası okunamadı; bozulmuş veya bu programa ait olmayabilir."
            }
            Self::UnsupportedVersion => {
                "Hafıza dosyası daha yeni bir sürümle yazılmış. Programı güncelleyip tekrar dene."
            }
            Self::AuthenticationFailed => {
                "Hafıza dosyası değiştirilmiş, bozulmuş veya başka bir anahtarla şifrelenmiş. Dosya açılmadı."
            }
            Self::KeyMissing => {
                "Hafızayı çözecek anahtar bu bilgisayarın anahtar saklama alanında yok. Hafızayı tamamen silerek yeniden başlayabilirsin."
            }
            Self::KeyIdDamaged => {
                "Hafıza klasöründeki anahtar bilgisi bozulmuş. Hafızayı tamamen silerek yeniden başlayabilirsin."
            }
            // The key store's own messages speak of the API key.
            Self::KeyStore(KeyStoreError::CorruptEntry) => {
                "Hafızanın şifreleme anahtarı bozulmuş. Hafızayı tamamen silerek yeniden başlayabilirsin."
            }
            Self::KeyStore(KeyStoreError::Failed) => {
                "Hafızanın şifreleme anahtarı için saklama alanında işlem tamamlanamadı. Tekrar dene. Sorun sürerse BT birimine veya amirine bildir."
            }
            Self::KeyStore(error) => return fmt::Display::fmt(error, formatter),
            Self::Random => {
                "Bu bilgisayar güvenli rastgele veri üretemedi. Hafıza kaydedilmedi. Sorun sürerse BT birimine veya amirine bildir."
            }
            Self::Io(_) => {
                "Hafıza klasörüne erişilemedi. Klasörün var olduğunu ve yazma iznini kontrol et. Sorun sürerse BT birimine veya amirine bildir."
            }
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for MemoryError {}

impl From<SealError> for MemoryError {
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

impl From<KeyStoreError> for MemoryError {
    fn from(error: KeyStoreError) -> Self {
        Self::KeyStore(error)
    }
}

/// What a record is about.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    AboutMe,
    Rules,
    LastSession,
    OpenTasks,
    Notes,
}

impl Section {
    /// Every section, in the order to show them.
    pub const ALL: [Self; 5] = [
        Self::AboutMe,
        Self::Rules,
        Self::LastSession,
        Self::OpenTasks,
        Self::Notes,
    ];

    /// The stable name used in the file and by tool arguments.
    pub const fn name(self) -> &'static str {
        match self {
            Self::AboutMe => "about_me",
            Self::Rules => "rules",
            Self::LastSession => "last_session",
            Self::OpenTasks => "open_tasks",
            Self::Notes => "notes",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|section| section.name() == name)
    }

    /// The Turkish heading shown to the user.
    pub const fn title(self) -> &'static str {
        match self {
            Self::AboutMe => "Hakkımda",
            Self::Rules => "Kurallar",
            Self::LastSession => "Son oturum",
            Self::OpenTasks => "Açık işler",
            Self::Notes => "Serbest notlar",
        }
    }
}

/// The stable identifier of a record: 16 characters of `0-9 a-f`, random, so a
/// deleted record's id does not come to name another one.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(try_from = "String")]
pub struct RecordId(String);

impl RecordId {
    pub fn new(id: impl Into<String>) -> Result<Self, MemoryError> {
        let id = id.into();
        let valid = id.len() == ID_LEN
            && id
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        if valid {
            Ok(Self(id))
        } else {
            Err(MemoryError::InvalidRecordId)
        }
    }

    fn generate() -> Result<Self, MemoryError> {
        Ok(Self(sealed::hex(&sealed::random::<{ ID_LEN / 2 }>()?)))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for RecordId {
    type Error = MemoryError;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        Self::new(id)
    }
}

/// One remembered note.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryRecord {
    id: RecordId,
    section: Section,
    text: String,
    modified_ms: u64,
}

impl MemoryRecord {
    pub fn id(&self) -> &RecordId {
        &self.id
    }

    pub fn section(&self) -> Section {
        self.section
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// When the record was added or last replaced, to the millisecond.
    pub fn modified(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(self.modified_ms)
    }
}

impl fmt::Debug for MemoryRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MemoryRecord")
            .field("id", &self.id)
            .field("section", &self.section)
            .finish_non_exhaustive()
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    records: Vec<MemoryRecord>,
}

impl Document {
    fn position(&self, id: &RecordId) -> Result<usize, MemoryError> {
        self.records
            .iter()
            .position(|record| record.id == *id)
            .ok_or(MemoryError::RecordNotFound)
    }

    /// Checks a new text against the limits, not counting the record it replaces.
    fn check_text(&self, text: &str, replacing: Option<usize>) -> Result<(), MemoryError> {
        if text.trim().is_empty() {
            return Err(MemoryError::EmptyText);
        }
        if text.len() > MAX_RECORD_BYTES {
            return Err(MemoryError::RecordTooLarge);
        }
        let others: usize = self
            .records
            .iter()
            .enumerate()
            .filter(|(index, _)| Some(*index) != replacing)
            .map(|(_, record)| record.text.len())
            .sum();
        if others + text.len() > MAX_TOTAL_BYTES {
            return Err(MemoryError::MemoryFull);
        }
        Ok(())
    }
}

/// The encrypted memory in one directory.
pub struct MemoryStore {
    dir: SealedDir,
}

impl MemoryStore {
    /// Opens `dir` (created if missing) with the operating system's credential
    /// store as the key vault. Fails instead of falling back to a file when no
    /// credential store is usable. Reads no key and writes no memory.
    pub fn open_native(dir: impl Into<PathBuf>) -> Result<Self, MemoryError> {
        Self::open(dir, HistoryKeyStore::native()?)
    }

    pub fn open(
        dir: impl Into<PathBuf>,
        vault: impl KeyVault + 'static,
    ) -> Result<Self, MemoryError> {
        Ok(Self {
            dir: SealedDir::create(dir.into(), Box::new(vault), KEY_ID_FILE, TEMP_PREFIX)?,
        })
    }

    /// All records, oldest addition first. Empty when nothing was saved.
    pub fn list(&self) -> Result<Vec<MemoryRecord>, MemoryError> {
        let _lock = self.dir.lock()?;
        Ok(self.read()?.records)
    }

    pub fn get(&self, id: &RecordId) -> Result<MemoryRecord, MemoryError> {
        let _lock = self.dir.lock()?;
        let mut document = self.read()?;
        let index = document.position(id)?;
        Ok(document.records.swap_remove(index))
    }

    /// Saves a new record and returns it.
    ///
    /// The first write creates the key. When memory already exists but the key
    /// is gone, it fails rather than start over with a new key.
    pub fn add(&self, section: Section, text: &str) -> Result<MemoryRecord, MemoryError> {
        self.change(|document| {
            if document.records.len() >= MAX_RECORDS {
                return Err(MemoryError::TooManyRecords);
            }
            document.check_text(text, None)?;
            let id = loop {
                let id = RecordId::generate()?;
                if document.position(&id).is_err() {
                    break id;
                }
            };
            let record = MemoryRecord {
                id,
                section,
                text: text.to_string(),
                modified_ms: now_ms(),
            };
            document.records.push(record.clone());
            Ok(record)
        })
    }

    /// Replaces the text of a record, keeping its id and section.
    pub fn replace(&self, id: &RecordId, text: &str) -> Result<MemoryRecord, MemoryError> {
        self.change(|document| {
            let index = document.position(id)?;
            document.check_text(text, Some(index))?;
            let record = &mut document.records[index];
            record.text = text.to_string();
            record.modified_ms = now_ms();
            Ok(record.clone())
        })
    }

    pub fn delete(&self, id: &RecordId) -> Result<(), MemoryError> {
        self.change(|document| {
            let index = document.position(id)?;
            document.records.remove(index);
            Ok(())
        })
    }

    /// Deletes every record and the memory's key, without reading either, so it
    /// also works when the file or key is damaged. Nothing can be recovered.
    pub fn clear_all(&self) -> Result<(), MemoryError> {
        let _lock = self.dir.lock()?;
        sealed::remove_if_present(&self.file_path())?;
        self.dir.remove_stale_temp_files()?;
        self.dir.delete_key()?;
        Ok(())
    }

    fn file_path(&self) -> PathBuf {
        self.dir.path().join(MEMORY_FILE)
    }

    /// Must run under the directory lock.
    fn read(&self) -> Result<Document, MemoryError> {
        let Some(file) = FORMAT.read(&self.file_path())? else {
            return Ok(Document::default());
        };
        FORMAT.check_header(&file)?;
        let key = self.dir.existing_key()?;
        let plaintext = FORMAT.open(&key, &[], &file)?;
        serde_json::from_slice(&plaintext).map_err(|_| MemoryError::Unreadable)
    }

    /// Reads, edits and rewrites the memory under one lock. Nothing is written
    /// when `edit` fails.
    fn change<T>(
        &self,
        edit: impl FnOnce(&mut Document) -> Result<T, MemoryError>,
    ) -> Result<T, MemoryError> {
        let _lock = self.dir.lock()?;
        // Leftovers are only ciphertext; failing to remove one must not lose this change.
        let _ = self.dir.remove_stale_temp_files();
        let mut document = self.read()?;
        let result = edit(&mut document)?;
        self.write(&document)?;
        Ok(result)
    }

    fn write(&self, document: &Document) -> Result<(), MemoryError> {
        // Allocated once, so no plaintext copy is left behind by a reallocation.
        let mut buffer = Zeroizing::new(Vec::with_capacity(FORMAT.max_plaintext + TAG_LEN));
        serde_json::to_writer(&mut *buffer, document).map_err(|_| MemoryError::Unreadable)?;
        if buffer.len() > FORMAT.max_plaintext {
            return Err(MemoryError::TooLarge);
        }
        let key = self
            .dir
            .key_for_write(|| Ok(self.file_path().try_exists()?))?;
        let file = FORMAT.seal(&key, &[], &mut buffer)?;
        self.dir.write_atomically(&self.file_path(), &file)?;
        Ok(())
    }
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("MemoryStore { .. }")
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests;
