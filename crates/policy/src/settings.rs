//! The user's own choices, kept in `settings.toml` in the app data directory.
//!
//! The file holds switches and a model's name, never secrets. A choice that was never made is
//! absent. A file that is missing, damaged, not understood, not a plain file or,
//! on Unix, open to other writers counts as no choice at all, so every switch
//! falls back to its protected default. What a choice amounts to is decided
//! together with the machine policy, see [`crate::config::PolicyConfig`].

use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Deserializer, de::IgnoredAny};
use thiserror::Error;

const FILE_NAME: &str = "settings.toml";
const LOCK_NAME: &str = "settings.lock";
const MAX_BYTES: u64 = 4 * 1024;
const MAX_MODEL_BYTES: usize = 200;

/// The folder for the program's records (settings, audit log, saved
/// conversations), per user. `None` if the system does not say where.
pub fn data_dir() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|home| home.join(".local").join("share")))
    };
    base.map(|base| base.join("evren-ajan"))
}

#[derive(Debug, Error)]
#[error("Ayarların kaydedilemedi. Diskte yer olduğunu kontrol edip tekrar dene.")]
pub struct SettingsError(#[from] io::Error);

/// A model's name as EVREN lists it: not secret, but untrusted text. Held in
/// place so that the choices stay `Copy`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ModelId {
    bytes: [u8; MAX_MODEL_BYTES],
    len: u8,
}

impl ModelId {
    /// `None` for an empty or overlong name and one with control characters.
    pub fn new(id: &str) -> Option<Self> {
        if id.is_empty() || id.len() > MAX_MODEL_BYTES || id.chars().any(char::is_control) {
            return None;
        }
        let mut bytes = [0; MAX_MODEL_BYTES];
        bytes[..id.len()].copy_from_slice(id.as_bytes());
        Some(Self {
            bytes,
            len: u8::try_from(id.len()).ok()?,
        })
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }
}

impl fmt::Debug for ModelId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), formatter)
    }
}

/// A damaged value means automatic; it must not take the switches down with it.
fn model_or_automatic<'de, D: Deserializer<'de>>(source: D) -> Result<Option<ModelId>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Text(String),
        Other(#[allow(dead_code)] IgnoredAny),
    }
    Ok(match Value::deserialize(source)? {
        Value::Text(id) => ModelId::new(&id),
        Value::Other(_) => None,
    })
}

/// The user's saved choices; `None` means the user never chose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UserSettings {
    pub masking: Option<bool>,
    pub memory: Option<bool>,
    /// Whether conversations are saved by themselves.
    pub history: Option<bool>,
    pub screen: Option<bool>,
    /// The version of the Open Mode warning the user agreed to; absent means
    /// Secure Mode. See [`crate::config::PolicyConfig::with_user_choice`].
    pub open_warning: Option<u32>,
    /// The model picked for EVREN; absent means automatic.
    #[serde(deserialize_with = "model_or_automatic")]
    pub model: Option<ModelId>,
}

impl UserSettings {
    /// Read the saved choices from `data_dir`, which must be an absolute path.
    pub fn load(data_dir: &Path) -> Self {
        // A relative path would pick up a file from whatever folder the program
        // happens to run in.
        if !data_dir.is_absolute() {
            return Self::default();
        }
        let _locked = lock_for_reading(data_dir);
        Self::read(&data_dir.join(FILE_NAME))
    }

    /// Change the choices and save them, returning what was saved.
    ///
    /// The file is read and replaced under a lock, so a second window or process
    /// cannot put back a choice the user has just changed. Set only what the
    /// user chose just now. The old file stays whole if this fails.
    pub fn update(data_dir: &Path, change: impl FnOnce(&mut Self)) -> Result<Self, SettingsError> {
        if !data_dir.is_absolute() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
        }
        let _locked = lock_for_writing(data_dir)?;
        let mut settings = Self::read(&data_dir.join(FILE_NAME));
        change(&mut settings);
        settings.save(data_dir)?;
        Ok(settings)
    }

    fn read(path: &Path) -> Self {
        read_contents(path, MAX_BYTES)
            // Notepad saves a byte order mark that TOML does not allow.
            .and_then(|contents| toml::from_str(contents.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default()
    }

    fn save(&self, data_dir: &Path) -> Result<(), SettingsError> {
        let mut contents = String::new();
        for (name, choice) in [
            ("masking", self.masking),
            ("memory", self.memory),
            ("history", self.history),
            ("screen", self.screen),
        ] {
            if let Some(value) = choice {
                contents.push_str(&format!("{name} = {value}\n"));
            }
        }
        if let Some(version) = self.open_warning {
            contents.push_str(&format!("open_warning = {version}\n"));
        }
        if let Some(model) = self.model {
            // With no control characters, these two are all TOML needs escaped.
            let text = model.as_str().replace('\\', "\\\\").replace('"', "\\\"");
            contents.push_str(&format!("model = \"{text}\"\n"));
        }
        Ok(replace_file(data_dir, FILE_NAME, &contents)?)
    }
}

/// Keep writers out while the files in `data_dir` are read. No lock file means
/// nothing was ever saved by this program. Without the lock a reader can collide
/// with the replacing writer on Windows.
pub(crate) fn lock_for_reading(data_dir: &Path) -> Option<File> {
    open_regular(OpenOptions::new().read(true), &data_dir.join(LOCK_NAME))
        .ok()
        .filter(|lock| lock.lock_shared().is_ok())
}

/// Create `data_dir` and hold it for one read-change-replace.
pub(crate) fn lock_for_writing(data_dir: &Path) -> io::Result<File> {
    fs::create_dir_all(data_dir)?;
    let lock = open_regular(
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false),
        &data_dir.join(LOCK_NAME),
    )?;
    lock.lock()?;
    Ok(lock)
}

/// Replace `data_dir/name` whole, private to the user.
pub(crate) fn replace_file(data_dir: &Path, name: &str, contents: &str) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let temporary = data_dir.join(format!(
        "{name}.{}.{}.tmp",
        process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&temporary)?;
    let written = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let replaced = written.and_then(|()| fs::rename(&temporary, data_dir.join(name)));
    if replaced.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    replaced
}

/// Open a regular file only, never through a link and never waiting on a pipe.
fn open_regular(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    let refused = || io::Error::from(io::ErrorKind::InvalidInput);
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_file() => return Err(refused()),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    // In case the file is swapped for a link or a pipe after the check.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(options, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(refused());
    }
    Ok(file)
}

/// The text of a small settings file that nobody else could have written.
pub(crate) fn read_contents(path: &Path, limit: u64) -> Option<String> {
    let file = open_regular(OpenOptions::new().read(true), path).ok()?;
    if !is_own_file(&file) {
        return None;
    }
    let mut contents = String::new();
    file.take(limit + 1).read_to_string(&mut contents).ok()?;
    (contents.len() as u64 <= limit).then_some(contents)
}

#[cfg(unix)]
fn is_own_file(file: &File) -> bool {
    use std::os::unix::fs::MetadataExt;

    let Ok(metadata) = file.metadata() else {
        return false;
    };
    // The owner of `/proc/self` is the user this process runs as.
    #[cfg(target_os = "linux")]
    if fs::metadata("/proc/self").map(|own| own.uid()).ok() != Some(metadata.uid()) {
        return false;
    }
    metadata.mode() & 0o022 == 0
}

/// On Windows the per-user app data directory is already closed to other users.
#[cfg(not(unix))]
fn is_own_file(_file: &File) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("evren-settings-{name}-{}", process::id()));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn put(dir: &Path, settings: UserSettings) -> Result<UserSettings, SettingsError> {
        UserSettings::update(dir, |saved| *saved = settings)
    }

    fn write(path: &Path, contents: &[u8]) {
        fs::write(path, contents).unwrap();
        #[cfg(unix)]
        fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    }

    const OFF: &[u8] = b"masking = false\nmemory = true\n";

    #[test]
    fn choices_survive_saving_and_loading() {
        let dir = Dir::new("round-trip");
        assert_eq!(UserSettings::load(&dir.0), UserSettings::default());
        for (masking, memory) in [
            (Some(false), Some(true)),
            (Some(true), None),
            (None, Some(false)),
            (None, None),
        ] {
            let settings = UserSettings {
                masking,
                memory,
                history: masking,
                screen: memory,
                open_warning: masking.map(u32::from),
                model: masking.and_then(|_| ModelId::new(r#"a "b" \c ç"#)),
            };
            assert_eq!(put(&dir.0, settings).unwrap(), settings);
            assert_eq!(UserSettings::load(&dir.0), settings);
        }
        // Only the file and its lock: no temporary file is left behind.
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }

    #[test]
    fn a_damaged_file_counts_as_no_choice() {
        let dir = Dir::new("damaged");
        fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(FILE_NAME);
        let too_big = format!("masking = false\n{}", "#".repeat(MAX_BYTES as usize));
        for contents in [
            b"masking = fal".as_slice(),
            b"masking = 'false'",
            b"masking = 0",
            b"masking = false\nunknown = 1",
            b"masking = false\nmasking = false",
            b"memory = true\nunknown = 1",
            b"memory = 'true'",
            b"screen = 'true'",
            b"open_warning = true",
            b"open_warning = '1'",
            b"open_warning = -1",
            b"open_warning = 4294967296",
            b"masking = false\n\xff",
            b"\0\0\0\0",
            too_big.as_bytes(),
        ] {
            write(&path, contents);
            assert_eq!(UserSettings::load(&dir.0), UserSettings::default());
        }
        write(&path, "\u{feff}masking = false\n".as_bytes());
        assert_eq!(UserSettings::load(&dir.0).masking, Some(false));
    }

    #[test]
    fn a_damaged_model_means_automatic_and_keeps_the_switches() {
        let dir = Dir::new("model");
        fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(FILE_NAME);
        let long = format!("model = '{}'", "a".repeat(MAX_MODEL_BYTES + 1));
        for line in [
            "model = ''",
            "model = 5",
            "model = ['glm']",
            "model = \"a\\nb\"",
            &long,
        ] {
            write(&path, format!("masking = false\n{line}\n").as_bytes());
            let loaded = UserSettings::load(&dir.0);
            assert_eq!(
                (loaded.masking, loaded.model),
                (Some(false), None),
                "{line}"
            );
        }
        // A file from before the choice existed.
        write(&path, OFF);
        assert_eq!(UserSettings::load(&dir.0).model, None);
        let longest = "a".repeat(MAX_MODEL_BYTES);
        let saved = UserSettings::update(&dir.0, |saved| saved.model = ModelId::new(&longest));
        assert_eq!(saved.unwrap(), UserSettings::load(&dir.0));
        assert_eq!(UserSettings::load(&dir.0).model.unwrap().as_str(), longest);
    }

    #[test]
    fn a_failed_save_reports_it_and_leaves_no_temporary_file() {
        let dir = Dir::new("blocked");
        // A directory where the file belongs cannot be replaced.
        fs::create_dir_all(dir.0.join(FILE_NAME).join("inside")).unwrap();
        assert_eq!(UserSettings::load(&dir.0), UserSettings::default());
        let settings = UserSettings {
            masking: Some(false),
            memory: None,
            history: None,
            screen: None,
            open_warning: None,
            model: None,
        };
        assert!(put(&dir.0, settings).is_err());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }

    #[test]
    fn a_relative_directory_is_never_read_or_written() {
        // A settings file in the current folder must not be picked up.
        let name = format!("evren-relative-{}", process::id());
        fs::create_dir_all(&name).unwrap();
        write(&Path::new(&name).join(FILE_NAME), OFF);
        for dir in [Path::new(&name), Path::new("")] {
            assert_eq!(UserSettings::load(dir), UserSettings::default());
            assert!(put(dir, UserSettings::default()).is_err());
        }
        fs::remove_dir_all(&name).unwrap();
    }

    #[test]
    fn an_update_keeps_the_other_choice_as_it_is_on_disk() {
        let dir = Dir::new("update");
        UserSettings::update(&dir.0, |saved| saved.masking = Some(false)).unwrap();
        // Another window turns masking back on; this one only touches memory.
        UserSettings::update(&dir.0, |saved| saved.masking = Some(true)).unwrap();
        let saved = UserSettings::update(&dir.0, |saved| saved.memory = Some(true)).unwrap();
        assert_eq!(saved.masking, Some(true));
        assert_eq!(UserSettings::load(&dir.0), saved);
    }

    #[test]
    fn concurrent_writers_lose_no_choice_and_readers_see_whole_files() {
        let dir = Dir::new("concurrent");
        let start = UserSettings {
            masking: Some(false),
            memory: Some(false),
            history: None,
            screen: None,
            open_warning: None,
            model: None,
        };
        put(&dir.0, start).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..25 {
                        let seen = UserSettings::load(&dir.0);
                        assert!(seen.masking.is_some() && seen.memory.is_some(), "{seen:?}");
                    }
                });
            }
            scope.spawn(|| {
                for _ in 0..25 {
                    UserSettings::update(&dir.0, |saved| saved.masking = Some(true)).unwrap();
                }
            });
            scope.spawn(|| {
                for _ in 0..25 {
                    UserSettings::update(&dir.0, |saved| saved.memory = Some(true)).unwrap();
                }
            });
        });
        let end = UserSettings::load(&dir.0);
        assert_eq!((end.masking, end.memory), (Some(true), Some(true)));
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }

    #[test]
    fn a_link_in_place_of_the_file_is_not_followed() {
        let dir = Dir::new("link");
        fs::create_dir_all(&dir.0).unwrap();
        let target = dir.0.join("elsewhere.toml");
        write(&target, OFF);
        let link = dir.0.join(FILE_NAME);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        // Creating a link on Windows needs a privilege that may be missing.
        #[cfg(windows)]
        if std::os::windows::fs::symlink_file(&target, &link).is_err() {
            return;
        }
        assert_eq!(UserSettings::load(&dir.0), UserSettings::default());

        // Saving replaces the link and leaves its target alone.
        UserSettings::update(&dir.0, |saved| saved.memory = Some(false)).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_file());
        assert_eq!(fs::read(&target).unwrap(), OFF);
        assert_eq!(UserSettings::load(&dir.0).masking, None);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_others_can_write_or_a_pipe_counts_as_no_choice() {
        use std::os::unix::fs::PermissionsExt;

        let dir = Dir::new("untrusted");
        fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(FILE_NAME);
        write(&path, OFF);
        for mode in [0o620, 0o602, 0o666] {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(
                UserSettings::load(&dir.0),
                UserSettings::default(),
                "{mode:o}"
            );
        }
        // Unreadable, unless the tests run as root.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        if File::open(&path).is_err() {
            assert_eq!(UserSettings::load(&dir.0), UserSettings::default());
        }

        // A pipe nobody writes to would block a plain open forever.
        fs::remove_file(&path).unwrap();
        for name in [FILE_NAME, LOCK_NAME] {
            let pipe = dir.0.join(name);
            let _ = fs::remove_file(&pipe);
            let made = std::process::Command::new("mkfifo").arg(&pipe).status();
            assert!(made.is_ok_and(|status| status.success()));
            assert_eq!(UserSettings::load(&dir.0), UserSettings::default());
        }
        assert!(put(&dir.0, UserSettings::default()).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_saved_file_is_private_to_its_owner() {
        use std::os::unix::fs::MetadataExt;

        let dir = Dir::new("private");
        put(&dir.0, UserSettings::default()).unwrap();
        let mode = fs::metadata(dir.0.join(FILE_NAME)).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
