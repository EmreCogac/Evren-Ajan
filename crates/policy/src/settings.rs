//! The user's own choices, kept in `settings.toml` in the app data directory.
//!
//! The file holds switches only, never secrets. A choice that was never made is
//! absent. A file that is missing, damaged or not understood counts as no
//! choice at all, so every switch falls back to its protected default. What a
//! choice amounts to is decided together with the machine policy, see
//! [`crate::config::PolicyConfig`].

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
    process,
    sync::atomic::{AtomicU64, Ordering},
};

use serde::Deserialize;
use thiserror::Error;

const FILE_NAME: &str = "settings.toml";
const MAX_BYTES: u64 = 4 * 1024;

#[derive(Debug, Error)]
#[error("Ayarların kaydedilemedi. Diskte yer olduğunu kontrol edip tekrar dene.")]
pub struct SettingsError(#[from] io::Error);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UserSettings {
    pub masking: Option<bool>,
    pub memory: Option<bool>,
}

impl UserSettings {
    /// Read the saved choices from `data_dir`.
    pub fn load(data_dir: &Path) -> Self {
        read(&data_dir.join(FILE_NAME))
            .and_then(|contents| toml::from_str(&contents).ok())
            .unwrap_or_default()
    }

    /// Replace the saved choices. The old file stays whole if this fails.
    pub fn save(&self, data_dir: &Path) -> Result<(), SettingsError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);

        let mut contents = String::new();
        for (name, choice) in [("masking", self.masking), ("memory", self.memory)] {
            if let Some(value) = choice {
                contents.push_str(&format!("{name} = {value}\n"));
            }
        }
        fs::create_dir_all(data_dir)?;
        let temporary = data_dir.join(format!(
            "{FILE_NAME}.{}.{}.tmp",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let written = file
            .write_all(contents.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        let replaced = written.and_then(|()| fs::rename(&temporary, data_dir.join(FILE_NAME)));
        if replaced.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        Ok(replaced?)
    }
}

/// A small regular file only: a link or a pipe in its place is not opened.
fn read(path: &Path) -> Option<String> {
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut contents = String::new();
    File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut contents)
        .ok()?;
    if contents.len() as u64 > MAX_BYTES {
        return None;
    }
    // Notepad saves a byte order mark that TOML does not allow.
    Some(contents.trim_start_matches('\u{feff}').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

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
            let settings = UserSettings { masking, memory };
            settings.save(&dir.0).unwrap();
            assert_eq!(UserSettings::load(&dir.0), settings);
        }
        // No temporary file is left behind.
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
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
            b"masking = false\n\xff",
            b"\0\0\0\0",
            too_big.as_bytes(),
        ] {
            fs::write(&path, contents).unwrap();
            assert_eq!(UserSettings::load(&dir.0), UserSettings::default());
        }
        fs::write(&path, "\u{feff}masking = false\n").unwrap();
        assert_eq!(UserSettings::load(&dir.0).masking, Some(false));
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
        };
        assert!(settings.save(&dir.0).is_err());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }
}
