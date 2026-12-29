//! The whole chat against a scripted model: the PLAN.md class average task, and
//! what must never leave the computer while doing it.

use std::{fs, path::Path};

use evren_client::{
    auth::ApiKey,
    keystore::{HistoryKey, KeyStoreError},
};
use evren_core::{
    history::KeyVault,
    memory::{MemoryStore, Section},
};
use evren_mcp_office::{excel, ods};
use serde_json::{Value, json};
use wiremock::{
    Mock, MockServer, Request, Respond, ResponseTemplate,
    matchers::{method, path},
};

use super::{approval::action_name, tests::*, *};
use crate::console::testing::Script;

/// The sandbox's key store, shared with a store the test opens itself.
struct SharedVault(Arc<MemoryVault>);

impl KeyVault for SharedVault {
    fn load(&self, id: &str) -> Result<Option<HistoryKey>, KeyStoreError> {
        self.0.load(id)
    }

    fn save(&self, id: &str, key: &HistoryKey) -> Result<(), KeyStoreError> {
        self.0.save(id, key)
    }

    fn delete(&self, id: &str) -> Result<(), KeyStoreError> {
        self.0.delete(id)
    }
}

const SHEET: &str = "9-A Notları";
const SURNAMES: [&str; 5] = ["Çağlar", "Şahin", "Işık", "İnci", "Öztürk"];
const PHONES: [&str; 5] = [
    "0532 000 00 01",
    "0532 000 00 02",
    "0532 000 00 03",
    "0532 000 00 04",
    "0532 000 00 05",
];

/// A made-up identity number whose check digits are right.
fn tckn(seed: u64) -> String {
    let mut digits: Vec<u64> = format!("{seed}")
        .bytes()
        .map(|b| u64::from(b - b'0'))
        .collect();
    assert_eq!(digits.len(), 9);
    let odd: u64 = digits.iter().step_by(2).sum();
    let even: u64 = digits.iter().skip(1).step_by(2).sum();
    digits.push((odd * 7 + 90 - even) % 10);
    digits.push(digits.iter().sum::<u64>() % 10);
    digits.iter().map(u64::to_string).collect()
}

fn identity_numbers() -> Vec<String> {
    (100_000_001..=100_000_005).map(tckn).collect()
}

/// The fixture class list with identity numbers and phones added.
fn class_list(extension: &str) -> Vec<u8> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mcp-office/tests/fixtures")
        .join(format!("sinif-listesi.{extension}"));
    let bytes = fs::read(fixture).unwrap();
    let columns = [
        ("TC Kimlik No", identity_numbers()),
        ("Veli Telefonu", PHONES.map(str::to_owned).to_vec()),
    ];
    columns.into_iter().fold(bytes, |bytes, (header, values)| {
        let (sheet, header) = (SHEET.to_owned(), header.to_owned());
        if extension == "xlsx" {
            let change = excel::write::Change::AddColumn {
                sheet,
                header_row: 2,
                header,
                values: values
                    .into_iter()
                    .map(excel::write::CellValue::Text)
                    .collect(),
                number_format: None,
            };
            excel::write::apply(&bytes, &[change]).unwrap().bytes
        } else {
            let change = ods::Change::AddColumn {
                sheet,
                header_row: 2,
                header,
                values: values.into_iter().map(ods::CellValue::Text).collect(),
            };
            ods::apply(&bytes, &[change]).unwrap().bytes
        }
    })
}

fn table_text(bytes: &[u8], extension: &str) -> String {
    if extension == "xlsx" {
        let request = excel::read::ReadRequest {
            sheet: Some(SHEET.to_owned()),
            range: None,
            formulas: false,
        };
        excel::read::read_range(bytes, &request).unwrap()
    } else {
        let request = ods::ReadRequest {
            sheet: Some(SHEET.to_owned()),
            range: None,
            formulas: false,
        };
        ods::read_range(bytes, &request).unwrap()
    }
}

/// Reads the list, then adds the class average as a column, then says so. Any
/// question without "ortalama" just gets an answer.
struct Model(String);

impl Respond for Model {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let messages = body["messages"].as_array().unwrap();
        let asked = messages
            .iter()
            .rposition(|message| message["role"] == "user")
            .unwrap();
        let wanted = messages[asked]["content"].to_string().contains("ortalama");
        let done = messages[asked..]
            .iter()
            .filter(|message| message["role"] == "tool")
            .count();
        let call = |name: &str, arguments: Value| {
            stream(
                json!({"tool_calls": [{"index": 0, "id": format!("c{}", messages.len()),
                    "type": "function",
                    "function": {"name": name, "arguments": arguments.to_string()}}]}),
                "tool_calls",
            )
        };
        match (wanted, done) {
            (true, 0) => call("table_read", json!({"path": self.0, "sheet": SHEET})),
            (true, 1) => call(
                "table_add_column",
                json!({"path": self.0, "sheet": SHEET, "header_row": 2,
                    "header": "Sınıf Ort.", "values": [69.5, 69.5, 69.5, 69.5, 69.5]}),
            ),
            _ => stream(json!({"content": "Tamam."}), "stop"),
        }
    }
}

async fn gateway(file: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
            {"id": "m", "capabilities": {"tools": true}}
        ]})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(Model(file.to_owned()))
        .mount(&server)
        .await;
    server
}

fn client(server: &MockServer) -> EvrenClient {
    EvrenClient::for_loopback(
        &format!("{}/v1", server.uri()),
        ApiKey::new("evren_llm_test").unwrap(),
    )
    .unwrap()
}

async fn talk_to(server: &MockServer, settings: Settings, typed: &[&str]) -> String {
    let script = Arc::new(Script::new(&[]));
    let input = Arc::new(Typed(Mutex::new(
        typed.iter().map(|&line| line.to_owned()).collect(),
    )));
    chat(Arc::clone(&script), input, client(server), settings)
        .await
        .unwrap();
    script.shown()
}

/// The bodies of the chat requests, in order.
async fn sent(server: &MockServer) -> Vec<String> {
    let requests = server.received_requests().await.unwrap();
    requests
        .iter()
        .filter(|request| request.url.path() == "/v1/chat/completions")
        .map(|request| String::from_utf8(request.body.clone()).unwrap())
        .collect()
}

fn tools_of(body: &str) -> String {
    let body: Value = serde_json::from_str(body).unwrap();
    body["tools"].to_string()
}

fn private_values() -> Vec<String> {
    let mut values = identity_numbers();
    values.extend(PHONES.map(str::to_owned));
    values.extend(SURNAMES.map(str::to_owned));
    values
}

#[tokio::test]
async fn the_class_average_stays_private_and_can_be_undone() {
    for extension in ["xlsx", "ods"] {
        let sandbox = Sandbox::new();
        let name = format!("sinif.{extension}");
        let file = sandbox.0.join("ws").join(&name);
        let original = class_list(extension);
        fs::write(&file, &original).unwrap();
        let server = gateway(&name).await;
        let ask = "sınıf ortalaması için yeni sütun ekle";

        let hide: Vec<String> = SURNAMES.iter().map(|n| format!("/gizle {n}")).collect();
        let mut typed: Vec<&str> = hide.iter().map(String::as_str).collect();
        typed.extend([ask, "", "e", "/kaydet", "/çık"]);
        let shown = talk_to(&server, sandbox.settings(), &typed).await;
        let changed = fs::read(&file).unwrap();
        assert_ne!(changed, original, "{shown}");
        let table = table_text(&changed, extension);
        assert!(
            table.contains("Sınıf Ort.") && table.contains("69,5"),
            "{table}"
        );
        assert!(table.contains(&identity_numbers()[0]), "{table}");
        // The change is shown, marked, before the question.
        let question = shown.find("Onaylıyor musun?").unwrap();
        let details = shown.find("│ Var olan dosya değiştirilecek").unwrap();
        assert!(details < question, "{shown}");
        assert!(shown.contains("Çizelgeye sütun ekleme"), "{shown}");

        // Undo, a new chat where the change is refused, and the saved one again.
        fs::write(&file, &original).unwrap();
        let shown = talk_to(
            &server,
            sandbox.settings(),
            &[
                "/gizle Çağlar",
                "/gizle Şahin",
                "/gizle Işık",
                "/gizle İnci",
                "/gizle Öztürk",
                ask,
                "",
                "e",
                "/geri",
                "/yeni",
                ask,
                "",
                "h",
                "/devam",
                "teşekkürler",
                "/çık",
            ],
        )
        .await;
        assert!(shown.contains(&format!("Geri alındı: {name}")), "{shown}");
        assert!(shown.contains("onay verilmedi"), "{shown}");
        assert!(shown.contains("Gizleme listesi kaydedilmez"), "{shown}");
        assert_eq!(fs::read(&file).unwrap(), original, "{extension}");

        let bodies = sent(&server).await;
        assert!(bodies.len() >= 10, "{}", bodies.len());
        let first_tools = tools_of(&bodies[0]);
        assert!(!first_tools.contains("_memory"));
        for body in &bodies {
            for value in private_values() {
                assert!(!body.contains(&value), "{extension} {value}: {body}");
            }
            assert_eq!(tools_of(body), first_tools);
        }
        // The list did reach the model, only with the values replaced.
        for code in ["TCKN", "TELEFON", "GIZLI"] {
            assert!(bodies[1].contains(code), "{code}: {}", bodies[1]);
        }
        let audit = fs::read_to_string(sandbox.0.join("data").join("audit.jsonl")).unwrap();
        for value in private_values() {
            assert!(!audit.contains(&value), "{value}: {audit}");
        }
        assert!(audit.contains("table_add_column"), "{audit}");
    }
}

/// Also a sample conversation: `cargo test -p evren-cli full_name -- --nocapture`.
#[tokio::test]
async fn a_full_name_offers_its_single_words() {
    let sandbox = Sandbox::new();
    fs::write(sandbox.0.join("ws").join("sinif.xlsx"), class_list("xlsx")).unwrap();
    let server = gateway("sinif.xlsx").await;
    let typed = [
        "/gizle Kurgu Öztürk",
        "e",
        "sınıf ortalaması için yeni sütun ekle",
        "",
        "e",
        "/geri",
        "/çık",
    ];
    let shown = talk_to(&server, sandbox.settings(), &typed).await;
    println!("{shown}");
    assert!(shown.contains("gizlenmez: Kurgu, Öztürk"), "{shown}");
    // "Öztürk" also stands alone nowhere in what was sent.
    for body in sent(&server).await {
        assert!(
            !body.contains("Kurgu") && !body.contains("Öztürk"),
            "{body}"
        );
    }
}

#[tokio::test]
async fn memory_is_off_until_asked_for_and_its_records_can_be_managed() {
    let sandbox = Sandbox::new();
    let store = MemoryStore::open(
        sandbox.0.join("data").join("memory"),
        SharedVault(Arc::clone(&sandbox.1)),
    )
    .unwrap();
    let first = store.add(Section::ALL[0], "Birinci not").unwrap();
    store.add(Section::ALL[0], "İkinci not").unwrap();
    let server = gateway("x").await;

    talk_to(&server, sandbox.settings(), &["merhaba", "/çık"]).await;
    let body = sent(&server).await.pop().unwrap();
    assert!(!tools_of(&body).contains("_memory") && !body.contains("Birinci not"));

    let delete = format!("/hafıza sil {}", first.id().as_str());
    let shown = talk_to(
        &server,
        sandbox.settings(),
        &["/hafıza", &delete, "e", "/hafıza aç", "merhaba", "/çık"],
    )
    .await;
    assert!(
        shown.contains("│ Birinci not") && shown.contains("Kayıt silindi."),
        "{shown}"
    );
    let body = sent(&server).await.pop().unwrap();
    assert!(tools_of(&body).contains("save_memory"), "{body}");
    assert!(
        body.contains("İkinci not") && !body.contains("Birinci not"),
        "{body}"
    );

    // The choice was stored, the start line says so, and "no" deletes nothing.
    let shown = talk_to(
        &server,
        sandbox.settings(),
        &["/hafıza temizle", "", "h", "/çık"],
    )
    .await;
    assert!(shown.contains("Silinmedi."), "{shown}");
    assert_eq!(store.list().unwrap().len(), 1);
    let shown = talk_to(
        &server,
        sandbox.settings(),
        &[
            "/hafıza temizle",
            "",
            "e",
            "/hafıza kapat",
            "merhaba",
            "/çık",
        ],
    )
    .await;
    assert!(shown.contains("Hafıza tamamen silindi."), "{shown}");
    assert!(store.list().unwrap().is_empty());
    assert!(!tools_of(&sent(&server).await.pop().unwrap()).contains("_memory"));
}

#[tokio::test]
async fn masking_is_turned_off_only_after_a_clear_yes() {
    let sandbox = Sandbox::new();
    let server = gateway("x").await;
    let number = identity_numbers().remove(0);
    let typed = [
        "/maskeleme kapat",
        "h",
        &number,
        "/gizle Zerrin",
        "/maskeleme kapat",
        "e",
        &number,
        "/yeni",
        &number,
        "/gizle",
        "/çık",
    ];
    let shown = talk_to(&server, sandbox.settings(), &typed).await;
    for expected in [
        "olduğu gibi gider",
        "Kapatılmadı.",
        "Daha önce gönderilenler geri alınamaz",
        "sonraki sohbetten itibaren",
        "liste şu an hiçbir şeyi gizlemiyor",
    ] {
        assert!(shown.contains(expected), "{expected}: {shown}");
    }
    let bodies = sent(&server).await;
    let readable: Vec<bool> = bodies.iter().map(|body| body.contains(&number)).collect();
    assert_eq!(readable, [false, false, true]);
    let stored = UserSettings::load(&sandbox.0.join("data"));
    assert_eq!(stored.masking, Some(false));
}

#[tokio::test]
async fn a_locked_policy_cannot_be_changed_from_the_chat() {
    let sandbox = Sandbox::new();
    let server = gateway("x").await;
    let mut settings = sandbox.settings();
    settings.policy = PolicyConfig::for_tests(Some(true), true);
    let explanations = [
        settings.policy.masking(None).explanation,
        settings.policy.memory(None).explanation,
    ];
    let shown = talk_to(
        &server,
        settings,
        &["/maskeleme kapat", "e", "/hafıza aç", "/çık"],
    )
    .await;
    for explanation in explanations {
        assert!(shown.matches(explanation).count() >= 2, "{shown}");
    }
    let stored = UserSettings::load(&sandbox.0.join("data"));
    assert_eq!((stored.masking, stored.memory), (None, None));
}

#[tokio::test]
async fn an_unusable_policy_stops_before_anything_is_sent() {
    let sandbox = Sandbox::new();
    let server = gateway("x").await;
    let mut settings = sandbox.settings();
    settings.policy = PolicyConfig::unusable_for_tests();
    let message = settings.policy.admin_error().unwrap().to_string();
    let error = chat(
        Arc::new(Script::new(&[])),
        Arc::new(Typed(Mutex::default())),
        client(&server),
        settings,
    )
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), message);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn skills_are_listed_with_the_problems_of_the_users_own() {
    let sandbox = Sandbox::new();
    let broken = sandbox.0.join("data").join("skills").join("bozuk");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("SKILL.md"), "başlıksız").unwrap();
    let server = gateway("x").await;
    let shown = talk_to(&server, sandbox.settings(), &["/beceriler", "/çık"]).await;
    assert!(shown.contains("Yüklenemedi:"), "{shown}");
    assert!(shown.contains("Kendi kalıbını eklemek için:"), "{shown}");
}

#[tokio::test]
async fn every_tool_has_a_turkish_name() {
    let sandbox = Sandbox::new();
    let server = gateway("x").await;
    let settings = sandbox.settings();
    let mut session = AgentSession::start(SessionConfig {
        policy: settings.policy,
        settings: settings.choices,
        data_dir: settings.data_dir,
        folder: settings.folder,
        client: Arc::new(client(&server)),
        model: "m".to_owned(),
        approver: Ask {
            console: Arc::new(Script::new(&[])),
            input: Arc::new(Typed(Mutex::default())),
            pending: Arc::default(),
        },
        keys: settings.keys,
    })
    .await
    .unwrap();
    session.set_memory(true).await.unwrap();
    let names = session.tool_names();
    assert!(names.len() >= 22, "{names:?}");
    for name in names {
        assert_ne!(action_name(&name), name, "{name}");
    }
}
