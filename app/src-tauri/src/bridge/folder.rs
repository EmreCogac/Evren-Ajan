//! The one folder the agent works in: chosen in a native dialog or dropped on
//! the window. Paths never come from the interface, and only names inside the
//! folder, and the folder itself for display, go back to it.

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use evren_core::paths::{Existence, PathError, Workspace};
use evren_core::session::check_folder;
use evren_core::text::is_hidden;
use serde::Serialize;

use super::{Bridge, CommandError, blocking, lock};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Folder {
    pub name: String,
    pub display: String,
}

/// What the interface is told about something dropped on the window.
#[derive(Debug, Serialize)]
pub struct Dropped {
    pub kind: &'static str,
    pub name: String,
    pub inside: bool,
}

type Listener = Box<dyn Fn(Dropped) + Send>;

#[derive(Default)]
pub(super) struct Folders {
    current: Mutex<Option<(Arc<Workspace>, Folder)>>,
    /// What `drop_accept` would open, or why it cannot.
    pending: Mutex<Option<Result<PathBuf, CommandError>>>,
    listener: Mutex<Option<Listener>>,
}

fn refused(message: &str) -> CommandError {
    CommandError::new("refused", message)
}

pub(super) fn path_error(error: PathError) -> CommandError {
    let code = match error {
        PathError::NotFound => "not_found",
        _ => "refused",
    };
    CommandError::new(code, error.to_string())
}

/// A name that cannot hide what it is.
pub(super) fn shown(name: &OsStr) -> String {
    name.to_string_lossy()
        .chars()
        .map(|c| {
            if is_hidden(c) || c.is_control() {
                '?'
            } else {
                c
            }
        })
        .collect()
}

/// The names of a path, without touching the disk.
fn names(path: &Path) -> Vec<String> {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    Path::new(text)
        .components()
        .filter(|part| !matches!(part, Component::RootDir | Component::CurDir))
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect()
}

fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

/// The rest of `path` below `root`, or `None` when it is elsewhere.
fn below(path: &[String], root: &[String]) -> Option<Vec<String>> {
    let starts = path.len() >= root.len() && path.iter().zip(root).all(|(a, b)| same_name(a, b));
    starts.then(|| path[root.len()..].to_vec())
}

/// The canonical names of a path that need not exist yet.
fn canonical(path: &Path) -> Vec<String> {
    for base in path.ancestors() {
        if let Ok(found) = fs::canonicalize(base) {
            let mut all = names(&found);
            all.extend(path.strip_prefix(base).map(names).unwrap_or_default());
            return all;
        }
    }
    names(path)
}

fn open(
    path: &Path,
    data_dir: Option<&Path>,
    home: Option<&Path>,
) -> Result<(Workspace, Folder), CommandError> {
    let workspace = Workspace::open(path).map_err(path_error)?;
    let root = workspace.root();
    if root.parent().is_none() {
        return Err(refused(
            "Sürücünün tamamı çalışma klasörü olamaz. İçinden bir klasör seç.",
        ));
    }
    let parts = canonical(root);
    if home.is_some_and(|home| below(&canonical(home), &parts).is_some()) {
        return Err(refused(
            "Kullanıcı klasörünün tamamı çalışma klasörü olamaz. İçinden bir klasör seç, \
             örneğin Belgeler'de yeni bir klasör.",
        ));
    }
    let data = data_dir
        .map(canonical)
        .ok_or_else(|| refused("Programın veri klasörü bulunamadığı için klasör açılamadı."))?;
    if below(&data, &parts).is_some() || below(&parts, &data).is_some() {
        return Err(refused(
            "Bu klasör programın kendi verilerini içeriyor. Başka bir klasör seç.",
        ));
    }
    // Also refuses record folders that are linked to somewhere else.
    if let Some(data_dir) = data_dir {
        check_folder(data_dir, root).map_err(|error| refused(&error.to_string()))?;
    }
    let display = root.to_string_lossy();
    let display = display.strip_prefix(r"\\?\").unwrap_or(&display);
    let folder = Folder {
        name: root.file_name().map(shown).unwrap_or_default(),
        display: shown(OsStr::new(display)),
    };
    Ok((workspace, folder))
}

/// Refused from the text alone: asking anything of a network path already
/// sends the user's Windows sign-in to that machine.
pub(super) fn is_network(path: &Path) -> bool {
    let text = path.to_string_lossy().replace('/', r"\");
    let verbatim_drive = text
        .strip_prefix(r"\\?\")
        .is_some_and(|rest| rest.chars().nth(1) == Some(':'));
    text.starts_with(r"\\") && !verbatim_drive
}

impl Bridge {
    pub fn folder(&self) -> Option<Folder> {
        lock(&self.folders.current)
            .as_ref()
            .map(|(_, folder)| folder.clone())
    }

    /// Where the agent would work now.
    pub(super) fn work_root(&self) -> Option<PathBuf> {
        lock(&self.folders.current)
            .as_ref()
            .map(|(workspace, _)| workspace.root().to_owned())
    }

    /// Refused while the agent works: a run belongs to its folder.
    pub fn may_change_folder(&self) -> Result<(), CommandError> {
        self.chat.gate.while_idle(|| ())
    }

    /// `path` comes from the dialog or a drop, never from the interface.
    pub async fn folder_set(&self, path: PathBuf) -> Result<Folder, CommandError> {
        let data_dir = self.data_dir.clone();
        let home = self.host.home.clone();
        let (workspace, folder) =
            blocking(move || open(&path, data_dir.as_deref(), home.as_deref())).await??;
        self.chat.gate.while_idle(|| {
            let mut current = lock(&self.folders.current);
            if current
                .as_ref()
                .is_none_or(|(old, _)| old.root() != workspace.root())
            {
                self.chat.new_folder();
            }
            *current = Some((Arc::new(workspace), folder.clone()));
        })?;
        lock(&self.folders.pending).take();
        Ok(folder)
    }

    pub fn listen(&self, listener: Listener) {
        *lock(&self.folders.listener) = Some(listener);
    }

    /// Something was dropped on the window. Only the first item counts.
    pub fn dropped(&self, paths: &[PathBuf]) {
        let Some(path) = paths.first() else { return };
        // Held throughout: of two quick drops, the one announced last must
        // also be the one `drop_accept` opens.
        let listener = lock(&self.folders.listener);
        let (dropped, pending) = self.look_at(path);
        *lock(&self.folders.pending) = pending;
        if let Some(listener) = listener.as_ref() {
            listener(dropped);
        }
    }

    fn look_at(&self, path: &Path) -> (Dropped, Option<Result<PathBuf, CommandError>>) {
        let name = path.file_name().map(shown).unwrap_or_default();
        let unusable = |error| {
            let dropped = Dropped {
                kind: "folder",
                name: name.clone(),
                inside: false,
            };
            (dropped, Some(Err(error)))
        };
        if is_network(path) {
            return unusable(path_error(PathError::RemoteRoot));
        }
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_symlink() => {
                return unusable(path_error(PathError::LinkNotAllowed));
            }
            Ok(metadata) => metadata,
            Err(_) => return unusable(path_error(PathError::NotFound)),
        };
        let kind = if metadata.is_dir() { "folder" } else { "file" };
        let workspace = lock(&self.folders.current)
            .as_ref()
            .map(|(workspace, _)| Arc::clone(workspace));
        // Judged by the workspace, so a link inside the folder is not inside.
        let relative = workspace.and_then(|workspace| {
            let rest = below(&names(path), &names(workspace.root()))?.join("/");
            let found = rest.is_empty() || workspace.resolve(&rest, Existence::MustExist).is_ok();
            found.then_some(rest)
        });
        let inside = relative.is_some();
        let pending = match (kind, path.parent()) {
            ("folder", _) => Some(Ok(path.to_owned())),
            (_, Some(parent)) if !inside => Some(Ok(parent.to_owned())),
            _ => None,
        };
        let name = relative
            .filter(|rest| !rest.is_empty())
            .map_or(name, |rest| shown(OsStr::new(&rest)));
        (Dropped { kind, name, inside }, pending)
    }

    pub async fn drop_accept(&self) -> Result<Folder, CommandError> {
        let pending = lock(&self.folders.pending).clone().ok_or_else(|| {
            CommandError::new(
                "not_found",
                "Açılacak bir klasör yok. Klasörü yeniden sürükle.",
            )
        })?;
        self.folder_set(pending?).await
    }
}

#[cfg(test)]
mod tests;
