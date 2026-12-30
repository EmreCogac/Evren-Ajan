//! The client of the built-in office server, and the only MCP client there is.
//!
//! The server runs inside this program and is reached through function calls
//! carrying MCP messages. No other server can be added: [`builtin_tools`]
//! takes no address, command or configuration.
//!
//! Every server tool becomes an ordinary [`Tool`], so approval, the audit log
//! and output limits apply as for built-in tools. Nothing the server says
//! decides how much it may do: levels come from [`LEVELS`], and each call gets
//! access to the one file the user was shown, writable only if its level is.

use std::{
    io::Read,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use evren_mcp_office::{
    limits::{self, RunError},
    server::{Failure, OfficeFiles, Server},
};
use evren_policy::{approval::ApprovalLevel, audit::AuditLog};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::oneshot;

use crate::{
    message::ToolOutput,
    parser::Parser,
    paths::{FileAccess, PathError},
    registry::MAX_TARGET_CHARS,
    tool::{Rejection, Tool, ToolError, ToolFuture},
    tools::write::WriteContext,
};

/// The approval level of every office tool. A tool not listed here is refused.
pub(crate) const LEVELS: &[(&str, ApprovalLevel)] = &[
    ("table_read", ApprovalLevel::Read),
    ("table_write_cells", ApprovalLevel::Write),
    ("table_add_column", ApprovalLevel::Write),
    ("table_format", ApprovalLevel::Write),
    ("table_add_sheet", ApprovalLevel::Write),
    ("table_rename_sheet", ApprovalLevel::Write),
    ("table_delete_sheet", ApprovalLevel::Delete),
    ("table_create", ApprovalLevel::Write),
    ("word_read", ApprovalLevel::Read),
    ("word_create", ApprovalLevel::Write),
    ("word_edit", ApprovalLevel::Write),
    ("pdf_read", ApprovalLevel::Read),
];

/// Longer than the parsers' own limits, so that their message gets through.
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(90);
/// The caller waits for a summary, so it has a short limit.
const SUMMARY_TIMEOUT: Duration = Duration::from_secs(2);
/// A summary that parses the document first; a slow computer needs seconds for a
/// long one.
pub(crate) const DOCUMENT_SUMMARY_TIMEOUT: Duration = Duration::from_secs(15);
/// Tools whose approval summary must read the document it would change. Their
/// summary goes through the document parsers; the others do not.
const SUMMARY_READS_FILE: &[&str] = &["word_edit"];
const MAX_REPLY_BYTES: usize = 1024 * 1024;
/// Longer than any sensible letter or class list, still possible to page
/// through.
const MAX_SUMMARY_CHARS: usize = 100_000;

const BROKEN: &str = "Ofis aracı beklenmedik biçimde durdu ve işlemi tamamlayamadı.";
const BAD_REPLY: &str = "Ofis aracından anlaşılır bir yanıt alınamadı.";
const TOO_LARGE_REPLY: &str =
    "Ofis aracının yanıtı çok büyük olduğu için alınmadı. Daha küçük bir bölüm iste.";
const TOO_SLOW: &str = "Ofis işlemi çok uzun sürdüğü için durduruldu.";
const BUSY: &str = "Önceki ofis işlemleri hâlâ sürüyor. Biraz bekle ya da programı yeniden başlat.";
const LONG_PATH: &str = "Dosya yolu onayda tam gösterilemeyecek kadar uzun olduğu için işlem \
                         yapılmadı.";
const LONG_SUMMARY: &str = "Değişiklik onayda tam gösterilemeyecek kadar büyük. Daha küçük \
                            parçalara bölerek yap.";
const CHANGED_THEN_FAILED: &str = "Ofis aracı dosyayı değiştirdikten sonra hata verdi. Dosyayı \
                                   kontrol et; değişikliği /geri ile geri alabilirsin.";

const CHANGED_WHILE_ASKING: &str = "Onay beklenirken dosya değiştiği için yazılmadı. Dosyayı \
                                    yeniden okuyup işlemi tekrar dene.";
const OTHER_FILE: &str = "Bu işlem yalnızca onayda gösterilen dosyayla çalışabilir.";
const READ_ONLY: &str = "Okuma işlemi dosyayı değiştiremez.";
const ONE_WRITE: &str = "Bir işlem dosyayı yalnızca bir kez yazabilir.";
const STOPPED: &str = "İşlem durdurulduğu için dosya değiştirilmedi.";
const TOO_BIG_FILE: &str = "Dosya çok büyük olduğu için açılmadı.";
const HAS_MACROS: &str = "Dosyada makro olduğu için üzerine yazılmadı. Makrosuz bir kopyayla \
                          devam edebilirsin.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum McpError {
    #[error("Ofis araçları başlatılamadı.")]
    Handshake,
    #[error("Onay seviyesi tanımlanmamış bir ofis aracı olduğu için ofis araçları açılmadı.")]
    UnlistedTool,
}

/// Carries one message to the server and returns its reply.
pub(crate) type Transport = dyn Fn(&[u8], &mut dyn OfficeFiles) -> Option<Vec<u8>> + Send + Sync;

/// The office tools of this program, ready to register. They share the undo
/// history of `writes`.
pub fn builtin_tools(writes: WriteContext) -> Result<Vec<Box<dyn Tool>>, McpError> {
    // The handshake has few slots: sessions that start together take turns.
    static STARTING: Mutex<()> = Mutex::new(());
    let _turn = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    connect(
        office_transport(Parser::system()),
        writes,
        LEVELS,
        CALL_TIMEOUT,
    )
}

/// Messages that work on a file go to the parser child. The rest (handshake,
/// listing, summaries made from the arguments alone) reads no file and is
/// answered here.
pub(crate) fn office_transport(parser: Parser) -> Arc<Transport> {
    let server = Server::builtin();
    Arc::new(move |message, files| {
        if works_on_a_file(message) {
            parser.tool(message, files)
        } else {
            server.handle(message, &mut NoFiles)
        }
    })
}

fn works_on_a_file(message: &[u8]) -> bool {
    let Ok(message) = serde_json::from_slice::<Value>(message) else {
        return false;
    };
    match message["method"].as_str() {
        Some("tools/call") => true,
        Some("evren/summary") => message["params"]["name"]
            .as_str()
            .is_some_and(|name| SUMMARY_READS_FILE.contains(&name)),
        _ => false,
    }
}

pub(crate) fn connect(
    transport: Arc<Transport>,
    writes: WriteContext,
    levels: &[(&str, ApprovalLevel)],
    timeout: Duration,
) -> Result<Vec<Box<dyn Tool>>, McpError> {
    let link = Link { transport, timeout };
    // The fixed listing of the built-in server reads no file, so it takes none
    // of the few slots that parsers share: a busy program can still start.
    let ask = |method: &str, params: Value| {
        link.ask_light(method, params)
            .map_err(|_| McpError::Handshake)
    };
    ask(
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "evren-ajan", "version": env!("CARGO_PKG_VERSION") },
        }),
    )?;
    let listed = ask("tools/list", json!({}))?;
    let listed = listed["tools"].as_array().ok_or(McpError::Handshake)?;

    let mut tools: Vec<Box<dyn Tool>> = Vec::new();
    for definition in listed {
        let text = |key: &str| definition[key].as_str().ok_or(McpError::Handshake);
        let name = text("name")?.to_owned();
        let level = levels
            .iter()
            .find(|(listed, _)| *listed == name)
            .map(|(_, level)| *level)
            .ok_or(McpError::UnlistedTool)?;
        tools.push(Box::new(OfficeProxy {
            description: text("description")?.to_owned(),
            parameters: definition["inputSchema"].clone(),
            name,
            level,
            link: link.clone(),
            writes: writes.clone(),
            asked: Mutex::default(),
        }));
    }
    Ok(tools)
}

#[derive(Clone)]
struct Link {
    transport: Arc<Transport>,
    timeout: Duration,
}

impl Link {
    /// Sends one request that may read files, and returns its `result`.
    fn ask(
        &self,
        method: &str,
        params: Value,
        files: Box<dyn OfficeFiles + Send>,
    ) -> Result<Value, &'static str> {
        self.exchange(method, params, files, false)
    }

    /// Sends one request that reads no file: the handshake and the approval
    /// summaries of tools not listed in `SUMMARY_READS_FILE`. It gets no file
    /// access and runs in its own slots, so it never waits for the document
    /// parsers.
    fn ask_light(&self, method: &str, params: Value) -> Result<Value, &'static str> {
        self.exchange(method, params, Box::new(NoFiles), true)
    }

    /// Blocks for at most the timeout; a panic or a hang in the server ends here.
    fn exchange(
        &self,
        method: &str,
        params: Value,
        mut files: Box<dyn OfficeFiles + Send>,
        light: bool,
    ) -> Result<Value, &'static str> {
        let request = request(method, params);
        let transport = Arc::clone(&self.transport);
        let work = move || transport(&request, files.as_mut());
        let run = if light {
            limits::run_light(self.timeout, work)
        } else {
            limits::run_bounded(self.timeout, work)
        };
        let reply = run
            .map_err(|error| match error {
                RunError::TimedOut => TOO_SLOW,
                RunError::Busy => BUSY,
                _ => BROKEN,
            })?
            .ok_or(BAD_REPLY)?;
        result_of(&reply)
    }
}

fn request(method: &str, params: Value) -> Vec<u8> {
    json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
        .to_string()
        .into_bytes()
}

fn result_of(reply: &[u8]) -> Result<Value, &'static str> {
    if reply.len() > MAX_REPLY_BYTES {
        return Err(TOO_LARGE_REPLY);
    }
    let mut reply: Value = serde_json::from_slice(reply).map_err(|_| BAD_REPLY)?;
    if reply["jsonrpc"] != "2.0" || reply["id"] != 1 {
        return Err(BAD_REPLY);
    }
    match reply.get_mut("result") {
        Some(result) if result.is_object() => Ok(result.take()),
        _ => Err(BAD_REPLY),
    }
}

/// The text of a tool result and whether it reports a failure.
fn tool_text(result: &Value) -> Result<(String, bool), &'static str> {
    let is_error = result["isError"].as_bool().ok_or(BAD_REPLY)?;
    let parts = result["content"].as_array().ok_or(BAD_REPLY)?;
    let mut text = String::new();
    for part in parts {
        text.push_str(part["text"].as_str().ok_or(BAD_REPLY)?);
    }
    Ok((text, is_error))
}

/// Gives an approval summary the document the user is asked about, and no
/// other file. It can read that one file and never write.
struct SummaryFiles {
    writes: WriteContext,
    /// Workspace-relative path the user was shown.
    target: String,
    /// What the file held when the user was asked: the same bytes as the question.
    content: Option<Vec<u8>>,
}

impl OfficeFiles for SummaryFiles {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, Failure> {
        let resolved = self
            .writes
            .resolve(path)
            .map_err(|error| Failure(error.to_string()))?;
        if resolved.relative() != self.target {
            return Err(OTHER_FILE.into());
        }
        self.content
            .clone()
            .ok_or_else(|| Failure(PathError::NotFound.to_string()))
    }

    fn write(&mut self, _path: &str, _content: &[u8]) -> Result<(), Failure> {
        Err(READ_ONLY.into())
    }
}

struct NoFiles;

impl OfficeFiles for NoFiles {
    fn read(&mut self, _path: &str) -> Result<Vec<u8>, Failure> {
        Err(OTHER_FILE.into())
    }

    fn write(&mut self, _path: &str, _content: &[u8]) -> Result<(), Failure> {
        Err(OTHER_FILE.into())
    }
}

#[derive(Default)]
struct CallState {
    /// Nobody waits for the call any more; it must not change anything.
    stopped: bool,
    written: bool,
}

fn lock(state: &Mutex<CallState>) -> MutexGuard<'_, CallState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The workspace as one call sees it.
struct CallFiles {
    writes: WriteContext,
    /// Workspace-relative path the user was shown.
    target: String,
    level: ApprovalLevel,
    state: Arc<Mutex<CallState>>,
    /// What the file held when the user was asked (`Some(None)`: nothing).
    asked: Option<Option<Vec<u8>>>,
}

impl CallFiles {
    fn check(&self, path: &str) -> Result<(), Failure> {
        let resolved = self
            .writes
            .resolve(path)
            .map_err(|error| Failure(error.to_string()))?;
        if resolved.relative() == self.target {
            Ok(())
        } else {
            Err(OTHER_FILE.into())
        }
    }

    /// The content of the target, or `None` when there is no such file.
    fn current(&self, limit: u64) -> Result<Option<Vec<u8>>, Failure> {
        let failure = |error: PathError| Failure(error.to_string());
        let workspace = self.writes.workspace();
        let target = self
            .writes
            .resolve(&self.target)
            .map_err(|error| Failure(error.to_string()))?;
        if !target.exists() {
            return Ok(None);
        }
        let file = workspace
            .open_file(&target, FileAccess::Read)
            .map_err(failure)?;
        let mut content = Vec::new();
        file.take(limit + 1)
            .read_to_end(&mut content)
            .map_err(|error| failure(PathError::Io(error.kind())))?;
        if content.len() as u64 > limit {
            return Err(TOO_BIG_FILE.into());
        }
        Ok(Some(content))
    }
}

impl OfficeFiles for CallFiles {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, Failure> {
        self.check(path)?;
        self.current(limits::Limits::default().max_file_bytes)?
            .ok_or_else(|| Failure(PathError::NotFound.to_string()))
    }

    fn write(&mut self, path: &str, content: &[u8]) -> Result<(), Failure> {
        if !matches!(self.level, ApprovalLevel::Write | ApprovalLevel::Delete) {
            return Err(READ_ONLY.into());
        }
        self.check(path)?;
        // A file that is not a plain office document is never replaced.
        let old = self.current(limits::Limits::default().max_file_bytes)?;
        if self.asked.as_ref().is_some_and(|asked| *asked != old) {
            return Err(CHANGED_WHILE_ASKING.into());
        }
        if let Some(old) = old {
            let info = limits::inspect(&old).map_err(|error| Failure(error.to_string()))?;
            if info.has_macros {
                return Err(HAS_MACROS.into());
            }
        }
        // Held during the write, so that a call cannot be given up halfway.
        let mut state = lock(&self.state);
        if state.stopped {
            return Err(STOPPED.into());
        }
        if state.written {
            return Err(ONE_WRITE.into());
        }
        let result = self.writes.lock().write(&self.target, content);
        state.written = result.is_ok();
        result.map_err(|error| Failure(ToolError::from(error).to_string()))
    }
}

/// Stops the call's writing when the caller goes away, also by cancellation.
struct StopOnDrop(Arc<Mutex<CallState>>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        lock(&self.0).stopped = true;
    }
}

struct OfficeProxy {
    name: String,
    description: String,
    parameters: Value,
    level: ApprovalLevel,
    link: Link,
    writes: WriteContext,
    /// Set by the approval question, used up by the call it was asked for.
    asked: Mutex<Option<(String, Option<Vec<u8>>)>>,
}

fn path_argument(arguments: &Value) -> Result<&str, ToolError> {
    arguments
        .get("path")
        .and_then(Value::as_str)
        .ok_or(ToolError::InvalidArguments)
}

impl OfficeProxy {
    async fn run(&self, arguments: &Value) -> Result<ToolOutput, ToolError> {
        let input = path_argument(arguments)?;
        let target = self.writes.resolve(input)?;
        let state = Arc::new(Mutex::new(CallState::default()));
        let guard = StopOnDrop(Arc::clone(&state));
        let asked = self
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .filter(|(path, _)| path == target.relative())
            .map(|(_, content)| content);
        let files = CallFiles {
            writes: self.writes.clone(),
            target: target.relative().to_owned(),
            level: self.level,
            state: Arc::clone(&state),
            asked,
        };

        let link = self.link.clone();
        let params = json!({ "name": self.name, "arguments": arguments });
        let (sender, receiver) = oneshot::channel();
        // Parsing is slow and blocking, so it stays off the async runtime.
        thread::Builder::new()
            .spawn(move || {
                let _ = sender.send(link.ask("tools/call", params, Box::new(files)));
            })
            .map_err(|_| ToolError::Failed(BROKEN))?;
        let outcome = receiver.await.unwrap_or(Err(BROKEN));
        drop(guard);

        let written = lock(&state).written;
        match outcome.and_then(|result| tool_text(&result)) {
            Ok((text, false)) => Ok(ToolOutput::new(text)),
            _ if written => Err(ToolError::Failed(CHANGED_THEN_FAILED)),
            // The server's own words, so that the model can correct the call.
            Ok((text, true)) => Ok(ToolOutput::failure(format!("Hata: {text}"))),
            Err(message) => Err(ToolError::Failed(message)),
        }
    }
}

impl Tool for OfficeProxy {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters(&self) -> Value {
        self.parameters.clone()
    }

    fn approval_level(&self) -> ApprovalLevel {
        self.level
    }

    fn target(&self, arguments: &Value) -> Result<String, ToolError> {
        let resolved = self.writes.resolve(path_argument(arguments)?)?;
        Ok(resolved.relative().to_owned())
    }

    /// A change that cannot be described in full is not offered for approval.
    fn approval_details(&self, arguments: &Value) -> Result<Option<String>, Rejection> {
        if self.level == ApprovalLevel::Read {
            return Ok(None);
        }
        let target = self.target(arguments)?;
        if target.chars().count() > MAX_TARGET_CHARS {
            return Err(ToolError::Refused(LONG_PATH).into());
        }
        // Remembered, so that a file that changes while the user reads is not
        // overwritten.
        let files = CallFiles {
            writes: self.writes.clone(),
            target: target.clone(),
            level: ApprovalLevel::Read,
            state: Arc::default(),
            asked: None,
        };
        let content = files
            .current(limits::Limits::default().max_file_bytes)
            .map_err(|error| Rejection::Explain(error.0))?;
        let reads_file = SUMMARY_READS_FILE.contains(&self.name.as_str());
        let limit = if reads_file {
            DOCUMENT_SUMMARY_TIMEOUT
        } else {
            SUMMARY_TIMEOUT
        };
        let link = Link {
            timeout: self.link.timeout.min(limit),
            ..self.link.clone()
        };
        let params = json!({
            "name": self.name,
            "arguments": arguments,
            "exists": content.is_some(),
        });
        let answer = if reads_file {
            let reader = SummaryFiles {
                writes: self.writes.clone(),
                target: target.clone(),
                content: content.clone(),
            };
            link.ask("evren/summary", params, Box::new(reader))
        } else {
            link.ask_light("evren/summary", params)
        };
        let (summary, is_error) = answer
            .and_then(|result| tool_text(&result))
            .map_err(ToolError::Failed)?;
        if is_error {
            return Err(Rejection::Explain(summary));
        }
        if summary.trim().is_empty() {
            return Err(ToolError::InvalidArguments.into());
        }
        if summary.chars().count() > MAX_SUMMARY_CHARS {
            return Err(ToolError::Refused(LONG_SUMMARY).into());
        }
        *self.asked.lock().unwrap_or_else(PoisonError::into_inner) = Some((target, content));
        Ok(Some(summary))
    }

    fn audit_log(&self) -> Option<&AuditLog> {
        Some(self.writes.audit_log())
    }

    fn execute<'a>(&'a self, arguments: &'a Value) -> ToolFuture<'a> {
        Box::pin(self.run(arguments))
    }
}

#[cfg(test)]
mod office_tests;
#[cfg(test)]
pub(crate) mod tests;
