//! Undo for file changes.
//!
//! Every write the agent makes goes through [`Snapshots::write`], which keeps
//! the previous content first. When that is not possible, nothing is written.
//!
//! Snapshots stay in memory: a copy of the user's documents on disk would be a
//! new place for them to leak from. Undo therefore covers the running session.

use std::{fmt, io::Read};

use thiserror::Error;

use crate::paths::{Existence, FileAccess, PathError, ResolvedPath, Workspace};

/// Largest file that can be changed, before or after the change.
pub const MAX_SNAPSHOT_FILE_BYTES: usize = 5 * 1024 * 1024;
/// Total kept; the oldest changes can no longer be undone beyond this.
const MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SnapshotError {
    #[error(transparent)]
    Path(#[from] PathError),
    #[error("Dosya 5 MB sınırından büyük olduğu için değiştirilmedi.")]
    TooLarge,
    #[error(
        "Dosya sonradan değiştirildiği için geri alınmadı. Yeni değişikliklerin korunuyor; \
             bu adım geri alma listesinden çıkarıldı."
    )]
    ChangedSince,
}

enum Before {
    /// The file did not exist; these folders were created for it.
    Missing(Vec<ResolvedPath>),
    Content(Vec<u8>),
}

struct Change {
    target: ResolvedPath,
    before: Before,
    after: Vec<u8>,
}

impl Change {
    fn size(&self) -> usize {
        match &self.before {
            Before::Missing(_) => self.after.len(),
            Before::Content(before) => before.len() + self.after.len(),
        }
    }
}

/// The changes made to one workspace, newest last.
pub struct Snapshots {
    workspace: Workspace,
    changes: Vec<Change>,
}

impl fmt::Debug for Snapshots {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshots")
            .field("changes", &self.changes.len())
            .finish_non_exhaustive()
    }
}

impl Snapshots {
    pub fn new(workspace: Workspace) -> Self {
        Self {
            workspace,
            changes: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.changes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// The path that [`Snapshots::undo`] would act on.
    pub fn newest(&self) -> Option<&str> {
        self.changes.last().map(|change| change.target.relative())
    }

    /// The content of an existing file, or `None` when there is none.
    fn current(&self, target: &ResolvedPath) -> Result<Option<Vec<u8>>, SnapshotError> {
        let file = match self.workspace.open_file(target, FileAccess::Read) {
            Ok(file) => file,
            Err(PathError::NotFound) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut content = Vec::new();
        file.take(MAX_SNAPSHOT_FILE_BYTES as u64 + 1)
            .read_to_end(&mut content)
            .map_err(|error| PathError::Io(error.kind()))?;
        if content.len() > MAX_SNAPSHOT_FILE_BYTES {
            return Err(SnapshotError::TooLarge);
        }
        Ok(Some(content))
    }

    /// Creates or replaces the file at `path`, keeping what was there.
    pub fn write(&mut self, path: &str, content: &[u8]) -> Result<(), SnapshotError> {
        if content.len() > MAX_SNAPSHOT_FILE_BYTES {
            return Err(SnapshotError::TooLarge);
        }
        let target = self.workspace.resolve(path, Existence::MayBeNew)?;
        let before = match self.current(&target)? {
            Some(previous) => {
                if let Err(error) = self.workspace.replace_file(&target, content) {
                    // Keep the only good copy, so that undo can try once more.
                    if error == PathError::Damaged
                        && let Ok(Some(after)) = self.current(&target)
                    {
                        self.changes.push(Change {
                            target,
                            before: Before::Content(previous),
                            after,
                        });
                    }
                    return Err(error.into());
                }
                Before::Content(previous)
            }
            None => Before::Missing(self.workspace.create_file(&target, content)?),
        };
        self.changes.push(Change {
            target,
            before,
            after: content.to_vec(),
        });
        while self.changes.len() > 1
            && self.changes.iter().map(Change::size).sum::<usize>() > MAX_TOTAL_BYTES
        {
            self.changes.remove(0);
        }
        Ok(())
    }

    /// Takes back the newest change and returns its workspace-relative path,
    /// or `None` when there is nothing left. A file that was edited by someone
    /// else in the meantime is left alone: that is reported once, and the
    /// change is dropped so that older ones can still be undone.
    pub fn undo(&mut self) -> Result<Option<String>, SnapshotError> {
        let Some(change) = self.changes.last() else {
            return Ok(None);
        };
        let now = match self.current(&change.target) {
            // Grown past the limit since, so certainly edited by someone else.
            Err(SnapshotError::TooLarge) => {
                self.changes.pop();
                return Err(SnapshotError::ChangedSince);
            }
            now => now?,
        };
        match now {
            Some(now) if now == change.after => match &change.before {
                Before::Content(previous) => {
                    self.workspace.replace_file(&change.target, previous)?;
                }
                Before::Missing(folders) => {
                    self.workspace.remove_file(&change.target)?;
                    // A folder that has gained other files stays.
                    for folder in folders.iter().rev() {
                        let _ = self.workspace.remove_empty_dir(folder);
                    }
                }
            },
            // Someone else removed the new file: it is already undone.
            None if matches!(change.before, Before::Missing(_)) => {}
            _ => {
                self.changes.pop();
                return Err(SnapshotError::ChangedSince);
            }
        }
        Ok(self
            .changes
            .pop()
            .map(|change| change.target.relative().to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::tools::testing::Sandbox;

    fn snapshots(sandbox: &Sandbox) -> Snapshots {
        Snapshots::new(sandbox.context.workspace().clone())
    }

    #[test]
    fn an_edit_and_a_new_file_can_both_be_undone() {
        let sandbox = Sandbox::new();
        sandbox.write("a.txt", b"eski");
        let mut changes = snapshots(&sandbox);
        changes.write("a.txt", b"yeni").unwrap();
        changes.write("alt/klasor/b.txt", b"b").unwrap();

        assert_eq!(changes.undo().unwrap().unwrap(), "alt/klasor/b.txt");
        assert!(!sandbox.path("alt").exists());
        assert_eq!(changes.undo().unwrap().unwrap(), "a.txt");
        assert_eq!(fs::read(sandbox.path("a.txt")).unwrap(), b"eski");
        assert_eq!(changes.undo(), Ok(None));
    }

    #[test]
    fn a_later_edit_by_the_user_is_never_overwritten() {
        let sandbox = Sandbox::new();
        let mut changes = snapshots(&sandbox);
        changes.write("a.txt", b"ajan").unwrap();
        sandbox.write("a.txt", b"kullanici");
        assert_eq!(changes.undo(), Err(SnapshotError::ChangedSince));
        assert_eq!(fs::read(sandbox.path("a.txt")).unwrap(), b"kullanici");
        assert!(changes.is_empty());
    }

    #[test]
    fn nothing_is_written_when_the_old_content_cannot_be_kept() {
        let sandbox = Sandbox::new();
        let big = vec![b'a'; MAX_SNAPSHOT_FILE_BYTES + 1];
        sandbox.write("buyuk.txt", &big);
        let mut changes = snapshots(&sandbox);
        assert_eq!(
            changes.write("buyuk.txt", b"x"),
            Err(SnapshotError::TooLarge)
        );
        assert_eq!(fs::read(sandbox.path("buyuk.txt")).unwrap(), big);
        assert!(changes.is_empty());
    }

    #[test]
    fn writes_outside_the_workspace_are_refused() {
        let sandbox = Sandbox::new();
        assert_eq!(
            snapshots(&sandbox).write("../x.txt", b"x"),
            Err(SnapshotError::Path(PathError::ParentTraversal))
        );
    }
}

#[cfg(test)]
mod stuck_tests {
    use std::fs;

    use super::*;
    use crate::tools::testing::Sandbox;

    #[test]
    fn a_change_that_cannot_be_undone_is_reported_once_and_does_not_block_older_ones() {
        let sandbox = Sandbox::new();
        sandbox.write("a.txt", b"eski");
        let mut changes = Snapshots::new(sandbox.context.workspace().clone());
        changes.write("a.txt", b"ajan").unwrap();
        changes.write("b.txt", b"ajan").unwrap();
        changes.write("c.txt", b"ajan").unwrap();
        sandbox.write("b.txt", b"kullanici");
        fs::remove_file(sandbox.path("c.txt")).unwrap();
        sandbox.write("c.txt", &vec![b'x'; MAX_SNAPSHOT_FILE_BYTES + 1]);

        assert_eq!(changes.undo(), Err(SnapshotError::ChangedSince));
        assert_eq!(changes.undo(), Err(SnapshotError::ChangedSince));
        assert_eq!(changes.undo().unwrap().unwrap(), "a.txt");
        assert_eq!(fs::read(sandbox.path("a.txt")).unwrap(), b"eski");
        assert_eq!(fs::read(sandbox.path("b.txt")).unwrap(), b"kullanici");
    }
}
