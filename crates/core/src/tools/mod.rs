//! Built-in file tools. Each one is confined to a [`Workspace`] and records
//! what it touches in the audit log before it does anything.

use std::sync::Arc;

use evren_policy::audit::{AuditEntry, AuditLog};
use serde_json::Value;

use crate::{paths::Workspace, tool::ToolError};

pub mod memory;
pub mod read;
pub mod write;

/// Logged in place of a path that the workspace rules refused, so that nothing
/// the model made up reaches the log.
const REFUSED_TARGET: &str = "(reddedilen yol)";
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

    /// Records one action. An action that cannot be recorded must not run.
    fn record(&self, tool: &str, target: &str) -> Result<(), ToolError> {
        AuditEntry::new(tool, target)
            .and_then(|entry| self.audit.append(&entry))
            .map_err(|_| ToolError::Refused(AUDIT_FAILED))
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
        base: PathBuf,
        pub(crate) context: FileContext,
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
            fs::create_dir_all(base.join("ws")).unwrap();
            // The audit log refuses links on the way, so use the real spelling.
            let base = fs::canonicalize(&base).unwrap();
            let base = PathBuf::from(base.to_string_lossy().trim_start_matches(r"\\?\"));
            let workspace = Workspace::open(base.join("ws")).unwrap();
            let audit = Arc::new(AuditLog::open(&base.join("audit.jsonl")).unwrap());
            Self {
                context: FileContext::new(workspace, audit),
                base,
            }
        }

        pub(crate) fn path(&self, relative: &str) -> PathBuf {
            self.base.join("ws").join(relative)
        }

        pub(crate) fn write(&self, relative: &str, content: &[u8]) {
            let path = self.path(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        pub(crate) fn audit_text(&self) -> String {
            fs::read_to_string(self.base.join("audit.jsonl")).unwrap()
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }
}
