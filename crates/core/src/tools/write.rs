//! `write_file` and `edit_file`. Both need the user's approval, and both write
//! through [`Snapshots`] so every change can be undone.

use std::sync::{Arc, Mutex, PoisonError};

use evren_policy::approval::ApprovalLevel;
use serde_json::{Value, json};

use super::{
    FileContext, REFUSED_TARGET,
    read::{decode, read_limited},
    text_argument,
};
use crate::{
    message::ToolOutput,
    paths::{Existence, FileAccess, ResolvedPath},
    snapshot::{SnapshotError, Snapshots},
    tool::{Tool, ToolError, ToolFuture},
};

const NOT_FOUND_TEXT: &str = "Değiştirilecek metin dosyada bulunamadı. Dosyayı yeniden okuyup \
                              metni birebir ver.";
const AMBIGUOUS_TEXT: &str = "Değiştirilecek metin dosyada birden fazla yerde geçiyor. \
                              Çevresindeki satırları da ekleyerek tek yeri belirt.";
const UNENCODABLE: &str = "Yeni metin dosyanın karakter kodlamasıyla kaydedilemiyor.";

impl From<SnapshotError> for ToolError {
    fn from(error: SnapshotError) -> Self {
        match error {
            SnapshotError::Path(error) => Self::Path(error),
            SnapshotError::TooLarge => {
                Self::Refused("Dosya 5 MB sınırından büyük olduğu için değiştirilmedi.")
            }
            SnapshotError::ChangedSince => Self::Refused(
                "Dosya sonradan değiştirildiği için geri alınmadı. Yeni değişiklikler korunuyor.",
            ),
        }
    }
}

/// The workspace and its undo history, shared by the writing tools.
#[derive(Clone)]
pub struct WriteContext {
    files: FileContext,
    snapshots: Arc<Mutex<Snapshots>>,
}

impl WriteContext {
    pub fn new(files: FileContext) -> Self {
        let snapshots = Arc::new(Mutex::new(Snapshots::new(files.workspace().clone())));
        Self { files, snapshots }
    }

    /// Takes back the newest change. Returns the path, or `None` when there is
    /// nothing to undo.
    pub fn undo(&self) -> Result<Option<String>, ToolError> {
        self.files.record("undo", "(son değişiklik)")?;
        Ok(self.lock().undo()?)
    }

    pub(crate) fn workspace(&self) -> &crate::paths::Workspace {
        self.files.workspace()
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, Snapshots> {
        self.snapshots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn resolve(&self, input: &str) -> Result<ResolvedPath, ToolError> {
        Ok(self.files.workspace().resolve(input, Existence::MayBeNew)?)
    }

    /// The target of a call, recorded before anything is touched.
    pub(crate) fn recorded(&self, tool: &str, input: &str) -> Result<ResolvedPath, ToolError> {
        match self.resolve(input) {
            Ok(target) => {
                self.files.record(tool, target.relative())?;
                Ok(target)
            }
            Err(error) => {
                self.files.record(tool, REFUSED_TARGET)?;
                Err(error)
            }
        }
    }

    fn current(&self, target: &ResolvedPath) -> Result<Vec<u8>, ToolError> {
        read_limited(self.files.workspace().open_file(target, FileAccess::Read)?)
    }

    fn target_of(&self, arguments: &Value) -> Result<String, ToolError> {
        let target = self.resolve(text_argument(arguments, "path")?)?;
        Ok(target.relative().to_owned())
    }
}

/// Creates a file, or replaces its whole content.
pub struct WriteFile(pub WriteContext);

impl WriteFile {
    fn run(&self, arguments: &Value) -> Result<ToolOutput, ToolError> {
        let input = text_argument(arguments, "path")?;
        let content = text_argument(arguments, "content")?;
        let target = self.0.recorded("write_file", input)?;

        // An existing file keeps its encoding and line endings. A file that is
        // not text is never overwritten with text.
        let bytes = if target.exists() {
            let old = self.0.current(&target)?;
            decode(&old)?
                .encode(content)
                .map_err(|_| ToolError::Refused(UNENCODABLE))?
        } else {
            content.as_bytes().to_vec()
        };
        self.0.lock().write(target.relative(), &bytes)?;
        Ok(ToolOutput::new("Dosya kaydedildi."))
    }
}

impl Tool for WriteFile {
    fn name(&self) -> &str {
        "write_file"
    }

    fn description(&self) -> &str {
        "Çalışma klasöründe yeni bir metin dosyası oluşturur ya da var olanın tüm içeriğini \
         değiştirir. Küçük değişiklikler için edit_file kullanılmalı."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Çalışma klasörüne göre dosya yolu." },
                "content": { "type": "string", "description": "Dosyanın yeni içeriği." }
            },
            "required": ["path", "content"],
            "additionalProperties": false
        })
    }

    fn approval_level(&self) -> ApprovalLevel {
        ApprovalLevel::Write
    }

    fn target(&self, arguments: &Value) -> Result<String, ToolError> {
        self.0.target_of(arguments)
    }

    fn execute<'a>(&'a self, arguments: &'a Value) -> ToolFuture<'a> {
        Box::pin(async move { self.run(arguments) })
    }
}

/// Replaces one exact piece of text in a file.
pub struct EditFile(pub WriteContext);

impl EditFile {
    fn run(&self, arguments: &Value) -> Result<ToolOutput, ToolError> {
        let input = text_argument(arguments, "path")?;
        let old_text = text_argument(arguments, "old_text")?;
        let new_text = text_argument(arguments, "new_text")?;
        if old_text.is_empty() {
            return Err(ToolError::InvalidArguments);
        }
        let target = self.0.recorded("edit_file", input)?;
        let bytes = self.0.current(&target)?;
        let decoded = decode(&bytes)?;

        // The model writes `\n`; match it against files that use `\r\n`.
        let text = decoded.text();
        let crlf = text.matches("\r\n").count() > 0
            && text.matches("\r\n").count() == text.matches('\n').count();
        let normalize = |value: &str| {
            if crlf {
                value.replace("\r\n", "\n")
            } else {
                value.to_owned()
            }
        };
        let text = normalize(text);
        let old_text = normalize(old_text);
        let mut matches = text.match_indices(old_text.as_str());
        let Some((start, _)) = matches.next() else {
            return Err(ToolError::Refused(NOT_FOUND_TEXT));
        };
        // Look again one character later so overlapping matches count too.
        let step = old_text.chars().next().map_or(1, char::len_utf8);
        if text[start + step..].contains(old_text.as_str()) {
            return Err(ToolError::Refused(AMBIGUOUS_TEXT));
        }
        let mut edited = text.clone();
        edited.replace_range(start..start + old_text.len(), &normalize(new_text));

        let encoded = decoded
            .encode(&edited)
            .map_err(|_| ToolError::Refused(UNENCODABLE))?;
        self.0.lock().write(target.relative(), &encoded)?;
        Ok(ToolOutput::new("Dosya güncellendi."))
    }
}

impl Tool for EditFile {
    fn name(&self) -> &str {
        "edit_file"
    }

    fn description(&self) -> &str {
        "Bir metin dosyasında tam olarak bir kez geçen bir parçayı yenisiyle değiştirir."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Çalışma klasörüne göre dosya yolu." },
                "old_text": { "type": "string", "description": "Değiştirilecek metin, birebir." },
                "new_text": { "type": "string", "description": "Yerine yazılacak metin." }
            },
            "required": ["path", "old_text", "new_text"],
            "additionalProperties": false
        })
    }

    fn approval_level(&self) -> ApprovalLevel {
        ApprovalLevel::Write
    }

    fn target(&self, arguments: &Value) -> Result<String, ToolError> {
        self.0.target_of(arguments)
    }

    fn execute<'a>(&'a self, arguments: &'a Value) -> ToolFuture<'a> {
        Box::pin(async move { self.run(arguments) })
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use evren_policy::approval::{
        ApprovalDenied, ApprovalRequest, ApprovalUnavailable, Approver, UserDecision,
    };

    use super::super::testing::Sandbox;
    use super::*;
    use crate::{paths::PathError, registry::ToolRegistry};

    struct Answer(UserDecision);

    impl Approver for Answer {
        async fn request_approval(
            &self,
            _request: ApprovalRequest<'_>,
        ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
            Ok(Some(self.0))
        }
    }

    fn registry(context: &WriteContext) -> ToolRegistry {
        let mut registry = ToolRegistry::new();
        registry
            .register(Box::new(WriteFile(context.clone())))
            .unwrap();
        registry
            .register(Box::new(EditFile(context.clone())))
            .unwrap();
        registry
    }

    fn edit(context: &WriteContext, old: &str, new: &str) -> Result<ToolOutput, ToolError> {
        EditFile(context.clone()).run(&json!({"path": "a.txt", "old_text": old, "new_text": new}))
    }

    #[tokio::test]
    async fn nothing_is_written_without_approval() {
        let sandbox = Sandbox::new();
        let context = WriteContext::new(sandbox.context.clone());
        let result = registry(&context)
            .execute(
                "write_file",
                &json!({"path": "a.txt", "content": "x"}),
                "a.txt",
                &Answer(UserDecision::Denied),
                Duration::from_secs(5),
            )
            .await;
        assert_eq!(
            result,
            Err(ToolError::NotApproved(ApprovalDenied::Rejected))
        );
        assert!(!sandbox.path("a.txt").exists());
    }

    #[tokio::test]
    async fn an_approved_write_can_be_undone_and_is_logged_without_content() {
        let sandbox = Sandbox::new();
        let context = WriteContext::new(sandbox.context.clone());
        registry(&context)
            .execute(
                "write_file",
                &json!({"path": "a.txt", "content": "cok-gizli"}),
                "a.txt",
                &Answer(UserDecision::Approved),
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        assert_eq!(fs::read(sandbox.path("a.txt")).unwrap(), b"cok-gizli");
        assert_eq!(context.undo(), Ok(Some("a.txt".to_owned())));
        assert!(!sandbox.path("a.txt").exists());
        let log = sandbox.audit_text();
        assert!(log.contains("write_file") && log.contains("undo"));
        assert!(!log.contains("cok-gizli"));
    }

    #[test]
    fn editing_keeps_windows_line_endings_and_encoding() {
        let sandbox = Sandbox::new();
        // "ğüş" in Windows-1254, CRLF endings.
        sandbox.write("a.txt", b"\xf0\xfc\xfe\r\niki\r\n");
        let context = WriteContext::new(sandbox.context.clone());
        edit(&context, "iki\n", "üç\nşu\n").unwrap();
        assert_eq!(
            fs::read(sandbox.path("a.txt")).unwrap(),
            b"\xf0\xfc\xfe\r\n\xfc\xe7\r\n\xfeu\r\n"
        );
    }

    #[test]
    fn editing_needs_exactly_one_match() {
        let sandbox = Sandbox::new();
        sandbox.write("a.txt", b"aaa");
        let context = WriteContext::new(sandbox.context.clone());
        assert_eq!(
            edit(&context, "yok", "x"),
            Err(ToolError::Refused(NOT_FOUND_TEXT))
        );
        // Overlapping matches are still two places.
        assert_eq!(
            edit(&context, "aa", "x"),
            Err(ToolError::Refused(AMBIGUOUS_TEXT))
        );
        assert_eq!(fs::read(sandbox.path("a.txt")).unwrap(), b"aaa");
    }

    #[test]
    fn a_binary_file_is_not_overwritten_with_text() {
        let sandbox = Sandbox::new();
        sandbox.write("a.xlsx", &[0, 1, 2]);
        let context = WriteContext::new(sandbox.context.clone());
        let result = WriteFile(context).run(&json!({"path": "a.xlsx", "content": "x"}));
        assert!(matches!(result, Err(ToolError::Refused(_))));
        assert_eq!(fs::read(sandbox.path("a.xlsx")).unwrap(), [0, 1, 2]);
    }

    #[test]
    fn paths_outside_the_workspace_are_refused_before_approval() {
        let sandbox = Sandbox::new();
        let context = WriteContext::new(sandbox.context.clone());
        let arguments = json!({"path": "../x.txt", "content": "x"});
        let tool = WriteFile(context);
        let refused = ToolError::Path(PathError::ParentTraversal);
        assert_eq!(tool.target(&arguments), Err(refused));
        assert_eq!(tool.run(&arguments), Err(refused));
    }
}
