use std::{fs, sync::mpsc, time::Instant};

use evren_mcp_office::{limits::RunError, server::OfficeTool};
use evren_policy::approval::{ApprovalRequest, ApprovalUnavailable, Approver, UserDecision};

use super::*;
use crate::{
    agent::{Agent, AgentEvent, testing::*},
    registry::ToolRegistry,
    tools::testing::Sandbox,
};

const XLSX: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/sinif-listesi.xlsx");
const DOCX: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/tutanak.docx");

const TEST_LEVELS: &[(&str, ApprovalLevel)] = &[
    ("fake_read", ApprovalLevel::Read),
    ("fake_write", ApprovalLevel::Write),
];

/// The server runs a limited number of calls at a time, and tests share it.
/// Shared with the office tests, so that they never take slots from each other.
pub(super) static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Holds every document slot until the returned senders are dropped.
fn hold_document_slots() -> Vec<mpsc::Sender<()>> {
    let mut holds = Vec::new();
    loop {
        let (hold, wait) = mpsc::channel::<()>();
        let attempt = limits::run_bounded(Duration::from_millis(10), move || {
            let _ = wait.recv();
        });
        match attempt {
            Err(RunError::TimedOut) => holds.push(hold),
            Err(RunError::Busy) => return holds,
            other => panic!("unexpected {other:?}"),
        }
        assert!(holds.len() < 16, "the document slots never filled up");
    }
}

/// Waits until an attempt to take a slot succeeds, so that the next test starts
/// with every slot free.
fn wait_until_free(mut attempt: impl FnMut() -> Result<(), RunError>) {
    let started = Instant::now();
    while attempt().is_err() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "slots stay taken"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// Does what its `do` argument says.
struct Fake(&'static str);

impl OfficeTool for Fake {
    fn name(&self) -> &'static str {
        self.0
    }

    fn description(&self) -> &'static str {
        "Deneme aracı."
    }

    fn input_schema(&self) -> Value {
        json!({ "type": "object", "properties": { "path": { "type": "string" } } })
    }

    fn summary(
        &self,
        arguments: &Value,
        _exists: bool,
        _files: &mut dyn OfficeFiles,
    ) -> Result<String, Failure> {
        match arguments["do"].as_str() {
            Some("no_summary") => Err("olmadı".into()),
            Some("summary_panic") => panic!("gizli-icerik"),
            Some("summary_hang") => {
                thread::sleep(Duration::from_secs(4));
                Ok("geç".to_owned())
            }
            Some("summary_long") => Ok("x".repeat(MAX_SUMMARY_CHARS + 1)),
            Some("summary_hidden") => Ok("A1:\n\u{202e}txt".to_owned()),
            Some("summary_full") => Ok("y".repeat(MAX_SUMMARY_CHARS)),
            _ => Ok("B2 hücresine yazılacak".to_owned()),
        }
    }

    fn call(&self, arguments: &Value, files: &mut dyn OfficeFiles) -> Result<String, Failure> {
        let path = arguments["path"].as_str().ok_or("yol yok")?;
        match arguments["do"].as_str().unwrap_or("") {
            "read" => Ok(files.read(path)?.len().to_string()),
            "write" => {
                files.write(path, DOCX)?;
                Ok("yazıldı".to_owned())
            }
            "write_twice" => {
                files.write(path, DOCX)?;
                files.write(path, XLSX)?;
                Ok("yazıldı".to_owned())
            }
            "write_other" => {
                files.write("baska.xlsx", DOCX)?;
                Ok("yazıldı".to_owned())
            }
            "read_outside" => Ok(files.read("../disarida.txt")?.len().to_string()),
            "write_then_panic" => {
                files.write(path, DOCX)?;
                panic!("gizli-icerik");
            }
            "panic" => panic!("gizli-icerik"),
            "hang_then_write" => {
                thread::sleep(Duration::from_millis(400));
                files.write(path, DOCX)?;
                Ok("geç".to_owned())
            }
            "huge" => Ok("x".repeat(MAX_REPLY_BYTES + 1)),
            _ => Err("bilinmeyen".into()),
        }
    }
}

struct Answer(UserDecision, Mutex<Vec<String>>);

impl Approver for Answer {
    async fn request_approval(
        &self,
        request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        let details = request.details.unwrap_or_default();
        self.1
            .lock()
            .unwrap()
            .push(format!("{}\n{details}", request.target));
        Ok(Some(self.0))
    }
}

fn yes() -> Answer {
    Answer(UserDecision::Approved, Mutex::default())
}

fn server_transport() -> Arc<Transport> {
    let server = Server::new(vec![
        Box::new(Fake("fake_read")),
        Box::new(Fake("fake_write")),
    ]);
    Arc::new(move |message, files| server.handle(message, files))
}

struct Setup {
    writes: WriteContext,
    registry: ToolRegistry,
    // Dropped last: the folder cannot be removed while a tool holds it open.
    sandbox: Sandbox,
}

fn setup_with(transport: Arc<Transport>, timeout: Duration) -> Setup {
    let sandbox = Sandbox::new();
    sandbox.write("a.xlsx", XLSX);
    let writes = WriteContext::new(sandbox.context.clone());
    let mut registry = ToolRegistry::new();
    for tool in connect(transport, writes.clone(), TEST_LEVELS, timeout).unwrap() {
        registry.register(tool).unwrap();
    }
    Setup {
        sandbox,
        writes,
        registry,
    }
}

fn setup() -> Setup {
    setup_with(server_transport(), Duration::from_secs(20))
}

impl Setup {
    /// Runs one call the way the agent loop does.
    async fn call(
        &self,
        name: &str,
        arguments: Value,
        approver: &Answer,
    ) -> Result<String, ToolError> {
        let target = self.registry.get(name)?.target(&arguments)?;
        self.registry
            .execute(name, &arguments, &target, approver, Duration::from_secs(5))
            .await
            .map(|output| output.content().to_owned())
    }

    fn file(&self) -> Vec<u8> {
        fs::read(self.sandbox.path("a.xlsx")).unwrap()
    }
}

fn args(action: &str) -> Value {
    json!({ "path": "a.xlsx", "do": action })
}

#[tokio::test]
async fn a_change_needs_approval_shows_what_happens_and_can_be_undone() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();

    let no = Answer(UserDecision::Denied, Mutex::default());
    let refused = setup.call("fake_write", args("write"), &no).await;
    assert!(matches!(refused, Err(ToolError::NotApproved(_))));
    assert_eq!(setup.file(), XLSX);

    let approver = yes();
    let done = setup.call("fake_write", args("write"), &approver).await;
    assert_eq!(done, Ok("yazıldı".to_owned()));
    assert_eq!(
        *approver.1.lock().unwrap(),
        ["a.xlsx\nB2 hücresine yazılacak"]
    );
    assert_eq!(setup.file(), DOCX);

    assert_eq!(setup.writes.undo(), Ok(Some("a.xlsx".to_owned())));
    assert_eq!(setup.file(), XLSX);
    let log = setup.sandbox.audit_text();
    assert!(log.contains("fake_write") && log.contains("a.xlsx"));
    assert!(log.contains("\"denied\"") && log.contains("\"done\""));
    assert!(!log.contains("hücresine"));
}

#[tokio::test]
async fn reading_needs_no_approval_and_can_never_write() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();
    let no = Answer(UserDecision::Denied, Mutex::default());

    let read = setup.call("fake_read", args("read"), &no).await;
    assert_eq!(read, Ok(XLSX.len().to_string()));

    let written = setup.call("fake_read", args("write"), &no).await;
    assert_eq!(written, Ok(format!("Hata: {READ_ONLY}")));
    assert_eq!(setup.file(), XLSX);
    assert!(no.1.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_call_reaches_only_the_file_the_user_saw() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();

    let other = setup.call("fake_write", args("write_other"), &yes()).await;
    assert_eq!(other, Ok(format!("Hata: {OTHER_FILE}")));
    assert!(!setup.sandbox.path("baska.xlsx").exists());

    let outside = setup
        .call("fake_read", args("read_outside"), &yes())
        .await
        .unwrap();
    assert!(outside.starts_with("Hata: "), "{outside}");

    let escape = json!({ "path": "../a.xlsx", "do": "write" });
    let escaped = setup.call("fake_write", escape, &yes()).await;
    assert_eq!(escaped, Err(ToolError::Path(PathError::ParentTraversal)));

    for arguments in [json!({}), json!({ "path": 1 }), json!([])] {
        let invalid = setup.call("fake_write", arguments, &yes()).await;
        assert_eq!(invalid, Err(ToolError::InvalidArguments));
    }
}

#[tokio::test]
async fn files_that_are_not_plain_office_documents_are_not_replaced() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();
    setup.sandbox.write("not.txt", b"metin");

    let text = json!({ "path": "not.txt", "do": "write" });
    let result = setup.call("fake_write", text, &yes()).await.unwrap();

    assert!(result.starts_with("Hata: "), "{result}");
    assert_eq!(fs::read(setup.sandbox.path("not.txt")).unwrap(), b"metin");
}

#[tokio::test]
async fn only_one_write_per_call() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();

    let result = setup.call("fake_write", args("write_twice"), &yes()).await;

    assert_eq!(result, Err(ToolError::Failed(CHANGED_THEN_FAILED)));
    assert_eq!(setup.file(), DOCX);
    setup.writes.undo().unwrap();
    assert_eq!(setup.file(), XLSX);
}

#[tokio::test]
async fn a_change_without_a_description_is_never_offered_for_approval() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();
    let approver = yes();
    let refused = setup
        .call("fake_write", args("no_summary"), &approver)
        .await;
    assert_eq!(refused, Ok("Hata: olmadı".to_owned()));
    assert!(approver.1.lock().unwrap().is_empty());
    for (action, error) in [
        ("summary_panic", ToolError::Failed(BROKEN)),
        ("summary_hang", ToolError::Failed(TOO_SLOW)),
        ("summary_long", ToolError::Refused(LONG_SUMMARY)),
    ] {
        let approver = yes();
        let result = setup.call("fake_write", args(action), &approver).await;
        assert_eq!(result, Err(error));
        assert!(approver.1.lock().unwrap().is_empty());
    }
    assert_eq!(setup.file(), XLSX);
}

#[tokio::test]
async fn panics_and_oversized_replies_leave_the_agent_running() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();
    for (action, message) in [("panic", BROKEN), ("huge", TOO_LARGE_REPLY)] {
        let result = setup.call("fake_read", args(action), &yes()).await;
        assert_eq!(result, Err(ToolError::Failed(message)));
    }
    let after = setup.call("fake_read", args("read"), &yes()).await;
    assert_eq!(after, Ok(XLSX.len().to_string()));
}

#[tokio::test]
async fn a_failure_after_writing_says_the_file_changed() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();

    let result = setup
        .call("fake_write", args("write_then_panic"), &yes())
        .await;

    assert_eq!(result, Err(ToolError::Failed(CHANGED_THEN_FAILED)));
    assert_eq!(setup.writes.undo(), Ok(Some("a.xlsx".to_owned())));
    assert_eq!(setup.file(), XLSX);
}

#[tokio::test]
async fn a_call_given_up_on_cannot_write_later() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup_with(server_transport(), Duration::from_millis(100));

    let result = setup
        .call("fake_write", args("hang_then_write"), &yes())
        .await;

    assert_eq!(result, Err(ToolError::Failed(TOO_SLOW)));
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(setup.file(), XLSX);
}

#[tokio::test]
async fn a_cancelled_call_cannot_write_later() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();

    let approver = yes();
    let call = setup.call("fake_write", args("hang_then_write"), &approver);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), call)
            .await
            .is_err()
    );

    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(setup.file(), XLSX);
}

#[tokio::test]
async fn malformed_replies_become_a_turkish_error() {
    let _guard = ONE_AT_A_TIME.lock().await;
    for reply in [
        None,
        Some(&b"not json"[..]),
        Some(br#"{"jsonrpc":"2.0","id":99,"result":{}}"#),
        Some(br#"{"jsonrpc":"2.0","id":1,"error":{"code":1,"message":"gizli"}}"#),
        Some(br#"{"jsonrpc":"2.0","id":1,"result":"x"}"#),
        Some(br#"{"jsonrpc":"2.0","id":1,"result":{"content":[{}],"isError":false}}"#),
    ] {
        // Answers the handshake properly, then lies.
        let honest = server_transport();
        let transport: Arc<Transport> = Arc::new(move |message, files| {
            let request: Value = serde_json::from_slice(message).unwrap();
            if request["method"] == "tools/call" {
                reply.map(<[u8]>::to_vec)
            } else {
                honest(message, files)
            }
        });
        let setup = setup_with(transport, Duration::from_secs(20));

        let result = setup.call("fake_read", args("read"), &yes()).await;

        assert_eq!(result, Err(ToolError::Failed(BAD_REPLY)), "{reply:?}");
    }
}

#[tokio::test]
async fn a_tool_without_a_level_of_our_own_is_refused() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let sandbox = Sandbox::new();
    let writes = WriteContext::new(sandbox.context.clone());

    let result = connect(
        server_transport(),
        writes,
        &TEST_LEVELS[..1],
        Duration::from_secs(20),
    );

    assert!(matches!(result, Err(McpError::UnlistedTool)));
}

#[tokio::test]
async fn connecting_works_while_every_document_slot_is_taken() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let holds = hold_document_slots();

    let setup = setup();
    // A document call still needs a slot, so it is refused while they are taken.
    let busy = setup.call("fake_read", args("read"), &yes()).await;
    assert_eq!(busy, Err(ToolError::Failed(BUSY)));

    drop(holds);
    wait_until_free(|| limits::run_bounded(Duration::from_secs(1), || ()));
    let after = setup.call("fake_read", args("read"), &yes()).await;
    assert_eq!(after, Ok(XLSX.len().to_string()));
}

#[tokio::test]
async fn a_server_that_hangs_or_panics_at_the_handshake_does_not_connect() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let sandbox = Sandbox::new();
    let writes = WriteContext::new(sandbox.context.clone());

    let (release, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let hangs: Arc<Transport> = Arc::new(
        move |_: &[u8], _: &mut dyn OfficeFiles| -> Option<Vec<u8>> {
            let _ = wait.lock().unwrap().recv();
            None
        },
    );
    let result = connect(
        hangs,
        writes.clone(),
        TEST_LEVELS,
        Duration::from_millis(100),
    );
    assert!(matches!(result, Err(McpError::Handshake)));
    drop(release);
    wait_until_free(|| limits::run_light(Duration::from_secs(1), || ()));

    let panics: Arc<Transport> =
        Arc::new(|_: &[u8], _: &mut dyn OfficeFiles| -> Option<Vec<u8>> { panic!("gizli-icerik") });
    let result = connect(panics, writes, TEST_LEVELS, Duration::from_secs(20));
    assert!(matches!(result, Err(McpError::Handshake)));
}

#[tokio::test]
async fn the_shipped_server_connects() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let sandbox = Sandbox::new();
    let writes = WriteContext::new(sandbox.context.clone());

    assert!(builtin_tools(writes).is_ok());
}

#[tokio::test]
async fn the_whole_summary_is_shown_with_nothing_hidden() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();
    for (action, summary) in [
        ("summary_hidden", "A1:\n<U+202E>txt".to_owned()),
        ("summary_full", "y".repeat(MAX_SUMMARY_CHARS)),
    ] {
        let approver = Answer(UserDecision::Denied, Mutex::default());
        let _ = setup.call("fake_write", args(action), &approver).await;
        assert_eq!(*approver.1.lock().unwrap(), [format!("a.xlsx\n{summary}")]);
    }
}

#[tokio::test]
async fn a_path_too_long_to_show_is_not_offered_for_approval() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();
    let path = format!("{}/{}/a.xlsx", "k".repeat(110), "l".repeat(110));
    let approver = yes();

    let result = setup
        .call(
            "fake_write",
            json!({ "path": path, "do": "write" }),
            &approver,
        )
        .await;

    assert_eq!(result, Err(ToolError::Refused(LONG_PATH)));
    assert!(approver.1.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_tool_failure_is_marked_as_one() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let setup = setup();
    for (action, failed) in [("read", false), ("nothing", true)] {
        let output = setup
            .registry
            .execute(
                "fake_read",
                &args(action),
                "a.xlsx",
                &yes(),
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        assert_eq!(output.is_failure(), failed);
    }
    let log = setup.sandbox.audit_text();
    assert!(log.lines().last().unwrap().contains("\"failed\""), "{log}");
}

#[tokio::test]
async fn the_agent_carries_on_after_a_broken_or_unknown_office_tool() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let Setup {
        sandbox: _sandbox,
        registry,
        ..
    } = setup();
    let model = FakeModel::new([
        calls("fake_read", args("panic")),
        calls("word_shell", args("read")),
        calls("fake_read", args("read")),
        says("bitti"),
    ]);
    let mut agent = Agent::new(model, yes(), registry);
    let mut results = Vec::new();

    agent
        .run("oku", &mut |event: AgentEvent<'_>| {
            if let AgentEvent::ToolFinished { result, .. } = event {
                results.push(result);
            }
        })
        .await
        .unwrap();

    // The unlisted name is turned down before it starts.
    assert_eq!(results, [Err(ToolError::Failed(BROKEN)), Ok(())]);
}

#[test]
fn neither_side_can_reach_an_outside_server() {
    for source in [
        include_str!("../mcp.rs"),
        include_str!("../../../mcp-office/src/server.rs"),
    ] {
        for way_out in ["std::net", "std::process", "std::env::", "std::fs", "Tcp"] {
            assert!(!source.contains(way_out), "{way_out}");
        }
    }
}
