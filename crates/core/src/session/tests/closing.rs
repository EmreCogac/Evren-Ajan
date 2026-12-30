//! The example job of phase 2, from the class list on disk to the undo, through
//! the real session and tools against a scripted model.

use evren_mcp_office::{
    create::{self, Format, Sheet, Value as Cell},
    excel::read::{ReadRequest, read_range},
};
use evren_policy::approval::ApprovalLevel;
use wiremock::Request;

use super::*;

/// Made up; only the check digits are right.
const NUMBER_AS_TEXT: &str = "12345678950";
const IBAN: &str = "TR770000000000000000000042";

/// Level and tool of each question, and the file as it was at that moment.
type Asked = Arc<Mutex<Vec<(ApprovalLevel, String, Vec<u8>)>>>;

/// Says yes and keeps what was asked.
struct Yes {
    file: PathBuf,
    asked: Asked,
}

impl Approver for Yes {
    async fn request_approval(
        &self,
        request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        self.asked.lock().unwrap().push((
            request.level,
            request.tool.to_owned(),
            fs::read(&self.file).unwrap(),
        ));
        Ok(Some(UserDecision::Approved))
    }
}

fn answer(delta: Value, finish: &str) -> ResponseTemplate {
    let chunk = json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]});
    let end = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]});
    ResponseTemplate::new(200).set_body_raw(
        format!("data: {chunk}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
        "text/event-stream",
    )
}

fn calls(tool: &str, arguments: Value) -> ResponseTemplate {
    let call = json!({"index": 0, "id": format!("call-{tool}"), "type": "function",
        "function": {"name": tool, "arguments": arguments.to_string()}});
    answer(json!({ "tool_calls": [call] }), "tool_calls")
}

/// The averages of columns E and F of the table the tool showed the model.
fn averages(shown: &str) -> Vec<f64> {
    shown
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('\t').collect();
            let row: u32 = cells.first()?.parse().ok()?;
            let grade = |i: usize| cells.get(i)?.replace(',', ".").parse::<f64>().ok();
            if row < 2 {
                return None;
            }
            Some((grade(5)? + grade(6)?) / 2.0)
        })
        .collect()
}

/// Reads the list, then writes the averages of what it read, then answers.
fn model(request: &Request) -> ResponseTemplate {
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    let results: Vec<&str> = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str())
        .collect();
    match results[..] {
        [] => calls("table_read", json!({"path": "liste.xlsx"})),
        [shown] => calls(
            "table_add_column",
            json!({"path": "liste.xlsx", "sheet": "9-A", "header_row": 1,
                   "header": "Ortalama", "values": averages(shown)}),
        ),
        _ => answer(json!({"content": "Ortalamaları yazdım."}), "stop"),
    }
}

fn class_list() -> Vec<u8> {
    let text = |value: &str| Cell::Text(value.to_owned());
    let row = |number: f64, name: &str, identity: Cell, iban: Cell, a: f64, b: f64| {
        vec![
            Cell::Number(number),
            text(name),
            identity,
            iban,
            Cell::Number(a),
            Cell::Number(b),
        ]
    };
    let sheet = Sheet {
        name: "9-A".to_owned(),
        header: [
            "Sıra",
            "Öğrenci",
            "TC Kimlik No",
            "IBAN",
            "1. Sınav",
            "2. Sınav",
        ]
        .map(text)
        .to_vec(),
        rows: vec![
            row(
                1.0,
                "Deneme Bir",
                text(NUMBER_AS_TEXT),
                text(IBAN),
                80.0,
                91.0,
            ),
            // Class lists often hold the number as a number.
            row(
                2.0,
                "Deneme İki",
                Cell::Number(10_000_000_146.0),
                Cell::Empty,
                60.0,
                70.0,
            ),
        ],
        widths: Vec::new(),
        formats: Vec::new(),
        landscape: false,
    };
    create::create(Format::Xlsx, &[sheet]).unwrap()
}

#[tokio::test]
async fn the_phase_2_example_job_keeps_personal_data_on_this_computer() {
    let _guard = crate::mcp::tests::ONE_AT_A_TIME.lock().await;
    let folders = Folders::new();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(model)
        .mount(&server)
        .await;
    let file = folders.0.join("ws").join("liste.xlsx");
    let original = class_list();
    fs::write(&file, &original).unwrap();

    let asked = Asked::default();
    let config = folders.config(&server, PolicyConfig::for_tests(None, false));
    let mut session = AgentSession::start(SessionConfig {
        approver: Yes {
            file: file.clone(),
            asked: Arc::clone(&asked),
        },
        policy: config.policy,
        settings: config.settings,
        data_dir: config.data_dir,
        folder: config.folder,
        client: config.client,
        model: config.model,
        keys: config.keys,
        hidden: config.hidden,
    })
    .await
    .unwrap();
    session
        .run(
            "Bu Excel'deki öğrencilerin ortalamasını hesapla, yeni sütuna yaz.",
            &mut |_: AgentEvent<'_>| {},
        )
        .await
        .unwrap();

    // Only the change was asked about, before anything was written.
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, ApprovalLevel::Write);
        assert_eq!(asked[0].1, "table_add_column");
        assert!(asked[0].2 == original);
    }

    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3);
    for body in &sent {
        for secret in [NUMBER_AS_TEXT, TCKN, IBAN] {
            assert!(!body.contains(secret), "{secret} left the computer: {body}");
        }
    }
    // The model did see the rows, with placeholders in their place.
    assert!(sent[1].contains("Deneme Bir") && sent[1].contains("TCKN_2"));
    assert!(sent[1].contains("IBAN_1"), "{}", sent[1]);

    let written = fs::read(&file).unwrap();
    let request = ReadRequest {
        sheet: Some("9-A".to_owned()),
        range: None,
        formulas: false,
    };
    let table = read_range(&written, &request).unwrap();
    for line in [
        "Ortalama".to_owned(),
        format!("2\t1\tDeneme Bir\t{NUMBER_AS_TEXT}\t{IBAN}\t80\t91\t85,5"),
        format!("3\t2\tDeneme İki\t{TCKN}\t\t60\t70\t65"),
    ] {
        assert!(table.contains(&line), "{line}: {table}");
    }

    assert_eq!(session.undo().unwrap().as_deref(), Some("liste.xlsx"));
    assert!(fs::read(&file).unwrap() == original);
}
