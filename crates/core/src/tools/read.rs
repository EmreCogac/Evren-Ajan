//! `list_files` and `read_file`: reading needs no approval.

use std::{fs::File, io::Read};

use evren_masking::cut::Borders;
use evren_policy::{approval::ApprovalLevel, audit::AuditLog};
use serde_json::{Value, json};

use super::{FileContext, REFUSED_TARGET, count_argument, text_argument};
use crate::{
    message::ToolOutput,
    output::{OutputLimits, limit_output},
    paths::{EntryKind, Existence, FileAccess, ResolvedPath},
    text::{DecodedText, TextError},
    tool::{Tool, ToolError, ToolFuture},
};

/// Largest file that is loaded at all.
pub(crate) const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
const LIMITS: OutputLimits = OutputLimits {
    max_lines: 1000,
    max_bytes: 40_000,
};

const TOO_LARGE: &str = "Dosya 5 MB sınırından büyük olduğu için açılmadı.";
const NOT_TEXT: &str = "Bu dosya düz metin değil (örneğin resim, PDF ya da Office belgesi). \
                        Şu an yalnızca metin dosyaları okunabiliyor.";
const BAD_ENCODING: &str = "Dosyanın metin kodlaması desteklenmiyor.";
const NOT_A_FOLDER: &str = "Bu yol bir klasör değil; dosyayı okumak için read_file kullanılmalı.";
const PAST_END: &str = "İstenen satır dosyanın sonundan sonra.";

impl FileContext {
    pub(crate) fn existing(&self, input: &str) -> Result<ResolvedPath, ToolError> {
        Ok(self.workspace.resolve(input, Existence::MustExist)?)
    }
}

/// Reads a whole file, refusing one that is larger than the limit.
pub(crate) fn read_limited(file: File) -> Result<Vec<u8>, ToolError> {
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ToolError::ExecutionFailed)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ToolError::Refused(TOO_LARGE));
    }
    Ok(bytes)
}

pub(crate) fn decode(bytes: &[u8]) -> Result<DecodedText<'_>, ToolError> {
    DecodedText::decode(bytes).map_err(|error| {
        ToolError::Refused(match error {
            TextError::UnsupportedEncoding => BAD_ENCODING,
            TextError::BinaryData | TextError::UnrepresentableEdit => NOT_TEXT,
        })
    })
}

impl FileContext {
    /// The path shown while a read runs. A refused one still reaches
    /// `execute`, which explains the refusal.
    fn shown(&self, arguments: &Value) -> String {
        let input = arguments.get("path").and_then(Value::as_str).unwrap_or(".");
        self.workspace
            .resolve(input, Existence::MustExist)
            .map_or_else(
                |_| REFUSED_TARGET.to_owned(),
                |target| target.relative().to_owned(),
            )
    }
}

/// Lists one folder of the workspace.
pub struct ListFiles(pub FileContext);

impl ListFiles {
    fn run(&self, arguments: &Value) -> Result<ToolOutput, ToolError> {
        let input = match arguments.get("path") {
            None | Some(Value::Null) => ".",
            Some(_) => text_argument(arguments, "path")?,
        };
        let target = self.0.existing(input)?;
        if !target.is_dir() {
            return Err(ToolError::Refused(NOT_A_FOLDER));
        }
        let mut entries = self.0.workspace.open_dir(&target)?.entries()?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        if entries.is_empty() {
            return Ok(ToolOutput::new("Klasör boş."));
        }
        let listing: String = entries
            .iter()
            .map(|entry| match entry.kind {
                EntryKind::Directory => format!("{}/\n", entry.name),
                EntryKind::File => format!("{}\n", entry.name),
            })
            .collect();
        let limited = limit_output(&listing, LIMITS);
        let mut text = limited.text;
        if limited.truncated {
            text.push_str("\n[Liste uzun olduğu için kısaltıldı.]");
        }
        Ok(ToolOutput::new(text))
    }
}

impl Tool for ListFiles {
    fn name(&self) -> &str {
        "list_files"
    }

    fn description(&self) -> &str {
        "Çalışma klasöründeki bir klasörün içeriğini listeler. Klasör adları / ile biter."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Çalışma klasörüne göre klasör yolu. Boş bırakılırsa en üst klasör."
                }
            },
            "additionalProperties": false
        })
    }

    fn approval_level(&self) -> ApprovalLevel {
        ApprovalLevel::Read
    }

    fn target(&self, arguments: &Value) -> Result<String, ToolError> {
        Ok(self.0.shown(arguments))
    }

    fn audit_log(&self) -> Option<&AuditLog> {
        Some(&self.0.audit)
    }

    fn execute<'a>(&'a self, arguments: &'a Value) -> ToolFuture<'a> {
        Box::pin(async move { self.run(arguments) })
    }
}

/// Reads a text file, or a range of its lines.
pub struct ReadFile(pub FileContext);

impl ReadFile {
    fn run(&self, arguments: &Value) -> Result<ToolOutput, ToolError> {
        let input = text_argument(arguments, "path")?;
        let first = count_argument(arguments, "offset")?.unwrap_or(1);
        let count = count_argument(arguments, "limit")?.unwrap_or(LIMITS.max_lines);

        let target = self.0.existing(input)?;
        let file = self.0.workspace.open_file(&target, FileAccess::Read)?;
        let bytes = read_limited(file)?;
        let decoded = decode(&bytes)?;
        let text = decoded.text();

        let total = text.split_inclusive('\n').count();
        if first > total.max(1) {
            return Err(ToolError::Refused(PAST_END));
        }
        let length = |lines: usize, from: usize| -> usize {
            let lines = text[from..].split_inclusive('\n').take(lines);
            lines.map(str::len).sum()
        };
        let mut first = first;
        let mut begin = length(first - 1, 0);
        let mut end = begin + length(count.min(LIMITS.max_lines), begin);
        // The model chooses the window: a value wrapped over its edge would be
        // shown in halves, so the other lines of it come along.
        let borders = Borders::new(text);
        while !borders.allows(begin) {
            begin = text[..begin - 1].rfind('\n').map_or(0, |at| at + 1);
            first -= 1;
        }
        while !borders.allows(end) {
            end += length(1, end);
        }
        let limited = limit_output(&text[begin..end], LIMITS);
        let shown = limited.text.split_inclusive('\n').count();
        let last = (first + shown).saturating_sub(1);

        let mut output = limited.text;
        if limited.truncated || last < total {
            output.push_str(&format!(
                "\n[Dosyanın tamamı gösterilmedi: {total} satırın {first}-{last} arası.]"
            ));
        }
        Ok(ToolOutput::new(output))
    }
}

impl Tool for ReadFile {
    fn name(&self) -> &str {
        "read_file"
    }

    fn description(&self) -> &str {
        "Çalışma klasöründeki bir metin dosyasını okur. Uzun dosyalar parça parça okunur."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Çalışma klasörüne göre dosya yolu." },
                "offset": { "type": "integer", "description": "Okunacak ilk satır, 1'den başlar." },
                "limit": { "type": "integer", "description": "En fazla kaç satır okunacağı." }
            },
            "required": ["path"],
            "additionalProperties": false
        })
    }

    fn approval_level(&self) -> ApprovalLevel {
        ApprovalLevel::Read
    }

    fn target(&self, arguments: &Value) -> Result<String, ToolError> {
        Ok(self.0.shown(arguments))
    }

    fn audit_log(&self) -> Option<&AuditLog> {
        Some(&self.0.audit)
    }

    fn execute<'a>(&'a self, arguments: &'a Value) -> ToolFuture<'a> {
        Box::pin(async move { self.run(arguments) })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use evren_policy::approval::{ApprovalRequest, ApprovalUnavailable, Approver, UserDecision};

    use crate::registry::ToolRegistry;

    use super::super::testing::Sandbox;
    use super::*;
    use crate::paths::PathError;

    fn read(sandbox: &Sandbox, arguments: Value) -> Result<String, ToolError> {
        ReadFile(sandbox.context.clone())
            .run(&arguments)
            .map(|output| output.content().to_owned())
    }

    fn list(sandbox: &Sandbox, arguments: Value) -> Result<String, ToolError> {
        ListFiles(sandbox.context.clone())
            .run(&arguments)
            .map(|output| output.content().to_owned())
    }

    #[test]
    fn lists_folders_and_files_in_order() {
        let sandbox = Sandbox::new();
        sandbox.write("b.txt", b"x");
        sandbox.write("a/ic.txt", b"x");
        assert_eq!(list(&sandbox, json!({})).unwrap(), "a/\nb.txt\n");
        assert_eq!(list(&sandbox, json!({"path": "a"})).unwrap(), "ic.txt\n");
        assert_eq!(
            list(&sandbox, json!({"path": "b.txt"})),
            Err(ToolError::Refused(NOT_A_FOLDER))
        );
    }

    #[test]
    fn reads_text_and_line_ranges() {
        let sandbox = Sandbox::new();
        sandbox.write("a.txt", "bir\niki\nüç\n".as_bytes());
        assert_eq!(
            read(&sandbox, json!({"path": "a.txt"})).unwrap(),
            "bir\niki\nüç\n"
        );
        let part = read(&sandbox, json!({"path": "a.txt", "offset": 2, "limit": 1})).unwrap();
        assert!(
            part.starts_with("iki\n") && part.contains("3 satırın 2-2"),
            "{part}"
        );
        assert_eq!(
            read(&sandbox, json!({"path": "a.txt", "offset": 9})),
            Err(ToolError::Refused(PAST_END))
        );
    }

    #[test]
    fn refuses_binary_and_oversized_files_in_plain_turkish() {
        let sandbox = Sandbox::new();
        sandbox.write("resim.bin", &[0, 1, 2, 3, 0]);
        sandbox.write("dev.txt", &vec![b'a'; MAX_FILE_BYTES as usize + 1]);
        assert_eq!(
            read(&sandbox, json!({"path": "resim.bin"})),
            Err(ToolError::Refused(NOT_TEXT))
        );
        assert_eq!(
            read(&sandbox, json!({"path": "dev.txt"})),
            Err(ToolError::Refused(TOO_LARGE))
        );
    }

    async fn call(sandbox: &Sandbox, name: &str, arguments: Value) -> Result<(), ToolError> {
        let mut registry = ToolRegistry::new();
        registry
            .register(Box::new(ReadFile(sandbox.context.clone())))
            .unwrap();
        registry
            .register(Box::new(ListFiles(sandbox.context.clone())))
            .unwrap();
        let target = registry.get(name).unwrap().target(&arguments).unwrap();
        registry
            .execute(name, &arguments, &target, &NoQuestions, Duration::ZERO)
            .await
            .map(drop)
    }

    struct NoQuestions;

    impl Approver for NoQuestions {
        async fn request_approval(
            &self,
            _request: ApprovalRequest<'_>,
        ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
            Err(ApprovalUnavailable)
        }
    }

    #[tokio::test]
    async fn refuses_paths_outside_the_workspace_and_logs_the_attempt_without_them() {
        let sandbox = Sandbox::new();
        assert_eq!(
            call(&sandbox, "read_file", json!({"path": "../gizli-yol.txt"})).await,
            Err(ToolError::Path(PathError::ParentTraversal))
        );
        let log = sandbox.audit_text();
        assert!(log.contains(REFUSED_TARGET) && log.contains("\"refused\""));
        assert!(!log.contains("gizli-yol"));
    }

    #[tokio::test]
    async fn every_call_is_logged_with_its_target_but_no_content() {
        let sandbox = Sandbox::new();
        sandbox.write("rapor.txt", b"cok-gizli-icerik");
        call(&sandbox, "read_file", json!({"path": "rapor.txt"}))
            .await
            .unwrap();
        call(&sandbox, "list_files", json!({})).await.unwrap();
        let log = sandbox.audit_text();
        assert_eq!(log.lines().count(), 4);
        assert!(log.contains("read_file") && log.contains("rapor.txt"));
        assert!(log.contains("list_files") && log.contains("\"done\""));
        assert!(!log.contains("cok-gizli-icerik"));
    }

    #[test]
    fn both_tools_only_need_read_approval() {
        let sandbox = Sandbox::new();
        let read = ReadFile(sandbox.context.clone());
        let list = ListFiles(sandbox.context.clone());
        assert_eq!(read.approval_level(), ApprovalLevel::Read);
        assert_eq!(list.approval_level(), ApprovalLevel::Read);
    }

    #[test]
    fn rejects_arguments_of_the_wrong_shape() {
        let sandbox = Sandbox::new();
        for arguments in [
            json!({}),
            json!({"path": 1}),
            json!({"path": "a", "limit": 0}),
        ] {
            assert_eq!(read(&sandbox, arguments), Err(ToolError::InvalidArguments));
        }
    }
}

#[cfg(test)]
mod cut_tests {
    use serde_json::json;

    use super::*;
    use crate::tools::testing::Sandbox;

    #[test]
    fn a_number_wrapped_over_two_lines_is_not_split_by_the_line_window() {
        let sandbox = Sandbox::new();
        // Made up.
        sandbox.write(
            "a.txt",
            b"ilk satir\nIBAN TR33 0006 1005 1978\n6457 8413 26 son\nbitti\n",
        );
        let reader = ReadFile(sandbox.context.clone());
        for (offset, limit) in [(3, 1), (2, 1), (3, 2)] {
            let shown = reader
                .run(&json!({"path": "a.txt", "offset": offset, "limit": limit}))
                .unwrap();
            let shown = shown.content();
            assert!(shown.contains("TR33 0006"), "{offset},{limit}: {shown}");
            assert!(shown.contains("8413 26"), "{offset},{limit}: {shown}");
        }
    }
}
