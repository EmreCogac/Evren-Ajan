//! The interface every agent tool implements.

use std::{future::Future, pin::Pin};

use evren_policy::{
    approval::{ApprovalDenied, ApprovalLevel},
    audit::AuditLog,
};
use serde_json::Value;
use thiserror::Error;

use crate::{message::ToolOutput, paths::PathError};

/// Failure of a single tool call. Variants carry no payload so raw arguments
/// or file content cannot leak through errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ToolError {
    #[error("İstenen araç bulunamadı.")]
    UnknownTool,
    #[error("Araç için verilen bilgiler geçersiz.")]
    InvalidArguments,
    #[error("Araç işlemi tamamlayamadı.")]
    ExecutionFailed,
    /// The path was refused or could not be used.
    #[error(transparent)]
    Path(#[from] PathError),
    /// A fixed explanation for the user and the model.
    #[error("{0}")]
    Refused(&'static str),
    /// Like `Refused`, for a tool that broke down instead of saying no.
    #[error("{0}")]
    Failed(&'static str),
    /// Raised by the registry, never by a tool.
    #[error(transparent)]
    NotApproved(#[from] ApprovalDenied),
}

/// Why a call is not even offered for approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    Tool(ToolError),
    /// Told to the model, so it can correct the call. Never logged.
    Explain(String),
}

impl From<ToolError> for Rejection {
    fn from(error: ToolError) -> Self {
        Self::Tool(error)
    }
}

pub type ToolFuture<'a> = Pin<Box<dyn Future<Output = Result<ToolOutput, ToolError>> + Send + 'a>>;

/// A capability the model may request.
///
/// `approval_level` has no default and takes no arguments: each tool must
/// state its level in code, and model-supplied arguments can never change it.
/// The registry reads `name`, `description`, `parameters` and `approval_level`
/// once at registration.
///
/// `execute` performs no approval check and is only reachable through
/// `ToolRegistry::execute`, which runs the check with the registered level.
pub trait Tool: Send + Sync {
    /// Lowercase ASCII name, see `registry::is_valid_tool_name`.
    fn name(&self) -> &str;

    fn description(&self) -> &str;

    /// JSON Schema (`"type": "object"`) describing the accepted arguments.
    fn parameters(&self) -> Value;

    fn approval_level(&self) -> ApprovalLevel;

    /// What the call would act on, for the approval prompt. It must be derived
    /// from the arguments by the same rules `execute` uses.
    fn target(&self, _arguments: &Value) -> Result<String, ToolError> {
        Ok(self.name().to_owned())
    }

    /// The arguments as they should be shown and run. The request to the
    /// model escapes some text; a tool that writes files takes that back so a
    /// file's own content is not changed.
    fn restore(&self, arguments: &Value) -> Value {
        arguments.clone()
    }

    /// Where calls to this tool are recorded. There is no default: a tool
    /// must say so itself when it keeps no record, which only fakes should.
    fn audit_log(&self) -> Option<&AuditLog>;

    /// Everything a call would write or send, one item a line, for the
    /// approval question only and never for the audit log. It may quote file
    /// content. It must be complete: it is shown, never cut. It is asked for
    /// right before the question; an error stops the call without asking.
    fn approval_details(&self, _arguments: &Value) -> Result<Option<String>, Rejection> {
        Ok(None)
    }

    fn execute<'a>(&'a self, arguments: &'a Value) -> ToolFuture<'a>;
}
