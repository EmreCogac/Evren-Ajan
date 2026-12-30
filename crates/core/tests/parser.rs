//! The path the real program takes: this test program, started again by
//! `helper_main`'s rules, parses the documents. Also prints what that costs.

use std::{env, fs, process, time::Instant};

use evren_core::{
    mcp::builtin_tools,
    paths::Workspace,
    registry::ToolRegistry,
    tools::{FileContext, write::WriteContext},
};
use evren_mcp_office::{
    create::{self, Format, Sheet, Value as Cell},
    server::{Failure, OfficeFiles, Server},
};
use evren_policy::{
    approval::{ApprovalRequest, ApprovalUnavailable, Approver, UserDecision},
    audit::AuditLog,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

const SMALL: &[u8] = include_bytes!("../../mcp-office/tests/fixtures/sinif-listesi.xlsx");

struct Yes;

impl Approver for Yes {
    async fn request_approval(
        &self,
        _: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        Ok(Some(UserDecision::Approved))
    }
}

struct One(Vec<u8>);

impl OfficeFiles for One {
    fn read(&mut self, _: &str) -> Result<Vec<u8>, Failure> {
        Ok(self.0.clone())
    }

    fn write(&mut self, _: &str, _: &[u8]) -> Result<(), Failure> {
        Err("yok".into())
    }
}

fn large() -> Vec<u8> {
    let rows = (0..2_400)
        .map(|row| {
            (0..8)
                .map(|column| Cell::Number(f64::from(row * 8 + column)))
                .collect()
        })
        .collect();
    let sheet = Sheet {
        name: "Büyük".to_owned(),
        header: (0..8).map(|n| Cell::Text(format!("S{n}"))).collect(),
        rows,
        formats: Vec::new(),
        widths: Vec::new(),
        landscape: false,
    };
    create::create(Format::Xlsx, &[sheet]).unwrap()
}

async fn read(registry: &ToolRegistry, path: &str) -> String {
    let arguments = json!({ "path": path });
    let target = registry
        .get("table_read")
        .unwrap()
        .target(&arguments)
        .unwrap();
    registry
        .execute(
            "table_read",
            &arguments,
            &target,
            &Yes,
            Duration::from_secs(5),
        )
        .await
        .map_or_else(
            |error| error.to_string(),
            |output| output.content().to_owned(),
        )
}

/// The same request answered in this process, as before.
fn in_process(content: &[u8]) -> Value {
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "table_read", "arguments": { "path": "a.xlsx" } } });
    let reply = Server::builtin()
        .handle(message.to_string().as_bytes(), &mut One(content.to_vec()))
        .unwrap();
    serde_json::from_slice(&reply).unwrap()
}

fn main() {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    if arguments
        .first()
        .is_some_and(|first| first == evren_core::parser::HELPER_ARGUMENT)
    {
        process::exit(evren_core::helper_main(arguments.into_iter()).unwrap_or(9));
    }

    let base = env::temp_dir().join(format!("evren-parser-test-{}", process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("ws")).unwrap();
    let base = fs::canonicalize(&base).unwrap();
    let base = std::path::PathBuf::from(base.to_string_lossy().trim_start_matches(r"\\?\"));
    fs::write(base.join("ws/a.xlsx"), SMALL).unwrap();
    let large = large();
    fs::write(base.join("ws/b.xlsx"), &large).unwrap();

    let audit = Arc::new(AuditLog::open(&base.join("audit.jsonl")).unwrap());
    let workspace = Workspace::open(base.join("ws")).unwrap();
    let writes = WriteContext::new(FileContext::new(workspace, audit));
    let mut registry = ToolRegistry::new();
    for tool in builtin_tools(writes).unwrap() {
        registry.register(tool).unwrap();
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();

    // Before `helper_main` this program may not be started as a child.
    let said = runtime.block_on(read(&registry, "a.xlsx"));
    assert!(said.contains("yardımcı süreç başlatılamadı"), "{said}");
    assert_eq!(evren_core::helper_main(std::iter::empty()), None);

    for (path, content) in [("a.xlsx", SMALL), ("b.xlsx", large.as_slice())] {
        let started = Instant::now();
        let before = in_process(content);
        let own = started.elapsed();
        let started = Instant::now();
        let said = runtime.block_on(read(&registry, path));
        let child = started.elapsed();
        assert_eq!(
            Some(said.as_str()),
            before["result"]["content"][0]["text"].as_str()
        );
        println!(
            "{path} ({} KB): in process {own:?}, in the child {child:?}",
            content.len() / 1024
        );
    }
    let _ = fs::remove_dir_all(&base);
    println!("parser: ok");
}
