//! Workspace-confined path resolution and file access for file tools.
//!
//! Tools receive model-controlled strings. [`Workspace::resolve`] turns such a
//! string into a workspace-relative name list or refuses it, and
//! [`Workspace::open_file`] / [`Workspace::open_dir`] open what it names.
//! Absolute paths are rejected here, so callers do not need a separate check.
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
//! The result is the canonical, link-free spelling of the root. It is then
//! opened **once** as a directory handle, again without following any link in
//! any component, and that handle is the workspace from then on. The stored
//! path is for display only and is never used to reach the disk again.
//!
//! What the root check cannot do without `unsafe` or a platform crate: tell a
//! mapped network drive from a local one before the first `stat` (that single
//! metadata request is the only access that happens before the refusal).
//!
//! # Access below the root
//!
//! Every access to an existing file or folder goes through the root handle
//! with the validated relative names, and the operating system is told not to
//! follow links:
//!
//! - **Linux:** `openat2` relative to the root handle with `RESOLVE_BENEATH`,
//!   `RESOLVE_NO_SYMLINKS`, `RESOLVE_NO_MAGICLINKS` and `RESOLVE_NO_XDEV`
//!   (kernel 5.6 or newer). A symbolic link, a mount point or a bind mount in
//!   any component, the last included, makes the call fail. The same call
//!   opens the root itself. Where `openat2` is unavailable (an old kernel, a
//!   sandbox that blocks the call) the workspace cannot be opened and the
//!   error is [`PathError::Unsupported`]; nothing falls back to paths.
//! - **Windows:** the `cap-std` crate (4.0.3 or newer; older releases have
//!   known sandbox escapes) opens each component relative to the handle of
//!   the one before it, without following links, and the opened handle is
//!   checked again. A symbolic link, a junction or any other reparse point
//!   (OneDrive placeholders included) is refused by its attribute, whatever
//!   its tag.
//! - **Other hosts** have no such primitive here; opening a workspace fails
//!   with [`PathError::Unsupported`].
//!
//! Content is read and written through the returned handle only. A file must
//! be a regular file with a link count of one; a hard link is refused because
//! it may be a second name for something outside the workspace
//! ([`PathError::HardLink`]; legitimately multiply-linked files are refused
//! too).
//!
//! # What is and is not guaranteed
//!
//! Because the handle is fixed when the workspace is opened and each open is
//! resolved by the operating system below that handle, replacing, renaming or
//! linking a folder of the workspace (or an ancestor of the root) afterwards
//! cannot make an open reach outside the workspace. The root handle keeps
//! meaning the folder that was opened.
//!
//! What remains:
//!
//! - [`ResolvedPath`] is a check-time answer for the approval prompt and the
//!   audit target. Another process may have replaced the file by another
//!   *regular file of the workspace* before it is opened; callers that must
//!   notice compare what they read to what was shown, as a snapshot does.
//! - After an open returns, nothing protects the *name*: the file can be
//!   renamed or replaced while the caller holds the handle.
//! - The root is reached from the filesystem root without links, so on Windows
//!   a volume mounted into a folder is refused. On Linux a mount point
//!   *below* the root is refused by `RESOLVE_NO_XDEV`; one at or above the
//!   root is accepted because it is how the root is reached.
//! - Windows: every ancestor of the root is opened on the way, so the account
//!   must be allowed to read each of them; otherwise opening fails. While a
//!   workspace is open, its root and the folders above it cannot be renamed.
//! - Linux: opening a regular file may update its access time.
//! - Creating, replacing and deleting use the same handle-relative walk.
//!
//! # Names
//!
//! An existing file or folder is used only under the exact name of its
//! directory entry. Another letter case or a Windows 8.3 short name is refused
//! with [`PathError::NameMismatch`], so that the approval prompt and the audit
//! log name what is really touched. (Linux checks this only before replacing a
//! file, for case-insensitive volumes such as FAT.)
//!
//! # Replacing a file
//!
//! A replacement keeps the file's metadata or does not happen.
//!
//! - **Linux:** the new content goes to a temporary file in the same folder,
//!   which is renamed over the target, so a crash leaves either the old or the
//!   new content. The temporary file is created readable by its owner only,
//!   then gets the owner, group, extended attributes (POSIX ACL included) and
//!   mode of the target. If one of them cannot be given, the target is left
//!   alone ([`PathError::MetadataNotKept`]); a file owned by another account
//!   is the usual case. A name swapped for a link just before the rename is
//!   replaced itself; what it points to is not touched.
//! - **Windows:** the content is rewritten in place through the checked handle.
//!   The security descriptor, alternate streams (`Zone.Identifier`),
//!   attributes, encryption and creation time stay because the file stays.
//!   Copying them to a new file is not possible without `unsafe`, and
//!   path-based calls such as `ReplaceFileW` would leave the handle boundary.
//!   The price: a crash or power loss **during** the write can leave a mix of
//!   old and new content. A failed write is undone from memory, and space for a
//!   longer content is reserved before anything is overwritten. Other programs
//!   cannot write, rename or delete the file meanwhile.

use std::{
    ffi::{OsStr, OsString},
    fmt,
    fs::{self, File},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use thiserror::Error;

#[cfg(target_os = "linux")]
#[path = "paths/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "paths/windows.rs"]
mod platform;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "paths/unsupported.rs"]
mod platform;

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
    #[error(
        "Bu öğe diskte farklı yazılmış bir adla duruyor (büyük/küçük harf veya kısa ad farkı). \
         Klasörü listeleyip adı aynen yaz."
    )]
    NameMismatch,
    #[error("Dosya başka bir programda açık. O programı kapatıp yeniden dene.")]
    InUse,
    #[error(
        "Dosyanın sahibi, izinleri veya ek bilgileri korunamadığı için dosya değiştirilmedi. \
         Dosyanın bir kopyasını oluşturup onunla devam edebilirsin."
    )]
    MetadataNotKept,
    #[error(
        "Dosya yazılırken hata oluştu ve eski içerik geri yazılamadı. Dosyayı açıp kontrol et; \
         bozulmuşsa bir yedeğinden geri yükle."
    )]
    Damaged,
    #[error("Bu adda bir dosya veya klasör zaten var.")]
    AlreadyExists,
    #[error(
        "Bu bilgisayarda çalışma klasörü sınırı güvenli biçimde uygulanamıyor, bu yüzden \
         dosyalara erişilmiyor. İşletim sistemini güncelle veya BT birimine bildir."
    )]
    Unsupported,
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

/// What an entry of a workspace folder is. Links and special files are never
/// reported as either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
}

/// One entry of [`WorkspaceDir::entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub kind: EntryKind,
}

/// A workspace-relative target that passed every check at the time it was
/// resolved. It holds names only; it cannot be turned into a path.
///
/// Its `Debug` output omits the location, so logging it does not leak what the
/// model asked for.
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedPath {
    relative: String,
    kind: Option<EntryKind>,
}

impl fmt::Debug for ResolvedPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedPath")
            .field("exists", &self.exists())
            .finish_non_exhaustive()
    }
}

impl ResolvedPath {
    /// The workspace-relative form with `/` separators, `.` for the root.
    /// Use this for approval prompts and audit targets.
    pub fn relative(&self) -> &str {
        &self.relative
    }

    /// Whether the target existed when it was resolved.
    pub fn exists(&self) -> bool {
        self.kind.is_some()
    }

    /// Whether the target existed as a folder when it was resolved.
    pub fn is_dir(&self) -> bool {
        self.kind == Some(EntryKind::Directory)
    }
}

/// An open folder of the workspace, reached through the root handle.
pub struct WorkspaceDir {
    inner: platform::Directory,
}

impl fmt::Debug for WorkspaceDir {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkspaceDir").finish_non_exhaustive()
    }
}

impl WorkspaceDir {
    /// The regular files and folders directly inside, in no particular order.
    /// Links, special files and names that the path rules would refuse are
    /// left out. To use an entry, resolve its relative path again; on Linux
    /// that is also where a listed mount point is refused.
    pub fn entries(&self) -> Result<Vec<DirEntry>, PathError> {
        let mut entries = self.inner.entries()?;
        entries.retain(|entry| validate_name(&entry.name).is_ok());
        Ok(entries)
    }
}

/// A local folder that file tools are confined to.
///
/// It owns a directory handle that was opened once, without following links;
/// see the module documentation. Clones share that handle. Its `Debug` output
/// omits the location.
#[derive(Clone)]
pub struct Workspace {
    root: PathBuf,
    handle: Arc<platform::Root>,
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
    ///
    /// Fails with [`PathError::Unsupported`] where the host cannot open
    /// handle-relative paths without following links.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, PathError> {
        let root = resolve_root(root.as_ref())?;
        let handle = platform::Root::open(&root)?;
        Ok(Self {
            root,
            handle: Arc::new(handle),
        })
    }

    /// The canonical location of the root **for display**. Never build a path
    /// from it to reach the disk; use the methods of this type.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Checks `input` and looks it up below the root handle without following
    /// links. A link in any component, the last one included, is refused.
    pub fn resolve(&self, input: &str, existence: Existence) -> Result<ResolvedPath, PathError> {
        let names = parse_relative(input)?;
        let kind = self.handle.lookup(&names)?;
        if kind.is_none() && existence == Existence::MustExist {
            return Err(PathError::NotFound);
        }
        Ok(ResolvedPath {
            relative: relative_text(&names),
            kind,
        })
    }

    /// Opens an existing regular file of the workspace and returns a handle
    /// that is known to be that file.
    ///
    /// The target is looked up again here, below the root handle, so a stale
    /// or long-approved [`ResolvedPath`] cannot be used to reach anything
    /// outside the workspace. The opened handle must be a regular file with a
    /// link count of one; other names for the file are refused with
    /// [`PathError::HardLink`]. Read and write through the returned handle
    /// only. The residual risks are listed in the module documentation.
    pub fn open_file(&self, target: &ResolvedPath, access: FileAccess) -> Result<File, PathError> {
        let names = parse_relative(&target.relative)?;
        if names.is_empty() {
            return Err(PathError::SpecialFile);
        }
        self.handle.open_file(&names, access)
    }

    /// Creates a new file holding `content`, creating missing parent folders.
    /// Returns the folders that were created, outermost first.
    pub fn create_file(
        &self,
        target: &ResolvedPath,
        content: &[u8],
    ) -> Result<Vec<ResolvedPath>, PathError> {
        let names = parse_relative(&target.relative)?;
        let Some((last, parents)) = names.split_last() else {
            return Err(PathError::SpecialFile);
        };
        let mut created = Vec::new();
        for depth in 1..=parents.len() {
            if self.handle.create_dir(&parents[..depth])? {
                created.push(ResolvedPath {
                    relative: relative_text(&parents[..depth]),
                    kind: Some(EntryKind::Directory),
                });
            }
        }
        let mut file = self.handle.create_new(parents, last)?;
        if let Err(error) = write_all_synced(&mut file, content) {
            drop(file);
            let _ = self.handle.remove_file(parents, last);
            return Err(error);
        }
        Ok(created)
    }

    /// Replaces the content of an existing regular file, keeping its name,
    /// permissions and other metadata. See the module documentation for how
    /// this is done on each host and what a crash can leave behind.
    pub fn replace_file(&self, target: &ResolvedPath, content: &[u8]) -> Result<(), PathError> {
        let names = parse_relative(&target.relative)?;
        let Some((last, parents)) = names.split_last() else {
            return Err(PathError::SpecialFile);
        };
        self.handle.replace(parents, last, content)
    }

    /// Deletes a file. A link is never followed.
    pub fn remove_file(&self, target: &ResolvedPath) -> Result<(), PathError> {
        let names = parse_relative(&target.relative)?;
        let Some((last, parents)) = names.split_last() else {
            return Err(PathError::SpecialFile);
        };
        self.handle.remove_file(parents, last)
    }

    /// Deletes a folder that is empty.
    pub fn remove_empty_dir(&self, target: &ResolvedPath) -> Result<(), PathError> {
        let names = parse_relative(&target.relative)?;
        let Some((last, parents)) = names.split_last() else {
            return Err(PathError::SpecialFile);
        };
        self.handle.remove_dir(parents, last)
    }

    /// Opens an existing folder of the workspace for listing.
    pub fn open_dir(&self, target: &ResolvedPath) -> Result<WorkspaceDir, PathError> {
        let names = parse_relative(&target.relative)?;
        Ok(WorkspaceDir {
            inner: self.handle.open_dir(&names)?,
        })
    }
}

fn write_error(error: io::Error) -> PathError {
    PathError::Io(error.kind())
}

fn write_all_synced(file: &mut File, content: &[u8]) -> Result<(), PathError> {
    file.write_all(content)
        .and_then(|()| file.sync_all())
        .map_err(write_error)
}

fn relative_text(names: &[&str]) -> String {
    if names.is_empty() {
        ".".to_owned()
    } else {
        names.join("/")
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
    "fuse.ceph-fuse",
    "fuse.smbnetfs",
    "fuse.gvfsd-fuse",
    "fuse.kio-fuse",
    "fuse.google-drive-ocamlfuse",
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
pub(crate) fn is_reserved_device_name(name: &str) -> bool {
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

    fn open_workspace(root: impl AsRef<Path>) -> Result<(), PathError> {
        Workspace::open(root).map(drop)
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
        assert!(!file.is_dir());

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
        assert!(root.is_dir());
        assert!(resolve(&scratch, "docs").unwrap().is_dir());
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
    fn open_requires_an_existing_folder_that_is_not_a_filesystem_root() {
        let scratch = Scratch::new();
        assert_eq!(
            open_workspace(scratch.ws_path("yok")),
            Err(PathError::InvalidRoot)
        );
        scratch.file("dosya.txt");
        assert_eq!(
            open_workspace(scratch.ws_path("dosya.txt")),
            Err(PathError::InvalidRoot)
        );
        let drive_root = std::env::temp_dir()
            .ancestors()
            .last()
            .unwrap()
            .to_path_buf();
        assert_eq!(open_workspace(drive_root), Err(PathError::InvalidRoot));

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
            PathError::Unsupported,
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
44 36 0:44 / /mnt/gnome rw - fuse.gvfsd-fuse gvfsd-fuse rw\n\
45 36 0:45 / /mnt/kde rw - fuse.kio-fuse kio-fuse rw\n\
46 36 0:46 / /mnt/smbnet rw - fuse.smbnetfs smbnetfs rw\n\
47 36 0:47 / /mnt/ceph rw - fuse.ceph-fuse x rw\n\
48 36 0:48 / /mnt/drive rw - fuse.google-drive-ocamlfuse x rw\n\
49 36 8:3 / /mnt/usb rw - fuseblk /dev/sdc1 rw\n\
malformed line\n";
        let marks = |root: &str| mount_table_marks_network(table, Path::new(root));
        assert!(marks("/mnt/share"));
        assert!(marks("/mnt/share/work/deep"));
        assert!(marks("/mnt/ssh/a"));
        assert!(marks("/mnt/win"));
        assert!(marks("/mnt/gnome/a"));
        assert!(marks("/mnt/kde"));
        assert!(marks("/mnt/smbnet/a/b"));
        assert!(marks("/mnt/ceph"));
        assert!(marks("/mnt/drive/docs"));
        // NTFS disks and USB sticks mounted through fuseblk stay local.
        assert!(!marks("/mnt/usb"));
        assert!(!marks("/mnt/usb/belgeler"));
        assert!(!marks("/mnt/share/local dir"));
        assert!(!marks("/mnt/share/local dir/x"));
        assert!(!marks("/mnt/sharex"));
        assert!(!marks("/home/user"));
        assert!(!mount_table_marks_network("", Path::new("/home")));
        assert_eq!(unescape_mountinfo("a\\040b\\134c\\12"), "a b\\c\\12");
    }

    fn planned(workspace: &Workspace, input: &str) -> ResolvedPath {
        workspace.resolve(input, Existence::MayBeNew).unwrap()
    }

    #[test]
    fn creates_replaces_and_removes_inside_the_workspace() {
        let scratch = Scratch::new();
        let workspace = scratch.workspace();
        let target = planned(&workspace, "yeni/alt/a.txt");

        let created = workspace.create_file(&target, b"bir").unwrap();
        let names: Vec<_> = created.iter().map(ResolvedPath::relative).collect();
        assert_eq!(names, ["yeni", "yeni/alt"]);
        assert_eq!(
            workspace.create_file(&target, b"x").map(drop),
            Err(PathError::AlreadyExists)
        );

        workspace.replace_file(&target, b"iki").unwrap();
        assert_eq!(fs::read(scratch.ws_path("yeni/alt/a.txt")).unwrap(), b"iki");
        // No temporary file is left behind.
        assert_eq!(
            fs::read_dir(scratch.ws_path("yeni/alt")).unwrap().count(),
            1
        );

        assert!(workspace.remove_empty_dir(&created[1]).is_err());
        workspace.remove_file(&target).unwrap();
        workspace.remove_empty_dir(&created[1]).unwrap();
        workspace.remove_empty_dir(&created[0]).unwrap();
        assert_eq!(fs::read_dir(scratch.ws_path("")).unwrap().count(), 0);
    }

    #[test]
    fn writing_never_goes_through_a_folder_link() {
        let mut scratch = Scratch::new();
        scratch.dir("klasor");
        let workspace = scratch.workspace();
        let new_file = planned(&workspace, "klasor/yeni.txt");
        let old_file = planned(&workspace, "klasor/secret.txt");

        let folder = scratch.ws_path("klasor");
        fs::remove_dir(&folder).unwrap();
        make_dir_link(&folder, &scratch.outside());
        scratch.track_link(folder);

        let refused = Err(PathError::LinkNotAllowed);
        assert_eq!(workspace.create_file(&new_file, b"x").map(drop), refused);
        assert_eq!(workspace.replace_file(&old_file, b"x"), refused);
        assert_eq!(workspace.remove_file(&old_file), refused);
        assert!(!scratch.outside().join("yeni.txt").exists());
        assert_eq!(
            fs::read(scratch.outside().join("secret.txt")).unwrap(),
            b"secret"
        );
    }

    #[test]
    fn a_hard_linked_file_is_not_replaced() {
        let scratch = Scratch::new();
        fs::hard_link(
            scratch.outside().join("secret.txt"),
            scratch.ws_path("dis.txt"),
        )
        .unwrap();
        let workspace = scratch.workspace();
        assert_eq!(
            workspace.replace_file(&planned(&workspace, "dis.txt"), b"x"),
            Err(PathError::HardLink)
        );
        assert_eq!(
            fs::read(scratch.outside().join("secret.txt")).unwrap(),
            b"secret"
        );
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
            open_workspace(scratch.base.join("ws").join("..").join("ws")),
            Err(PathError::InvalidRoot)
        );
    }

    /// Moves `folder` away and puts a link to `outside/` in its place. Windows
    /// refuses the move while the workspace holds a handle at or below it.
    fn try_swap_for_outside_link(scratch: &mut Scratch, folder: PathBuf) {
        let moved = folder.with_extension("eski");
        let renamed = fs::rename(&folder, moved);
        assert_eq!(renamed.is_ok(), !cfg!(windows), "{renamed:?}");
        if renamed.is_ok() {
            make_dir_link(&folder, &scratch.outside());
            scratch.track_link(folder);
        }
    }

    #[test]
    fn replacing_the_root_after_open_never_redirects_access() {
        let mut scratch = Scratch::new();
        scratch.file("a.txt");
        let workspace = scratch.workspace();

        let root = scratch.base.join("ws");
        try_swap_for_outside_link(&mut scratch, root);

        assert_eq!(
            workspace.resolve("secret.txt", Existence::MustExist),
            Err(PathError::NotFound)
        );
        assert!(workspace.resolve("a.txt", Existence::MustExist).is_ok());
    }

    #[test]
    fn replacing_an_ancestor_of_the_root_never_redirects_access() {
        let mut scratch = Scratch::new();
        fs::create_dir_all(scratch.base.join("derin").join("ws")).unwrap();
        fs::write(scratch.base.join("derin").join("ws").join("a.txt"), "x").unwrap();
        let workspace = Workspace::open(scratch.base.join("derin").join("ws")).unwrap();

        let ancestor = scratch.base.join("derin");
        try_swap_for_outside_link(&mut scratch, ancestor);

        assert_eq!(
            workspace.resolve("secret.txt", Existence::MustExist),
            Err(PathError::NotFound)
        );
        assert!(workspace.resolve("a.txt", Existence::MustExist).is_ok());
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
        for access in [FileAccess::Read, FileAccess::ReadWrite] {
            assert_eq!(
                open_file(&scratch, "klasor", access).map(drop),
                Err(PathError::SpecialFile)
            );
        }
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

    fn listing(dir: &WorkspaceDir) -> Vec<(String, EntryKind)> {
        let mut found: Vec<_> = dir
            .entries()
            .unwrap()
            .into_iter()
            .map(|entry| (entry.name, entry.kind))
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    #[test]
    fn lists_only_the_files_and_folders_directly_inside() {
        let mut scratch = Scratch::new();
        scratch.file("a.txt");
        scratch.file("alt/derin.txt");
        let link = scratch.ws_path("kisayol");
        make_dir_link(&link, &scratch.outside());
        scratch.track_link(link);

        let workspace = scratch.workspace();
        let root = workspace.resolve(".", Existence::MustExist).unwrap();
        assert_eq!(
            listing(&workspace.open_dir(&root).unwrap()),
            [
                ("a.txt".to_owned(), EntryKind::File),
                ("alt".to_owned(), EntryKind::Directory),
            ]
        );
        let sub = workspace.resolve("alt", Existence::MustExist).unwrap();
        assert_eq!(
            listing(&workspace.open_dir(&sub).unwrap()),
            [("derin.txt".to_owned(), EntryKind::File)]
        );
    }

    #[test]
    fn open_dir_resolves_again_instead_of_trusting_a_stale_result() {
        let mut scratch = Scratch::new();
        scratch.dir("klasor");
        let workspace = scratch.workspace();
        let resolved = workspace.resolve("klasor", Existence::MustExist).unwrap();

        let folder = scratch.ws_path("klasor");
        fs::remove_dir(&folder).unwrap();
        make_dir_link(&folder, &scratch.outside());
        scratch.track_link(folder);

        assert_eq!(
            workspace.open_dir(&resolved).map(drop),
            Err(PathError::LinkNotAllowed)
        );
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
            assert_eq!(open_workspace(&first), Err(PathError::InvalidRoot));

            let mut previous = scratch.base.join("ws");
            for index in 0..=MAX_ROOT_LINK_HOPS {
                let link = scratch.base.join(format!("zincir{index}"));
                symlink(&previous, &link).unwrap();
                scratch.track_link(link.clone());
                previous = link;
            }
            assert_eq!(open_workspace(&previous), Err(PathError::InvalidRoot));
        }

        #[test]
        fn a_file_swapped_for_a_symlink_is_not_opened() {
            let mut scratch = Scratch::new();
            scratch.file("a.txt");
            let workspace = scratch.workspace();
            let resolved = workspace.resolve("a.txt", Existence::MustExist).unwrap();

            let link = scratch.ws_path("a.txt");
            fs::remove_file(&link).unwrap();
            symlink(scratch.outside().join("secret.txt"), &link).unwrap();
            scratch.track_link(link);

            for access in [FileAccess::Read, FileAccess::ReadWrite] {
                assert_eq!(
                    workspace.open_file(&resolved, access).map(drop),
                    Err(PathError::LinkNotAllowed)
                );
            }
        }

        #[test]
        fn a_file_swapped_for_a_fifo_is_refused_without_blocking() {
            let scratch = Scratch::new();
            scratch.file("boru");
            let workspace = scratch.workspace();
            let resolved = workspace.resolve("boru", Existence::MustExist).unwrap();

            fs::remove_file(scratch.ws_path("boru")).unwrap();
            let made = process::Command::new("mkfifo")
                .arg(scratch.ws_path("boru"))
                .status();
            if !matches!(made, Ok(status) if status.success()) {
                eprintln!("mkfifo unavailable; skipping");
                return;
            }
            assert_eq!(
                workspace.open_file(&resolved, FileAccess::Read).map(drop),
                Err(PathError::SpecialFile)
            );
        }
    }

    #[cfg(windows)]
    mod replace_windows {
        use super::*;

        fn run(program: &str, arguments: &[&OsStr]) -> Vec<u8> {
            let output = process::Command::new(program)
                .args(arguments)
                .output()
                .unwrap();
            assert!(output.status.success(), "{program} failed");
            output.stdout
        }

        fn acl(path: &Path) -> Vec<u8> {
            run("icacls", &[path.as_os_str()])
        }

        fn stream(path: &Path) -> PathBuf {
            let mut name = path.as_os_str().to_owned();
            name.push(":Zone.Identifier");
            name.into()
        }

        fn real_names(scratch: &Scratch) -> Vec<OsString> {
            fs::read_dir(scratch.ws_path(""))
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect()
        }

        #[test]
        fn replacing_keeps_an_explicit_acl_and_alternate_streams() {
            let scratch = Scratch::new();
            scratch.file("a.txt");
            let path = scratch.ws_path("a.txt");
            let user = String::from_utf8_lossy(&run("whoami", &[]))
                .trim()
                .to_owned();
            run(
                "icacls",
                &[
                    path.as_os_str(),
                    "/inheritance:r".as_ref(),
                    "/grant:r".as_ref(),
                    format!("{user}:F").as_ref(),
                ],
            );
            fs::write(stream(&path), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
            let before = acl(&path);

            let workspace = scratch.workspace();
            let target = planned(&workspace, "a.txt");
            // Longer, then shorter than what is there.
            for content in ["a much longer new content", "x"] {
                workspace.replace_file(&target, content.as_bytes()).unwrap();
                assert_eq!(fs::read_to_string(&path).unwrap(), content);
                assert_eq!(acl(&path), before);
                assert_eq!(
                    fs::read_to_string(stream(&path)).unwrap(),
                    "[ZoneTransfer]\r\nZoneId=3\r\n"
                );
            }
        }

        #[test]
        fn another_spelling_of_a_name_never_renames_the_file() {
            let scratch = Scratch::new();
            scratch.file("Uzun Klasor Adi/Uzun Dosya Adi.xlsx");
            let workspace = scratch.workspace();
            for input in [
                "Uzun Klasor Adi/UZUN DOSYA ADI.XLSX",
                "uzun klasor adi/Uzun Dosya Adi.xlsx",
            ] {
                assert_eq!(
                    workspace.resolve(input, Existence::MayBeNew),
                    Err(PathError::NameMismatch),
                    "{input}"
                );
            }
            // A result made before the file got its present spelling.
            let stale = ResolvedPath {
                relative: "Uzun Klasor Adi/uzun dosya adi.xlsx".to_owned(),
                kind: Some(EntryKind::File),
            };
            assert_eq!(
                workspace.replace_file(&stale, b"x"),
                Err(PathError::NameMismatch)
            );
            assert_eq!(
                workspace.open_file(&stale, FileAccess::Read).map(drop),
                Err(PathError::NameMismatch)
            );
        }

        #[test]
        fn a_short_name_is_refused_and_the_long_name_survives() {
            let scratch = Scratch::new();
            scratch.file("Uzun Musteri Listesi.xlsx");
            let workspace = scratch.workspace();
            // Short names can be switched off per volume.
            if !scratch.ws_path("UZUNMU~1.XLS").exists() {
                eprintln!("8.3 names are off; skipping");
                return;
            }
            assert_eq!(
                workspace.resolve("UZUNMU~1.XLS", Existence::MayBeNew),
                Err(PathError::NameMismatch)
            );
            assert_eq!(real_names(&scratch), ["Uzun Musteri Listesi.xlsx"]);
        }

        #[test]
        fn a_brief_hold_by_another_program_does_not_fail_an_operation() {
            use crate::retry::testing::{Held, SHARE_NOTHING};

            let scratch = Scratch::new();
            scratch.file("a.txt");
            let workspace = scratch.workspace();
            let target = planned(&workspace, "a.txt");
            let path = scratch.ws_path("a.txt");

            let held = Held::release_on_first_pause(&path, SHARE_NOTHING);
            workspace.open_file(&target, FileAccess::Read).unwrap();
            assert!(held.released());

            let held = Held::release_on_first_pause(&path, SHARE_NOTHING);
            workspace.replace_file(&target, b"x").unwrap();
            assert!(held.released());
            assert_eq!(fs::read_to_string(&path).unwrap(), "x");

            let held = Held::release_on_first_pause(&path, SHARE_NOTHING);
            workspace.remove_file(&target).unwrap();
            assert!(held.released());
            assert!(!path.exists());
        }

        #[test]
        fn a_file_another_program_holds_for_writing_is_left_alone() {
            use std::os::windows::fs::OpenOptionsExt;

            let scratch = Scratch::new();
            scratch.file("a.txt");
            let workspace = scratch.workspace();
            // Share for reading only, as office programs do.
            let held = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(1)
                .open(scratch.ws_path("a.txt"))
                .unwrap();
            assert_eq!(
                workspace.replace_file(&planned(&workspace, "a.txt"), b"x"),
                Err(PathError::InUse)
            );
            drop(held);
            assert_eq!(
                fs::read_to_string(scratch.ws_path("a.txt")).unwrap(),
                "content"
            );
        }
    }

    #[cfg(target_os = "linux")]
    mod replace_linux {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        use rustix::fs::{XattrFlags, getxattr, setxattr};

        use super::*;

        const ACCESS_ACL: &str = "system.posix_acl_access";
        const DEFAULT_ACL: &str = "system.posix_acl_default";

        /// `user::rw-, user:<id>:rw-, group::r--, mask::rw-, other::---` in the
        /// kernel's binary form.
        fn acl_with_user(id: u32) -> Vec<u8> {
            let mut value = 2u32.to_le_bytes().to_vec();
            for (tag, permissions, who) in [
                (0x01u16, 6u16, u32::MAX),
                (0x02, 6, id),
                (0x04, 4, u32::MAX),
                (0x10, 6, u32::MAX),
                (0x20, 0, u32::MAX),
            ] {
                value.extend(tag.to_le_bytes());
                value.extend(permissions.to_le_bytes());
                value.extend(who.to_le_bytes());
            }
            value
        }

        fn attribute(path: &Path, name: &str) -> Option<Vec<u8>> {
            let mut buffer = [0u8; 1024];
            getxattr(path, name, &mut buffer)
                .ok()
                .map(|length| buffer[..length].to_vec())
        }

        fn replace(scratch: &Scratch, name: &str) {
            let workspace = scratch.workspace();
            workspace
                .replace_file(&planned(&workspace, name), b"new")
                .unwrap();
            assert_eq!(fs::read(scratch.ws_path(name)).unwrap(), b"new");
        }

        fn mode(path: &Path) -> u32 {
            fs::metadata(path).unwrap().mode() & 0o7777
        }

        #[test]
        fn replacing_keeps_mode_group_and_extended_attributes() {
            let scratch = Scratch::new();
            scratch.file("a.txt");
            let path = scratch.ws_path("a.txt");
            // A second group of this account, when it has one.
            let output = process::Command::new("id").arg("-G").output().unwrap();
            let own = fs::metadata(&path).unwrap().gid();
            let other = String::from_utf8(output.stdout)
                .unwrap()
                .split_whitespace()
                .filter_map(|group| group.parse::<u32>().ok())
                .find(|group| *group != own);
            if let Some(group) = other {
                std::os::unix::fs::chown(&path, None, Some(group)).unwrap();
            }
            setxattr(&path, "user.note", b"keep", XattrFlags::empty()).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
            let gid = fs::metadata(&path).unwrap().gid();

            replace(&scratch, "a.txt");
            assert_eq!(mode(&path), 0o640);
            assert_eq!(fs::metadata(&path).unwrap().gid(), gid);
            assert_eq!(attribute(&path, "user.note").unwrap(), b"keep");
        }

        #[test]
        fn replacing_keeps_an_access_acl() {
            let scratch = Scratch::new();
            scratch.file("a.txt");
            let path = scratch.ws_path("a.txt");
            setxattr(
                &path,
                ACCESS_ACL,
                &acl_with_user(12345),
                XattrFlags::empty(),
            )
            .unwrap();
            let before = attribute(&path, ACCESS_ACL).unwrap();

            replace(&scratch, "a.txt");
            assert_eq!(attribute(&path, ACCESS_ACL).unwrap(), before);
            assert_eq!(mode(&path), 0o660);
        }

        #[test]
        fn a_default_acl_of_the_folder_is_not_added_to_the_file() {
            let scratch = Scratch::new();
            scratch.file("klasor/a.txt");
            let path = scratch.ws_path("klasor/a.txt");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o660)).unwrap();
            setxattr(
                scratch.ws_path("klasor"),
                DEFAULT_ACL,
                &acl_with_user(12345),
                XattrFlags::empty(),
            )
            .unwrap();

            replace(&scratch, "klasor/a.txt");
            assert_eq!(attribute(&path, ACCESS_ACL), None);
            assert_eq!(mode(&path), 0o660);
        }

        #[test]
        fn a_private_file_is_never_more_readable_while_it_is_replaced() {
            use std::sync::atomic::AtomicBool;

            let scratch = Scratch::new();
            scratch.file("klasor/a.txt");
            let folder = scratch.ws_path("klasor");
            let path = folder.join("a.txt");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            let workspace = scratch.workspace();
            let target = planned(&workspace, "klasor/a.txt");
            let done = AtomicBool::new(false);
            let content = vec![b'x'; 1 << 20];

            std::thread::scope(|scope| {
                let watcher = scope.spawn(|| {
                    let mut widest = 0;
                    while !done.load(Ordering::Relaxed) {
                        for entry in fs::read_dir(&folder).unwrap().flatten() {
                            if let Ok(metadata) = entry.metadata() {
                                widest |= metadata.mode() & 0o077;
                            }
                        }
                    }
                    widest
                });
                for _ in 0..50 {
                    workspace.replace_file(&target, &content).unwrap();
                }
                done.store(true, Ordering::Relaxed);
                assert_eq!(watcher.join().unwrap(), 0);
            });
            assert_eq!(mode(&path), 0o600);
        }

        #[test]
        fn a_file_whose_owner_cannot_be_kept_is_not_changed() {
            let scratch = Scratch::new();
            scratch.file("a.txt");
            let path = scratch.ws_path("a.txt");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
            // Another account's file needs root to set up, which CI has.
            let handed_over = process::Command::new("sudo")
                .args(["-n", "chown", "0"])
                .arg(&path)
                .status();
            if fs::metadata(&path).unwrap().uid() != 0 || handed_over.is_err() {
                return;
            }
            let workspace = scratch.workspace();
            let replaced = workspace.replace_file(&planned(&workspace, "a.txt"), b"new");
            // Root itself may keep the owner.
            if replaced.is_err() {
                assert_eq!(replaced, Err(PathError::MetadataNotKept));
                assert_eq!(fs::read(&path).unwrap(), b"content");
            }
            assert_eq!(fs::metadata(&path).unwrap().uid(), 0);
            assert_eq!(fs::read_dir(scratch.ws_path("")).unwrap().count(), 1);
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
                assert_eq!(open_workspace(&root), Err(PathError::RemoteRoot), "{root}");
            }
            assert_eq!(open_workspace("C:work"), Err(PathError::InvalidRoot));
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
            assert_eq!(open_workspace(&link), Err(PathError::RemoteRoot));
            assert_eq!(
                open_workspace(link.join("alt").join("klasor")),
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
                assert_eq!(
                    open_file(&scratch, "dosya-kisayolu.txt", FileAccess::Read).map(drop),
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
