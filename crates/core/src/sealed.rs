//! What the encrypted stores share: the sealed file envelope, the per-directory
//! key, the directory lock and atomic replacement.
//!
//! ```text
//! magic [8] | version u16 BE | nonce [24] | XChaCha20-Poly1305(plaintext, tag 16)
//! ```
//!
//! The magic names the purpose of a file. It and the version are always part of
//! the associated data, so a file of one purpose never opens as another even
//! with the same key.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use chacha20poly1305::{AeadInOut, KeyInit, XChaCha20Poly1305, XNonce};
use evren_client::keystore::{HistoryKey, KeyStoreError};
use zeroize::{Zeroize, Zeroizing};

use crate::{history::KeyVault, retry};

const MAGIC_LEN: usize = 8;
const NONCE_LEN: usize = 24;
pub(crate) const TAG_LEN: usize = 16;
pub(crate) const HEADER_LEN: usize = MAGIC_LEN + 2 + NONCE_LEN;
const KEY_ID_LEN: usize = 32;
const LOCK_FILE: &str = ".lock";
const TEMP_SUFFIX: &str = ".tmp";

/// Why a shared operation failed. Each store turns it into its own error.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SealError {
    TooLarge,
    Unreadable,
    UnsupportedVersion,
    AuthenticationFailed,
    KeyMissing,
    KeyIdDamaged,
    KeyStore(KeyStoreError),
    Random,
    Io(io::ErrorKind),
}

impl From<KeyStoreError> for SealError {
    fn from(error: KeyStoreError) -> Self {
        Self::KeyStore(error)
    }
}

impl From<io::Error> for SealError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind())
    }
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N], SealError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| SealError::Random)?;
    Ok(bytes)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

/// One kind of sealed file.
pub(crate) struct Format {
    pub magic: &'static [u8; MAGIC_LEN],
    pub version: u16,
    pub max_plaintext: usize,
}

impl Format {
    pub(crate) const fn max_file_bytes(&self) -> usize {
        HEADER_LEN + self.max_plaintext + TAG_LEN
    }

    fn associated_data(&self, context: &[u8]) -> Vec<u8> {
        let mut data = Vec::with_capacity(MAGIC_LEN + 2 + context.len());
        data.extend_from_slice(self.magic);
        data.extend_from_slice(&self.version.to_be_bytes());
        data.extend_from_slice(context);
        data
    }

    /// Encrypts `buffer` in place with a fresh random nonce and returns the file bytes.
    pub(crate) fn seal(
        &self,
        key: &HistoryKey,
        context: &[u8],
        buffer: &mut Zeroizing<Vec<u8>>,
    ) -> Result<Vec<u8>, SealError> {
        let nonce: [u8; NONCE_LEN] = random()?;
        cipher(key)
            .encrypt_in_place(
                &XNonce::from(nonce),
                &self.associated_data(context),
                &mut **buffer,
            )
            .map_err(|_| SealError::Unreadable)?;

        let mut file = Vec::with_capacity(HEADER_LEN + buffer.len());
        file.extend_from_slice(self.magic);
        file.extend_from_slice(&self.version.to_be_bytes());
        file.extend_from_slice(&nonce);
        file.extend_from_slice(buffer);
        Ok(file)
    }

    pub(crate) fn check_header(&self, file: &[u8]) -> Result<(), SealError> {
        if file.len() < HEADER_LEN + TAG_LEN || &file[..MAGIC_LEN] != self.magic {
            return Err(SealError::Unreadable);
        }
        if u16::from_be_bytes([file[MAGIC_LEN], file[MAGIC_LEN + 1]]) != self.version {
            return Err(SealError::UnsupportedVersion);
        }
        Ok(())
    }

    pub(crate) fn open(
        &self,
        key: &HistoryKey,
        context: &[u8],
        file: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, SealError> {
        self.check_header(file)?;
        let nonce: [u8; NONCE_LEN] = file[HEADER_LEN - NONCE_LEN..HEADER_LEN]
            .try_into()
            .map_err(|_| SealError::Unreadable)?;
        let mut plaintext = Zeroizing::new(file[HEADER_LEN..].to_vec());
        cipher(key)
            .decrypt_in_place(
                &XNonce::from(nonce),
                &self.associated_data(context),
                &mut *plaintext,
            )
            .map_err(|_| SealError::AuthenticationFailed)?;
        if plaintext.len() > self.max_plaintext {
            return Err(SealError::TooLarge);
        }
        Ok(plaintext)
    }

    /// The file's bytes, or `None` when there is no such file.
    pub(crate) fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, SealError> {
        let file = match retry::while_in_use(|| File::open(path)) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(SealError::Unreadable);
        }
        let limit = self.max_file_bytes() as u64;
        if metadata.len() > limit {
            return Err(SealError::TooLarge);
        }
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(SealError::TooLarge);
        }
        Ok(Some(bytes))
    }
}

fn cipher(key: &HistoryKey) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.expose_bytes().into())
}

/// A directory with its own key, named by a random, non-secret id file.
pub(crate) struct SealedDir {
    path: PathBuf,
    vault: Box<dyn KeyVault>,
    key_id_file: &'static str,
    temp_prefix: &'static str,
}

impl SealedDir {
    /// Creates `path` if missing, readable only by its owner on Unix.
    pub(crate) fn create(
        path: PathBuf,
        vault: Box<dyn KeyVault>,
        key_id_file: &'static str,
        temp_prefix: &'static str,
    ) -> Result<Self, SealError> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path)?;
        Ok(Self {
            path,
            vault,
            key_id_file,
            temp_prefix,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Exclusive lock shared by every writer of this directory, in this
    /// process and others. Released when the returned file is dropped.
    pub(crate) fn lock(&self) -> Result<File, SealError> {
        let path = self.path.join(LOCK_FILE);
        let file = retry::while_in_use(|| {
            private_options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
        })?;
        file.lock()?;
        Ok(file)
    }

    /// The id under which this directory's key is stored, if one was assigned.
    fn key_id(&self) -> Result<Option<String>, SealError> {
        let path = self.path.join(self.key_id_file);
        let file = match retry::while_in_use(|| File::open(&path)) {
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
            _ => Err(SealError::KeyIdDamaged),
        }
    }

    /// The key of existing data; never creates one.
    pub(crate) fn existing_key(&self) -> Result<HistoryKey, SealError> {
        let store_id = self.key_id()?.ok_or(SealError::KeyMissing)?;
        self.vault.load(&store_id)?.ok_or(SealError::KeyMissing)
    }

    /// Returns the key, creating it only when `has_data` says there is nothing
    /// an old key protects. Must run under [`Self::lock`] so two writers never
    /// create two keys.
    pub(crate) fn key_for_write(
        &self,
        has_data: impl FnOnce() -> Result<bool, SealError>,
    ) -> Result<HistoryKey, SealError> {
        let existing = self.key_id()?;
        if let Some(store_id) = &existing
            && let Some(key) = self.vault.load(store_id)?
        {
            return Ok(key);
        }
        if has_data()? {
            return Err(SealError::KeyMissing);
        }
        let store_id = match existing {
            Some(store_id) => store_id,
            None => {
                // Written before the key, so a crash here leaves no orphan key.
                let store_id = hex(&random::<16>()?);
                // Write nothing at all if the credential store cannot be used.
                self.vault.load(&store_id)?;
                self.write_atomically(&self.path.join(self.key_id_file), store_id.as_bytes())?;
                store_id
            }
        };
        let mut bytes = random::<32>()?;
        let key = HistoryKey::from_bytes(bytes);
        bytes.zeroize();
        self.vault.save(&store_id, &key)?;
        // Never write data under a key the store did not keep.
        match self.vault.load(&store_id)? {
            Some(stored) if stored.expose_bytes() == key.expose_bytes() => Ok(key),
            _ => Err(KeyStoreError::Failed.into()),
        }
    }

    /// Deletes this directory's key and its id. Must run under [`Self::lock`].
    pub(crate) fn delete_key(&self) -> Result<(), SealError> {
        match self.key_id() {
            // A damaged id names no key that could be deleted.
            Ok(None) | Err(SealError::KeyIdDamaged) => {}
            Ok(Some(store_id)) => self.vault.delete(&store_id)?,
            Err(error) => return Err(error),
        }
        remove_if_present(&self.path.join(self.key_id_file))?;
        self.sync()
    }

    /// Removes temporary files left by a crashed writer. Only called under the
    /// lock, so no live writer owns any of them.
    pub(crate) fn remove_stale_temp_files(&self) -> Result<(), SealError> {
        for entry in fs::read_dir(&self.path)? {
            let entry = entry?;
            let stale = entry.file_name().to_str().is_some_and(|name| {
                name.starts_with(self.temp_prefix) && name.ends_with(TEMP_SUFFIX)
            });
            if stale {
                remove_if_present(&entry.path())?;
            }
        }
        Ok(())
    }

    pub(crate) fn write_atomically(&self, target: &Path, bytes: &[u8]) -> Result<(), SealError> {
        let temp = self.path.join(format!(
            "{}{}{TEMP_SUFFIX}",
            self.temp_prefix,
            hex(&random::<8>()?)
        ));

        let result = write_synced(&temp, bytes)
            // A refused rename leaves both files as they were.
            .and_then(|()| retry::while_in_use(|| fs::rename(&temp, target)))
            .and_then(|()| self.sync().map_err(|_| io::ErrorKind::Other.into()));
        if let Err(error) = result {
            let _ = fs::remove_file(&temp);
            return Err(error.into());
        }
        Ok(())
    }

    /// Makes a rename or removal durable. Directories cannot be flushed on Windows.
    pub(crate) fn sync(&self) -> Result<(), SealError> {
        #[cfg(unix)]
        File::open(&self.path)?.sync_all()?;
        Ok(())
    }
}

pub(crate) fn remove_if_present(path: &Path) -> Result<(), SealError> {
    match retry::while_in_use(|| fs::remove_file(path)) {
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
    #[cfg(test)]
    written::record(bytes);
    let mut file = private_options().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Records everything this thread hands to a temporary file, so tests can check
/// what reaches the disk even though the file is renamed away.
#[cfg(test)]
pub(crate) mod written {
    use std::cell::RefCell;

    thread_local! {
        static WRITES: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn record(bytes: &[u8]) {
        WRITES.with_borrow_mut(|writes| writes.push(bytes.to_vec()));
    }

    pub(crate) fn take() -> Vec<Vec<u8>> {
        WRITES.take()
    }
}
