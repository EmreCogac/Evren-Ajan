use std::{
    collections::{HashMap, HashSet},
    env,
    fs::{self, File},
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use evren_client::keystore::HistoryKey;

use super::*;
use crate::{
    history::{HistoryError, HistoryStore, SessionId},
    message::Message,
};

const SECRET: &str = "SENTETIK-HAFIZA-METNI-9021 çğıİöşü";

static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "evren-memory-test-{}-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed),
            now_ms()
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

    fn memory(&self) -> PathBuf {
        self.0.join("memory.evm")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
struct Vault {
    keys: Mutex<HashMap<String, [u8; 32]>>,
    saves: AtomicUsize,
    fail: Mutex<Option<KeyStoreError>>,
    fail_delete: Mutex<bool>,
}

impl KeyVault for Arc<Vault> {
    fn load(&self, store_id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        if let Some(error) = *self.fail.lock().unwrap() {
            return Err(error);
        }
        let found = self.keys.lock().unwrap().get(store_id).copied();
        Ok(found.map(HistoryKey::from_bytes))
    }

    fn save(&self, store_id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        self.saves.fetch_add(1, Ordering::SeqCst);
        self.keys
            .lock()
            .unwrap()
            .insert(store_id.to_string(), *key.expose_bytes());
        Ok(())
    }

    fn delete(&self, store_id: &str) -> Result<(), KeyStoreError> {
        if *self.fail_delete.lock().unwrap() {
            return Err(KeyStoreError::AccessDenied);
        }
        self.keys.lock().unwrap().remove(store_id);
        Ok(())
    }
}

fn store_at(path: &Path, vault: &Arc<Vault>) -> MemoryStore {
    MemoryStore::open(path, vault.clone()).unwrap()
}

fn setup() -> (TempDir, Arc<Vault>, MemoryStore) {
    let dir = TempDir::new();
    let vault = Arc::new(Vault::default());
    let store = store_at(&dir.0, &vault);
    (dir, vault, store)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn records_round_trip_in_every_section() {
    let (dir, vault, store) = setup();
    let added: Vec<_> = Section::ALL
        .into_iter()
        .map(|section| {
            let text = format!("{SECRET} \"{}\"\n\u{0}", section.name());
            store.add(section, &text).unwrap()
        })
        .collect();

    let reopened = store_at(&dir.0, &vault);

    assert_eq!(reopened.list().unwrap(), added);
    for record in &added {
        assert_eq!(reopened.get(record.id()).unwrap(), *record);
    }
    let ids: HashSet<_> = added.iter().map(|record| record.id().clone()).collect();
    assert_eq!(ids.len(), added.len());
}

#[test]
fn replace_and_delete_keep_other_records() {
    let (_dir, _vault, store) = setup();
    let first = store.add(Section::Rules, "bir").unwrap();
    let second = store.add(Section::Notes, "iki").unwrap();
    thread::sleep(Duration::from_millis(20));

    let replaced = store.replace(first.id(), "üç").unwrap();

    assert_eq!(replaced.id(), first.id());
    assert_eq!(replaced.section(), Section::Rules);
    assert_eq!(replaced.text(), "üç");
    assert!(replaced.modified() > first.modified());
    assert_eq!(store.list().unwrap(), vec![replaced, second.clone()]);

    store.delete(first.id()).unwrap();

    assert_eq!(store.list().unwrap(), vec![second]);
    for error in [
        store.get(first.id()).unwrap_err(),
        store.replace(first.id(), "x").unwrap_err(),
        store.delete(first.id()).unwrap_err(),
    ] {
        assert_eq!(error, MemoryError::RecordNotFound);
    }
}

#[test]
fn an_unused_memory_is_empty_and_touches_no_key() {
    let (dir, vault, store) = setup();
    *vault.fail.lock().unwrap() = Some(KeyStoreError::AccessDenied);
    let id = RecordId::new("0".repeat(16)).unwrap();

    assert!(store.list().unwrap().is_empty());
    assert_eq!(store.delete(&id).unwrap_err(), MemoryError::RecordNotFound);
    assert_eq!(dir.file_names(), vec![".lock"]);
}

#[test]
fn disk_holds_no_plaintext_and_no_key() {
    let (dir, vault, store) = setup();
    let record = store.add(Section::AboutMe, SECRET).unwrap();
    store.replace(record.id(), SECRET).unwrap();
    store.add(Section::OpenTasks, SECRET).unwrap();

    let key = *vault.keys.lock().unwrap().values().next().unwrap();
    let key_hex = sealed::hex(&key);
    assert_eq!(
        dir.file_names(),
        vec![".lock", ".memory-key-id", "memory.evm"]
    );
    for name in dir.file_names() {
        let bytes = fs::read(dir.0.join(&name)).unwrap();
        for needle in [
            SECRET.as_bytes(),
            b"SENTETIK",
            "çğıİöşü".as_bytes(),
            b"about_me",
            b"records",
            record.id().as_str().as_bytes(),
            &key[..],
            key_hex.as_bytes(),
        ] {
            assert!(!contains(&bytes, needle), "{name} leaks {needle:?}");
        }
    }
}

#[test]
fn nothing_written_to_a_temporary_file_is_plaintext() {
    let (_dir, vault, store) = setup();
    sealed::written::take();

    let record = store.add(Section::AboutMe, SECRET).unwrap();
    store.replace(record.id(), SECRET).unwrap();
    store.add(Section::Rules, SECRET).unwrap();
    store.delete(record.id()).unwrap();

    let writes = sealed::written::take();
    // The key id once, then the memory file for each of the four changes.
    assert_eq!(writes.len(), 5);
    let key = *vault.keys.lock().unwrap().values().next().unwrap();
    for bytes in writes {
        for needle in [SECRET.as_bytes(), b"SENTETIK", b"records", &key[..]] {
            assert!(!contains(&bytes, needle));
        }
    }
}

#[test]
fn a_failed_write_leaves_no_temp_file_and_no_plaintext() {
    let (dir, _vault, store) = setup();
    // A directory squatting on the file's name makes reading and replacing fail.
    fs::create_dir(dir.memory()).unwrap();

    assert!(store.add(Section::Notes, SECRET).is_err());

    assert_eq!(dir.file_names(), vec![".lock", "memory.evm"]);
}

#[test]
fn any_changed_or_truncated_byte_is_rejected_and_not_overwritten() {
    let (dir, _vault, store) = setup();
    let record = store.add(Section::Notes, SECRET).unwrap();
    let original = fs::read(dir.memory()).unwrap();

    for position in 0..original.len() {
        let mut changed = original.clone();
        changed[position] ^= 0x01;
        for bytes in [changed.as_slice(), &original[..position]] {
            fs::write(dir.memory(), bytes).unwrap();
            assert!(store.list().is_err(), "byte {position}");
        }
    }
    let damaged = fs::read(dir.memory()).unwrap();
    assert!(store.add(Section::Notes, "yeni").is_err());
    assert!(store.delete(record.id()).is_err());
    assert_eq!(fs::read(dir.memory()).unwrap(), damaged);

    fs::write(dir.memory(), &original).unwrap();
    assert_eq!(store.list().unwrap(), vec![record]);
}

#[test]
fn purpose_is_bound_into_the_authenticated_data() {
    let (dir, vault, store) = setup();
    store.add(Section::Notes, SECRET).unwrap();
    let history = HistoryStore::open(&dir.0, vault.clone()).unwrap();
    let id = SessionId::new("s1").unwrap();
    // The history now looks up the very key the memory uses.
    fs::copy(dir.0.join(".memory-key-id"), dir.0.join(".key-id")).unwrap();
    let session = dir.0.join("session-s1.evh");
    let memory = fs::read(dir.memory()).unwrap();

    fs::write(&session, &memory).unwrap();
    assert_eq!(history.load(&id).unwrap_err(), HistoryError::Unreadable);
    let mut disguised = memory.clone();
    disguised[..8].copy_from_slice(b"EVRNHIST");
    fs::write(&session, &disguised).unwrap();
    assert_eq!(
        history.load(&id).unwrap_err(),
        HistoryError::AuthenticationFailed
    );

    history.save(&id, &[Message::user(SECRET)]).unwrap();
    let mut saved = fs::read(&session).unwrap();
    fs::write(dir.memory(), &saved).unwrap();
    assert_eq!(store.list().unwrap_err(), MemoryError::Unreadable);
    saved[..8].copy_from_slice(b"EVRNMEMO");
    fs::write(dir.memory(), &saved).unwrap();
    assert_eq!(store.list().unwrap_err(), MemoryError::AuthenticationFailed);
}

#[test]
fn memory_has_its_own_key_even_in_a_shared_directory() {
    let (dir, vault, store) = setup();
    let record = store.add(Section::Notes, SECRET).unwrap();
    let history = HistoryStore::open(&dir.0, vault.clone()).unwrap();
    let session = SessionId::new("s1").unwrap();
    history.save(&session, &[Message::user("merhaba")]).unwrap();
    let keys: HashSet<_> = vault.keys.lock().unwrap().values().copied().collect();
    assert_eq!(keys.len(), 2);

    history.reset().unwrap();
    assert_eq!(store.list().unwrap(), vec![record]);

    history.save(&session, &[Message::user("merhaba")]).unwrap();
    store.clear_all().unwrap();
    assert!(history.load(&session).is_ok());
}

#[test]
fn an_older_file_put_back_is_accepted_until_everything_is_cleared() {
    let (dir, _vault, store) = setup();
    let record = store.add(Section::Notes, SECRET).unwrap();
    let old = fs::read(dir.memory()).unwrap();
    store.delete(record.id()).unwrap();

    fs::write(dir.memory(), &old).unwrap();
    assert_eq!(store.list().unwrap(), vec![record]);

    store.clear_all().unwrap();
    fs::write(dir.memory(), &old).unwrap();
    assert_eq!(store.list().unwrap_err(), MemoryError::KeyMissing);
}

#[test]
fn clear_all_removes_file_key_and_leftovers_only() {
    let (dir, vault, store) = setup();
    store.add(Section::Rules, SECRET).unwrap();
    fs::write(dir.0.join(".memory-00ff00ff00ff00ff.tmp"), b"half a write").unwrap();
    fs::write(dir.0.join("notes.txt"), b"not ours").unwrap();

    store.clear_all().unwrap();

    assert_eq!(dir.file_names(), vec![".lock", "notes.txt"]);
    assert!(vault.keys.lock().unwrap().is_empty());
    assert!(store.list().unwrap().is_empty());
    store.clear_all().unwrap();
    store.add(Section::Rules, "yeni").unwrap();
}

#[test]
fn a_lost_key_or_damaged_key_id_is_never_replaced_silently() {
    let (dir, vault, store) = setup();
    store.add(Section::Rules, SECRET).unwrap();
    let before = fs::read(dir.memory()).unwrap();
    vault.keys.lock().unwrap().clear();

    assert_eq!(store.list().unwrap_err(), MemoryError::KeyMissing);
    assert_eq!(
        store.add(Section::Rules, "yeni").unwrap_err(),
        MemoryError::KeyMissing
    );
    assert_eq!(vault.saves.load(Ordering::SeqCst), 1);
    assert_eq!(fs::read(dir.memory()).unwrap(), before);

    fs::write(dir.0.join(".memory-key-id"), "../..").unwrap();
    assert_eq!(store.list().unwrap_err(), MemoryError::KeyIdDamaged);
    store.clear_all().unwrap();
    store.add(Section::Rules, "yeni").unwrap();
}

#[test]
fn an_unusable_credential_store_writes_nothing() {
    let (dir, vault, store) = setup();
    *vault.fail.lock().unwrap() = Some(KeyStoreError::AccessDenied);

    assert_eq!(
        store.add(Section::Notes, SECRET).unwrap_err(),
        MemoryError::KeyStore(KeyStoreError::AccessDenied)
    );
    assert_eq!(dir.file_names(), vec![".lock"]);
}

#[test]
fn text_limits_are_enforced_on_add_and_replace() {
    let (dir, _vault, store) = setup();
    let largest = "a".repeat(MAX_RECORD_BYTES);
    let record = store.add(Section::Notes, &largest).unwrap();
    let before = fs::read(dir.memory()).unwrap();

    for (text, expected) in [
        (String::new(), MemoryError::EmptyText),
        (" \n\t".to_string(), MemoryError::EmptyText),
        (
            "a".repeat(MAX_RECORD_BYTES + 1),
            MemoryError::RecordTooLarge,
        ),
        // Bytes count, not characters.
        (
            "ş".repeat(MAX_RECORD_BYTES / 2 + 1),
            MemoryError::RecordTooLarge,
        ),
    ] {
        assert_eq!(store.add(Section::Notes, &text).unwrap_err(), expected);
        assert_eq!(store.replace(record.id(), &text).unwrap_err(), expected);
    }
    assert_eq!(fs::read(dir.memory()).unwrap(), before);
}

#[test]
fn total_size_is_limited_even_with_worst_case_escaping() {
    let (_dir, _vault, store) = setup();
    let worst = "\u{1}".repeat(MAX_RECORD_BYTES);
    let records: Vec<_> = (0..MAX_TOTAL_BYTES / MAX_RECORD_BYTES)
        .map(|_| store.add(Section::Notes, &worst).unwrap())
        .collect();

    assert_eq!(
        store.add(Section::Notes, "a").unwrap_err(),
        MemoryError::MemoryFull
    );
    store.replace(records[0].id(), &worst).unwrap();
    store.replace(records[0].id(), "a").unwrap();
    store.add(Section::Notes, "a").unwrap();
    assert_eq!(store.list().unwrap().len(), records.len() + 1);
}

#[test]
fn record_count_is_limited_and_a_full_worst_case_memory_fits_the_file() {
    let (_dir, _vault, store) = setup();
    // As much text as fits in every record, each byte escaping to six.
    let text = "\u{1}".repeat(MAX_TOTAL_BYTES / MAX_RECORDS);
    let first = store.add(Section::LastSession, &text).unwrap();
    for _ in 1..MAX_RECORDS {
        store.add(Section::LastSession, &text).unwrap();
    }

    assert_eq!(
        store.add(Section::Notes, "a").unwrap_err(),
        MemoryError::TooManyRecords
    );
    assert_eq!(store.list().unwrap().len(), MAX_RECORDS);
    store.replace(first.id(), "b").unwrap();
    store.delete(first.id()).unwrap();
    store.add(Section::Notes, "a").unwrap();
}

#[test]
fn the_total_limit_is_exact_and_counts_bytes() {
    let (_dir, _vault, store) = setup();
    let largest = "ş".repeat(MAX_RECORD_BYTES / 2);
    for _ in 1..MAX_TOTAL_BYTES / MAX_RECORD_BYTES {
        store.add(Section::Notes, &largest).unwrap();
    }
    let last = store
        .add(Section::Notes, &"a".repeat(MAX_RECORD_BYTES - 1))
        .unwrap();
    let one = store.add(Section::Notes, "a").unwrap();

    assert_eq!(
        store.add(Section::Notes, "a").unwrap_err(),
        MemoryError::MemoryFull
    );
    assert_eq!(
        store.replace(one.id(), "ş").unwrap_err(),
        MemoryError::MemoryFull
    );
    assert_eq!(
        store
            .replace(last.id(), &"a".repeat(MAX_RECORD_BYTES))
            .unwrap_err(),
        MemoryError::MemoryFull
    );
    store
        .replace(last.id(), &"b".repeat(MAX_RECORD_BYTES - 1))
        .unwrap();
}

#[test]
fn concurrent_writers_lose_no_record() {
    let (dir, vault, _store) = setup();
    let writers: Vec<_> = (0..8)
        .map(|writer| {
            let (path, vault) = (dir.0.clone(), vault.clone());
            thread::spawn(move || {
                // Separate handles on the same directory, as separate processes would have.
                let store = store_at(&path, &vault);
                for index in 0..5 {
                    store
                        .add(Section::Notes, &format!("{writer}-{index}"))
                        .unwrap();
                    store.list().unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }

    let texts: HashSet<String> = store_at(&dir.0, &vault)
        .list()
        .unwrap()
        .iter()
        .map(|record| record.text().to_string())
        .collect();
    assert_eq!(texts.len(), 40);
    assert_eq!(vault.saves.load(Ordering::SeqCst), 1);
    assert_eq!(
        dir.file_names(),
        vec![".lock", ".memory-key-id", "memory.evm"]
    );
}

#[test]
fn oversized_files_are_rejected_without_being_read() {
    let (dir, _vault, store) = setup();
    let file = File::create(dir.memory()).unwrap();
    file.set_len(FORMAT.max_file_bytes() as u64 + 1).unwrap();
    drop(file);

    assert_eq!(store.list().unwrap_err(), MemoryError::TooLarge);

    let file = File::create(dir.memory()).unwrap();
    file.set_len(FORMAT.max_file_bytes() as u64).unwrap();
    drop(file);

    assert_eq!(store.list().unwrap_err(), MemoryError::Unreadable);
}

#[test]
fn a_memory_file_from_another_memory_is_rejected() {
    let (dir, vault, store) = setup();
    let other = TempDir::new();
    store.add(Section::Notes, "bir").unwrap();
    store_at(&other.0, &vault)
        .add(Section::Notes, "iki")
        .unwrap();

    fs::copy(other.memory(), dir.memory()).unwrap();

    assert_eq!(store.list().unwrap_err(), MemoryError::AuthenticationFailed);
}

#[test]
fn the_first_write_recovers_from_a_crash_at_any_step() {
    let id = "0123456789abcdef0123456789abcdef";
    for key_saved in [false, true] {
        let (dir, vault, store) = setup();
        fs::write(dir.0.join(".memory-key-id"), id).unwrap();
        if key_saved {
            vault.keys.lock().unwrap().insert(id.to_string(), [3; 32]);
        }
        fs::write(dir.0.join(".memory-00ff00ff00ff00ff.tmp"), b"half a write").unwrap();

        assert!(store.list().unwrap().is_empty());
        let record = store.add(Section::Notes, SECRET).unwrap();

        assert_eq!(store.list().unwrap(), vec![record]);
        assert_eq!(vault.keys.lock().unwrap().len(), 1);
        assert_eq!(
            dir.file_names(),
            vec![".lock", ".memory-key-id", "memory.evm"]
        );
    }
}

#[test]
fn a_failed_key_deletion_can_be_retried() {
    let (dir, vault, store) = setup();
    store.add(Section::Notes, SECRET).unwrap();
    *vault.fail_delete.lock().unwrap() = true;

    assert_eq!(
        store.clear_all().unwrap_err(),
        MemoryError::KeyStore(KeyStoreError::AccessDenied)
    );
    assert!(!dir.memory().exists());

    *vault.fail_delete.lock().unwrap() = false;
    store.clear_all().unwrap();
    assert!(vault.keys.lock().unwrap().is_empty());
    assert_eq!(dir.file_names(), vec![".lock"]);
}

#[test]
fn clearing_while_others_write_never_breaks_the_memory() {
    let (dir, vault, store) = setup();
    let writers: Vec<_> = (0..4)
        .map(|_| {
            let (path, vault) = (dir.0.clone(), vault.clone());
            thread::spawn(move || {
                let store = store_at(&path, &vault);
                for _ in 0..10 {
                    store.add(Section::Notes, "a").unwrap();
                    store.list().unwrap();
                }
            })
        })
        .collect();
    for _ in 0..10 {
        store.clear_all().unwrap();
        store.list().unwrap();
    }
    for writer in writers {
        writer.join().unwrap();
    }

    store.list().unwrap();
    assert!(vault.keys.lock().unwrap().len() <= 1);
    store.clear_all().unwrap();
    assert!(vault.keys.lock().unwrap().is_empty());
}

/// A vault in a directory, so that separate processes can share it.
struct FileVault(PathBuf);

impl KeyVault for FileVault {
    fn load(&self, store_id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        Ok(fs::read(self.0.join(store_id))
            .ok()
            .map(|bytes| HistoryKey::from_bytes(bytes.try_into().unwrap())))
    }

    fn save(&self, store_id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        fs::write(self.0.join(store_id), key.expose_bytes()).unwrap();
        Ok(())
    }

    fn delete(&self, store_id: &str) -> Result<(), KeyStoreError> {
        let _ = fs::remove_file(self.0.join(store_id));
        Ok(())
    }
}

const CHILD_ROOT: &str = "EVREN_TEST_MEMORY_ROOT";
const CHILD_ADDS: usize = 25;

/// Does nothing unless started by the test below.
#[test]
fn writer_process() {
    let Some(root) = env::var_os(CHILD_ROOT).map(PathBuf::from) else {
        return;
    };
    let store = MemoryStore::open(root.join("memory"), FileVault(root.join("keys"))).unwrap();
    while !root.join("go").exists() {
        thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..CHILD_ADDS {
        store.add(Section::Notes, "a").unwrap();
    }
}

#[test]
fn two_processes_lose_no_record() {
    let root = TempDir::new();
    fs::create_dir(root.0.join("keys")).unwrap();
    let children: Vec<_> = (0..2)
        .map(|_| {
            Command::new(env::current_exe().unwrap())
                .args(["--exact", "memory::tests::writer_process"])
                .env(CHILD_ROOT, &root.0)
                .stdout(Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    File::create(root.0.join("go")).unwrap();
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }

    let store = MemoryStore::open(root.0.join("memory"), FileVault(root.0.join("keys"))).unwrap();
    assert_eq!(store.list().unwrap().len(), 2 * CHILD_ADDS);
    assert_eq!(fs::read_dir(root.0.join("keys")).unwrap().count(), 1);
}

#[test]
fn record_ids_and_section_names_are_validated() {
    for bad in ["", "../x", "0123456789ABCDEF", "0123456789abcde", "ş"] {
        assert_eq!(
            RecordId::new(bad).unwrap_err(),
            MemoryError::InvalidRecordId
        );
    }
    for section in Section::ALL {
        assert_eq!(Section::from_name(section.name()), Some(section));
        assert_eq!(
            serde_json::to_value(section).unwrap(),
            serde_json::Value::from(section.name())
        );
    }
    assert_eq!(Section::from_name("Hakkımda"), None);
}

#[test]
fn debug_and_errors_do_not_leak_content_or_paths() {
    let (dir, _vault, store) = setup();
    let record = store.add(Section::Notes, SECRET).unwrap();
    let path = dir.0.to_string_lossy().into_owned();
    let mut shown = vec![format!("{store:?}"), format!("{record:?}")];
    for error in [
        MemoryError::InvalidRecordId,
        MemoryError::RecordNotFound,
        MemoryError::EmptyText,
        MemoryError::RecordTooLarge,
        MemoryError::TooManyRecords,
        MemoryError::MemoryFull,
        MemoryError::TooLarge,
        MemoryError::Unreadable,
        MemoryError::UnsupportedVersion,
        MemoryError::AuthenticationFailed,
        MemoryError::KeyMissing,
        MemoryError::KeyIdDamaged,
        MemoryError::KeyStore(KeyStoreError::CorruptEntry),
        MemoryError::KeyStore(KeyStoreError::Failed),
        MemoryError::Random,
        MemoryError::Io(io::ErrorKind::PermissionDenied),
    ] {
        let message = error.to_string();
        assert!(message.ends_with('.'), "{message}");
        assert!(!message.contains("API"), "{message}");
        shown.push(message);
    }

    for text in shown {
        assert!(
            !text.contains("SENTETIK") && !text.contains(&path),
            "{text}"
        );
    }
}

#[cfg(windows)]
#[test]
fn a_memory_file_briefly_held_by_another_program_does_not_lose_a_record() {
    use crate::retry::testing::{Held, SHARE_READ_WRITE};

    let (dir, _vault, store) = setup();
    store.add(Section::Notes, "ilk").unwrap();

    let held = Held::release_on_first_pause(&dir.memory(), SHARE_READ_WRITE);
    store.add(Section::Notes, "ikinci").unwrap();

    assert!(held.released());
    assert_eq!(store.list().unwrap().len(), 2);
}
