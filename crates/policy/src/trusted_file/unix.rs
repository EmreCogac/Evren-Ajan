//! Unix trust rules: root owns every level and nobody else can write to it.
//!
//! The group and other write bits are enough to express this. With a POSIX ACL
//! the group bits show the mask, which also caps every named user or group, so
//! a clear bit there means no extra writer either.

use std::{
    fs::{self, File, Metadata},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};

use super::{Role, TrustError};

const GROUP_OTHER_WRITE: u32 = 0o022;

#[derive(Clone)]
pub(super) struct Rules {
    owner: u32,
}

impl Rules {
    #[cfg(target_os = "linux")]
    pub(super) fn machine() -> Self {
        Self { owner: 0 }
    }
}

/// The root and the segments of a plain absolute path: no `..`, no `.`, no
/// empty segments, valid UTF-8. A `.` or doubled separator inside the text is
/// normalised away by `Path::components`, so the rebuilt path is what is opened.
pub(super) fn split(path: &Path) -> Option<(PathBuf, Vec<String>)> {
    if !path.is_absolute() {
        return None;
    }
    let mut segments = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(name) => segments.push(name.to_str()?.to_owned()),
            _ => return None,
        }
    }
    Some((PathBuf::from("/"), segments))
}

pub(super) fn same_name(left: &str, right: &str) -> bool {
    left == right
}

/// Check every level top-down, then open and re-check the file itself.
pub(super) fn read_chain(
    rules: &Rules,
    levels: &[(PathBuf, Role)],
    limit: u64,
) -> Result<Vec<u8>, TrustError> {
    let Some(((file, _), directories)) = levels.split_last() else {
        return Err(TrustError::Untrusted);
    };
    for (path, _) in directories {
        let metadata = fs::symlink_metadata(path).map_err(classify)?;
        check_owner_and_mode(rules, &metadata)?;
        if !metadata.file_type().is_dir() {
            return Err(TrustError::Unreadable);
        }
    }

    let before = fs::symlink_metadata(file).map_err(classify)?;
    check_owner_and_mode(rules, &before)?;
    if !before.file_type().is_file() || before.len() > limit {
        return Err(TrustError::Unreadable);
    }

    let file = open_without_following(file).map_err(|error| match error.raw_os_error() {
        // O_NOFOLLOW on a link that appeared after the check.
        Some(libc::ELOOP) => TrustError::Untrusted,
        _ => classify(error),
    })?;
    let opened = file.metadata().map_err(classify)?;
    check_owner_and_mode(rules, &opened)?;
    if !opened.file_type().is_file() || before.dev() != opened.dev() || before.ino() != opened.ino()
    {
        return Err(TrustError::Untrusted);
    }

    let mut contents = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut contents)
        .map_err(classify)?;
    if contents.len() as u64 > limit {
        return Err(TrustError::Unreadable);
    }
    Ok(contents)
}

fn check_owner_and_mode(rules: &Rules, metadata: &Metadata) -> Result<(), TrustError> {
    // A link is never trusted, wherever it points.
    if metadata.file_type().is_symlink()
        || metadata.uid() != rules.owner
        || metadata.mode() & GROUP_OTHER_WRITE != 0
    {
        return Err(TrustError::Untrusted);
    }
    Ok(())
}

fn classify(error: io::Error) -> TrustError {
    match error.kind() {
        io::ErrorKind::NotFound => TrustError::Missing,
        _ => TrustError::Unreadable,
    }
}

fn open_without_following(path: &Path) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // O_NONBLOCK keeps a swapped-in FIFO from blocking the open, O_NOFOLLOW refuses a link.
    options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY);
    options.open(path)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    pub(crate) fn prepare_dir(path: &Path) {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    pub(crate) fn prepare_file(path: &Path) {
        fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
    }

    /// The current user stands in for root. The owner of a fresh file is the
    /// current user, so no libc call is needed.
    pub(crate) fn rules_for(base: &Path) -> Rules {
        Rules {
            owner: fs::metadata(base).unwrap().uid(),
        }
    }

    /// Trust a user other than the one that created the fixture.
    pub(crate) fn foreign_rules(base: &Path) -> Option<Rules> {
        Some(Rules {
            owner: fs::metadata(base).unwrap().uid() ^ 1,
        })
    }

    pub(crate) fn cleanup(base: &Path) {
        let _ = fs::remove_dir_all(base);
    }

    use super::super::{TrustError, tests::Fixture};
    use std::os::unix::fs::symlink;

    #[test]
    fn group_and_other_write_and_foreign_owner_are_untrusted() {
        let fixture = Fixture::new("unix-mode");
        let file = fixture.write("ca.pem", b"data");
        for mode in [0o664, 0o646, 0o666, 0o622] {
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(
                fixture.trust.read(&file, 16),
                Err(TrustError::Untrusted),
                "{mode:o}"
            );
        }
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(fixture.trust.read(&file, 16).unwrap(), b"data");

        // A different owner is not the trusted one.
        let foreign = Rules {
            owner: rules_owner(&fixture) ^ 1,
        };
        let levels = [(fixture.base.clone(), Role::Ancestor), (file, Role::Admin)];
        assert_eq!(
            read_chain(&foreign, &levels, 16),
            Err(TrustError::Untrusted)
        );
    }

    fn rules_owner(fixture: &Fixture) -> u32 {
        fs::metadata(&fixture.base).unwrap().uid()
    }

    #[test]
    fn a_writable_directory_on_the_way_down_is_untrusted() {
        let fixture = Fixture::new("unix-dir");
        let nested = fixture.admin().join("nested");
        fs::create_dir(&nested).unwrap();
        prepare_dir(&nested);
        let file = nested.join("ca.pem");
        fs::write(&file, b"data").unwrap();
        prepare_file(&file);
        assert_eq!(fixture.trust.read(&file, 16).unwrap(), b"data");

        for dir in [nested.clone(), fixture.admin(), fixture.base.clone()] {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o757)).unwrap();
            assert_eq!(
                fixture.trust.read(&file, 16),
                Err(TrustError::Untrusted),
                "{}",
                dir.display()
            );
            prepare_dir(&dir);
        }
    }

    #[test]
    fn links_at_any_level_and_fifos_are_not_followed_or_opened() {
        let fixture = Fixture::new("unix-links");
        let real = fixture.write("ca.pem", b"data");

        let link = fixture.admin().join("link.pem");
        symlink(&real, &link).unwrap();
        assert_eq!(fixture.trust.read(&link, 16), Err(TrustError::Untrusted));

        // A linked directory in the middle of the path.
        let nested = fixture.admin().join("real-dir");
        fs::create_dir(&nested).unwrap();
        prepare_dir(&nested);
        fs::write(nested.join("ca.pem"), b"data").unwrap();
        prepare_file(&nested.join("ca.pem"));
        let linked_dir = fixture.admin().join("linked-dir");
        symlink(&nested, &linked_dir).unwrap();
        assert_eq!(
            fixture.trust.read(&linked_dir.join("ca.pem"), 16),
            Err(TrustError::Untrusted)
        );

        let fifo = fixture.admin().join("fifo.pem");
        if std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .is_ok_and(|status| status.success())
        {
            prepare_file(&fifo);
            // A writer-less FIFO would block a plain open forever.
            assert_eq!(fixture.trust.read(&fifo, 16), Err(TrustError::Unreadable));
        }
    }
}
