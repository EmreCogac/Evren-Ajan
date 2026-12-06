//! The interface every agent tool implements.

use std::{future::Future, pin::Pin};

use evren_policy::approval::{ApprovalDenied, ApprovalLevel};
use serde_json::Value;
use thiserror::Error;

use crate::message::ToolOutput;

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
    /// Raised by the registry, never by a tool.
    #[error(transparent)]
    NotApproved(#[from] ApprovalDenied),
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

    fn execute<'a>(&'a self, arguments: &'a Value) -> ToolFuture<'a>;
}
