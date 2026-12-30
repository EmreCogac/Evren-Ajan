//! Documents are parsed in a child process.
//!
//! A parser that hangs or eats memory on a hostile file must not take the
//! program with it, so every parse and every edit of a document from a file
//! runs in a second copy of this program. The child gets the bytes of one
//! file and one typed request on stdin, caps its own memory and answers on
//! stdout. It gets no key and no settings, is told a file name instead of a
//! path, and its code here opens no file and no connection.
//!
//! The parent keeps every decision: it reads the file through the workspace
//! rules, checks what comes back and writes it itself. Nothing is parsed in
//! the parent when the child fails or cannot be started.

use std::{
    ffi::OsString,
    io::{self, Read, Write},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use evren_child::runner::{self, Limits, RunError};
use evren_mcp_office::{
    limits::{self, Kind},
    pdf,
    server::{Failure, OfficeFiles, Server},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::mcp::{CALL_TIMEOUT, DOCUMENT_SUMMARY_TIMEOUT};

/// The argument that makes the program act as the parsing child.
pub const HELPER_ARGUMENT: &str = "--evren-parser-helper";

/// How long taking one page image out of a PDF may take.
const PAGE_TIMEOUT: Duration = Duration::from_secs(60);

/// Heap the child may hold. A 50 MB file that unpacks to the 200 MB the gate
/// allows still fits.
pub(crate) const MEMORY_LIMIT: usize = 1536 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 8 * 1024 * 1024;
const MAX_REQUEST_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ANSWER_BYTES: usize = 60 * 1024 * 1024;
/// Starts the answer, so that anything printed before it is skipped.
pub(crate) const MAGIC: &[u8] = b"\0evren-parser-1\0";

pub(crate) const NOT_STARTED: &str = "Dosyayı işlemek için yardımcı süreç başlatılamadı, dosyaya \
                                      dokunulmadı. Programı yeniden başlatıp dene.";
pub(crate) const TOO_SLOW: &str =
    "Dosya süresinde işlenemediği için işlem durduruldu; dosyaya dokunulmadı.";
pub(crate) const STOPPED: &str = "Dosya işlenirken yardımcı süreç durdu; dosyaya dokunulmadı. \
                                  Dosya çok büyük ya da bozuk olabilir.";
pub(crate) const BAD_ANSWER: &str =
    "Yardımcı süreçten anlaşılır bir yanıt alınamadı; dosyaya dokunulmadı.";
pub(crate) const BAD_DOCUMENT: &str =
    "Hazırlanan yeni dosya güvenlik denetiminden geçmediği için yazılmadı.";
const ONE_WRITE: &str = "Bir işlem dosyayı yalnızca bir kez yazabilir.";
const OTHER_FILE: &str = "Bu işlem yalnızca onayda gösterilen dosyayla çalışabilir.";

/// Set by [`helper_main`]. A program that does not call it would not act as
/// the child when started again, so it is never started.
static CAN_BE_HELPER: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum Request {
    /// One message for the office server. The body is the file, unless it
    /// could not be read.
    Tool {
        message: String,
        unreadable: Option<String>,
    },
    /// The body is a PDF; the answer's body is the picture of one page.
    PageImage { page: usize },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolAnswer {
    reply: Option<String>,
    /// The body is what the tool wants the file to hold.
    written: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PageAnswer {
    error: Option<String>,
}

type MakeCommand = Arc<dyn Fn() -> io::Result<Command> + Send + Sync>;

/// The parent's end of the pipe.
#[derive(Clone)]
pub(crate) struct Parser {
    command: MakeCommand,
    call_timeout: Duration,
    summary_timeout: Duration,
}

impl Parser {
    /// This program, started again as the helper.
    pub(crate) fn system() -> Self {
        Self::with_command(
            Arc::new(system_command),
            CALL_TIMEOUT,
            DOCUMENT_SUMMARY_TIMEOUT,
        )
    }

    pub(crate) fn with_command(
        command: MakeCommand,
        call_timeout: Duration,
        summary_timeout: Duration,
    ) -> Self {
        Self {
            command,
            call_timeout,
            summary_timeout,
        }
    }

    fn exchange<T: DeserializeOwned>(
        &self,
        request: &Request,
        body: &[u8],
        timeout: Duration,
    ) -> Result<(T, Vec<u8>), &'static str> {
        let command = (self.command)().map_err(|_| NOT_STARTED)?;
        let request = frame(request, body).ok_or(STOPPED)?;
        let limits = Limits {
            timeout,
            max_answer: MAX_ANSWER_BYTES,
        };
        let answer = runner::run(command, &request, limits).map_err(|error| match error {
            RunError::Start => NOT_STARTED,
            RunError::TimedOut => TOO_SLOW,
            RunError::TooLarge | RunError::Crashed => STOPPED,
        })?;
        let start = answer
            .windows(MAGIC.len())
            .position(|window| window == MAGIC)
            .ok_or(BAD_ANSWER)?;
        let (header, body) = unframe(&answer[start + MAGIC.len()..]).ok_or(BAD_ANSWER)?;
        Ok((header, body.to_vec()))
    }

    /// Answers one message of the office client that works on a file, the way
    /// [`Server::handle`] would. `files` is used here, never by the child.
    pub(crate) fn tool(&self, message: &[u8], files: &mut dyn OfficeFiles) -> Option<Vec<u8>> {
        let mut message: Value = serde_json::from_slice(message).ok()?;
        let id = message["id"].clone();
        let failed = |text: &str| Some(error_reply(&id, text));
        let timeout = if message["method"] == "evren/summary" {
            self.summary_timeout
        } else {
            self.call_timeout
        };
        let arguments = &mut message["params"]["arguments"];
        // A tool that is given no path says so itself.
        let path = arguments["path"].as_str().map(str::to_owned);
        if let Some(path) = &path {
            hide_folders(arguments, path);
        }
        let name = path.as_deref().map(file_name);
        let (body, unreadable) = match &path {
            Some(path) => match files.read(path) {
                Ok(content) => (content, None),
                Err(Failure(error)) => (Vec::new(), Some(error)),
            },
            None => (Vec::new(), None),
        };
        let existed = unreadable.is_none() && path.is_some();
        let request = Request::Tool {
            message: message.to_string(),
            unreadable,
        };
        let (answer, written) = match self.exchange::<ToolAnswer>(&request, &body, timeout) {
            Ok(answer) => answer,
            Err(text) => return failed(text),
        };
        if answer.written {
            let (Some(path), Some(name)) = (&path, name) else {
                return failed(BAD_ANSWER);
            };
            if !acceptable(&written, name, existed.then_some(body.as_slice())) {
                return failed(BAD_DOCUMENT);
            }
            if let Err(Failure(error)) = files.write(path, &written) {
                return failed(&error);
            }
        }
        answer.reply.map(String::into_bytes)
    }

    /// The picture of one page of a PDF. Blocks while the child runs.
    pub(crate) fn page_image(&self, pdf: &[u8], page: usize) -> Result<Vec<u8>, String> {
        let request = Request::PageImage { page };
        let (answer, image) = self.exchange::<PageAnswer>(&request, pdf, PAGE_TIMEOUT)?;
        match answer.error {
            None => Ok(image),
            Some(error) => Err(error.chars().take(500).collect()),
        }
    }
}

fn error_reply(id: &Value, text: &str) -> Vec<u8> {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": { "content": [{ "type": "text", "text": text }], "isError": true },
    })
    .to_string()
    .into_bytes()
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Replaces the path by the bare file name, also where a model repeated it in
/// a list of changes.
fn hide_folders(arguments: &mut Value, path: &str) {
    let name = Value::from(file_name(path));
    if let Some(changes) = arguments.get_mut("changes").and_then(Value::as_array_mut) {
        for change in changes {
            if let Some(repeated) = change.get_mut("path")
                && repeated.as_str() == Some(path)
            {
                *repeated = name.clone();
            }
        }
    }
    arguments["path"] = name;
}

/// Whether what the child made may replace the file: a plain office document of
/// the kind the file is or its name says, with nothing in it that the file did
/// not have.
fn acceptable(written: &[u8], name: &str, before: Option<&[u8]>) -> bool {
    let Ok(info) = limits::inspect(written) else {
        return false;
    };
    let before = before.and_then(|bytes| limits::inspect(bytes).ok());
    let extension = name.rsplit('.').next().unwrap_or_default();
    let named = match extension.to_ascii_lowercase().as_str() {
        "xlsx" => Some(Kind::Xlsx),
        "ods" => Some(Kind::Ods),
        "docx" => Some(Kind::Docx),
        _ => None,
    };
    info.kind != Kind::Pdf
        && !info.has_macros
        && (named == Some(info.kind) || before.is_some_and(|old| old.kind == info.kind))
        && (!info.has_external_links || before.is_some_and(|old| old.has_external_links))
}

fn frame(header: &impl Serialize, body: &[u8]) -> Option<Vec<u8>> {
    let header = serde_json::to_vec(header).ok()?;
    let length = u32::try_from(header.len()).ok()?;
    let mut out = Vec::with_capacity(4 + header.len() + body.len());
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(body);
    Some(out)
}

fn unframe<T: DeserializeOwned>(bytes: &[u8]) -> Option<(T, &[u8])> {
    let (length, rest) = bytes.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
    if length > MAX_HEADER_BYTES {
        return None;
    }
    let (header, body) = rest.split_at_checked(length)?;
    Some((serde_json::from_slice(header).ok()?, body))
}

fn system_command() -> io::Result<Command> {
    #[cfg(any(test, feature = "test-util"))]
    if let Some(command) = testing::command() {
        return command;
    }
    if !CAN_BE_HELPER.load(Ordering::Relaxed) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    runner::own_program(HELPER_ARGUMENT)
}

/// Like [`crate::helper_main`], for this kind of child only.
pub(crate) fn helper_main(mut arguments: impl Iterator<Item = OsString>) -> Option<i32> {
    CAN_BE_HELPER.store(true, Ordering::Relaxed);
    if arguments.next()? != HELPER_ARGUMENT {
        return None;
    }
    Some(serve())
}

/// What the child does before it looks at anything.
fn guard_child() -> bool {
    // The parent kills a child that hangs; this covers a parent that is gone.
    thread::spawn(|| {
        thread::sleep(CALL_TIMEOUT + Duration::from_secs(10));
        std::process::exit(3);
    });
    evren_child::limit_memory(MEMORY_LIMIT)
}

fn serve() -> i32 {
    if !guard_child() {
        return 2;
    }
    let mut input = Vec::new();
    if io::stdin()
        .take(MAX_REQUEST_BYTES)
        .read_to_end(&mut input)
        .is_err()
    {
        return 2;
    }
    let Some((request, body)) = unframe::<Request>(&input) else {
        return 2;
    };
    let answer = match request {
        Request::Tool {
            message,
            unreadable,
        } => run_tool(message, unreadable, body.to_vec()),
        Request::PageImage { page } => match pdf::page_image(body, page) {
            Ok(image) => frame(&PageAnswer { error: None }, &image.bytes),
            Err(error) => frame(
                &PageAnswer {
                    error: Some(error.to_string()),
                },
                &[],
            ),
        },
    };
    let Some(answer) = answer else {
        return 2;
    };
    let mut out = io::stdout().lock();
    let written = out.write_all(MAGIC).is_ok() && out.write_all(&answer).is_ok();
    i32::from(!(written && out.flush().is_ok()))
}

/// The one file of a request, held in memory.
struct Given {
    name: String,
    content: Result<Vec<u8>, String>,
    written: Option<Vec<u8>>,
}

impl OfficeFiles for Given {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, Failure> {
        if path != self.name {
            return Err(OTHER_FILE.into());
        }
        self.content.clone().map_err(Failure)
    }

    fn write(&mut self, path: &str, content: &[u8]) -> Result<(), Failure> {
        if path != self.name {
            return Err(OTHER_FILE.into());
        }
        if self.written.is_some() {
            return Err(ONE_WRITE.into());
        }
        self.written = Some(content.to_vec());
        Ok(())
    }
}

fn run_tool(message: String, unreadable: Option<String>, content: Vec<u8>) -> Option<Vec<u8>> {
    let value: Value = serde_json::from_str(&message).ok()?;
    let name = value["params"]["arguments"]["path"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let mut files = Given {
        name,
        content: unreadable.map_or(Ok(content), Err),
        written: None,
    };
    // On a parser thread: the main thread's stack is small.
    let (reply, written) = limits::run_bounded(CALL_TIMEOUT, move || {
        let reply = Server::builtin().handle(message.as_bytes(), &mut files);
        (reply, files.written)
    })
    .ok()?;
    let answer = ToolAnswer {
        reply: reply.and_then(|reply| String::from_utf8(reply).ok()),
        written: written.is_some(),
    };
    frame(&answer, written.as_deref().unwrap_or_default())
}

/// A test program is not the program itself: it names one of its own tests,
/// which calls [`serve_if_child`](testing::serve_if_child), as the child.
#[cfg(any(test, feature = "test-util"))]
pub mod testing {
    use std::{env, io, process::Command, sync::OnceLock};

    use evren_child::runner;

    /// Set for the child, with what it should do.
    pub(crate) const MODE: &str = "EVREN_TEST_PARSER";
    static ENTRY: OnceLock<&str> = OnceLock::new();

    /// Makes the test `name` of this test program the parsing child.
    pub fn use_test_child(name: &'static str) {
        let _ = ENTRY.set(name);
    }

    /// The child's work, when this process was started as one.
    pub fn serve_if_child() {
        if env::var_os(MODE).is_some_and(|mode| mode == "serve") {
            std::process::exit(super::serve());
        }
    }

    pub(crate) fn command_for(entry: &str, mode: &str) -> io::Result<Command> {
        let mut command = runner::own_program(entry)?;
        command
            .args(["--exact", "--quiet", "--nocapture"])
            .env(MODE, mode);
        Ok(command)
    }

    pub(super) fn command() -> Option<io::Result<Command>> {
        let own = cfg!(test).then_some("parser::tests::test_child");
        let entry = ENTRY.get().copied().or(own)?;
        Some(command_for(entry, "serve"))
    }
}

#[cfg(test)]
mod tests;
