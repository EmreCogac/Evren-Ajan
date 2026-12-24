//! Windows: every component is opened relative to the handle of its parent by
//! `cap-std` (4.0.3 or newer), without following links, and the opened handle
//! is inspected again.
//!
//! `cap-std` refuses symbolic links and junctions by their reparse tag. Other
//! reparse points (cloud placeholders, dedup, ...) are not links to it, so
//! every handle is also checked for the reparse attribute and refused. The
//! root is reached from the drive root the same way, so no component of it can
//! be a link either. Nothing here builds an absolute path after the root has
//! been opened.

use std::{
    fs::{File, OpenOptions as StdOpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
};

use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, MetadataExt, OpenOptions};

use super::{DirEntry, EntryKind, FileAccess, PathError};

const FILE_ATTRIBUTE_DIRECTORY: u64 = 0x10;
// Junctions and every other reparse point, whatever their tag.
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

pub(super) struct Root {
    dir: Dir,
}

pub(super) struct Directory {
    dir: Dir,
}

impl Root {
    /// Opens the canonical `root` from the drive root, one folder at a time,
    /// refusing a link or any other reparse point in every component.
    pub(super) fn open(root: &Path) -> Result<Self, PathError> {
        let mut base = PathBuf::new();
        let mut names = Vec::new();
        for component in root.components() {
            match component {
                Component::Prefix(_) | Component::RootDir => base.push(component.as_os_str()),
                Component::Normal(name) => names.push(name),
                Component::CurDir | Component::ParentDir => return Err(PathError::InvalidRoot),
            }
        }
        if !base.has_root() {
            return Err(PathError::InvalidRoot);
        }

        // The drive root is opened by name once; it has no ancestors that
        // could be redirected.
        let top = StdOpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&base)
            .map_err(|error| root_error(&error))?;
        check_handle(&top, Expect::Directory)?;
        let mut dir = Dir::from_std_file(top);
        for name in names {
            dir = match enter(&dir, name.to_str().ok_or(PathError::InvalidRoot)?) {
                Ok(Some(next)) => next,
                Ok(None) => return Err(PathError::InvalidRoot),
                Err(PathError::NotADirectory) => return Err(PathError::InvalidRoot),
                Err(error) => return Err(error),
            };
        }
        Ok(Self { dir })
    }

    /// Walks `names` and says what the last one is, or `None` when some
    /// component does not exist.
    pub(super) fn lookup(&self, names: &[&str]) -> Result<Option<EntryKind>, PathError> {
        let Some((last, parents)) = names.split_last() else {
            return Ok(Some(EntryKind::Directory));
        };
        let Some(parent) = self.walk(parents)? else {
            return Ok(None);
        };
        let metadata = match parent.symlink_metadata(last) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_error(&error)),
        };
        refuse_link(&metadata)?;
        if metadata.is_dir() {
            Ok(Some(EntryKind::Directory))
        } else if metadata.is_file() {
            Ok(Some(EntryKind::File))
        } else {
            Err(PathError::SpecialFile)
        }
    }

    pub(super) fn open_file(&self, names: &[&str], access: FileAccess) -> Result<File, PathError> {
        let Some((last, parents)) = names.split_last() else {
            return Err(PathError::SpecialFile);
        };
        let parent = self.walk(parents)?.ok_or(PathError::NotFound)?;
        // Say what is there before opening, so a link gets its own error.
        match parent.symlink_metadata(last) {
            Ok(metadata) => {
                refuse_link(&metadata)?;
                // Opening a folder as a file fails with "access denied",
                // which would read as a permission problem.
                if metadata.is_dir() {
                    return Err(PathError::SpecialFile);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(PathError::NotFound);
            }
            Err(error) => return Err(io_error(&error)),
        }

        let mut options = OpenOptions::new();
        options
            .read(true)
            .write(access == FileAccess::ReadWrite)
            .follow(FollowSymlinks::No);
        let file = parent
            .open_with(last, &options)
            .map_err(|error| io_error(&error))?
            .into_std();

        check_handle(&file, Expect::File)?;
        Ok(file)
    }

    /// Creates the folder named by `names`, whose parents exist. `false` when
    /// it was there already.
    pub(super) fn create_dir(&self, names: &[&str]) -> Result<bool, PathError> {
        let Some((last, parents)) = names.split_last() else {
            return Ok(false);
        };
        let parent = self.walk(parents)?.ok_or(PathError::NotFound)?;
        if enter(&parent, last)?.is_some() {
            return Ok(false);
        }
        match parent.create_dir(last) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(error) => Err(io_error(&error)),
        }
    }

    pub(super) fn create_new(&self, parents: &[&str], name: &str) -> Result<File, PathError> {
        let parent = self.walk(parents)?.ok_or(PathError::NotFound)?;
        let mut options = OpenOptions::new();
        options
            .write(true)
            .create_new(true)
            .follow(FollowSymlinks::No);
        match parent.open_with(name, &options) {
            Ok(file) => Ok(file.into_std()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                Err(PathError::AlreadyExists)
            }
            Err(error) => Err(io_error(&error)),
        }
    }

    pub(super) fn rename(&self, parents: &[&str], from: &str, to: &str) -> Result<(), PathError> {
        let parent = self.walk(parents)?.ok_or(PathError::NotFound)?;
        parent
            .rename(from, &parent, to)
            .map_err(|error| io_error(&error))
    }

    pub(super) fn remove_file(&self, parents: &[&str], name: &str) -> Result<(), PathError> {
        let parent = self.walk(parents)?.ok_or(PathError::NotFound)?;
        parent.remove_file(name).map_err(|error| io_error(&error))
    }

    pub(super) fn remove_dir(&self, parents: &[&str], name: &str) -> Result<(), PathError> {
        let parent = self.walk(parents)?.ok_or(PathError::NotFound)?;
        parent.remove_dir(name).map_err(|error| io_error(&error))
    }

    pub(super) fn open_dir(&self, names: &[&str]) -> Result<Directory, PathError> {
        let dir = self.walk(names)?.ok_or(PathError::NotFound)?;
        Ok(Directory { dir })
    }

    /// Opens the folder named by `names`, or `None` when part of it is missing.
    fn walk(&self, names: &[&str]) -> Result<Option<Dir>, PathError> {
        let mut current = self.dir.try_clone().map_err(|error| io_error(&error))?;
        for name in names {
            match enter(&current, name)? {
                Some(next) => current = next,
                None => return Ok(None),
            }
        }
        Ok(Some(current))
    }
}

impl Directory {
    pub(super) fn entries(&self) -> Result<Vec<DirEntry>, PathError> {
        let mut entries = Vec::new();
        for entry in self.dir.entries().map_err(|error| io_error(&error))? {
            let entry = entry.map_err(|error| io_error(&error))?;
            let (Ok(name), Ok(metadata)) = (entry.file_name().into_string(), entry.metadata())
            else {
                continue;
            };
            if is_reparse(&metadata) {
                continue;
            }
            let kind = if metadata.is_dir() {
                EntryKind::Directory
            } else if metadata.is_file() {
                EntryKind::File
            } else {
                continue;
            };
            entries.push(DirEntry { name, kind });
        }
        Ok(entries)
    }
}

/// Opens the folder `name` of `parent` without following a link and checks the
/// handle. `None` when it does not exist.
fn enter(parent: &Dir, name: &str) -> Result<Option<Dir>, PathError> {
    let metadata = match parent.symlink_metadata(name) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(&error)),
    };
    refuse_link(&metadata)?;
    if !metadata.is_dir() {
        return Err(PathError::NotADirectory);
    }
    let dir = match parent.open_dir_nofollow(name) {
        Ok(dir) => dir,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(&error)),
    };
    let handle = dir
        .try_clone()
        .map_err(|error| io_error(&error))?
        .into_std_file();
    check_handle(&handle, Expect::Directory)?;
    Ok(Some(dir))
}

fn is_reparse(metadata: &cap_std::fs::Metadata) -> bool {
    metadata.is_symlink() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn refuse_link(metadata: &cap_std::fs::Metadata) -> Result<(), PathError> {
    if is_reparse(metadata) {
        Err(PathError::LinkNotAllowed)
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Expect {
    File,
    Directory,
}

/// Looks at the opened handle itself, whatever name led to it.
fn check_handle(file: &File, expect: Expect) -> Result<(), PathError> {
    let information =
        winapi_util::file::information(file).map_err(|error| PathError::Io(error.kind()))?;
    if information.file_attributes() & u64::from(FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err(PathError::LinkNotAllowed);
    }
    let is_dir = information.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0;
    match expect {
        Expect::Directory if !is_dir => return Err(PathError::NotADirectory),
        Expect::File if is_dir => return Err(PathError::SpecialFile),
        _ => {}
    }
    if expect == Expect::File {
        let kind = winapi_util::file::typ(file).map_err(|error| PathError::Io(error.kind()))?;
        if !kind.is_disk() {
            return Err(PathError::SpecialFile);
        }
        match information.number_of_links() {
            0 => return Err(PathError::Changed),
            1 => {}
            _ => return Err(PathError::HardLink),
        }
    }
    Ok(())
}

fn root_error(error: &io::Error) -> PathError {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => PathError::InvalidRoot,
        kind => PathError::Io(kind),
    }
}

fn io_error(error: &io::Error) -> PathError {
    match error.kind() {
        io::ErrorKind::NotFound => PathError::NotFound,
        kind => PathError::Io(kind),
    }
}
