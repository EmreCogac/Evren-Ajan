//! `write_file` and `edit_file`. Both need the user's approval, and both write
//! through [`Snapshots`] so every change can be undone.

use std::sync::{Arc, Mutex, PoisonError};

use evren_policy::{
    approval::ApprovalLevel,
    audit::{AuditLog, Outcome},
};
use serde_json::{Value, json};

use super::{
    AUDIT_FAILED, FileContext, plain_text,
    read::{decode, read_limited},
    text_argument,
};
use crate::{
    message::ToolOutput,
    paths::{Existence, FileAccess, ResolvedPath},
    snapshot::{SnapshotError, Snapshots},
    text::{TextError, has_disallowed_controls},
    tool::{Rejection, Tool, ToolError, ToolFuture},
    tools::memory::quoted,
};

/// How the approval details of a write that creates a file begin.
pub const NEW_FILE: &str = "Yeni dosya oluşturulacak";

const NOT_FOUND_TEXT: &str = "Değiştirilecek metin dosyada bulunamadı. Dosyayı yeniden okuyup \
                              metni birebir ver.";
const AMBIGUOUS_TEXT: &str = "Değiştirilecek metin dosyada birden fazla yerde geçiyor. \
                              Çevresindeki satırları da ekleyerek tek yeri belirt.";
const CONTROL_CHARACTERS: &str =
    "Yeni metinde görünmeyen denetim karakterleri olduğu için dosya yazılmadı.";
const UNENCODABLE: &str = "Yeni metin dosyanın karakter kodlamasıyla kaydedilemiyor.";
const CHANGED_WHILE_ASKING: &str =
    "Onay beklenirken dosyanın durumu değiştiği için yazılmadı. İşlemi yeniden dene.";

impl From<SnapshotError> for ToolError {
    fn from(error: SnapshotError) -> Self {
        match error {
            SnapshotError::Path(error) => Self::Path(error),
            SnapshotError::TooLarge => {
                Self::Refused("Dosya 5 MB sınırından büyük olduğu için değiştirilmedi.")
            }
            SnapshotError::ChangedSince => Self::Refused(
                "Dosya sonradan değiştirildiği için geri alınmadı. Yeni değişiklikler korunuyor; bu adım geri alma listesinden çıkarıldı.",
            ),
        }
    }
}

/// The workspace and its undo history, shared by the writing tools.
#[derive(Clone)]
pub struct WriteContext {
    files: FileContext,
    snapshots: Arc<Mutex<Snapshots>>,
    asked: Arc<Mutex<Option<Asked>>>,
}

/// The file an approval question described.
struct Asked {
    path: String,
    /// What it held then, `None` when it did not exist.
    old: Option<Vec<u8>>,
}

impl WriteContext {
    pub fn new(files: FileContext) -> Self {
        let snapshots = Arc::new(Mutex::new(Snapshots::new(files.workspace().clone())));
        Self {
            files,
            snapshots,
            asked: Arc::default(),
        }
    }

    /// Takes back the newest change. Returns the path, or `None` when there is
    /// nothing to undo.
    pub fn undo(&self) -> Result<Option<String>, ToolError> {
        let mut snapshots = self.lock();
        let Some(path) = snapshots.newest().map(str::to_owned) else {
            return Ok(None);
        };
        let log = &self.files.audit;
        log.record("undo", &path, Outcome::Requested)
            .map_err(|_| ToolError::Refused(AUDIT_FAILED))?;
        let result = snapshots.undo();
        let outcome = if result.is_ok() {
            Outcome::Done
        } else {
            Outcome::Failed
        };
        let _ = log.record("undo", &path, outcome);
        Ok(result?)
    }

    pub(crate) fn workspace(&self) -> &crate::paths::Workspace {
        self.files.workspace()
    }

    pub(crate) fn audit_log(&self) -> &AuditLog {
        &self.files.audit
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, Snapshots> {
        self.snapshots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn resolve(&self, input: &str) -> Result<ResolvedPath, ToolError> {
        Ok(self.files.workspace().resolve(input, Existence::MayBeNew)?)
    }

    fn current(&self, target: &ResolvedPath) -> Result<Vec<u8>, ToolError> {
        read_limited(self.files.workspace().open_file(target, FileAccess::Read)?)
    }

    fn target_of(&self, arguments: &Value) -> Result<String, ToolError> {
        let target = self.resolve(text_argument(arguments, "path")?)?;
        Ok(target.relative().to_owned())
    }

    /// The path of the change that [`Self::undo`] would take back.
    pub fn newest(&self) -> Option<String> {
        self.lock().newest().map(str::to_owned)
    }

    /// Says how big the file is and will be, for the approval question, and
    /// remembers what it holds: the write that follows is refused if the file
    /// is no longer as described. A call that cannot be worked out is not
    /// offered for approval at all.
    fn describe(&self, planned: Result<Planned, ToolError>) -> Result<String, ToolError> {
        let planned = planned?;
        let new = planned.bytes.len();
        let size = match &planned.old {
            Some(old) => format!(
                "Var olan dosyanın üzerine yazılacak: {} bayt → {new} bayt.",
                old.len()
            ),
            None => format!("{NEW_FILE}: {new} bayt."),
        };
        *self.asked() = Some(Asked {
            path: planned.target.relative().to_owned(),
            old: planned.old,
        });
        Ok(size)
    }

    fn asked(&self) -> std::sync::MutexGuard<'_, Option<Asked>> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn planned_write(&self, arguments: &Value) -> Result<Planned, ToolError> {
        let input = text_argument(arguments, "path")?;
        let content = text_argument(arguments, "content")?;
        let extension = plain_text::extension(input)?;
        plain_text::check(extension, None, content)?;
        let target = self.resolve(input)?;

        // An existing file keeps its encoding and line endings. A file that is
        // not text is never overwritten with text.
        let (old, bytes) = if target.exists() {
            let old = self.current(&target)?;
            let bytes = decode(&old)?
                .encode(content)
                .map_err(|error| ToolError::Refused(refusal(error)))?;
            (Some(old), bytes)
        } else if has_disallowed_controls(content) {
            return Err(ToolError::Refused(CONTROL_CHARACTERS));
        } else {
            (None, content.as_bytes().to_vec())
        };
        Ok(Planned { target, old, bytes })
    }

    fn planned_edit(&self, arguments: &Value) -> Result<Planned, ToolError> {
        let input = text_argument(arguments, "path")?;
        let old_text = text_argument(arguments, "old_text")?;
        let new_text = text_argument(arguments, "new_text")?;
        if old_text.is_empty() {
            return Err(ToolError::InvalidArguments);
        }
        let extension = plain_text::extension(input)?;
        let target = self.resolve(input)?;
        let bytes = self.current(&target)?;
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
        plain_text::check(extension, Some(&text), &edited)?;

        let encoded = decoded
            .encode(&edited)
            .map_err(|error| ToolError::Refused(refusal(error)))?;
        drop(decoded);
        Ok(Planned {
            target,
            old: Some(bytes),
            bytes: encoded,
        })
    }

    /// Puts back the `<think>` tags that the request to the model escaped, in
    /// the arguments `names`, when the file itself holds the raw tag and not
    /// the escaped form.
    fn restore_tags(&self, arguments: &Value, names: &[&str]) -> Value {
        let mut restored = arguments.clone();
        let Some(text) = text_argument(arguments, "path")
            .and_then(|input| self.resolve(input))
            .and_then(|target| self.current(&target))
            .ok()
            .and_then(|bytes| Some(decode(&bytes).ok()?.text().to_owned()))
        else {
            return restored;
        };
        for (raw, escaped) in [("<think>", "&lt;think&gt;"), ("</think>", "<\\/think>")] {
            if !text.contains(raw) || text.contains(escaped) {
                continue;
            }
            for name in names {
                if let Some(Value::String(value)) = restored.get_mut(*name) {
                    *value = value.replace(escaped, raw);
                }
            }
        }
        restored
    }

    fn save(&self, planned: &Planned) -> Result<(), ToolError> {
        if let Some(asked) = self.asked().take()
            && asked.path == planned.target.relative()
            && asked.old != planned.old
        {
            return Err(ToolError::Refused(CHANGED_WHILE_ASKING));
        }
        Ok(self
            .lock()
            .write(planned.target.relative(), &planned.bytes)?)
    }
}

/// A change worked out but not yet written.
struct Planned {
    target: ResolvedPath,
    old: Option<Vec<u8>>,
    bytes: Vec<u8>,
}

fn refusal(error: TextError) -> &'static str {
    match error {
        TextError::BinaryData => CONTROL_CHARACTERS,
        TextError::UnsupportedEncoding | TextError::UnrepresentableEdit => UNENCODABLE,
    }
}

/// Creates a file, or replaces its whole content.
pub struct WriteFile(pub WriteContext);

impl WriteFile {
    fn run(&self, arguments: &Value) -> Result<ToolOutput, ToolError> {
        self.0.save(&self.0.planned_write(arguments)?)?;
        Ok(ToolOutput::new("Dosya kaydedildi."))
    }
}

impl Tool for WriteFile {
    fn name(&self) -> &str {
        "write_file"
    }

    fn description(&self) -> &str {
        "Çalışma klasöründe yeni bir metin dosyası oluşturur ya da var olanın tüm içeriğini \
         değiştirir. Küçük değişiklikler için edit_file kullanılmalı. Yalnızca txt, md, csv, \
         tsv, json, xml, yaml, yml, toml, ini ve log yazılabilir; CSV/TSV hücrelerine formül \
         yazılamaz."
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

    fn approval_details(&self, arguments: &Value) -> Result<Option<String>, Rejection> {
        let size = self.0.describe(self.0.planned_write(arguments))?;
        Ok(Some(format!(
            "{size}\n--- Yazılacak içerik ---{}",
            quoted(text_argument(arguments, "content")?)
        )))
    }

    fn restore(&self, arguments: &Value) -> Value {
        self.0.restore_tags(arguments, &["content"])
    }

    fn audit_log(&self) -> Option<&AuditLog> {
        Some(&self.0.files.audit)
    }

    fn execute<'a>(&'a self, arguments: &'a Value) -> ToolFuture<'a> {
        Box::pin(async move { self.run(arguments) })
    }
}

/// Replaces one exact piece of text in a file.
pub struct EditFile(pub WriteContext);

impl EditFile {
    fn run(&self, arguments: &Value) -> Result<ToolOutput, ToolError> {
        self.0.save(&self.0.planned_edit(arguments)?)?;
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

    fn approval_details(&self, arguments: &Value) -> Result<Option<String>, Rejection> {
        let size = self.0.describe(self.0.planned_edit(arguments))?;
        Ok(Some(format!(
            "{size}\n--- Eski ---{}\n--- Yeni ---{}",
            quoted(text_argument(arguments, "old_text")?),
            quoted(text_argument(arguments, "new_text")?)
        )))
    }

    fn restore(&self, arguments: &Value) -> Value {
        self.0.restore_tags(arguments, &["old_text", "new_text"])
    }

    fn audit_log(&self) -> Option<&AuditLog> {
        Some(&self.0.files.audit)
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
        sandbox.write("a.txt", &[0, 1, 2]);
        let context = WriteContext::new(sandbox.context.clone());
        let result = WriteFile(context).run(&json!({"path": "a.txt", "content": "x"}));
        assert!(matches!(result, Err(ToolError::Refused(_))));
        assert_eq!(fs::read(sandbox.path("a.txt")).unwrap(), [0, 1, 2]);
    }

    #[tokio::test]
    async fn what_would_run_when_opened_is_refused_before_the_question() {
        struct NotAsked;
        impl Approver for NotAsked {
            async fn request_approval(
                &self,
                request: ApprovalRequest<'_>,
            ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
                panic!("asked about {}", request.target);
            }
        }
        let sandbox = Sandbox::new();
        sandbox.write("a.bat", b"eski");
        sandbox.write("a.csv", b"x;=1\r\n");
        let context = WriteContext::new(sandbox.context.clone());
        let registry = registry(&context);
        for (tool, arguments) in [
            ("write_file", json!({"path": "b.hta", "content": "x"})),
            ("write_file", json!({"path": "b", "content": "x"})),
            ("write_file", json!({"path": "b.csv", "content": "a;=1"})),
            (
                "edit_file",
                json!({"path": "a.bat", "old_text": "eski", "new_text": "yeni"}),
            ),
            (
                "edit_file",
                json!({"path": "a.csv", "old_text": "x", "new_text": "@y"}),
            ),
        ] {
            let target = arguments["path"].as_str().unwrap();
            let result = registry
                .execute(tool, &arguments, target, &NotAsked, Duration::from_secs(5))
                .await;
            assert!(matches!(result, Err(ToolError::Refused(_))), "{arguments}");
        }
        assert!(!sandbox.path("b.csv").exists());
        // The formula that was there stays out of the way.
        EditFile(context)
            .run(&json!({"path": "a.csv", "old_text": "x", "new_text": "-5"}))
            .unwrap();
        assert_eq!(fs::read(sandbox.path("a.csv")).unwrap(), b"-5;=1\r\n");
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

    #[test]
    fn a_files_own_think_tags_are_written_back_unchanged() {
        let sandbox = Sandbox::new();
        sandbox.write("a.txt", b"<think>x</think>\n");
        let context = WriteContext::new(sandbox.context.clone());
        // What the model was shown, sent back.
        let seen = "&lt;think&gt;x<\\/think>";

        let tool = WriteFile(context.clone());
        let arguments = tool.restore(&json!({"path": "a.txt", "content": format!("{seen}\ny\n")}));
        tool.run(&arguments).unwrap();
        assert_eq!(
            fs::read(sandbox.path("a.txt")).unwrap(),
            b"<think>x</think>\ny\n"
        );

        let tool = EditFile(context.clone());
        let arguments =
            tool.restore(&json!({"path": "a.txt", "old_text": seen, "new_text": "<\\/think>"}));
        tool.run(&arguments).unwrap();
        assert_eq!(fs::read(sandbox.path("a.txt")).unwrap(), b"</think>\ny\n");

        // A file that really holds the escaped form keeps it.
        sandbox.write("b.txt", b"&lt;think&gt; <think>");
        let arguments = json!({"path": "b.txt", "content": "&lt;think&gt;"});
        assert_eq!(WriteFile(context).restore(&arguments), arguments);
    }

    #[test]
    fn a_file_that_changed_while_the_user_read_is_not_overwritten() {
        let sandbox = Sandbox::new();
        let context = WriteContext::new(sandbox.context.clone());
        let arguments = json!({"path": "a.txt", "content": "ajan"});
        let tool = WriteFile(context.clone());
        let changed = Err(ToolError::Refused(CHANGED_WHILE_ASKING));

        // Offered as a new file, but one appears.
        let asked = |tool: &WriteFile| tool.approval_details(&arguments);
        let details = asked(&tool).unwrap().unwrap();
        assert!(
            details.starts_with("Yeni dosya oluşturulacak: 4 bayt.")
                && details.ends_with("\n│ ajan"),
            "{details}"
        );
        sandbox.write("a.txt", b"kullanici");
        assert_eq!(tool.run(&arguments), changed);

        // Offered as a replacement of other content.
        let details = asked(&tool).unwrap().unwrap();
        assert!(
            details.contains("üzerine yazılacak: 9 bayt → 4 bayt"),
            "{details}"
        );
        sandbox.write("a.txt", b"yine degisti");
        assert_eq!(tool.run(&arguments), changed);

        // A file that is not text is not even offered.
        sandbox.write("a.txt", &[0]);
        assert!(asked(&tool).is_err());
        sandbox.write("a.txt", b"metin");

        asked(&tool).unwrap();
        tool.run(&arguments).unwrap();
        assert_eq!(fs::read(sandbox.path("a.txt")).unwrap(), b"ajan");
    }

    #[test]
    fn control_characters_are_refused_in_new_files_too() {
        let sandbox = Sandbox::new();
        let context = WriteContext::new(sandbox.context.clone());
        let result = WriteFile(context).run(&json!({"path": "n.txt", "content": "a\u{1b}[2J"}));
        assert_eq!(result, Err(ToolError::Refused(CONTROL_CHARACTERS)));
        assert!(!sandbox.path("n.txt").exists());
    }

    #[tokio::test]
    async fn every_outcome_is_on_record_and_nothing_runs_without_a_log_entry() {
        let sandbox = Sandbox::new();
        let context = WriteContext::new(sandbox.context.clone());
        let registry = registry(&context);
        let run = |decision, path: &'static str| {
            let registry = &registry;
            async move {
                let arguments = json!({"path": path, "content": "x"});
                registry
                    .execute(
                        "write_file",
                        &arguments,
                        path,
                        &Answer(decision),
                        Duration::from_secs(5),
                    )
                    .await
            }
        };
        let _ = run(UserDecision::Denied, "a.txt").await;
        registry.record_refused("write_file");
        registry.record_refused("secret-name");
        let log = sandbox.audit_text();
        let lines: Vec<&str> = log.lines().collect();
        assert_eq!(lines.len(), 4, "{log}");
        assert!(lines[0].contains("\"requested\""));
        assert!(lines[1].contains("\"denied\""));
        assert!(lines[2].contains("write_file") && lines[2].contains("\"refused\""));
        assert!(lines[3].contains("\"unknown\"") && !log.contains("secret-name"));
    }

    #[tokio::test]
    async fn an_action_that_cannot_be_recorded_does_not_run() {
        let sandbox = Sandbox::new();
        sandbox.write("a.txt", b"eski");
        sandbox.write("log", b"");
        let audit = AuditLog::unwritable(&sandbox.path("log")).unwrap();
        let workspace = sandbox.context.workspace().clone();
        let context = WriteContext::new(FileContext::new(workspace, Arc::new(audit)));
        let result = registry(&context)
            .execute(
                "write_file",
                &json!({"path": "a.txt", "content": "yeni"}),
                "a.txt",
                &Answer(UserDecision::Approved),
                Duration::from_secs(5),
            )
            .await;
        assert_eq!(result, Err(ToolError::Refused(AUDIT_FAILED)));
        assert_eq!(fs::read(sandbox.path("a.txt")).unwrap(), b"eski");
    }

    #[tokio::test]
    async fn a_stopped_question_is_recorded_as_unanswered() {
        struct Never;
        impl Approver for Never {
            async fn request_approval(
                &self,
                _request: ApprovalRequest<'_>,
            ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
                std::future::pending().await
            }
        }
        let sandbox = Sandbox::new();
        let context = WriteContext::new(sandbox.context.clone());
        let registry = registry(&context);
        let arguments = json!({"path": "a.txt", "content": "x"});
        let call = registry.execute(
            "write_file",
            &arguments,
            "a.txt",
            &Never,
            Duration::from_secs(60),
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(20), call)
                .await
                .is_err()
        );
        assert!(sandbox.audit_text().contains("\"unanswered\""));
        assert!(!sandbox.path("a.txt").exists());
    }
}
