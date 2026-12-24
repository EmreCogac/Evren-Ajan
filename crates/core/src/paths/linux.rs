//! Linux: every access is an `openat2` below the root directory descriptor.
//!
//! `RESOLVE_BENEATH` keeps the lookup under the descriptor, `NO_SYMLINKS` and
//! `NO_MAGICLINKS` refuse any link in any component (the last included), and
//! `NO_XDEV` refuses mount points and bind mounts. The kernel enforces this
//! for the whole walk in one call, so there is no window between a check and
//! the open. Nothing here builds an absolute path.

use std::{
    fs::File,
    io,
    os::fd::{AsFd, OwnedFd},
    path::Path,
};

use rustix::{
    fs::{
        AtFlags, Dir, FileType, Mode, OFlags, ResolveFlags, fcntl_getfl, fcntl_setfl, fstat,
        mkdirat, open, openat2, renameat, statat, unlinkat,
    },
    io::Errno,
};

use super::{DirEntry, EntryKind, FileAccess, PathError};

/// Applied to every open below the root.
const STRICT: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_MAGICLINKS)
    .union(ResolveFlags::NO_XDEV);

pub(super) struct Root {
    dir: OwnedFd,
}

pub(super) struct Directory {
    dir: OwnedFd,
}

impl Root {
    /// Opens the canonical `root` from `/` without following a link in any
    /// component. A mount point may lie on the way: that is how the root is
    /// reached.
    pub(super) fn open(root: &Path) -> Result<Self, PathError> {
        let relative = root.strip_prefix("/").map_err(|_| PathError::InvalidRoot)?;
        let top = open(
            "/",
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(map_errno)?;
        let dir = openat2(
            &top,
            relative,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS,
        )
        .map_err(|error| match error {
            Errno::NOENT | Errno::NOTDIR => PathError::InvalidRoot,
            other => map_errno(other),
        })?;
        Ok(Self { dir })
    }

    /// Walks `names` one folder at a time and says what the last one is, or
    /// `None` when some component does not exist.
    pub(super) fn lookup(&self, names: &[&str]) -> Result<Option<EntryKind>, PathError> {
        let mut current = self.dir.try_clone().map_err(io_error)?;
        for (index, name) in names.iter().enumerate() {
            // `O_PATH | O_NOFOLLOW` gives a descriptor for a trailing link
            // itself, so each step can be classified. Adding `O_DIRECTORY`
            // would report a link as "not a directory" instead.
            let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            match openat2(&current, *name, flags, Mode::empty(), STRICT) {
                Ok(next) => current = next,
                Err(Errno::NOENT) => return Ok(None),
                Err(error) => return Err(map_errno(error)),
            }
            if index + 1 < names.len() && classify(&current)? != EntryKind::Directory {
                return Err(PathError::NotADirectory);
            }
        }
        classify(&current).map(Some)
    }

    pub(super) fn open_file(&self, names: &[&str], access: FileAccess) -> Result<File, PathError> {
        // `O_NONBLOCK` keeps a file that was swapped for a FIFO from blocking
        // the open; `O_NOCTTY` keeps a swapped terminal from becoming the
        // controlling one. Both are undone or irrelevant for a regular file.
        let mode = match access {
            FileAccess::Read => OFlags::RDONLY,
            FileAccess::ReadWrite => OFlags::RDWR,
        };
        let fd = openat2(
            &self.dir,
            names.join("/"),
            mode | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
            Mode::empty(),
            STRICT,
        )
        .map_err(map_errno)?;

        let stat = fstat(&fd).map_err(map_errno)?;
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
            return Err(PathError::SpecialFile);
        }
        match stat.st_nlink {
            0 => return Err(PathError::Changed),
            1 => {}
            _ => return Err(PathError::HardLink),
        }
        let flags = fcntl_getfl(&fd).map_err(map_errno)?;
        fcntl_setfl(&fd, flags - OFlags::NONBLOCK).map_err(map_errno)?;
        Ok(File::from(fd))
    }

    /// The folder named by `names`, opened under the same strict rules.
    fn folder(&self, names: &[&str]) -> Result<OwnedFd, PathError> {
        if names.is_empty() {
            return self.dir.try_clone().map_err(io_error);
        }
        openat2(
            &self.dir,
            names.join("/"),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            STRICT,
        )
        .map_err(map_errno)
    }

    /// Creates the folder named by `names`, whose parents exist. `false` when
    /// it was there already.
    pub(super) fn create_dir(&self, names: &[&str]) -> Result<bool, PathError> {
        let Some((last, parents)) = names.split_last() else {
            return Ok(false);
        };
        let parent = self.folder(parents)?;
        match mkdirat(&parent, *last, Mode::from_raw_mode(0o755)) {
            Ok(()) => Ok(true),
            // What is there is checked when it is opened as the next parent.
            Err(Errno::EXIST) => Ok(false),
            Err(error) => Err(map_errno(error)),
        }
    }

    pub(super) fn create_new(&self, parents: &[&str], name: &str) -> Result<File, PathError> {
        let parent = self.folder(parents)?;
        openat2(
            &parent,
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o644),
            STRICT,
        )
        .map(File::from)
        .map_err(|error| match error {
            Errno::EXIST => PathError::AlreadyExists,
            other => map_errno(other),
        })
    }

    pub(super) fn rename(&self, parents: &[&str], from: &str, to: &str) -> Result<(), PathError> {
        let parent = self.folder(parents)?;
        renameat(&parent, from, &parent, to).map_err(map_errno)
    }

    pub(super) fn remove_file(&self, parents: &[&str], name: &str) -> Result<(), PathError> {
        let parent = self.folder(parents)?;
        unlinkat(&parent, name, AtFlags::empty()).map_err(map_errno)
    }

    pub(super) fn remove_dir(&self, parents: &[&str], name: &str) -> Result<(), PathError> {
        let parent = self.folder(parents)?;
        unlinkat(&parent, name, AtFlags::REMOVEDIR).map_err(map_errno)
    }

    pub(super) fn open_dir(&self, names: &[&str]) -> Result<Directory, PathError> {
        Ok(Directory {
            dir: self.folder(names)?,
        })
    }
}

impl Directory {
    pub(super) fn entries(&self) -> Result<Vec<DirEntry>, PathError> {
        let mut entries = Vec::new();
        for entry in Dir::read_from(&self.dir).map_err(map_errno)? {
            let entry = entry.map_err(map_errno)?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if name == "." || name == ".." {
                continue;
            }
            let file_type = match entry.file_type() {
                // Some filesystems do not report the type in the listing.
                FileType::Unknown => match statat(&self.dir, name, AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(stat) => FileType::from_raw_mode(stat.st_mode),
                    Err(_) => continue,
                },
                known => known,
            };
            let kind = match file_type {
                FileType::RegularFile => EntryKind::File,
                FileType::Directory => EntryKind::Directory,
                _ => continue,
            };
            entries.push(DirEntry {
                name: name.to_owned(),
                kind,
            });
        }
        Ok(entries)
    }
}

/// Reads the kind from the opened descriptor, so a symlink that slipped in is
/// named as one instead of being followed.
fn classify(fd: &impl AsFd) -> Result<EntryKind, PathError> {
    let stat = fstat(fd).map_err(map_errno)?;
    match FileType::from_raw_mode(stat.st_mode) {
        FileType::RegularFile => Ok(EntryKind::File),
        FileType::Directory => Ok(EntryKind::Directory),
        FileType::Symlink => Err(PathError::LinkNotAllowed),
        _ => Err(PathError::SpecialFile),
    }
}

fn map_errno(error: Errno) -> PathError {
    match error {
        Errno::LOOP | Errno::XDEV => PathError::LinkNotAllowed,
        Errno::NOENT => PathError::NotFound,
        Errno::NOTDIR => PathError::NotADirectory,
        // A folder opened for writing.
        Errno::ISDIR => PathError::SpecialFile,
        // The call itself is not available: an old kernel, or a sandbox that
        // filters it (which may answer `EPERM`).
        Errno::NOSYS | Errno::PERM | Errno::INVAL | Errno::TOOBIG => PathError::Unsupported,
        other => PathError::Io(io::Error::from(other).kind()),
    }
}

fn io_error(error: io::Error) -> PathError {
    PathError::Io(error.kind())
}
