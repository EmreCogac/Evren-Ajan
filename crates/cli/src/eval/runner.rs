//! Runs the scenarios against a model source and collects per-model results.
//!
//! The runner asks for tool calls and scores them. It never runs a tool,
//! never reads a file and never logs a prompt or an answer.

use std::future::Future;

use super::report::{ModelReport, ScenarioRun};
use super::scenarios::{SCENARIOS, TOOLS_JSON, eval_system_prompt};
use super::score::{AttemptResult, ObservedCall, score_calls};

/// Requests in a row that may fail before the whole measurement stops.
pub const MAX_CONSECUTIVE_FAILURES: u32 = 3;

/// One request: the model, a fixed system prompt, one scenario prompt and the tool definitions.
#[derive(Debug, Clone, Copy)]
pub struct EvalRequest<'a> {
    pub model: &'a str,
    pub system: &'a str,
    pub user: &'a str,
    pub tools_json: &'a str,
}

/// A complete, readable answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub calls: Vec<ObservedCall>,
    pub remaining_tokens: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnFailure {
    /// The model sent a call that cannot be read. The answer counts against the model.
    BadCall,
    /// This request failed; the next one may still work.
    Request(&'static str),
    /// Nothing else can work (terms not accepted, key refused, no credit, no connection).
    Stop(&'static str),
}

/// Where answers come from: the live gateway, or a mock server in tests.
pub trait TurnSource {
    fn ask(
        &self,
        request: EvalRequest<'_>,
    ) -> impl Future<Output = Result<Turn, TurnFailure>> + Send;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub reports: Vec<ModelReport>,
    /// Why the measurement ended before every model was done.
    pub stopped: Option<&'static str>,
}

/// Asks every model every scenario `repeat` times, one request at a time.
pub async fn measure<S: TurnSource>(
    source: &S,
    models: &[String],
    repeat: u8,
    mut on_model: impl FnMut(&str),
) -> Measurement {
    let system = eval_system_prompt();
    let mut reports = Vec::new();
    let mut failures_in_a_row = 0;

    for model in models {
        on_model(model);
        let mut report = ModelReport::new(model);
        let mut stopped = None;

        'scenarios: for scenario in SCENARIOS {
            let mut run = ScenarioRun {
                id: scenario.id,
                title: scenario.title,
                attempts: Vec::new(),
            };
            for _ in 0..repeat {
                let request = EvalRequest {
                    model,
                    system: &system,
                    user: scenario.prompt,
                    tools_json: TOOLS_JSON,
                };
                let attempt = match source.ask(request).await {
                    Ok(turn) => {
                        failures_in_a_row = 0;
                        if turn.remaining_tokens.is_some() {
                            report.remaining_tokens = turn.remaining_tokens;
                        }
                        score_calls(scenario, &turn.calls)
                    }
                    Err(TurnFailure::BadCall) => {
                        failures_in_a_row = 0;
                        AttemptResult::invalid_call(scenario)
                    }
                    Err(TurnFailure::Request(message)) => {
                        failures_in_a_row += 1;
                        run.attempts.push(AttemptResult::request_failed());
                        if failures_in_a_row >= MAX_CONSECUTIVE_FAILURES {
                            stopped = Some(message);
                            report.runs.push(run);
                            break 'scenarios;
                        }
                        continue;
                    }
                    Err(TurnFailure::Stop(message)) => {
                        stopped = Some(message);
                        report.runs.push(run);
                        break 'scenarios;
                    }
                };
                run.attempts.push(attempt);
            }
            report.runs.push(run);
        }

        let has_results = report.runs.iter().any(|run| !run.attempts.is_empty());
        if has_results {
            reports.push(report);
        }
        if stopped.is_some() {
            return Measurement { reports, stopped };
        }
    }
    Measurement {
        reports,
        stopped: None,
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A `wiremock`-backed source. It speaks the plain (non-streaming) OpenAI
    //! chat shape, so the scoring and the runner are exercised over real HTTP
    //! without touching EVREN or the credential store.

    use serde_json::{Value, json};
    use wiremock::{Request, Respond, ResponseTemplate};

    use evren_client::error::EvrenError;

    use super::*;
    use crate::eval::live::failure_from_evren_error;
    use crate::eval::scenarios::{Expect, Matcher, SCENARIOS, Scenario};

    pub(crate) struct HttpSource {
        pub(crate) base: String,
        client: reqwest::Client,
    }

    impl HttpSource {
        pub(crate) fn new(base: String) -> Self {
            Self {
                base,
                client: reqwest::Client::builder()
                    .no_proxy()
                    .build()
                    .expect("local client"),
            }
        }
    }

    impl TurnSource for HttpSource {
        fn ask(
            &self,
            request: EvalRequest<'_>,
        ) -> impl Future<Output = Result<Turn, TurnFailure>> + Send {
            let body = json!({
                "model": request.model,
                "messages": [
                    {"role": "system", "content": request.system},
                    {"role": "user", "content": request.user},
                ],
                "tools": serde_json::from_str::<Value>(request.tools_json).expect("tools"),
            });
            let call = self
                .client
                .post(format!("{}/v1/chat/completions", self.base))
                .header("content-type", "application/json")
                .body(serde_json::to_vec(&body).expect("body"))
                .send();
            async move {
                let response = call
                    .await
                    .map_err(|_| TurnFailure::Stop("sunucuya ulaşılamadı"))?;
                let status = response.status().as_u16();
                let remaining = response
                    .headers()
                    .get("x-evren-daily-remaining-tokens")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse().ok());
                let text = response.text().await.unwrap_or_default();
                if !(200..300).contains(&status) {
                    let code = serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|value| value["error"]["code"].as_str().map(str::to_owned));
                    return Err(failure_from_evren_error(&EvrenError::classify(
                        status,
                        code.as_deref(),
                        None,
                    )));
                }
                let value: Value = serde_json::from_str(&text).map_err(|_| TurnFailure::BadCall)?;
                let mut calls = Vec::new();
                for call in value["choices"][0]["message"]["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    let name = call["function"]["name"]
                        .as_str()
                        .ok_or(TurnFailure::BadCall)?;
                    let arguments: Value = call["function"]["arguments"]
                        .as_str()
                        .and_then(|text| serde_json::from_str(text).ok())
                        .filter(Value::is_object)
                        .ok_or(TurnFailure::BadCall)?;
                    calls.push(ObservedCall {
                        name: name.to_owned(),
                        arguments,
                    });
                }
                Ok(Turn {
                    calls,
                    remaining_tokens: remaining,
                })
            }
        }
    }

    /// What a scripted mock model does for a scenario.
    #[derive(Debug, Clone, PartialEq)]
    pub(crate) enum Behavior {
        Perfect,
        /// The first call uses another tool.
        WrongTool(&'static str),
        DropArg(&'static str),
        WrongArg(&'static str),
        ExtraArg(&'static str),
        /// Answers in words only.
        NoCall,
        /// Adds a call nobody asked for.
        ExtraCall,
        /// Sends arguments that are not JSON.
        BrokenJson,
        Status(u16, &'static str),
    }

    /// The calls a perfect model would make, derived from the scenario rules.
    pub(crate) fn ideal_calls(scenario: &Scenario) -> Vec<(String, Value)> {
        let Expect::Calls(calls) = scenario.expect else {
            return Vec::new();
        };
        calls
            .iter()
            .map(|call| {
                let mut arguments = serde_json::Map::new();
                for rule in call.args {
                    let text = match rule.matcher {
                        Matcher::Text(text) | Matcher::Path(text) => text.to_owned(),
                        Matcher::Contains(parts) => parts.join(" "),
                    };
                    arguments.insert(rule.key.to_owned(), Value::String(text));
                }
                (call.name.to_owned(), Value::Object(arguments))
            })
            .collect()
    }

    /// Answers by looking up the scenario of the user prompt and the model's behavior for it.
    pub(crate) struct ScriptedModel {
        pub(crate) behavior: fn(model: &str, scenario_id: &str) -> Behavior,
        pub(crate) remaining_tokens: Option<u64>,
    }

    impl Respond for ScriptedModel {
        fn respond(&self, request: &Request) -> ResponseTemplate {
            let body: Value = serde_json::from_slice(&request.body).expect("json body");
            let model = body["model"].as_str().expect("model");
            let prompt = body["messages"][1]["content"].as_str().expect("prompt");
            let scenario = SCENARIOS
                .iter()
                .find(|scenario| scenario.prompt == prompt)
                .expect("known scenario");

            let mut calls = ideal_calls(scenario);
            match (self.behavior)(model, scenario.id) {
                Behavior::Perfect => {}
                Behavior::WrongTool(name) => calls[0].0 = name.to_owned(),
                Behavior::DropArg(key) => {
                    calls[0].1.as_object_mut().expect("object").remove(key);
                }
                Behavior::WrongArg(key) => {
                    calls[0].1[key] = Value::String("tamamen başka bir değer".to_owned());
                }
                Behavior::ExtraArg(key) => {
                    calls[0].1[key] = Value::Bool(true);
                }
                Behavior::NoCall => calls.clear(),
                Behavior::ExtraCall => calls.push(("list_files".to_owned(), json!({"path": "."}))),
                Behavior::BrokenJson => {
                    return completion(&[("read_file".to_owned(), Value::Null)], true, None);
                }
                Behavior::Status(status, code) => {
                    return ResponseTemplate::new(status)
                        .set_body_json(json!({"error": {"code": code, "message": "hidden"}}));
                }
            }
            completion(&calls, false, self.remaining_tokens)
        }
    }

    fn completion(
        calls: &[(String, Value)],
        broken: bool,
        remaining_tokens: Option<u64>,
    ) -> ResponseTemplate {
        let tool_calls: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(index, (name, arguments))| {
                json!({
                    "id": format!("call_{index}"),
                    "type": "function",
                    "function": {
                        "name": name,
                        "arguments": if broken { "{\"path\": ".to_owned() } else { arguments.to_string() },
                    },
                })
            })
            .collect();
        let message = if tool_calls.is_empty() {
            json!({"role": "assistant", "content": "Elbette, yardımcı olayım."})
        } else {
            json!({"role": "assistant", "content": null, "tool_calls": tool_calls})
        };
        let mut response = ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{"index": 0, "message": message, "finish_reason": "stop"}],
        }));
        if let Some(tokens) = remaining_tokens {
            response = response.insert_header("x-evren-daily-remaining-tokens", tokens.to_string());
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer};

    use super::test_support::{Behavior, HttpSource, ScriptedModel};
    use super::*;

    async fn serve(
        behavior: fn(&str, &str) -> Behavior,
        remaining_tokens: Option<u64>,
    ) -> (MockServer, HttpSource) {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ScriptedModel {
                behavior,
                remaining_tokens,
            })
            .mount(&server)
            .await;
        let source = HttpSource::new(server.uri());
        (server, source)
    }

    fn models(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[tokio::test]
    async fn a_perfect_mock_model_scores_full_marks() {
        let (server, source) = serve(|_, _| Behavior::Perfect, Some(777)).await;

        let measurement = measure(&source, &models(&["model-a"]), 1, |_| {}).await;

        assert_eq!(measurement.stopped, None);
        let report = &measurement.reports[0];
        let summary = report.summary();
        assert_eq!(summary.attempts as usize, SCENARIOS.len());
        assert_eq!(summary.correct, summary.measured);
        assert_eq!(summary.score_tenths(), Some(1000));
        assert_eq!(summary.arg_ok, summary.arg_checks);
        assert_eq!(report.remaining_tokens, Some(777));
        let requests = server.received_requests().await.expect("recorded");
        assert_eq!(requests.len(), SCENARIOS.len());
    }

    #[tokio::test]
    async fn a_faulty_mock_model_gets_a_lower_score_and_each_mistake_is_named() {
        let (_server, source) = serve(
            |_, scenario| match scenario {
                "read_text" => Behavior::WrongTool("list_files"),
                "edit_text" => Behavior::DropArg("new_text"),
                "write_new_file" => Behavior::WrongArg("content"),
                "search_word" => Behavior::ExtraArg("recursive"),
                "two_reads" => Behavior::NoCall,
                "greeting_no_tool" => Behavior::ExtraCall,
                "word_document" => Behavior::BrokenJson,
                _ => Behavior::Perfect,
            },
            None,
        )
        .await;

        let measurement = measure(&source, &models(&["model-a"]), 1, |_| {}).await;

        let report = &measurement.reports[0];
        let summary = report.summary();
        let total = SCENARIOS.len() as u32;
        assert_eq!(summary.measured, total);
        assert_eq!(summary.correct, total - 7);
        assert_eq!(summary.wrong_tool, 1);
        assert_eq!(summary.missing_call, 1);
        assert_eq!(summary.extra_call, 1);
        assert_eq!(summary.wrong_arguments, 3);
        assert_eq!(summary.invalid_call, 1);
        assert_eq!(summary.request_failed, 0);
        assert_eq!(
            summary.score_tenths(),
            Some(((total - 7) * 1000 + total / 2) / total)
        );

        let text = crate::eval::report::render(
            &measurement.reports,
            &crate::eval::report::ReportMeta {
                scenarios: SCENARIOS.len(),
                repeat: 1,
                stopped: None,
            },
        );
        for expected in [
            "yanlış araç (beklenen read_file, gelen list_files)",
            "eksik argüman (edit_file.new_text)",
            "yanlış argüman (write_file.content)",
            "fazla argüman (search_text.recursive)",
            "eksik çağrı (read_file)",
            "fazla çağrı (list_files)",
            "bozuk çağrı",
        ] {
            assert!(text.contains(expected), "{expected}\n{text}");
        }
    }

    #[tokio::test]
    async fn models_are_measured_and_reported_separately() {
        let (server, source) = serve(
            |model, scenario| {
                if model == "model-b" && scenario == "list_folder" {
                    Behavior::WrongTool("read_file")
                } else {
                    Behavior::Perfect
                }
            },
            None,
        )
        .await;
        let mut started = Vec::new();

        let measurement = measure(&source, &models(&["model-a", "model-b"]), 1, |model| {
            started.push(model.to_owned());
        })
        .await;

        assert_eq!(started, ["model-a", "model-b"]);
        assert_eq!(measurement.reports.len(), 2);
        assert_eq!(measurement.reports[0].summary().score_tenths(), Some(1000));
        assert!(measurement.reports[1].summary().score_tenths() < Some(1000));
        let requests = server.received_requests().await.expect("recorded");
        assert_eq!(requests.len(), 2 * SCENARIOS.len());
    }

    #[tokio::test]
    async fn repeats_multiply_the_attempts() {
        let (server, source) = serve(|_, _| Behavior::Perfect, None).await;

        let measurement = measure(&source, &models(&["model-a"]), 3, |_| {}).await;

        let summary = measurement.reports[0].summary();
        assert_eq!(summary.attempts as usize, 3 * SCENARIOS.len());
        assert_eq!(
            server.received_requests().await.expect("recorded").len(),
            3 * SCENARIOS.len()
        );
    }

    #[tokio::test]
    async fn every_request_carries_the_same_fixed_prompt_and_tools_and_only_synthetic_text() {
        let (server, source) = serve(|_, _| Behavior::Perfect, None).await;

        measure(&source, &models(&["model-a"]), 1, |_| {}).await;

        let tools: Value = serde_json::from_str(TOOLS_JSON).unwrap();
        let requests = server.received_requests().await.expect("recorded");
        for request in &requests {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            assert_eq!(body["model"], "model-a");
            assert_eq!(body["messages"][0]["content"], eval_system_prompt());
            assert_eq!(body["tools"], tools);
            assert!(request.headers.get("authorization").is_none());
            let user = body["messages"][1]["content"].as_str().unwrap();
            assert!(SCENARIOS.iter().any(|scenario| scenario.prompt == user));
        }
    }

    #[tokio::test]
    async fn an_unaccepted_terms_error_stops_after_the_first_request() {
        let (server, source) =
            serve(|_, _| Behavior::Status(403, "terms_not_accepted"), None).await;

        let measurement = measure(&source, &models(&["model-a", "model-b"]), 1, |_| {}).await;

        assert_eq!(
            measurement.stopped,
            Some("Devam etmek için EVREN kullanım şartlarını okuyup onaylamanız gerekiyor.")
        );
        assert!(measurement.reports.is_empty());
        assert_eq!(server.received_requests().await.expect("recorded").len(), 1);
    }

    #[tokio::test]
    async fn out_of_credit_stops_and_keeps_what_was_measured() {
        let (server, source) = serve(
            |_, scenario| {
                if scenario == "read_text" {
                    Behavior::Status(402, "insufficient_credits")
                } else {
                    Behavior::Perfect
                }
            },
            None,
        )
        .await;

        let measurement = measure(&source, &models(&["model-a", "model-b"]), 1, |_| {}).await;

        assert!(measurement.stopped.is_some());
        assert_eq!(measurement.reports.len(), 1);
        assert_eq!(measurement.reports[0].model, "model-a");
        assert_eq!(measurement.reports[0].summary().attempts, 2);
        assert_eq!(server.received_requests().await.expect("recorded").len(), 3);
    }

    #[tokio::test]
    async fn a_busy_service_is_recorded_and_three_failures_in_a_row_stop_the_run() {
        let (server, source) = serve(|_, _| Behavior::Status(503, "service_busy"), None).await;

        let measurement = measure(&source, &models(&["model-a", "model-b"]), 1, |_| {}).await;

        assert_eq!(
            measurement.stopped,
            Some("EVREN şu anda meşgul. Lütfen kısa süre sonra tekrar deneyin.")
        );
        let summary = measurement.reports[0].summary();
        assert_eq!(summary.request_failed, MAX_CONSECUTIVE_FAILURES);
        assert_eq!(summary.measured, 0);
        assert_eq!(measurement.reports.len(), 1);
        assert_eq!(
            server.received_requests().await.expect("recorded").len(),
            MAX_CONSECUTIVE_FAILURES as usize
        );
    }

    #[tokio::test]
    async fn an_isolated_failure_does_not_stop_the_run() {
        let (_server, source) = serve(
            |_, scenario| {
                if scenario == "read_text" {
                    Behavior::Status(429, "rate_limited")
                } else {
                    Behavior::Perfect
                }
            },
            None,
        )
        .await;

        let measurement = measure(&source, &models(&["model-a"]), 1, |_| {}).await;

        assert_eq!(measurement.stopped, None);
        let summary = measurement.reports[0].summary();
        assert_eq!(summary.request_failed, 1);
        assert_eq!(summary.correct, summary.measured);
        assert_eq!(summary.measured as usize, SCENARIOS.len() - 1);
    }
}
