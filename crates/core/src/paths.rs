//! Workspace-confined path resolution for file tools.
//!
//! Tools receive model-controlled strings. [`Workspace::resolve`] turns such a
//! string into a path under the workspace root or refuses it. Absolute paths
//! are rejected here, so callers do not need a separate check.
//!
//! # Rules
//!
//! Lexical rules apply on every host, so a path is judged the same way on
//! Windows and Linux and a workspace can move between them:
//!
//! - Only paths relative to the workspace are accepted. Anything rooted
//!   (`/x`, `\x`), UNC (`\\server\share`), device or verbatim (`\\.\`,
//!   `\\?\`) or drive-based (`C:\x`, `C:x`) is refused.
//! - `/` and `\` both separate components; empty and `.` components are
//!   dropped. Every `..` is refused, even when the result would stay inside.
//! - Names with control or bidirectional-override characters, or any of
//!   `< > : " | ? *` are refused. The colon rule covers NTFS alternate data
//!   streams. Names ending in a dot or space are refused because Windows
//!   would silently strip them.
//! - Windows device names (`CON`, `NUL`, `COM1`, `LPT¹`, ...) are refused with
//!   any extension.
//!
//! # The workspace root
//!
//! [`Workspace::open`] receives a path the user picked, which is as untrusted
//! as the tool input: it may be a UNC path, a link to one, or sit below a
//! redirection. The root is therefore resolved by hand, one component at a
//! time from the filesystem root, and nothing is asked of a component before
//! the text that led to it has been checked:
//!
//! - UNC, device and verbatim network spellings (`\\server\share`, `\\.\`,
//!   `\\?\UNC\`, `\\?\GLOBALROOT\`, `\??\`) and drive-relative `C:x` are
//!   refused from the text alone, before any filesystem call. The same check
//!   runs on the target of every link met on the way (read with `read_link`,
//!   which reads the link itself and does not reach the target) and on the
//!   final canonical form. A mapped network drive canonicalizes to a UNC
//!   path, so it is refused too.
//! - Links in the spelling of the root are followed only by this resolver, up
//!   to a fixed number of hops, so a link used as the root is accepted and
//!   replaced by what it points to. `..` in the given root is refused.
//! - On Linux the mount table is consulted and a root on a network filesystem
//!   (NFS, SMB, `sshfs`, ...) is refused. The check is best effort: if
//!   `/proc/self/mountinfo` cannot be read the root is accepted.
//!
//! The stored root is the canonical, link-free result. Every later
//! [`Workspace::resolve`] walks it again from the top with `symlink_metadata`,
//! so an ancestor that was swapped for a link after the workspace was opened
//! is noticed before anything below it is touched.
//!
//! What the root check cannot do without `unsafe` or a platform crate: tell a
//! mapped network drive from a local one before the first `stat` (that single
//! metadata request is the only access that happens before the refusal), and
//! recognise a bind mount.
//!
//! # Resolving
//!
//! The path is walked from the root one component at a time with
//! `symlink_metadata`, so links are never followed. A symbolic link, junction
//! or other reparse point in any component, including the last one, is
//! refused outright instead of being resolved. A path to something that does
//! not exist yet is accepted only when asked for ([`Existence::MayBeNew`]);
//! the part that exists is still verified and the rest is checked by the
//! lexical rules alone. Nothing is created or modified.
//!
//! # What is and is not guaranteed
//!
//! [`ResolvedPath`] is a **check-time answer**. Another process that can
//! change the workspace between [`Workspace::resolve`] and a file operation
//! can swap a directory for a link in that window (time of check to time of
//! use). Std has no way to open "relative to a verified directory without
//! following links", so for paths that are used by name this module narrows
//! the window but does not close it. A workspace that hostile local processes
//! can write to is outside the threat model.
//!
//! Reading and changing the content of an **existing regular file** is the
//! one case that is closed, by [`Workspace::open_file`]: the file is opened
//! without following a final link, then the whole chain is verified again,
//! and the opened handle must be the very file now found at that path and
//! must have no other name (no hard link). All further I/O goes through the
//! returned handle, never through the path. The residual risks of that
//! function are listed on it.
//!
//! Hard links in the workspace cannot be seen by [`Workspace::resolve`]
//! (`symlink_metadata` does not report the link count on Windows), only by
//! [`Workspace::open_file`]. Reparse points that are not links (for example
//! OneDrive placeholders) are refused inside the workspace too, because they
//! cannot be told apart from links without `unsafe` code.
//!
//! # Contract for tools
//!
//! - Content of an existing file: [`Workspace::resolve`] for the approval
//!   prompt and audit target (`relative()`), then [`Workspace::open_file`]
//!   after approval; read or write through the returned `File` only. Never
//!   reopen [`ResolvedPath::absolute`].
//! - Listing a folder, creating a file or folder, renaming, deleting: these
//!   go by name and keep the window described above. Resolve immediately
//!   before, never follow what the OS returns (skip links in listings,
//!   re-resolve each child by its relative path), create new files with
//!   `create_new` and never with a truncating open, and do not claim more
//!   than "checked at time of use" to the user.

use std::{
    ffi::{OsStr, OsString},
    fmt,
    fs::{self, File, OpenOptions},
    io,
    path::{Component, Path, PathBuf},
};

use thiserror::Error;

const MAX_INPUT_BYTES: usize = 4096;
const MAX_NAME_BYTES: usize = 255;
const MAX_ROOT_LINK_HOPS: usize = 32;
const MAX_ROOT_STEPS: usize = 4096;

/// Why a path was refused. Messages never repeat the path that was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PathError {
    #[error("Dosya yolu boş olamaz.")]
    Empty,
    #[error("Dosya yolu veya içindeki bir ad çok uzun.")]
    TooLong,
    #[error(
        "Yalnızca çalışma klasörüne göre yazılmış yollar kullanılabilir; tam yol, sürücü harfi \
         ve ağ yolları kabul edilmez."
    )]
    Absolute,
    #[error("Yol çalışma klasörünün dışına çıkabilir; '..' kullanılamaz.")]
    ParentTraversal,
    #[error(
        "Yolda kullanılamayan bir karakter var ya da bir ad nokta veya boşlukla bitiyor. \
         Denetim karakterleri ile < > : \" | ? * kullanılamaz."
    )]
    InvalidCharacters,
    #[error("Yoldaki bir ad Windows'un ayırdığı aygıt adlarından biri (CON, NUL, COM1 gibi).")]
    ReservedName,
    #[error(
        "Yol bir kısayol, sembolik bağlantı veya bağlantı noktası içeriyor. Güvenlik için \
         bunlara izin verilmiyor."
    )]
    LinkNotAllowed,
    #[error("Yol çalışma klasörünün dışına çıkıyor.")]
    OutsideWorkspace,
    #[error("Dosya veya klasör bulunamadı.")]
    NotFound,
    #[error("Yolun ortasındaki bir öğe klasör değil.")]
    NotADirectory,
    #[error("Bu öğe normal bir dosya veya klasör değil.")]
    SpecialFile,
    #[error("Yol denetlenemedi. Erişim iznini veya bağlantıyı kontrol et.")]
    Io(io::ErrorKind),
    #[error("Çalışma klasörü kullanılamıyor. Var olan, sürücü kökü olmayan bir klasör seç.")]
    InvalidRoot,
    #[error(
        "Çalışma klasörü ağ konumunda veya aygıt yolunda olamaz. Bu bilgisayardaki bir klasör \
         seç."
    )]
    RemoteRoot,
    #[error("Bu dosyanın başka bir adı daha var (sabit bağlantı). Güvenlik için kullanılmıyor.")]
    HardLink,
    #[error("Dosya denetlenirken değişti. İşlemi yeniden dene.")]
    Changed,
}

/// Whether the final target of a resolution has to exist already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existence {
    /// Reading, listing or changing an entry that is already there.
    MustExist,
    /// Creating a file or folder; the target may be absent, and so may its
    /// parent folders.
    MayBeNew,
}

/// How [`Workspace::open_file`] opens an existing file. Neither mode creates
/// or truncates; truncate through the returned handle after the checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAccess {
    Read,
    ReadWrite,
}

/// A path that passed every check at the time it was resolved.
///
/// Its `Debug` output omits the location, so logging it does not leak what the
/// model asked for.
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedPath {
    absolute: PathBuf,
    relative: String,
    exists: bool,
    is_dir: bool,
}

impl fmt::Debug for ResolvedPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedPath")
            .field("exists", &self.exists)
            .finish_non_exhaustive()
    }
}

impl ResolvedPath {
    /// The location as it was at check time. It is **not** a promise about
    /// the next file operation: the workspace may have changed since. Use it
    /// for listing and creating by name only as the module documentation
    /// describes, and use [`Workspace::open_file`] for file content.
    pub fn absolute(&self) -> &Path {
        &self.absolute
    }

    /// The workspace-relative form with `/` separators, `.` for the root.
    /// Use this for approval prompts and audit targets.
    pub fn relative(&self) -> &str {
        &self.relative
    }

    /// Whether the target existed when it was resolved.
    pub fn exists(&self) -> bool {
        self.exists
    }

    /// Same caveat as [`ResolvedPath::absolute`].
    pub fn into_path_buf(self) -> PathBuf {
        self.absolute
    }
}

/// A local folder that file tools are confined to.
///
/// Its `Debug` output omits the location.
#[derive(Clone, PartialEq, Eq)]
pub struct Workspace {
    root: PathBuf,
}

impl fmt::Debug for Workspace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Workspace").finish_non_exhaustive()
    }
}

impl Workspace {
    /// Opens `root`, which the user picked. See the module documentation for
    /// how the root is checked before anything is read from it. A filesystem
    /// root is refused because it would make the boundary meaningless.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, PathError> {
        Ok(Self {
            root: resolve_root(root.as_ref())?,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves a workspace-relative `input` without following links.
    pub fn resolve(&self, input: &str, existence: Existence) -> Result<ResolvedPath, PathError> {
        let names = parse_relative(input)?;
        self.verify_root_chain()?;

        let mut current = self.root.clone();
        let mut deepest_existing = self.root.clone();
        let mut exists = true;
        let mut is_dir = true;
        for (index, name) in names.iter().enumerate() {
            current.push(name);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if is_link(&metadata) {
                        return Err(PathError::LinkNotAllowed);
                    }
                    if index + 1 < names.len() {
                        if !metadata.is_dir() {
                            return Err(PathError::NotADirectory);
                        }
                    } else if !metadata.is_dir() && !metadata.is_file() {
                        return Err(PathError::SpecialFile);
                    }
                    is_dir = metadata.is_dir();
                    deepest_existing.clone_from(&current);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if existence == Existence::MustExist {
                        return Err(PathError::NotFound);
                    }
                    exists = false;
                    is_dir = false;
                    current.extend(&names[index + 1..]);
                    break;
                }
                Err(error) => return Err(PathError::Io(error.kind())),
            }
        }

        self.ensure_within(&deepest_existing)?;

        let relative = if names.is_empty() {
            ".".to_owned()
        } else {
            names.join("/")
        };
        Ok(ResolvedPath {
            absolute: current,
            relative,
            exists,
            is_dir,
        })
    }

    /// Opens an existing regular file of the workspace and returns a handle
    /// that is known to be that file.
    ///
    /// The target is resolved again here, so a stale or long-approved
    /// [`ResolvedPath`] cannot be used to reach something that was swapped in
    /// since. The file is opened without following a final link, the chain
    /// from the filesystem root is verified once more, and the opened handle
    /// must be the same file (device and inode, or volume and file index) that
    /// the verified path names now, a regular file, not a link, with a link
    /// count of one. A file that has other names, such as a hard link to
    /// something outside the workspace, is refused with
    /// [`PathError::HardLink`]; so are legitimate multiply-linked files.
    ///
    /// Read and write through the returned handle only.
    ///
    /// # Residual risks
    ///
    /// - The file at `target` may have been replaced by another file since
    ///   the target was resolved (for example between an approval prompt and
    ///   this call). Callers that must notice that compare what they read to
    ///   what was shown, as a snapshot does.
    /// - Opening goes by name, so a local attacker can make `open` itself
    ///   touch another file during the window; the file is closed again
    ///   before anything is read, but access-time updates and a blocking
    ///   open of a special file cannot be ruled out (Linux opens with
    ///   `O_NONBLOCK` to avoid the second).
    /// - A bind mount or a mount point inside the workspace is not visible.
    /// - After this call returns, nothing protects the *name*: the file can be
    ///   renamed or replaced while the caller holds the handle.
    pub fn open_file(&self, target: &ResolvedPath, access: FileAccess) -> Result<File, PathError> {
        let before = self.resolve(&target.relative, Existence::MustExist)?;
        if before.is_dir {
            return Err(PathError::SpecialFile);
        }
        let file = open_without_following(&before.absolute, access).map_err(open_error)?;
        // Anything that was swapped before the open shows up in this second
        // walk, or as a different file in the identity check below.
        let after = self.resolve(&target.relative, Existence::MustExist)?;
        if after.is_dir {
            return Err(PathError::SpecialFile);
        }
        verify_opened(&file, &after.absolute)?;
        Ok(file)
    }

    /// Walks the stored root from the filesystem root down. The root is the
    /// link-free result of [`resolve_root`], so a link here means something
    /// was swapped after [`Workspace::open`].
    fn verify_root_chain(&self) -> Result<(), PathError> {
        let mut current = PathBuf::new();
        for component in self.root.components() {
            current.push(component.as_os_str());
            if matches!(component, Component::Prefix(_) | Component::RootDir) {
                continue;
            }
            let metadata = fs::symlink_metadata(&current).map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => PathError::InvalidRoot,
                kind => PathError::Io(kind),
            })?;
            if metadata.file_type().is_symlink() {
                return Err(PathError::LinkNotAllowed);
            }
            if !metadata.is_dir() {
                return Err(PathError::InvalidRoot);
            }
        }
        Ok(())
    }

    /// Last line of defense: whatever the walk accepted must still
    /// canonicalize to somewhere under the root.
    fn ensure_within(&self, existing: &Path) -> Result<(), PathError> {
        let canonical = fs::canonicalize(existing).map_err(|error| PathError::Io(error.kind()))?;
        if canonical.starts_with(&self.root) {
            Ok(())
        } else {
            Err(PathError::OutsideWorkspace)
        }
    }
}

enum RootStep {
    Name(OsString),
    Parent,
}

/// Turns the root the user picked into its canonical, link-free form without
/// ever asking the filesystem about a spelling that has not been checked.
fn resolve_root(input: &Path) -> Result<PathBuf, PathError> {
    refuse_remote_spelling(input.as_os_str())?;
    if input
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(PathError::InvalidRoot);
    }
    let absolute = std::path::absolute(input).map_err(|_| PathError::InvalidRoot)?;
    refuse_remote_spelling(absolute.as_os_str())?;

    let mut resolved = root_base(&absolute);
    let mut todo = root_steps(&absolute);
    let mut hops = 0;
    let mut steps = 0;
    while let Some(step) = todo.pop() {
        steps += 1;
        if steps > MAX_ROOT_STEPS {
            return Err(PathError::InvalidRoot);
        }
        let name = match step {
            RootStep::Parent => {
                resolved.pop();
                continue;
            }
            RootStep::Name(name) => name,
        };
        resolved.push(&name);
        let metadata = fs::symlink_metadata(&resolved).map_err(root_io_error)?;
        if metadata.file_type().is_symlink() {
            hops += 1;
            if hops > MAX_ROOT_LINK_HOPS {
                return Err(PathError::InvalidRoot);
            }
            let target = fs::read_link(&resolved).map_err(root_io_error)?;
            refuse_remote_spelling(target.as_os_str())?;
            resolved.pop();
            match target.components().next() {
                Some(Component::Prefix(_)) => resolved = root_base(&target),
                Some(Component::RootDir) => {
                    let mut base = PathBuf::new();
                    if let Some(prefix @ Component::Prefix(_)) = resolved.components().next() {
                        base.push(prefix.as_os_str());
                    }
                    base.push(Component::RootDir.as_os_str());
                    resolved = base;
                }
                _ => {}
            }
            todo.extend(root_steps(&target));
        } else if !metadata.is_dir() {
            return Err(PathError::InvalidRoot);
        }
    }

    // Nothing but local, non-redirecting components is left in `resolved`, so
    // this no longer follows anything that has not been checked.
    let canonical = fs::canonicalize(&resolved).map_err(root_io_error)?;
    refuse_remote_spelling(canonical.as_os_str())?;
    refuse_network_mount(&canonical)?;
    if !canonical.is_dir() || canonical.parent().is_none() {
        return Err(PathError::InvalidRoot);
    }
    Ok(canonical)
}

/// The prefix and root components of `path`, if it has any.
fn root_base(path: &Path) -> PathBuf {
    path.components()
        .take_while(|component| matches!(component, Component::Prefix(_) | Component::RootDir))
        .map(Component::as_os_str)
        .collect()
}

/// The named and parent components of `path`, last first, so that `pop` yields
/// them in path order.
fn root_steps(path: &Path) -> Vec<RootStep> {
    let mut steps: Vec<RootStep> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(RootStep::Name(name.to_owned())),
            Component::ParentDir => Some(RootStep::Parent),
            Component::Prefix(_) | Component::RootDir | Component::CurDir => None,
        })
        .collect();
    steps.reverse();
    steps
}

fn root_io_error(error: io::Error) -> PathError {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => PathError::InvalidRoot,
        kind => PathError::Io(kind),
    }
}

/// Windows only: refuses spellings that lead off this machine or into the
/// device namespace. Other hosts have no such spelling.
fn refuse_remote_spelling(path: &OsStr) -> Result<(), PathError> {
    if cfg!(windows) {
        classify_windows_spelling(&path.to_string_lossy())
    } else {
        Ok(())
    }
}

/// Pure text check, so it can run before anything touches the disk and be
/// tested on every host.
fn classify_windows_spelling(text: &str) -> Result<(), PathError> {
    let text: String = text
        .chars()
        .map(|c| if c == '/' { '\\' } else { c })
        .collect();
    if let Some(rest) = text.strip_prefix("\\\\?\\") {
        let lower = rest.to_ascii_lowercase();
        // Verbatim paths are only trusted when they name a local disk or a
        // local volume; `UNC\`, `GLOBALROOT\` and the rest are not.
        return if has_drive_letter(rest) || lower.starts_with("volume{") {
            Ok(())
        } else {
            Err(PathError::RemoteRoot)
        };
    }
    if text.starts_with("\\\\") || text.starts_with("\\??\\") {
        return Err(PathError::RemoteRoot);
    }
    let mut chars = text.chars();
    if has_drive_prefix(&text) && chars.nth(2) != Some('\\') {
        // `C:` or `C:dir` depends on a per-drive current folder.
        return Err(PathError::InvalidRoot);
    }
    Ok(())
}

fn has_drive_letter(text: &str) -> bool {
    has_drive_prefix(text) && matches!(text.chars().nth(2), None | Some('\\'))
}

#[cfg(target_os = "linux")]
fn refuse_network_mount(root: &Path) -> Result<(), PathError> {
    match fs::read_to_string("/proc/self/mountinfo") {
        Ok(table) if mount_table_marks_network(&table, root) => Err(PathError::RemoteRoot),
        _ => Ok(()),
    }
}

#[cfg(not(target_os = "linux"))]
fn refuse_network_mount(_root: &Path) -> Result<(), PathError> {
    Ok(())
}

const NETWORK_FILESYSTEMS: &[&str] = &[
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "smbfs",
    "ncpfs",
    "afs",
    "9p",
    "ceph",
    "glusterfs",
    "lustre",
    "davfs",
    "fuse.sshfs",
    "fuse.rclone",
    "fuse.s3fs",
    "fuse.gcsfuse",
    "fuse.davfs2",
    "fuse.curlftpfs",
    "fuse.glusterfs",
];

/// Finds the mount that holds `root` (the one with the longest matching mount
/// point) in a `/proc/self/mountinfo` table and tells whether it is a network
/// filesystem.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn mount_table_marks_network(table: &str, root: &Path) -> bool {
    let mut best: Option<(usize, bool)> = None;
    for line in table.lines() {
        let Some((head, tail)) = line.split_once(" - ") else {
            continue;
        };
        let Some(mount_point) = head.split(' ').nth(4) else {
            continue;
        };
        let Some(fs_type) = tail.split(' ').next() else {
            continue;
        };
        let mount_point = PathBuf::from(unescape_mountinfo(mount_point));
        if !root.starts_with(&mount_point) {
            continue;
        }
        let depth = mount_point.components().count();
        if best.is_none_or(|(best_depth, _)| depth >= best_depth) {
            best = Some((depth, NETWORK_FILESYSTEMS.contains(&fs_type)));
        }
    }
    best.is_some_and(|(_, network)| network)
}

/// `/proc/self/mountinfo` writes space, tab, newline and backslash as octal
/// escapes such as `\040`.
fn unescape_mountinfo(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let octal = bytes
            .get(index + 1..index + 4)
            .filter(|digits| {
                bytes[index] == b'\\' && digits.iter().all(|d| (b'0'..=b'7').contains(d))
            })
            .and_then(|digits| u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok());
        if let Some(byte) = octal {
            out.push(byte);
            index += 4;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Splits and validates `input` using only its text. Never touches the disk.
fn parse_relative(input: &str) -> Result<Vec<&str>, PathError> {
    if input.is_empty() {
        return Err(PathError::Empty);
    }
    if input.len() > MAX_INPUT_BYTES {
        return Err(PathError::TooLong);
    }
    if input.starts_with(['/', '\\']) {
        return Err(PathError::Absolute);
    }

    let mut names = Vec::new();
    for (index, name) in input.split(['/', '\\']).enumerate() {
        if name.is_empty() || name == "." {
            continue;
        }
        if index == 0 && has_drive_prefix(name) {
            return Err(PathError::Absolute);
        }
        if name == ".." {
            return Err(PathError::ParentTraversal);
        }
        validate_name(name)?;
        names.push(name);
    }
    Ok(names)
}

fn has_drive_prefix(name: &str) -> bool {
    let mut chars = name.chars();
    matches!((chars.next(), chars.next()), (Some(letter), Some(':')) if letter.is_ascii_alphabetic())
}

fn validate_name(name: &str) -> Result<(), PathError> {
    if name.len() > MAX_NAME_BYTES {
        return Err(PathError::TooLong);
    }
    if name.chars().any(is_forbidden_char) || name.ends_with(['.', ' ']) {
        return Err(PathError::InvalidCharacters);
    }
    if is_reserved_device_name(name) {
        return Err(PathError::ReservedName);
    }
    // The host must agree that this is a single plain name; joining it onto
    // the root then cannot replace or leave the root.
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(PathError::InvalidCharacters),
    }
}

fn is_forbidden_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')
        // Bidirectional overrides and isolates can make a name read as another
        // one in approval prompts.
        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Windows treats `NUL.txt` and `nul .tar.gz` as the NUL device, so only the
/// part before the first dot counts. Full Unicode uppercasing may refuse a
/// few more exotic spellings than Windows would; that is the safe direction.
fn is_reserved_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    let upper: String = stem.chars().flat_map(char::to_uppercase).collect();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
        .is_some_and(|number| {
            let mut chars = number.chars();
            matches!(
                (chars.next(), chars.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    let reparse_point = {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    };
    #[cfg(not(windows))]
    let reparse_point = false;
    metadata.file_type().is_symlink() || reparse_point
}

#[cfg(windows)]
const FILE_ATTRIBUTE_DIRECTORY: u64 = 0x10;
// Junctions and every other reparse point, whatever their tag.
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
#[cfg(windows)]
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
#[cfg(windows)]
const FILE_READ_ATTRIBUTES: u32 = 0x80;

#[cfg(unix)]
fn open_without_following(path: &Path, access: FileAccess) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    // `O_NOFOLLOW` refuses a final link; `O_NONBLOCK` keeps a file that was
    // swapped for a FIFO from blocking the open; `O_NOCTTY` keeps a swapped
    // terminal from becoming the controlling one.
    OpenOptions::new()
        .read(true)
        .write(access == FileAccess::ReadWrite)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

#[cfg(windows)]
fn open_without_following(path: &Path, access: FileAccess) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    // A final link is opened as the link itself, and found out afterwards.
    OpenOptions::new()
        .read(true)
        .write(access == FileAccess::ReadWrite)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

fn open_error(error: io::Error) -> PathError {
    #[cfg(unix)]
    if error.raw_os_error() == Some(libc::ELOOP) {
        return PathError::LinkNotAllowed;
    }
    match error.kind() {
        io::ErrorKind::NotFound => PathError::NotFound,
        kind => PathError::Io(kind),
    }
}

/// Checks that `file`, already open, is a plain regular file with no other
/// name and is the one that `path` names right now.
#[cfg(unix)]
fn verify_opened(file: &File, path: &Path) -> Result<(), PathError> {
    use std::os::unix::fs::MetadataExt;

    let opened = file
        .metadata()
        .map_err(|error| PathError::Io(error.kind()))?;
    if !opened.is_file() {
        return Err(PathError::SpecialFile);
    }
    if opened.nlink() == 0 {
        return Err(PathError::Changed);
    }
    if opened.nlink() != 1 {
        return Err(PathError::HardLink);
    }
    let current = fs::symlink_metadata(path).map_err(changed_error)?;
    if !current.is_file() || current.dev() != opened.dev() || current.ino() != opened.ino() {
        return Err(PathError::Changed);
    }
    Ok(())
}

#[cfg(windows)]
fn verify_opened(file: &File, path: &Path) -> Result<(), PathError> {
    use std::os::windows::fs::OpenOptionsExt;

    let information = |file: &File| {
        winapi_util::file::information(file).map_err(|error| PathError::Io(error.kind()))
    };
    let opened = information(file)?;
    if opened.file_attributes() & u64::from(FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err(PathError::LinkNotAllowed);
    }
    if opened.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
        return Err(PathError::SpecialFile);
    }
    if opened.number_of_links() == 0 {
        return Err(PathError::Changed);
    }
    if opened.number_of_links() != 1 {
        return Err(PathError::HardLink);
    }
    // A second handle to whatever the path names now, taken without following
    // a final link and without asking for any data access.
    let probe = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .map_err(changed_error)?;
    let current = information(&probe)?;
    if current.file_attributes() & u64::from(FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
        return Err(PathError::LinkNotAllowed);
    }
    if current.volume_serial_number() != opened.volume_serial_number()
        || current.file_index() != opened.file_index()
    {
        return Err(PathError::Changed);
    }
    Ok(())
}

fn changed_error(error: io::Error) -> PathError {
    match error.kind() {
        io::ErrorKind::NotFound => PathError::Changed,
        kind => PathError::Io(kind),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        process,
        sync::atomic::{AtomicU32, Ordering},
    };

    use super::*;

    /// A scratch directory holding `ws/` (the workspace) and `outside/`.
    struct Scratch {
        base: PathBuf,
        links: Vec<PathBuf>,
    }

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let base = std::env::temp_dir().join(format!(
                "evren-paths-test-{}-{}",
                process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(base.join("ws")).unwrap();
            fs::create_dir_all(base.join("outside")).unwrap();
            fs::write(base.join("outside").join("secret.txt"), "secret").unwrap();
            Self {
                base,
                links: Vec::new(),
            }
        }

        fn ws_path(&self, relative: &str) -> PathBuf {
            self.base.join("ws").join(relative)
        }

        fn outside(&self) -> PathBuf {
            self.base.join("outside")
        }

        fn workspace(&self) -> Workspace {
            Workspace::open(self.base.join("ws")).unwrap()
        }

        fn file(&self, relative: &str) {
            let path = self.ws_path(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "content").unwrap();
        }

        fn dir(&self, relative: &str) {
            fs::create_dir_all(self.ws_path(relative)).unwrap();
        }

        fn track_link(&mut self, link: PathBuf) {
            self.links.push(link);
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // Remove links first so the recursive delete can never reach
            // through one.
            for link in &self.links {
                let _ = fs::remove_dir(link).or_else(|_| fs::remove_file(link));
            }
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    fn resolve(scratch: &Scratch, input: &str) -> Result<ResolvedPath, PathError> {
        scratch.workspace().resolve(input, Existence::MustExist)
    }

    fn resolve_new(scratch: &Scratch, input: &str) -> Result<ResolvedPath, PathError> {
        scratch.workspace().resolve(input, Existence::MayBeNew)
    }

    #[test]
    fn rejects_rooted_drive_unc_device_and_verbatim_paths_on_every_host() {
        for input in [
            "/etc/passwd",
            "\\windows\\system32",
            "//server/share/file",
            "\\\\server\\share\\file",
            "\\\\?\\C:\\Windows",
            "\\\\.\\COM1",
            "\\\\?\\UNC\\server\\share",
            "//?/C:/Windows",
            "C:\\Windows\\win.ini",
            "C:/Windows",
            "c:",
            "C:file.txt",
            "z:\\",
        ] {
            assert_eq!(parse_relative(input), Err(PathError::Absolute), "{input}");
        }
    }

    #[test]
    fn rejects_parent_segments_even_when_they_would_stay_inside() {
        for input in [
            "..",
            "../x",
            "..\\x",
            "a/../b",
            "a\\..\\..\\b",
            "./..",
            "a/b/..",
            "docs/../../outside",
        ] {
            assert_eq!(
                parse_relative(input),
                Err(PathError::ParentTraversal),
                "{input}"
            );
        }
    }

    #[test]
    fn rejects_streams_wildcards_controls_and_trailing_dot_or_space() {
        for input in [
            "a.txt:stream",
            "a.txt::$DATA",
            "dir/a.txt:hidden:$DATA",
            "a/C:file",
            "x*.txt",
            "what?.txt",
            "a<b",
            "a>b",
            "a\"b",
            "a|b",
            "a\0b",
            "a\nb",
            "a\tb",
            "a\u{7f}b",
            "a\u{85}b",
            "name.",
            "name ",
            "dir/name./x",
            "dir/ name /x",
            "...",
            ". .",
            " ",
            "a\u{202e}txt.exe",
            "\u{2066}a",
        ] {
            assert_eq!(
                parse_relative(input),
                Err(PathError::InvalidCharacters),
                "{input:?}"
            );
        }
    }

    #[test]
    fn rejects_windows_device_names_with_any_extension_and_case() {
        for input in [
            "CON",
            "con",
            "Prn",
            "AUX",
            "nul",
            "NUL.txt",
            "dir/nul.tar.gz",
            "nul .txt",
            "COM1",
            "com9.log",
            "COM0",
            "LPT1",
            "lpt3.txt",
            "COM\u{b9}",
            "LPT\u{b2}.txt",
            "COM\u{b3}",
            "CONIN$",
            "conout$",
            "a\\aux\\b",
        ] {
            assert_eq!(
                parse_relative(input),
                Err(PathError::ReservedName),
                "{input:?}"
            );
        }
    }

    #[test]
    fn accepts_names_that_only_resemble_device_names() {
        for input in [
            "console.txt",
            "COM10",
            "COM",
            "LPT",
            "COMX",
            "nulled",
            "auxiliary/x",
            "CON-tract.docx",
            "com.example",
        ] {
            assert!(parse_relative(input).is_ok(), "{input}");
        }
    }

    #[test]
    fn rejects_empty_and_oversized_input() {
        assert_eq!(parse_relative(""), Err(PathError::Empty));
        assert_eq!(
            parse_relative(&"a/".repeat(MAX_INPUT_BYTES)),
            Err(PathError::TooLong)
        );
        assert_eq!(
            parse_relative(&"a".repeat(MAX_NAME_BYTES + 1)),
            Err(PathError::TooLong)
        );
        assert!(parse_relative(&"a".repeat(MAX_NAME_BYTES)).is_ok());
    }

    #[test]
    fn normalizes_separators_and_dot_segments() {
        assert_eq!(parse_relative("./docs//a.txt").unwrap(), ["docs", "a.txt"]);
        assert_eq!(parse_relative(".\\docs\\a.txt").unwrap(), ["docs", "a.txt"]);
        assert_eq!(parse_relative("a\\b/c").unwrap(), ["a", "b", "c"]);
        assert_eq!(parse_relative("docs/").unwrap(), ["docs"]);
        assert!(parse_relative(".").unwrap().is_empty());
        assert!(parse_relative("./").unwrap().is_empty());
    }

    #[test]
    fn handles_unicode_names_without_panicking() {
        for input in [
            "çalışma/Öğrenci Listesi.xlsx",
            "İstanbul/ığdır ŞĞÜ.docx",
            "日本語/ファイル.txt",
            "📄 not.txt",
            "e\u{301}/x",
            "\u{fe0f}",
            "ＮＵＬ.txt",
            "a\u{ff0e}\u{ff0e}/b",
            "a\u{ff3c}b",
            "a\u{ff0f}b",
            "\u{200b}x",
        ] {
            assert!(parse_relative(input).is_ok(), "{input:?}");
        }
        // Full-width look-alikes are ordinary names, not separators or dots.
        assert_eq!(parse_relative("a\u{ff3c}b").unwrap(), ["a\u{ff3c}b"]);
        assert_eq!(
            parse_relative("\u{ff0e}\u{ff0e}").unwrap(),
            ["\u{ff0e}\u{ff0e}"]
        );
    }

    #[test]
    fn every_scalar_value_is_classified_without_panic_and_accepted_names_are_plain() {
        for code in 0..=0x10_FFFFu32 {
            let Some(c) = char::from_u32(code) else {
                continue;
            };
            for input in [format!("a{c}b"), format!("{c}"), format!("{c}.{c}/{c}")] {
                let Ok(names) = parse_relative(&input) else {
                    continue;
                };
                for name in names {
                    let mut parts = Path::new(name).components();
                    assert!(
                        matches!(
                            (parts.next(), parts.next()),
                            (Some(Component::Normal(_)), None)
                        ),
                        "{input:?}"
                    );
                    assert!(!name.contains(['/', '\\', ':']), "{input:?}");
                    assert!(!name.ends_with(['.', ' ']), "{input:?}");
                    assert!(!name.chars().any(char::is_control), "{input:?}");
                    assert_ne!(name, "..");
                }
            }
        }
    }

    #[test]
    fn resolves_existing_files_and_folders_inside_the_workspace() {
        let scratch = Scratch::new();
        scratch.file("docs/rapor.docx");
        scratch.file("çalışma/Öğrenci Listesi.xlsx");

        let file = resolve(&scratch, "docs/rapor.docx").unwrap();
        assert_eq!(file.relative(), "docs/rapor.docx");
        assert!(file.exists());
        assert!(file.absolute().starts_with(scratch.workspace().root()));
        assert!(
            file.absolute()
                .ends_with(Path::new("docs").join("rapor.docx"))
        );

        assert_eq!(resolve(&scratch, ".\\docs\\\\rapor.docx").unwrap(), file);
        assert_eq!(resolve(&scratch, "docs").unwrap().relative(), "docs");
        assert_eq!(
            resolve(&scratch, "çalışma/Öğrenci Listesi.xlsx")
                .unwrap()
                .relative(),
            "çalışma/Öğrenci Listesi.xlsx"
        );

        let root = resolve(&scratch, ".").unwrap();
        assert_eq!(root.relative(), ".");
        assert_eq!(root.absolute(), scratch.workspace().root());
    }

    #[test]
    fn missing_targets_depend_on_the_requested_existence() {
        let scratch = Scratch::new();
        scratch.dir("docs");

        assert_eq!(resolve(&scratch, "docs/yok.txt"), Err(PathError::NotFound));
        assert_eq!(resolve(&scratch, "yok/yok.txt"), Err(PathError::NotFound));

        let new_file = resolve_new(&scratch, "docs/yeni.txt").unwrap();
        assert!(!new_file.exists());
        assert_eq!(new_file.relative(), "docs/yeni.txt");
        assert_eq!(
            new_file.absolute(),
            scratch.workspace().root().join("docs").join("yeni.txt")
        );

        let nested = resolve_new(&scratch, "yeni/klasör/dosya.txt").unwrap();
        assert!(!nested.exists());
        assert_eq!(nested.relative(), "yeni/klasör/dosya.txt");

        let existing = resolve_new(&scratch, "docs").unwrap();
        assert!(existing.exists());
    }

    #[test]
    fn resolving_never_creates_anything() {
        let scratch = Scratch::new();
        resolve_new(&scratch, "a/b/c.txt").unwrap();
        assert_eq!(fs::read_dir(scratch.base.join("ws")).unwrap().count(), 0);
    }

    #[test]
    fn a_file_in_the_middle_of_the_path_is_not_a_folder() {
        let scratch = Scratch::new();
        scratch.file("a.txt");
        assert_eq!(resolve(&scratch, "a.txt/b"), Err(PathError::NotADirectory));
        assert_eq!(
            resolve_new(&scratch, "a.txt/b/c"),
            Err(PathError::NotADirectory)
        );
    }

    #[test]
    fn escapes_are_rejected_before_the_disk_is_consulted() {
        let scratch = Scratch::new();
        scratch.file("a/b.txt");
        let outside = format!("../outside/{}", "secret.txt");
        for input in [
            outside.as_str(),
            "a/../a/b.txt",
            "/etc/passwd",
            "C:\\Windows\\win.ini",
            "\\\\server\\share",
            "a/b.txt:stream",
        ] {
            assert!(resolve(&scratch, input).is_err(), "{input}");
            assert!(resolve_new(&scratch, input).is_err(), "{input}");
        }
        // An absolute path to a real file inside the workspace is refused too.
        let inside = scratch.ws_path("a/b.txt");
        assert_eq!(
            resolve(&scratch, inside.to_str().unwrap()),
            Err(PathError::Absolute)
        );
    }

    #[test]
    fn ensure_within_rejects_paths_that_canonicalize_elsewhere() {
        let scratch = Scratch::new();
        let workspace = scratch.workspace();
        assert_eq!(workspace.ensure_within(workspace.root()), Ok(()));
        assert_eq!(
            workspace.ensure_within(&scratch.outside()),
            Err(PathError::OutsideWorkspace)
        );
        assert_eq!(
            workspace.ensure_within(&scratch.outside().join("secret.txt")),
            Err(PathError::OutsideWorkspace)
        );
        assert_eq!(
            workspace.ensure_within(&scratch.ws_path("yok")),
            Err(PathError::Io(io::ErrorKind::NotFound))
        );
    }

    #[test]
    fn open_requires_an_existing_folder_that_is_not_a_filesystem_root() {
        let scratch = Scratch::new();
        assert_eq!(
            Workspace::open(scratch.ws_path("yok")),
            Err(PathError::InvalidRoot)
        );
        scratch.file("dosya.txt");
        assert_eq!(
            Workspace::open(scratch.ws_path("dosya.txt")),
            Err(PathError::InvalidRoot)
        );
        let drive_root = std::env::temp_dir()
            .ancestors()
            .last()
            .unwrap()
            .to_path_buf();
        assert_eq!(Workspace::open(drive_root), Err(PathError::InvalidRoot));

        let opened = Workspace::open(scratch.base.join("ws").join(".")).unwrap();
        assert_eq!(opened.root(), scratch.workspace().root());
    }

    #[test]
    fn error_messages_are_turkish_and_do_not_echo_input() {
        let secret = "gizli-ad";
        for error in [
            PathError::Empty,
            PathError::TooLong,
            PathError::Absolute,
            PathError::ParentTraversal,
            PathError::InvalidCharacters,
            PathError::ReservedName,
            PathError::LinkNotAllowed,
            PathError::OutsideWorkspace,
            PathError::NotFound,
            PathError::NotADirectory,
            PathError::SpecialFile,
            PathError::Io(io::ErrorKind::PermissionDenied),
            PathError::InvalidRoot,
            PathError::RemoteRoot,
            PathError::HardLink,
            PathError::Changed,
        ] {
            let message = error.to_string();
            assert!(!message.is_empty());
            assert!(!message.contains(secret));
        }
        assert_eq!(
            PathError::ParentTraversal.to_string(),
            "Yol çalışma klasörünün dışına çıkabilir; '..' kullanılamaz."
        );
    }

    /// A directory link: a symbolic link on Unix, a junction on Windows (which
    /// needs no privilege).
    fn make_dir_link(link: &Path, target: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        {
            // `mklink` reads a `/` in a path as the start of a switch.
            let backslashed = |path: &Path| path.to_string_lossy().replace('/', "\\");
            let status = process::Command::new("cmd")
                .arg("/C")
                .arg("mklink")
                .arg("/J")
                .arg(backslashed(link))
                .arg(backslashed(target))
                .stdout(process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "mklink /J failed");
        }
    }

    #[test]
    fn windows_spellings_that_leave_the_machine_are_refused_from_the_text_alone() {
        for text in [
            "\\\\server\\share",
            "\\\\server\\share\\dir",
            "//server/share/dir",
            "\\\\192.0.2.1\\c$",
            "\\\\.\\COM1",
            "\\\\.\\pipe\\x",
            "//./pipe/x",
            "\\\\?\\UNC\\server\\share",
            "\\\\?\\unc\\server\\share\\x",
            "\\\\?\\GLOBALROOT\\Device\\Mup\\server\\share",
            "\\\\?\\Harddisk0Partition1\\x",
            "\\??\\C:\\x",
            "\\??\\UNC\\server\\share",
        ] {
            assert_eq!(
                classify_windows_spelling(text),
                Err(PathError::RemoteRoot),
                "{text}"
            );
        }
        for text in ["C:", "c:dir", "C:dir\\x", "z:x"] {
            assert_eq!(
                classify_windows_spelling(text),
                Err(PathError::InvalidRoot),
                "{text}"
            );
        }
        for text in [
            "C:\\Users\\x",
            "c:/Users/x",
            "\\\\?\\C:\\Users\\x",
            "\\\\?\\c:\\",
            "\\\\?\\Volume{01234567-89ab-cdef-0123-456789abcdef}\\x",
            "\\Users\\x",
            "relative\\dir",
            ".",
            "/home/user/work",
        ] {
            assert_eq!(classify_windows_spelling(text), Ok(()), "{text}");
        }
    }

    #[test]
    fn linux_mount_table_marks_network_filesystems_by_the_longest_mount_point() {
        let table = "\
36 35 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n\
40 36 0:40 / /mnt/share rw,relatime - nfs4 server:/x rw\n\
41 40 8:2 / /mnt/share/local\\040dir rw - ext4 /dev/sdb rw\n\
42 36 0:42 / /mnt/ssh rw - fuse.sshfs user@host: rw\n\
43 36 0:43 / /mnt/win rw - cifs //host/share rw\n\
malformed line\n";
        let marks = |root: &str| mount_table_marks_network(table, Path::new(root));
        assert!(marks("/mnt/share"));
        assert!(marks("/mnt/share/work/deep"));
        assert!(marks("/mnt/ssh/a"));
        assert!(marks("/mnt/win"));
        assert!(!marks("/mnt/share/local dir"));
        assert!(!marks("/mnt/share/local dir/x"));
        assert!(!marks("/mnt/sharex"));
        assert!(!marks("/home/user"));
        assert!(!mount_table_marks_network("", Path::new("/home")));
        assert_eq!(unescape_mountinfo("a\\040b\\134c\\12"), "a b\\c\\12");
    }

    #[test]
    fn debug_output_hides_the_real_targets() {
        let scratch = Scratch::new();
        let workspace = scratch.workspace();
        let resolved = workspace
            .resolve("gizli-klasor/gizli-dosya.txt", Existence::MayBeNew)
            .unwrap();
        let shown = format!("{workspace:?} {resolved:?} {:#?}", Some(&resolved));
        for secret in [
            "gizli",
            "evren-paths-test",
            scratch.base.to_str().unwrap(),
            workspace.root().to_str().unwrap(),
        ] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
        assert!(shown.contains("Workspace"));
        assert!(shown.contains("ResolvedPath"));
    }

    #[test]
    fn open_accepts_a_link_as_the_root_and_stores_what_it_points_to() {
        let mut scratch = Scratch::new();
        scratch.file("a.txt");
        let link = scratch.base.join("kok-kisayolu");
        make_dir_link(&link, &scratch.base.join("ws"));
        scratch.track_link(link.clone());

        let workspace = Workspace::open(&link).unwrap();
        assert_eq!(workspace.root(), scratch.workspace().root());
        assert!(workspace.resolve("a.txt", Existence::MustExist).is_ok());
    }

    #[test]
    fn open_resolves_a_link_among_the_ancestors_of_the_root() {
        let mut scratch = Scratch::new();
        let link = scratch.base.join("ust-kisayol");
        make_dir_link(&link, &scratch.base);
        scratch.track_link(link.clone());

        let workspace = Workspace::open(link.join("ws")).unwrap();
        assert_eq!(workspace.root(), scratch.workspace().root());
    }

    #[test]
    fn open_refuses_parent_segments_in_the_root() {
        let scratch = Scratch::new();
        assert_eq!(
            Workspace::open(scratch.base.join("ws").join("..").join("ws")),
            Err(PathError::InvalidRoot)
        );
    }

    #[test]
    fn a_root_that_became_a_link_after_open_is_refused() {
        let mut scratch = Scratch::new();
        scratch.file("a.txt");
        let workspace = scratch.workspace();
        assert!(workspace.resolve("a.txt", Existence::MustExist).is_ok());

        let root = scratch.base.join("ws");
        fs::remove_dir_all(&root).unwrap();
        make_dir_link(&root, &scratch.outside());
        scratch.track_link(root);

        assert_eq!(
            workspace.resolve("secret.txt", Existence::MustExist),
            Err(PathError::LinkNotAllowed)
        );
        assert_eq!(
            workspace.resolve("yeni.txt", Existence::MayBeNew),
            Err(PathError::LinkNotAllowed)
        );
    }

    #[test]
    fn an_ancestor_of_the_root_that_became_a_link_after_open_is_refused() {
        let mut scratch = Scratch::new();
        fs::create_dir_all(scratch.base.join("derin").join("ws")).unwrap();
        fs::write(scratch.base.join("derin").join("ws").join("a.txt"), "x").unwrap();
        let workspace = Workspace::open(scratch.base.join("derin").join("ws")).unwrap();
        assert!(workspace.resolve("a.txt", Existence::MustExist).is_ok());

        // Same content, reachable again through a link.
        fs::rename(scratch.base.join("derin"), scratch.base.join("derin-eski")).unwrap();
        let link = scratch.base.join("derin");
        make_dir_link(&link, &scratch.base.join("derin-eski"));
        scratch.track_link(link);

        assert_eq!(
            workspace.resolve("a.txt", Existence::MustExist),
            Err(PathError::LinkNotAllowed)
        );
    }

    fn open_file(scratch: &Scratch, input: &str, access: FileAccess) -> Result<File, PathError> {
        let workspace = scratch.workspace();
        let resolved = workspace.resolve(input, Existence::MustExist)?;
        workspace.open_file(&resolved, access)
    }

    #[test]
    fn open_file_reads_and_writes_through_the_verified_handle() {
        use std::io::{Read, Seek, SeekFrom, Write};

        let scratch = Scratch::new();
        scratch.file("docs/rapor.txt");

        let mut text = String::new();
        open_file(&scratch, "docs/rapor.txt", FileAccess::Read)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "content");
        assert!(
            open_file(&scratch, "docs/rapor.txt", FileAccess::Read)
                .unwrap()
                .write_all(b"x")
                .is_err()
        );

        let mut file = open_file(&scratch, "docs/rapor.txt", FileAccess::ReadWrite).unwrap();
        file.write_all(b"CONT").unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        text.clear();
        file.read_to_string(&mut text).unwrap();
        assert_eq!(text, "CONTent");
        assert_eq!(
            fs::read_to_string(scratch.ws_path("docs/rapor.txt")).unwrap(),
            "CONTent"
        );
    }

    #[test]
    fn open_file_refuses_what_is_not_an_existing_regular_file() {
        let scratch = Scratch::new();
        scratch.dir("klasor");
        assert_eq!(
            open_file(&scratch, "klasor", FileAccess::Read).map(drop),
            Err(PathError::SpecialFile)
        );
        assert_eq!(
            open_file(&scratch, ".", FileAccess::Read).map(drop),
            Err(PathError::SpecialFile)
        );
        assert_eq!(
            open_file(&scratch, "yok.txt", FileAccess::Read).map(drop),
            Err(PathError::NotFound)
        );

        let workspace = scratch.workspace();
        let planned = workspace.resolve("yeni.txt", Existence::MayBeNew).unwrap();
        assert_eq!(
            workspace.open_file(&planned, FileAccess::Read).map(drop),
            Err(PathError::NotFound)
        );
        assert!(!scratch.ws_path("yeni.txt").exists());
    }

    #[test]
    fn open_file_resolves_again_instead_of_trusting_a_stale_result() {
        let mut scratch = Scratch::new();
        scratch.file("a.txt");
        let workspace = scratch.workspace();
        let resolved = workspace.resolve("a.txt", Existence::MustExist).unwrap();

        // After the approval, the file is replaced by a link to the outside.
        fs::remove_file(scratch.ws_path("a.txt")).unwrap();
        let link = scratch.ws_path("a.txt");
        make_dir_link(&link, &scratch.outside());
        scratch.track_link(link);

        assert_eq!(
            workspace.open_file(&resolved, FileAccess::Read).map(drop),
            Err(PathError::LinkNotAllowed)
        );
    }

    #[test]
    fn open_file_refuses_a_file_that_has_another_name() {
        let scratch = Scratch::new();
        // A hard link planted in the workspace to a file outside it, and a
        // second name for a file that is inside.
        fs::hard_link(
            scratch.outside().join("secret.txt"),
            scratch.ws_path("dis-dosya.txt"),
        )
        .unwrap();
        scratch.file("ic.txt");
        fs::hard_link(scratch.ws_path("ic.txt"), scratch.ws_path("ic-ikinci.txt")).unwrap();

        // The resolver alone cannot see this on every host.
        assert!(resolve(&scratch, "dis-dosya.txt").is_ok());
        for input in ["dis-dosya.txt", "ic.txt", "ic-ikinci.txt"] {
            assert_eq!(
                open_file(&scratch, input, FileAccess::Read).map(drop),
                Err(PathError::HardLink),
                "{input}"
            );
            assert_eq!(
                open_file(&scratch, input, FileAccess::ReadWrite).map(drop),
                Err(PathError::HardLink),
                "{input}"
            );
        }
        assert_eq!(
            fs::read_to_string(scratch.outside().join("secret.txt")).unwrap(),
            "secret"
        );

        // Removing the extra name makes the file usable again.
        fs::remove_file(scratch.ws_path("ic-ikinci.txt")).unwrap();
        assert!(open_file(&scratch, "ic.txt", FileAccess::Read).is_ok());
    }

    #[test]
    fn a_handle_for_another_file_than_the_one_at_the_path_is_rejected() {
        let scratch = Scratch::new();
        scratch.file("a.txt");
        scratch.file("b.txt");
        let a = File::open(scratch.ws_path("a.txt")).unwrap();

        assert_eq!(verify_opened(&a, &scratch.ws_path("a.txt")), Ok(()));
        assert_eq!(
            verify_opened(&a, &scratch.ws_path("b.txt")),
            Err(PathError::Changed)
        );
        assert_eq!(
            verify_opened(&a, &scratch.ws_path("yok.txt")),
            Err(PathError::Changed)
        );

        // The name now belongs to a different file with the same content.
        fs::remove_file(scratch.ws_path("a.txt")).unwrap();
        scratch.file("a.txt");
        assert_eq!(
            verify_opened(&a, &scratch.ws_path("a.txt")),
            Err(PathError::Changed)
        );
    }

    #[test]
    fn a_handle_for_a_directory_is_not_a_file() {
        let scratch = Scratch::new();
        scratch.dir("klasor");
        #[cfg(unix)]
        {
            let directory = File::open(scratch.ws_path("klasor")).unwrap();
            assert_eq!(
                verify_opened(&directory, &scratch.ws_path("klasor")),
                Err(PathError::SpecialFile)
            );
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let directory = OpenOptions::new()
                .read(true)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(scratch.ws_path("klasor"))
                .unwrap();
            assert_eq!(
                verify_opened(&directory, &scratch.ws_path("klasor")),
                Err(PathError::SpecialFile)
            );
        }
    }

    #[cfg(unix)]
    mod unix {
        use std::os::unix::fs::symlink;

        use super::*;

        #[test]
        fn symlinked_folder_pointing_outside_is_refused_in_the_middle_of_a_path() {
            let mut scratch = Scratch::new();
            let link = scratch.ws_path("link");
            symlink(scratch.outside(), &link).unwrap();
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "link/secret.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(
                resolve_new(&scratch, "link/new.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(resolve(&scratch, "link"), Err(PathError::LinkNotAllowed));
        }

        #[test]
        fn symlinked_file_is_refused_for_reading_and_for_overwriting() {
            let mut scratch = Scratch::new();
            let link = scratch.ws_path("kisayol.txt");
            symlink(scratch.outside().join("secret.txt"), &link).unwrap();
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "kisayol.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(
                resolve_new(&scratch, "kisayol.txt"),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn dangling_symlink_cannot_be_used_to_create_a_file_outside() {
            let mut scratch = Scratch::new();
            let link = scratch.ws_path("yeni.txt");
            symlink(scratch.outside().join("olusacak.txt"), &link).unwrap();
            scratch.track_link(link);

            assert_eq!(
                resolve_new(&scratch, "yeni.txt"),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn symlink_staying_inside_the_workspace_is_still_refused() {
            let mut scratch = Scratch::new();
            scratch.file("gercek/a.txt");
            let link = scratch.ws_path("takma");
            symlink(scratch.ws_path("gercek"), &link).unwrap();
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "takma/a.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert!(resolve(&scratch, "gercek/a.txt").is_ok());
        }

        #[test]
        fn nested_link_below_a_real_folder_is_found() {
            let mut scratch = Scratch::new();
            scratch.dir("a/b");
            let link = scratch.ws_path("a/b/c");
            symlink(scratch.outside(), &link).unwrap();
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "a/b/c/secret.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert!(resolve(&scratch, "a/b").is_ok());
        }

        #[test]
        fn symlink_loops_are_refused_without_following() {
            let mut scratch = Scratch::new();
            let first = scratch.ws_path("a");
            let second = scratch.ws_path("b");
            symlink(&second, &first).unwrap();
            symlink(&first, &second).unwrap();
            scratch.track_link(first);
            scratch.track_link(second);

            assert_eq!(resolve(&scratch, "a/x"), Err(PathError::LinkNotAllowed));
            assert_eq!(resolve_new(&scratch, "b"), Err(PathError::LinkNotAllowed));
        }

        #[test]
        fn backslash_is_a_separator_not_a_file_name_character() {
            let scratch = Scratch::new();
            scratch.file("a\\b.txt");
            // Created above as one file named `a\b.txt`; the resolver reads the
            // input as folder `a` and file `b.txt`, which does not exist.
            assert_eq!(resolve(&scratch, "a\\b.txt"), Err(PathError::NotFound));
        }

        #[test]
        fn fifo_is_not_a_regular_file() {
            let scratch = Scratch::new();
            let made = process::Command::new("mkfifo")
                .arg(scratch.ws_path("boru"))
                .status();
            if !matches!(made, Ok(status) if status.success()) {
                eprintln!("mkfifo unavailable; skipping");
                return;
            }
            assert_eq!(resolve(&scratch, "boru"), Err(PathError::SpecialFile));
        }

        #[test]
        fn relative_and_chained_root_links_are_resolved_by_hand() {
            let mut scratch = Scratch::new();
            scratch.file("a.txt");
            let first = scratch.base.join("birinci");
            let second = scratch.base.join("ikinci");
            symlink("ws", &first).unwrap();
            symlink("birinci", &second).unwrap();
            scratch.track_link(first);
            scratch.track_link(second.clone());

            assert_eq!(
                Workspace::open(&second).unwrap().root(),
                scratch.workspace().root()
            );

            // `..` inside a link target applies to the real directory.
            let up = scratch.base.join("yukari");
            symlink("ws/../ws", &up).unwrap();
            scratch.track_link(up.clone());
            assert_eq!(
                Workspace::open(&up).unwrap().root(),
                scratch.workspace().root()
            );
        }

        #[test]
        fn root_link_loops_and_long_chains_are_refused() {
            let mut scratch = Scratch::new();
            let first = scratch.base.join("a");
            let second = scratch.base.join("b");
            symlink(&second, &first).unwrap();
            symlink(&first, &second).unwrap();
            scratch.track_link(first.clone());
            scratch.track_link(second);
            assert_eq!(Workspace::open(&first), Err(PathError::InvalidRoot));

            let mut previous = scratch.base.join("ws");
            for index in 0..=MAX_ROOT_LINK_HOPS {
                let link = scratch.base.join(format!("zincir{index}"));
                symlink(&previous, &link).unwrap();
                scratch.track_link(link.clone());
                previous = link;
            }
            assert_eq!(Workspace::open(&previous), Err(PathError::InvalidRoot));
        }

        #[test]
        fn opening_does_not_follow_a_final_symlink() {
            let mut scratch = Scratch::new();
            let link = scratch.ws_path("kisayol.txt");
            symlink(scratch.outside().join("secret.txt"), &link).unwrap();
            scratch.track_link(link.clone());

            let error = open_without_following(&link, FileAccess::Read).unwrap_err();
            assert_eq!(open_error(error), PathError::LinkNotAllowed);
            assert_eq!(
                open_file(&scratch, "kisayol.txt", FileAccess::Read).map(drop),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn opening_a_fifo_does_not_block() {
            let scratch = Scratch::new();
            let made = process::Command::new("mkfifo")
                .arg(scratch.ws_path("boru"))
                .status();
            if !matches!(made, Ok(status) if status.success()) {
                eprintln!("mkfifo unavailable; skipping");
                return;
            }
            // A FIFO swapped in after the check: the open returns at once and
            // the handle check refuses it.
            let file = open_without_following(&scratch.ws_path("boru"), FileAccess::Read).unwrap();
            assert_eq!(
                verify_opened(&file, &scratch.ws_path("boru")),
                Err(PathError::SpecialFile)
            );
        }
    }

    #[cfg(windows)]
    mod windows {
        use super::*;

        use std::time::{Duration, Instant};

        fn make_junction(link: &Path, target: &Path) {
            make_dir_link(link, target);
        }

        /// Hosts that do not answer for a long time, so any attempt to reach
        /// them would be visible as a delay (TEST-NET-1, RFC 5737).
        const UNREACHABLE: &str = "\\\\192.0.2.1\\evren-test-share";

        #[test]
        fn network_and_device_roots_are_refused_before_any_access() {
            let started = Instant::now();
            for root in [
                format!("{UNREACHABLE}\\work"),
                UNREACHABLE.replace('\\', "/"),
                "\\\\?\\UNC\\192.0.2.1\\evren-test-share\\work".to_owned(),
                "\\\\.\\pipe\\evren-test".to_owned(),
                "\\\\?\\GLOBALROOT\\Device\\Mup\\192.0.2.1\\x".to_owned(),
                "\\??\\UNC\\192.0.2.1\\x".to_owned(),
            ] {
                assert_eq!(Workspace::open(&root), Err(PathError::RemoteRoot), "{root}");
            }
            assert_eq!(Workspace::open("C:work"), Err(PathError::InvalidRoot));
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "refusal took {:?}, so something reached out",
                started.elapsed()
            );
        }

        #[test]
        fn a_link_to_a_network_share_is_refused_without_following_it() {
            use std::os::windows::fs::symlink_dir;

            let mut scratch = Scratch::new();
            let link = scratch.base.join("uzak");
            if symlink_dir(UNREACHABLE, &link).is_err() {
                eprintln!("symbolic links not permitted for this account; skipping");
                return;
            }
            scratch.track_link(link.clone());

            let started = Instant::now();
            assert_eq!(Workspace::open(&link), Err(PathError::RemoteRoot));
            assert_eq!(
                Workspace::open(link.join("alt").join("klasor")),
                Err(PathError::RemoteRoot)
            );
            assert!(started.elapsed() < Duration::from_secs(2));
        }

        #[test]
        fn a_verbatim_disk_spelling_of_the_root_is_accepted() {
            let scratch = Scratch::new();
            let verbatim = format!("\\\\?\\{}", scratch.base.join("ws").display());
            assert_eq!(
                Workspace::open(&verbatim).unwrap().root(),
                scratch.workspace().root()
            );
        }

        #[test]
        fn a_file_symlink_is_not_a_regular_file_for_open_file() {
            use std::os::windows::fs::symlink_file;

            let mut scratch = Scratch::new();
            let link = scratch.ws_path("kisayol.txt");
            if symlink_file(scratch.outside().join("secret.txt"), &link).is_err() {
                eprintln!("symbolic links not permitted for this account; skipping");
                return;
            }
            scratch.track_link(link.clone());

            // Opened as the link itself, then recognised by the handle check.
            let file = open_without_following(&link, FileAccess::Read).unwrap();
            assert_eq!(verify_opened(&file, &link), Err(PathError::LinkNotAllowed));
            assert_eq!(
                open_file(&scratch, "kisayol.txt", FileAccess::Read).map(drop),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn junction_pointing_outside_is_refused_in_the_middle_of_a_path() {
            let mut scratch = Scratch::new();
            let link = scratch.ws_path("baglanti");
            make_junction(&link, &scratch.outside());
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "baglanti/secret.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(
                resolve(&scratch, "baglanti\\secret.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(
                resolve_new(&scratch, "baglanti/yeni.txt"),
                Err(PathError::LinkNotAllowed)
            );
            assert_eq!(
                resolve(&scratch, "baglanti"),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn junction_staying_inside_the_workspace_is_still_refused() {
            let mut scratch = Scratch::new();
            scratch.file("gercek/a.txt");
            let link = scratch.ws_path("takma");
            make_junction(&link, &scratch.ws_path("gercek"));
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "takma/a.txt"),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn nested_junction_below_a_real_folder_is_found() {
            let mut scratch = Scratch::new();
            scratch.dir("a/b");
            let link = scratch.ws_path("a/b/c");
            make_junction(&link, &scratch.outside());
            scratch.track_link(link);

            assert_eq!(
                resolve(&scratch, "a/b/c/secret.txt"),
                Err(PathError::LinkNotAllowed)
            );
        }

        #[test]
        fn symlinks_are_refused_when_the_account_may_create_them() {
            use std::os::windows::fs::{symlink_dir, symlink_file};

            let mut scratch = Scratch::new();
            let dir_link = scratch.ws_path("klasor-kisayolu");
            if symlink_dir(scratch.outside(), &dir_link).is_ok() {
                scratch.track_link(dir_link);
                assert_eq!(
                    resolve(&scratch, "klasor-kisayolu/secret.txt"),
                    Err(PathError::LinkNotAllowed)
                );
            } else {
                eprintln!("symbolic links not permitted for this account; skipping");
            }
            let file_link = scratch.ws_path("dosya-kisayolu.txt");
            if symlink_file(scratch.outside().join("secret.txt"), &file_link).is_ok() {
                scratch.track_link(file_link);
                assert_eq!(
                    resolve(&scratch, "dosya-kisayolu.txt"),
                    Err(PathError::LinkNotAllowed)
                );
            }
        }

        #[test]
        fn windows_spellings_of_the_workspace_root_are_not_inputs() {
            let scratch = Scratch::new();
            let root = scratch.workspace().root().to_path_buf();
            let plain = root.to_string_lossy().replace("\\\\?\\", "");
            for input in [root.to_string_lossy().into_owned(), plain] {
                assert_eq!(
                    resolve(&scratch, &input),
                    Err(PathError::Absolute),
                    "{input}"
                );
            }
        }
    }
}
