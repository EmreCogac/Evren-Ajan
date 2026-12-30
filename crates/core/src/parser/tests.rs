//! The parent against a child that misbehaves. [`test_child`] is that child.

use std::{
    fs,
    hint::black_box,
    io::{self, Read, Write},
    process, thread,
    time::{Duration, Instant},
};

use evren_policy::approval::{ApprovalRequest, ApprovalUnavailable, Approver, UserDecision};

use super::{testing::MODE, *};
use crate::{
    mcp::{self, office_transport, tests::ONE_AT_A_TIME},
    registry::ToolRegistry,
    tools::{testing::Sandbox, write::WriteContext},
};

const XLSX: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/sinif-listesi.xlsx");
const DOCX: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/tutanak.docx");
const SCAN: &[u8] = include_bytes!("../../../mcp-office/tests/fixtures/tarama.pdf");
const CHUNK: usize = 256 * 1024 * 1024;

fn answer(answer: &ToolAnswer, body: &[u8]) {
    let mut out = io::stdout();
    out.write_all(MAGIC).unwrap();
    out.write_all(&frame(answer, body).unwrap()).unwrap();
    out.flush().unwrap();
}

fn success(written: bool) -> ToolAnswer {
    let reply = json!({ "jsonrpc": "2.0", "id": 1, "result": {
        "content": [{ "type": "text", "text": "oldu" }], "isError": false } });
    ToolAnswer {
        reply: Some(reply.to_string()),
        written,
    }
}

#[test]
fn test_child() {
    let Some(mode) = std::env::var_os(MODE) else {
        return;
    };
    let mode = mode.to_string_lossy().into_owned();
    if mode == "serve" {
        testing::serve_if_child();
    }
    let mut request = Vec::new();
    io::stdin().read_to_end(&mut request).unwrap();
    match mode.as_str() {
        "hang" => thread::sleep(Duration::from_secs(60)),
        "crash" => process::abort(),
        "flood" => loop {
            if io::stdout().write_all(&[b'x'; 65536]).is_err() {
                process::exit(1);
            }
        },
        // Reserves memory without touching it, past the limit. Answers with
        // success if nothing stopped it, which fails the test.
        "allocate" => {
            assert!(guard_child());
            let held: Vec<Vec<u8>> = (0..MEMORY_LIMIT / CHUNK + 2)
                .map(|_| Vec::with_capacity(CHUNK))
                .collect();
            black_box(&held);
            answer(&success(false), b"");
        }
        "rubbish" => io::stdout().write_all(b"merhaba").unwrap(),
        "bad_header" => {
            io::stdout().write_all(MAGIC).unwrap();
            io::stdout().write_all(&[255, 255, 255, 255, b'{']).unwrap();
        }
        "bad_document" => answer(&success(true), b"PK\x03\x04 not a document"),
        "wrong_kind" => answer(&success(true), DOCX),
        _ => {}
    }
    io::stdout().flush().unwrap();
    process::exit(0);
}

fn parser(mode: &'static str, timeout: Duration) -> Parser {
    Parser::with_command(
        Arc::new(move || testing::command_for("parser::tests::test_child", mode)),
        timeout,
        timeout,
    )
}

struct Yes;

impl Approver for Yes {
    async fn request_approval(
        &self,
        _: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        Ok(Some(UserDecision::Approved))
    }
}

/// What a call on `file` says when the child is `parser`; the file must stay.
async fn call(parser: Parser, tool: &str, file: &str, arguments: Value) -> String {
    let sandbox = Sandbox::new();
    let original = if file.ends_with(".docx") { DOCX } else { XLSX };
    sandbox.write(file, original);
    let writes = WriteContext::new(sandbox.context.clone());
    let mut registry = ToolRegistry::new();
    for tool in mcp::connect(
        office_transport(parser),
        writes,
        mcp::LEVELS,
        mcp::CALL_TIMEOUT,
    )
    .unwrap()
    {
        registry.register(tool).unwrap();
    }
    let target = registry.get(tool).unwrap().target(&arguments).unwrap();
    let said = match registry
        .execute(tool, &arguments, &target, &Yes, Duration::from_secs(5))
        .await
    {
        Ok(output) => output.content().to_owned(),
        Err(error) => error.to_string(),
    };
    assert_eq!(fs::read(sandbox.path(file)).unwrap(), original, "{said}");
    said
}

fn add_column() -> Value {
    json!({ "path": "a.xlsx", "sheet": "9-A Notları", "header_row": 2,
        "header": "Not", "values": [1, 2, 3, 4, 5] })
}

#[tokio::test]
async fn a_misbehaving_child_changes_nothing_and_gets_a_plain_message() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let long = Duration::from_secs(60);
    for (mode, message) in [
        ("crash", STOPPED),
        ("flood", STOPPED),
        ("allocate", STOPPED),
        ("rubbish", BAD_ANSWER),
        ("bad_header", BAD_ANSWER),
        ("bad_document", BAD_DOCUMENT),
        ("wrong_kind", BAD_DOCUMENT),
    ] {
        let said = call(
            parser(mode, long),
            "table_add_column",
            "a.xlsx",
            add_column(),
        )
        .await;
        assert!(said.contains(message), "{mode}: {said}");
    }
    let started = Instant::now();
    let said = call(
        parser("hang", Duration::from_secs(2)),
        "table_add_column",
        "a.xlsx",
        add_column(),
    )
    .await;
    assert!(said.contains(TOO_SLOW), "{said}");
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[tokio::test]
async fn a_summary_that_reads_the_document_is_made_in_the_child_too() {
    let _guard = ONE_AT_A_TIME.lock().await;
    let arguments = json!({ "path": "a.docx", "do": "set_paragraph", "number": 1, "text": "x" });
    let said = call(
        parser("crash", Duration::from_secs(60)),
        "word_edit",
        "a.docx",
        arguments,
    )
    .await;
    assert!(said.contains(STOPPED), "{said}");
}

#[test]
fn a_page_image_comes_from_the_child_or_not_at_all() {
    let image = parser("serve", Duration::from_secs(60))
        .page_image(SCAN, 1)
        .unwrap();
    assert!(image.starts_with(b"\x89PNG") || image.starts_with(&[0xFF, 0xD8]));
    let missing = parser("serve", Duration::from_secs(60))
        .page_image(SCAN, 9)
        .unwrap_err();
    assert!(!missing.is_empty());
    let crashed = parser("crash", Duration::from_secs(60)).page_image(SCAN, 1);
    assert_eq!(crashed, Err(STOPPED.to_owned()));
    let none = Parser::with_command(
        Arc::new(|| Ok(Command::new("evren-no-such-program"))),
        CALL_TIMEOUT,
        CALL_TIMEOUT,
    );
    assert_eq!(none.page_image(SCAN, 1), Err(NOT_STARTED.to_owned()));
}

#[test]
fn the_child_is_told_a_file_name_and_what_it_makes_is_checked() {
    let mut arguments = json!({ "path": "Gizli/Ahmet/a.docx",
        "changes": [{ "path": "Gizli/Ahmet/a.docx" }, { "path": "b.docx" }] });
    hide_folders(&mut arguments, "Gizli/Ahmet/a.docx");
    assert_eq!(
        arguments,
        json!({ "path": "a.docx", "changes": [{ "path": "a.docx" }, { "path": "b.docx" }] })
    );
    assert!(acceptable(XLSX, "a.xlsx", None));
    assert!(acceptable(XLSX, "a.ods", Some(XLSX)));
    assert!(!acceptable(XLSX, "a.docx", None));
    assert!(!acceptable(SCAN, "a.pdf", Some(SCAN)));
    assert!(!acceptable(b"yazi", "a.xlsx", None));
}
