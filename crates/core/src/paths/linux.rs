//! Linux: every access is an `openat2` below the root directory descriptor.
//!
//! `RESOLVE_BENEATH` keeps the lookup under the descriptor, `NO_SYMLINKS` and
//! `NO_MAGICLINKS` refuse any link in any component (the last included), and
//! `NO_XDEV` refuses mount points and bind mounts. The kernel enforces this
//! for the whole walk in one call, so there is no window between a check and
//! the open. Nothing here builds an absolute path.

use std::{
    fs::File,
    io::{self, Write},
    os::fd::{AsFd, OwnedFd},
    path::Path,
    sync::atomic::{AtomicU32, Ordering},
};

use rustix::{
    fs::{
        AtFlags, Dir, FileType, Gid, Mode, OFlags, ResolveFlags, Uid, XattrFlags, fchmod, fchown,
        fcntl_getfl, fcntl_setfl, fgetxattr, flistxattr, fremovexattr, fsetxattr, fstat, mkdirat,
        open, openat2, renameat, statat, unlinkat,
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
        open_regular(&self.dir, &names.join("/"), access)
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
        create_exclusive(&self.folder(parents)?, name, 0o644)
    }

    /// Writes a temporary file that is a copy of the target in everything but
    /// content, and renames it over the target.
    pub(super) fn replace(
        &self,
        parents: &[&str],
        name: &str,
        content: &[u8],
    ) -> Result<(), PathError> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let parent = self.folder(parents)?;
        // Refuses links, hard links and special files before anything changes.
        let original = open_regular(&parent, name, FileAccess::ReadWrite)?;
        require_exact_name(&parent, name)?;

        let temporary = format!(
            ".evren-tmp-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        // Owner only until it has the permissions of the original.
        let mut file = create_exclusive(&parent, &temporary, 0o600)?;
        let written = fill_like(&original, &mut file, content);
        drop(file);
        let result = written
            .and_then(|()| renameat(&parent, temporary.as_str(), &parent, name).map_err(map_errno));
        if result.is_err() {
            let _ = unlinkat(&parent, temporary.as_str(), AtFlags::empty());
        }
        result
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

/// Opens the regular, singly linked file at `path` below `dir`.
fn open_regular(dir: &OwnedFd, path: &str, access: FileAccess) -> Result<File, PathError> {
    // `O_NONBLOCK` keeps a file that was swapped for a FIFO from blocking
    // the open; `O_NOCTTY` keeps a swapped terminal from becoming the
    // controlling one. Both are undone or irrelevant for a regular file.
    let mode = match access {
        FileAccess::Read => OFlags::RDONLY,
        FileAccess::ReadWrite => OFlags::RDWR,
    };
    let fd = openat2(
        dir,
        path,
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

fn create_exclusive(parent: &OwnedFd, name: &str, mode: u32) -> Result<File, PathError> {
    openat2(
        parent,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::from_raw_mode(mode),
        STRICT,
    )
    .map(File::from)
    .map_err(|error| match error {
        Errno::EXIST => PathError::AlreadyExists,
        other => map_errno(other),
    })
}

/// A case-insensitive volume finds a file under any spelling, and the rename
/// would then give it that spelling.
fn require_exact_name(parent: &OwnedFd, name: &str) -> Result<(), PathError> {
    for entry in Dir::read_from(parent).map_err(map_errno)? {
        if entry.map_err(map_errno)?.file_name().to_bytes() == name.as_bytes() {
            return Ok(());
        }
    }
    Err(PathError::NameMismatch)
}

/// Gives `copy` the content, then the owner, group, extended attributes and
/// mode of `original`.
fn fill_like(original: &File, copy: &mut File, content: &[u8]) -> Result<(), PathError> {
    let wanted = fstat(original).map_err(map_errno)?;
    let made = fstat(&*copy).map_err(map_errno)?;
    // Before the content, so that a refusal never writes it anywhere.
    let owner = (made.st_uid != wanted.st_uid).then(|| Uid::from_raw(wanted.st_uid));
    let group = (made.st_gid != wanted.st_gid).then(|| Gid::from_raw(wanted.st_gid));
    if owner.is_some() || group.is_some() {
        fchown(&*copy, owner, group).map_err(|_| PathError::MetadataNotKept)?;
    }
    copy.write_all(content)
        .map_err(|error| PathError::Io(error.kind()))?;
    // After the content: writing clears some of these.
    copy_attributes(original, copy)?;
    let mode = wanted.st_mode & 0o7777;
    if fstat(&*copy).map_err(map_errno)?.st_mode & 0o7777 != mode {
        fchmod(&*copy, Mode::from_raw_mode(mode)).map_err(|_| PathError::MetadataNotKept)?;
    }
    copy.sync_all().map_err(|error| PathError::Io(error.kind()))
}

const ACCESS_ACL: &[u8] = b"system.posix_acl_access";

fn copy_attributes(original: &File, copy: &File) -> Result<(), PathError> {
    let mut kept = attribute_names(original)?;
    // An ACL inherited from the folder must not stay: the later `chmod` would
    // open it up. `security.` labels are assigned by the system itself.
    for name in attribute_names(copy)? {
        if !kept.contains(&name)
            && fremovexattr(copy, name.as_slice()).is_err()
            && !name.starts_with(b"security.")
        {
            return Err(PathError::MetadataNotKept);
        }
    }
    // The ACL last, as it may take away the right to set the others.
    kept.sort_by_key(|name| name.as_slice() == ACCESS_ACL);
    for name in kept {
        let value = attribute(original, &name)?;
        if attribute(copy, &name).is_ok_and(|present| present == value) {
            continue;
        }
        fsetxattr(copy, name.as_slice(), &value, XattrFlags::empty())
            .map_err(|_| PathError::MetadataNotKept)?;
    }
    Ok(())
}

/// The names of the extended attributes; none where they are not supported.
fn attribute_names(file: &File) -> Result<Vec<Vec<u8>>, PathError> {
    // The kernel's limit for the whole list.
    let mut list = vec![0; 64 * 1024];
    let length = match flistxattr(file, list.as_mut_slice()) {
        Ok(length) => length,
        Err(Errno::OPNOTSUPP) => 0,
        Err(_) => return Err(PathError::MetadataNotKept),
    };
    Ok(list[..length]
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(<[u8]>::to_vec)
        .collect())
}

fn attribute(file: &File, name: &[u8]) -> Result<Vec<u8>, PathError> {
    // The kernel's limit for one value.
    let mut value = vec![0; 64 * 1024];
    let length =
        fgetxattr(file, name, value.as_mut_slice()).map_err(|_| PathError::MetadataNotKept)?;
    value.truncate(length);
    Ok(value)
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
