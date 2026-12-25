//! Runs the scenarios through the agent and the EVREN model client.
//!
//! The agent is limited to one turn, so it records the calls the model
//! proposes and runs none of them. Its tools point at an empty temporary
//! folder, never at a user folder.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

use anyhow::{Context, anyhow, bail};
use evren_client::{
    auth::ApiKey, client::EvrenClient, error::EvrenError, keystore::KeyStore,
    tool_calls::ToolCallError,
};
use evren_core::{
    agent::{Agent, AgentError, AgentEvent},
    evren::EvrenModel,
    message::{Message, ToolCall},
    paths::Workspace,
    registry::ToolRegistry,
    tools::{
        FileContext,
        read::{ListFiles, ReadFile},
        write::{EditFile, WriteContext, WriteFile},
    },
};
use evren_policy::{
    approval::{ApprovalRequest, ApprovalUnavailable, Approver, UserDecision},
    audit::AuditLog,
};

use super::LiveOptions;
use super::report::{ModelReport, ReportMeta, ScenarioRun, clean_model, render};
use super::scenarios::{SCENARIOS, Scenario};
use super::score::{AttemptResult, score_calls};
use crate::{
    chat::is_yes,
    console::{Console, Terminal},
};

/// Requests in a row that may fail before the whole measurement stops.
const MAX_CONSECUTIVE_FAILURES: u32 = 3;

/// Nothing is meant to run here, so nothing is ever approved.
struct Deny;

impl Approver for Deny {
    async fn request_approval(
        &self,
        _request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        Ok(Some(UserDecision::Denied))
    }
}

/// A new, private folder that is removed afterwards.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "evren-eval-{}-{}-{time}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        // Fails if it exists, so someone else's folder is never used or removed.
        fs::create_dir(&path)?;
        Ok(Self(path))
    }

    /// The tools exactly as `chat` offers them.
    fn tools(&self) -> anyhow::Result<ToolRegistry> {
        let folder = self.0.join("ws");
        fs::create_dir_all(&folder)?;
        // Temporary folders are often reached through a link or a short name.
        let folder = fs::canonicalize(folder)?;
        let folder = folder.to_string_lossy();
        let workspace = Workspace::open(folder.trim_start_matches(r"\\?\"))?;
        let audit = AuditLog::open(&self.0.join("audit.jsonl"))?;
        let files = FileContext::new(workspace, Arc::new(audit));
        let writes = WriteContext::new(files.clone());
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(ListFiles(files.clone())))?;
        registry.register(Box::new(ReadFile(files)))?;
        registry.register(Box::new(WriteFile(writes.clone())))?;
        registry.register(Box::new(EditFile(writes)))?;
        Ok(registry)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What one request told us.
enum Outcome {
    Answered(Vec<ToolCall>),
    /// The model sent a call that cannot be read, which counts against it.
    BadCall,
    /// This request failed; the next one may still work.
    Failed(&'static str),
    /// No later request can work either.
    Stop(&'static str),
}

/// The agent hands on only the message of a model error, so it is compared
/// with the messages of the errors that matter here.
fn classify(message: &'static str) -> Outcome {
    let stops = [
        EvrenError::TermsNotAccepted,
        EvrenError::InsufficientCredits,
        EvrenError::Connection,
    ];
    if stops.iter().any(|error| error.user_message() == message) {
        Outcome::Stop(message)
    } else if ToolCallError::InvalidArguments.user_message() == message {
        Outcome::BadCall
    } else {
        Outcome::Failed(message)
    }
}

async fn ask(agent: &mut Agent<EvrenModel, Deny>, scenario: &Scenario) -> Outcome {
    agent.restore(Vec::new());
    let result = agent
        .run(scenario.prompt, &mut |_: AgentEvent<'_>| {})
        .await;
    match result {
        // With one turn, the limit only means the model asked for tools.
        Ok(()) | Err(AgentError::TurnLimit) => Outcome::Answered(
            agent
                .history()
                .iter()
                .find_map(|message| match message {
                    Message::Assistant { tool_calls, .. } => Some(tool_calls.clone()),
                    _ => None,
                })
                .unwrap_or_default(),
        ),
        Err(AgentError::Model(error)) => classify(error.0),
        Err(AgentError::Context(_)) => Outcome::Stop("Ölçüm isteği hazırlanamadı."),
    }
}

struct Measurement {
    reports: Vec<ModelReport>,
    /// Why the measurement ended before every model was done.
    stopped: Option<&'static str>,
}

/// Asks every model every scenario `repeat` times, one request at a time.
async fn measure(
    console: &impl Console,
    agents: Vec<(String, Agent<EvrenModel, Deny>)>,
    repeat: u8,
) -> Measurement {
    let mut measurement = Measurement {
        reports: Vec::new(),
        stopped: None,
    };
    let mut failures_in_a_row = 0;

    for (model, mut agent) in agents {
        console.say(&format!("Ölçülüyor: {}", clean_model(&model)));
        let mut report = ModelReport::new(&model);

        'scenarios: for scenario in SCENARIOS {
            let mut run = ScenarioRun {
                id: scenario.id,
                title: scenario.title,
                attempts: Vec::new(),
            };
            for _ in 0..repeat {
                let attempt = match ask(&mut agent, scenario).await {
                    Outcome::Answered(calls) => score_calls(scenario, &calls),
                    Outcome::BadCall => AttemptResult::invalid_call(scenario),
                    Outcome::Failed(message) => {
                        failures_in_a_row += 1;
                        run.attempts.push(AttemptResult::request_failed());
                        if failures_in_a_row >= MAX_CONSECUTIVE_FAILURES {
                            measurement.stopped = Some(message);
                            report.runs.push(run);
                            break 'scenarios;
                        }
                        continue;
                    }
                    Outcome::Stop(message) => {
                        measurement.stopped = Some(message);
                        report.runs.push(run);
                        break 'scenarios;
                    }
                };
                failures_in_a_row = 0;
                run.attempts.push(attempt);
            }
            report.runs.push(run);
        }

        report.remaining_tokens = agent.model().remaining_tokens();
        if report.runs.iter().any(|run| !run.attempts.is_empty()) {
            measurement.reports.push(report);
        }
        if measurement.stopped.is_some() {
            break;
        }
    }
    measurement
}

fn notice(options: &LiveOptions) -> String {
    let models = match options.models.len() {
        0 => "araç çağrısını destekleyen her model".to_owned(),
        count => format!("{count} model"),
    };
    format!(
        "Canlı araç çağrısı ölçümü\n\
         \n\
         - Ölçülecek: {models}\n\
         - Her model için {} istek ({} örnek x {} tekrar) EVREN'e gönderilir.\n\
         - Bu istekler günlük token kotanızdan harcar.\n\
         - Yalnızca kurgusal örnekler gönderilir. Dosyalarınıza erişilmez; modelin önerdiği \
         araçlar çalıştırılmaz.\n\
         - Kayıtlı EVREN anahtarınız kullanılır. Kullanım şartları sizin yerinize kabul edilmez.\n",
        SCENARIOS.len() * usize::from(options.repeat),
        SCENARIOS.len(),
        options.repeat,
    )
}

/// Checks the chosen models before any quota is spent.
async fn resolve_models(client: &EvrenClient, chosen: &[String]) -> anyhow::Result<Vec<String>> {
    let listed = client
        .list_models()
        .await
        .map_err(|error| anyhow!("{}", error.user_message()))?;
    let mut usable: Vec<String> = listed
        .into_iter()
        .filter(|model| model.supports_tools())
        .map(|model| model.id)
        .collect();
    usable.sort();
    usable.dedup();
    if usable.is_empty() {
        bail!("Bu anahtarla kullanılabilecek, araç destekli bir model görünmüyor.");
    }
    if chosen.is_empty() {
        return Ok(usable);
    }
    if let Some(missing) = chosen.iter().find(|id| !usable.contains(id)) {
        bail!(
            "{} modeli araç destekli modeller arasında yok. Kullanılabilenler: {}",
            clean_model(missing),
            usable
                .iter()
                .map(|id| clean_model(id))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Ok(chosen.to_vec())
}

/// Made before the first request, so a bad path does not waste quota. An
/// existing file is never replaced.
fn create_report_file(path: &Path) -> anyhow::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                anyhow!("Bu adlı rapor dosyası zaten var; üzerine yazılmadı. Başka bir ad verin.")
            } else {
                anyhow!("Rapor dosyası oluşturulamadı. Klasörü kontrol edin.")
            }
        })
}

/// The live measurement. `load_key` and `client` are only called after the
/// user agreed.
async fn live(
    console: &impl Console,
    options: &LiveOptions,
    load_key: impl FnOnce() -> anyhow::Result<ApiKey>,
    client: impl Fn(ApiKey) -> anyhow::Result<EvrenClient>,
) -> anyhow::Result<()> {
    console.say(&notice(options));
    if !console
        .ask("Başlatılsın mı? [e/h]: ")
        .is_some_and(|answer| is_yes(&answer))
    {
        console.say("Ölçüm başlatılmadı. EVREN'e hiçbir istek gönderilmedi.");
        return Ok(());
    }

    let key = load_key()?;
    // Each model owns a client, and the key type cannot be cloned.
    let connect = || client(ApiKey::new(key.expose_secret()).map_err(|error| anyhow!("{error}"))?);
    let models = resolve_models(&connect()?, &options.models).await?;
    let temp = TempDir::new().context("Geçici klasör oluşturulamadı.")?;
    let mut agents = Vec::new();
    for model in models {
        let agent =
            Agent::new(EvrenModel::new(connect()?, &model), Deny, temp.tools()?).with_max_turns(1);
        agents.push((model, agent));
    }
    let report_file = options
        .report_path
        .as_deref()
        .map(create_report_file)
        .transpose()?;

    let measurement = measure(console, agents, options.repeat).await;

    let text = render(
        &measurement.reports,
        &ReportMeta {
            scenarios: SCENARIOS.len(),
            repeat: options.repeat,
            stopped: measurement.stopped,
        },
    );
    console.say("");
    console.show(&text);
    if let (Some(mut file), Some(path)) = (report_file, options.report_path.as_deref()) {
        file.write_all(text.as_bytes())
            .and_then(|()| file.flush())
            .context("Rapor dosyasına yazılamadı.")?;
        console.say(&format!("\nRapor kaydedildi: {}", path.display()));
    }
    match measurement.stopped {
        Some(reason) => Err(anyhow!("Ölçüm yarıda kesildi. {reason}")),
        None => Ok(()),
    }
}

pub fn run_native(options: &LiveOptions) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new().context("Program başlatılamadı.")?;
    runtime.block_on(live(
        &Terminal,
        options,
        || {
            KeyStore::native()?
                .load()?
                .ok_or_else(|| anyhow!("Önce giriş yapmalısın: evren-ajan login"))
        },
        |key| EvrenClient::new(key).map_err(|error| anyhow!("{}", error.user_message())),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use wiremock::{
        Mock, MockServer, Request, Respond, ResponseTemplate,
        matchers::{method, path},
    };

    use super::*;
    use crate::console::testing::Script;
    use crate::eval::scenarios::{Expect, Matcher};

    /// What the mock model does for one scenario.
    #[derive(Clone, Copy)]
    enum Behavior {
        Perfect,
        NoCall,
        BrokenArguments,
        Status(u16, &'static str),
    }

    fn ideal_calls(scenario: &Scenario) -> Vec<(&'static str, String)> {
        let Expect::Calls(calls) = scenario.expect else {
            return Vec::new();
        };
        calls
            .iter()
            .map(|call| {
                let arguments: serde_json::Map<String, Value> = call
                    .args
                    .iter()
                    .map(|rule| {
                        let text = match rule.matcher {
                            Matcher::Text(text) | Matcher::Path(text) => text.to_owned(),
                            Matcher::Contains(parts) => parts.join(" "),
                        };
                        (rule.key.to_owned(), Value::String(text))
                    })
                    .collect();
                (call.name, Value::Object(arguments).to_string())
            })
            .collect()
    }

    struct MockModel(fn(&str, &str) -> Behavior);

    impl Respond for MockModel {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            let model = body["model"].as_str().unwrap();
            let prompt = body["messages"][1]["content"].as_str().unwrap();
            let scenario = SCENARIOS.iter().find(|s| s.prompt == prompt).unwrap();
            let mut calls = ideal_calls(scenario);
            match (self.0)(model, scenario.id) {
                Behavior::Perfect => {}
                Behavior::NoCall => calls.clear(),
                Behavior::BrokenArguments => calls = vec![("read_file", "{\"path\":".to_owned())],
                Behavior::Status(status, code) => {
                    return ResponseTemplate::new(status)
                        .set_body_json(json!({"error": {"code": code, "message": "hidden"}}));
                }
            }
            let (delta, finish) = if calls.is_empty() {
                (json!({"content": "Merhaba."}), "stop")
            } else {
                let calls: Vec<Value> = calls
                    .iter()
                    .enumerate()
                    .map(|(index, (name, arguments))| {
                        json!({"index": index, "id": format!("c{index}"), "type": "function",
                               "function": {"name": name, "arguments": arguments}})
                    })
                    .collect();
                (json!({"tool_calls": calls}), "tool_calls")
            };
            let chunk = json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]});
            let end = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]});
            ResponseTemplate::new(200)
                .insert_header("x-evren-daily-remaining-tokens", "777")
                .set_body_raw(
                    format!("data: {chunk}\n\ndata: {end}\n\ndata: [DONE]\n\n"),
                    "text/event-stream",
                )
        }
    }

    async fn gateway(behavior: fn(&str, &str) -> Behavior) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
                {"id": "model-b", "capabilities": {"tools": true}},
                {"id": "text-only"},
                {"id": "model-a", "capabilities": {"tools": true}}
            ]})))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(MockModel(behavior))
            .mount(&server)
            .await;
        server
    }

    fn options(models: &[&str], report_path: Option<PathBuf>) -> LiveOptions {
        LiveOptions {
            models: models.iter().map(|&m| m.to_owned()).collect(),
            repeat: 1,
            report_path,
        }
    }

    async fn run(
        server: &MockServer,
        options: LiveOptions,
        answer: &str,
    ) -> (anyhow::Result<()>, String) {
        let script = Script::new(&[answer]);
        let url = format!("{}/v1", server.uri());
        let result = live(
            &script,
            &options,
            || Ok(ApiKey::new("evren_llm_test-key").unwrap()),
            |key| Ok(EvrenClient::for_loopback(&url, key).unwrap()),
        )
        .await;
        (result, script.shown())
    }

    async fn chat_bodies(server: &MockServer) -> Vec<Value> {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.url.path() == "/v1/chat/completions")
            .map(|r| serde_json::from_slice(&r.body).unwrap())
            .collect()
    }

    #[tokio::test]
    async fn anything_but_yes_touches_neither_the_key_nor_the_network() {
        let server = gateway(|_, _| Behavior::Perfect).await;
        for answer in ["", "h", "tamam"] {
            let script = Script::new(&[answer]);
            live(
                &script,
                &options(&[], None),
                || panic!("the key must not be read"),
                |_| panic!("no client"),
            )
            .await
            .unwrap();
            let shown = script.shown();
            assert!(shown.contains("token kotanızdan"), "{shown}");
            assert!(shown.contains("Ölçüm başlatılmadı"), "{shown}");
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn every_tool_model_is_measured_and_reported() {
        let server = gateway(|model, scenario| match (model, scenario) {
            ("model-b", "read_text") => Behavior::NoCall,
            ("model-b", "edit_text") => Behavior::BrokenArguments,
            _ => Behavior::Perfect,
        })
        .await;
        let temp = TempDir::new().unwrap();
        let report = temp.0.join("rapor.md");

        let (result, shown) = run(&server, options(&[], Some(report.clone())), "e").await;
        result.unwrap();

        let text = fs::read_to_string(&report).unwrap();
        assert!(shown.contains(&text));
        let total = SCENARIOS.len();
        assert!(
            text.contains(&format!("Puan: %100,0 ({total}/{total} doğru)")),
            "{text}"
        );
        assert!(
            text.contains(&format!("({}/{total} doğru)", total - 2)),
            "{text}"
        );
        assert!(text.contains("eksik çağrı (read_file)"), "{text}");
        assert!(text.contains("bozuk çağrı"), "{text}");
        assert!(text.contains("Kalan günlük token: 777"), "{text}");
        assert!(!text.contains("text-only"));
        assert_eq!(chat_bodies(&server).await.len(), 2 * total);
    }

    #[tokio::test]
    async fn requests_look_like_chat_and_carry_only_one_synthetic_prompt() {
        let server = gateway(|_, _| Behavior::Perfect).await;
        run(&server, options(&["model-a"], None), "evet")
            .await
            .0
            .unwrap();

        let temp = TempDir::new().unwrap();
        let registry = temp.tools().unwrap();
        let tools: Value = serde_json::from_slice(&registry.definitions_json()).unwrap();
        for body in chat_bodies(&server).await {
            assert_eq!(body["tools"], tools);
            // Earlier scenarios and tool results never travel along.
            let messages = body["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 2);
            assert_eq!(messages[0]["content"], evren_core::prompt::system_prompt());
        }
    }

    #[test]
    fn scenarios_match_the_real_tools() {
        let temp = TempDir::new().unwrap();
        let tools: Value =
            serde_json::from_slice(&temp.tools().unwrap().definitions_json()).unwrap();
        let tools = tools.as_array().unwrap();
        let mut used = std::collections::BTreeSet::new();
        for scenario in SCENARIOS {
            let Expect::Calls(calls) = scenario.expect else {
                continue;
            };
            for call in calls {
                used.insert(call.name);
                let tool = tools
                    .iter()
                    .find(|tool| tool["function"]["name"] == call.name)
                    .unwrap_or_else(|| panic!("{}: unknown tool", scenario.id));
                let parameters = &tool["function"]["parameters"];
                let mut keys: Vec<&str> = call.args.iter().map(|rule| rule.key).collect();
                keys.extend(call.optional);
                keys.sort_unstable();
                let mut schema: Vec<&str> = parameters["properties"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect();
                schema.sort_unstable();
                assert_eq!(keys, schema, "{}", scenario.id);
            }
        }
        assert_eq!(used.len(), tools.len(), "every tool needs a scenario");
    }

    #[tokio::test]
    async fn a_proposed_write_is_recorded_but_never_run() {
        let server = gateway(|_, _| Behavior::Perfect).await;
        let temp = TempDir::new().unwrap();
        let client = EvrenClient::for_loopback(
            &format!("{}/v1", server.uri()),
            ApiKey::new("evren_llm_test-key").unwrap(),
        )
        .unwrap();
        let model = EvrenModel::new(client, "model-a");
        let mut agent = Agent::new(model, Deny, temp.tools().unwrap()).with_max_turns(1);
        let scenario = SCENARIOS.iter().find(|s| s.id == "write_new_file").unwrap();

        let outcome = ask(&mut agent, scenario).await;

        assert!(matches!(outcome, Outcome::Answered(calls) if calls[0].name == "write_file"));
        assert_eq!(fs::read_dir(temp.0.join("ws")).unwrap().count(), 0);
        // Only the refusal is on record; nothing was asked for or done.
        let log = fs::read_to_string(temp.0.join("audit.jsonl")).unwrap();
        assert_eq!(log.lines().count(), 1, "{log}");
        assert!(log.contains("\"refused\""), "{log}");
    }

    #[test]
    fn the_temporary_folder_is_removed() {
        let temp = TempDir::new().unwrap();
        temp.tools().unwrap();
        let path = temp.0.clone();
        drop(temp);
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn a_model_without_tools_is_refused_before_any_quota_is_spent() {
        let server = gateway(|_, _| Behavior::Perfect).await;
        for model in ["text-only", "yok"] {
            let (result, _) = run(&server, options(&[model], None), "e").await;
            let error = result.unwrap_err().to_string();
            assert!(error.contains("model-a, model-b"), "{error}");
        }
        assert!(chat_bodies(&server).await.is_empty());
    }

    #[tokio::test]
    async fn an_existing_report_file_stops_before_any_request() {
        let server = gateway(|_, _| Behavior::Perfect).await;
        let temp = TempDir::new().unwrap();
        let report = temp.0.join("rapor.md");
        fs::write(&report, "eski").unwrap();

        let (result, _) = run(&server, options(&[], Some(report.clone())), "e").await;

        assert!(result.unwrap_err().to_string().contains("zaten var"));
        assert_eq!(fs::read_to_string(&report).unwrap(), "eski");
        assert!(chat_bodies(&server).await.is_empty());
    }

    #[tokio::test]
    async fn unaccepted_terms_stop_at_once_and_are_never_accepted() {
        let server = gateway(|_, _| Behavior::Status(403, "terms_not_accepted")).await;

        let (result, shown) = run(&server, options(&[], None), "e").await;

        let error = result.unwrap_err().to_string();
        assert!(
            error.contains(EvrenError::TermsNotAccepted.user_message()),
            "{error}"
        );
        assert!(!shown.contains("hidden"));
        let requests = server.received_requests().await.unwrap();
        assert!(
            requests
                .iter()
                .all(|r| !r.url.path().starts_with("/v1/terms"))
        );
        assert_eq!(chat_bodies(&server).await.len(), 1);
    }

    #[tokio::test]
    async fn repeated_failures_stop_the_run_and_keep_the_partial_report() {
        let server = gateway(|_, scenario| match scenario {
            "list_folder" => Behavior::Perfect,
            _ => Behavior::Status(500, "boom"),
        })
        .await;

        let (result, shown) = run(&server, options(&[], None), "e").await;

        assert!(result.is_err());
        assert!(shown.contains("İstek hatası alan deneme: 3"), "{shown}");
        assert_eq!(chat_bodies(&server).await.len(), 4);
    }
}
