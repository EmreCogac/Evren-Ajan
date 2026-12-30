//! Built-in file tools. Each one is confined to a [`Workspace`]; the registry
//! records every call in the tool's audit log before anything happens.

use std::sync::Arc;

use evren_policy::audit::AuditLog;
use serde_json::Value;

use crate::{paths::Workspace, tool::ToolError};

pub mod memory;
pub mod ocr;
mod plain_text;
pub mod read;
pub mod screen;
pub mod write;

/// Logged in place of a path that the workspace rules refused, so that nothing
/// the model made up reaches the log.
pub(crate) const REFUSED_TARGET: &str = "(reddedilen yol)";
pub(crate) const AUDIT_FAILED: &str = "İşlem kaydı yazılamadığı için işlem yapılmadı.";

/// What every file tool shares.
#[derive(Clone)]
pub struct FileContext {
    workspace: Workspace,
    audit: Arc<AuditLog>,
}

impl FileContext {
    pub fn new(workspace: Workspace, audit: Arc<AuditLog>) -> Self {
        Self { workspace, audit }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }
}

/// The string argument `name`, which must be present.
fn text_argument<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, ToolError> {
    arguments
        .get(name)
        .and_then(Value::as_str)
        .ok_or(ToolError::InvalidArguments)
}

/// An optional positive whole number.
fn count_argument(arguments: &Value, name: &str) -> Result<Option<usize>, ToolError> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .filter(|number| *number > 0)
            .and_then(|number| usize::try_from(number).ok())
            .map(Some)
            .ok_or(ToolError::InvalidArguments),
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use std::{
        fs,
        path::PathBuf,
        process,
        sync::atomic::{AtomicU32, Ordering},
    };

    use super::*;

    /// A temporary workspace with its audit log next to it, not inside it.
    pub(crate) struct Sandbox {
        // Fields drop in this order: the workspace holds its folder open, so it
        // must be closed before the folder can be removed.
        pub(crate) context: FileContext,
        base: Folder,
    }

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Sandbox {
        pub(crate) fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let base = std::env::temp_dir().join(format!(
                "evren-tools-test-{}-{}",
                process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&base);
            let mut folder = Folder(base.clone());
            fs::create_dir_all(base.join("ws")).unwrap();
            // The audit log refuses links on the way, so use the real spelling.
            let base = fs::canonicalize(&base).unwrap();
            let base = PathBuf::from(base.to_string_lossy().trim_start_matches(r"\\?\"));
            folder.0.clone_from(&base);
            let workspace = Workspace::open(base.join("ws")).unwrap();
            let audit = Arc::new(AuditLog::open(&base.join("audit.jsonl")).unwrap());
            Self {
                context: FileContext::new(workspace, audit),
                base: folder,
            }
        }

        pub(crate) fn path(&self, relative: &str) -> PathBuf {
            self.base.0.join("ws").join(relative)
        }

        pub(crate) fn write(&self, relative: &str, content: &[u8]) {
            let path = self.path(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        pub(crate) fn audit_text(&self) -> String {
            fs::read_to_string(self.base.0.join("audit.jsonl")).unwrap()
        }
    }
}
