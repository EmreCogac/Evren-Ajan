mod common;

use std::net::TcpListener;

use common::*;
use evren_policy::{config::PolicyConfig, http::open::OpenHttpClient};
use evren_providers::{
    BUILD_STRINGS, Message, ProviderError, ProviderModel,
    openai::{OpenAiModel, list_models},
};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::any};

fn model(server: &MockServer) -> OpenAiModel {
    OpenAiModel::new(client(server), key(), "model-a").unwrap()
}

fn events(chunks: &[Value]) -> String {
    let mut body: String = chunks.iter().map(|c| format!("data: {c}\n\n")).collect();
    body.push_str("data: [DONE]\n\n");
    body
}

fn delta(delta: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]})
}

fn finish(reason: &str) -> Value {
    json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]})
}

fn tool(index: u64, id: &str, name: &str, arguments: &str) -> Value {
    delta(json!({"tool_calls": [
        {"index": index, "id": id, "type": "function",
         "function": {"name": name, "arguments": arguments}}
    ]}))
}

fn more(index: u64, arguments: &str) -> Value {
    delta(json!({"tool_calls": [{"index": index, "function": {"arguments": arguments}}]}))
}

async fn outcome(body: impl Into<Vec<u8>>) -> Outcome {
    let server = serve(stream(body)).await;
    ask(&model(&server), &hello(), TOOLS).await
}

#[tokio::test]
async fn text_and_reasoning_are_streamed_and_the_request_is_exact() {
    let mut body = String::from(": keep-alive\n\nevent: ignored\n\n");
    body.push_str(&events(&[
        delta(json!({"role": "assistant"})),
        delta(json!({"reasoning_content": "düşünce "})),
        delta(json!({"reasoning": "devam"})),
        delta(json!({"content": "Mer"})),
        delta(json!({"content": "haba 🙂", "tool_calls": null})),
        finish("stop"),
        json!({"choices": [], "usage": {"total_tokens": 3}}),
    ]));
    let server = serve(stream(body)).await;
    let model = model(&server);
    assert_eq!(model.model_id(), "model-a");

    let outcome = ask(&model, &hello(), TOOLS).await;
    assert_eq!(outcome.text, "Merhaba 🙂");
    assert_eq!(outcome.reasoning, "düşünce devam");
    let answer = outcome.answer();
    assert_eq!(answer.text, "Merhaba 🙂");
    assert!(answer.tool_calls.is_empty() && !answer.cut_off);

    let request = &requests(&server).await[0];
    assert_eq!(request.url.path(), "/chat/completions");
    assert_eq!(
        request.headers["authorization"].to_str().unwrap(),
        format!("Bearer {KEY}")
    );
    assert!(!String::from_utf8_lossy(&request.body).contains(KEY));
    assert!(!request.url.as_str().contains(KEY));
    assert!(!request.headers.contains_key("user-agent"));
    let tools: Value = serde_json::from_slice(TOOLS).unwrap();
    assert_eq!(
        common::body(request),
        json!({
            "model": "model-a",
            "messages": [
                {"role": "system", "content": "Kısa yaz."},
                {"role": "user", "content": "Merhaba"},
            ],
            "tools": tools,
            "stream": true,
            "store": false,
        })
    );
}

#[tokio::test]
async fn several_tool_calls_are_put_together_and_their_results_sent_back() {
    let server = serve(stream(events(&[
        tool(0, "c1", "read_file", ""),
        tool(1, "c2", "list_dir", ""),
        more(0, "{\"path\":"),
        more(0, "\"a.txt\"}"),
        finish("tool_calls"),
    ])))
    .await;
    let model = model(&server);
    let answer = ask(&model, &hello(), TOOLS).await.answer();
    assert!(!answer.cut_off);
    assert!(
        answer.tool_calls
            == [
                call("c1", "read_file", json!({"path": "a.txt"})),
                call("c2", "list_dir", json!({})),
            ]
    );

    // The script answers with calls, none of them offered this time.
    ask(&model, &after_tools(), b"").await.error();
    let sent = common::body(&requests(&server).await[1]);
    assert!(sent.get("tools").is_none());
    assert_eq!(
        sent["messages"].as_array().unwrap()[2..],
        [
            json!({"role": "assistant", "content": "Bakıyorum.", "tool_calls": [
                {"id": "c1", "type": "function",
                 "function": {"name": "read_file", "arguments": "{\"path\":\"a.txt\"}"}},
                {"id": "c2", "type": "function",
                 "function": {"name": "list_dir", "arguments": "{}"}},
            ]}),
            json!({"role": "tool", "tool_call_id": "c1", "content": "içerik"}),
            json!({"role": "tool", "tool_call_id": "c2", "content": "a.txt"}),
        ]
    );
}

#[tokio::test]
async fn an_empty_assistant_message_stays_valid() {
    let server = serve(stream(events(&[finish("stop")]))).await;
    let messages = [Message::Assistant {
        content: None,
        tool_calls: Vec::new(),
    }];
    ask(&model(&server), &messages, b"").await.answer();
    assert_eq!(
        common::body(&requests(&server).await[0])["messages"],
        json!([{"role": "assistant", "content": ""}])
    );
}

#[tokio::test]
async fn an_answer_that_stopped_early_runs_no_tool() {
    for reason in ["length", "content_filter", "something_new"] {
        let answer = outcome(events(&[
            delta(json!({"content": "yarım"})),
            tool(0, "c1", "list_dir", "{}"),
            tool(1, "c2", "read_file", "{\"pa"),
            finish(reason),
        ]))
        .await
        .answer();
        assert!(answer.cut_off && answer.tool_calls.is_empty(), "{reason}");
        assert_eq!(answer.text, "yarım");
    }
}

#[tokio::test]
async fn a_broken_stream_gives_no_call() {
    let whole = tool(0, "c1", "list_dir", "{}");
    for body in [
        // The connection ends in the middle of a call.
        format!(
            "data: {}\n\ndata: {{\"cho",
            tool(0, "c1", "read_file", "{\"pa")
        ),
        // No end marker.
        format!("data: {whole}\n\ndata: {}\n\n", finish("tool_calls")),
        String::new(),
    ] {
        assert_eq!(outcome(body).await.error(), ProviderError::Interrupted);
    }

    let many: Vec<Value> = (0..33)
        .map(|i| tool(i, &format!("c{i}"), "list_dir", "{}"))
        .collect();
    let half = "a".repeat(600 * 1024);
    for chunks in [
        vec![whole.clone()],
        vec![finish("tool_calls")],
        vec![tool(0, "c1", "format_disk", "{}"), finish("tool_calls")],
        vec![tool(0, "c1", "read_file", "{\"pa"), finish("tool_calls")],
        vec![tool(0, "c1", "read_file", "[1]"), finish("tool_calls")],
        vec![tool(0, "", "list_dir", "{}"), finish("tool_calls")],
        vec![tool(0, "c 1", "list_dir", "{}"), finish("tool_calls")],
        vec![
            whole.clone(),
            tool(1, "c1", "list_dir", "{}"),
            finish("tool_calls"),
        ],
        vec![
            whole.clone(),
            tool(0, "c9", "list_dir", ""),
            finish("tool_calls"),
        ],
        vec![whole.clone(), finish("tool_calls"), more(0, "x")],
        vec![finish("stop"), finish("length")],
        vec![
            delta(json!({"tool_calls": [{"id": "c1"}]})),
            finish("tool_calls"),
        ],
        [many, vec![finish("tool_calls")]].concat(),
        vec![
            tool(0, "c1", "read_file", &half),
            more(0, &half),
            finish("tool_calls"),
        ],
    ] {
        assert_eq!(
            outcome(events(&chunks)).await.error(),
            ProviderError::BadAnswer
        );
    }

    for body in [
        "data: {not json}\n\n".to_owned(),
        format!("data: {}", "a".repeat(2 * 1024 * 1024)),
    ] {
        assert_eq!(outcome(body).await.error(), ProviderError::BadAnswer);
    }
    let endless = format!(": {}\n", "a".repeat(1000)).repeat(17 * 1024);
    assert_eq!(outcome(endless).await.error(), ProviderError::BadAnswer);

    let server = serve(ResponseTemplate::new(200).set_body_json(json!({"choices": []}))).await;
    let outcome = ask(&model(&server), &hello(), TOOLS).await;
    assert_eq!(outcome.error(), ProviderError::BadAnswer);
}

#[tokio::test]
async fn an_error_inside_the_stream_is_classified() {
    let body = format!(
        "data: {}\n\n",
        json!({"error": {"code": "rate_limit_exceeded", "message": "secret server text"}})
    );
    let error = outcome(body).await.error();
    assert_eq!(error, ProviderError::TooManyRequests);
    assert!(!format!("{error} {error:?}").contains("secret"));
}

#[tokio::test]
async fn every_refusal_has_its_own_message() {
    let cases = [
        (400, json!({}), ProviderError::Refused(400)),
        (
            400,
            json!({"code": "context_length_exceeded"}),
            ProviderError::TooLong,
        ),
        (401, json!({"message": "sk-leak"}), ProviderError::Key),
        (403, json!({}), ProviderError::Key),
        (402, json!({}), ProviderError::NoCredit),
        (404, json!({}), ProviderError::ModelNotFound),
        (413, json!({}), ProviderError::TooLong),
        (429, json!({}), ProviderError::TooManyRequests),
        (
            429,
            json!({"type": "insufficient_quota"}),
            ProviderError::NoCredit,
        ),
        (500, json!({}), ProviderError::ServerTrouble),
        (503, json!({}), ProviderError::ServerTrouble),
    ];
    for (status, error, expected) in cases {
        let server =
            serve(ResponseTemplate::new(status).set_body_json(json!({"error": error}))).await;
        let got = ask(&model(&server), &hello(), TOOLS).await.error();
        assert_eq!(got, expected, "{status}");
        assert!(BUILD_STRINGS.contains(&got.user_message()));
        assert_eq!(requests(&server).await.len(), 1, "{status}");
    }
}

#[tokio::test]
async fn only_a_clear_refusal_with_a_short_wait_is_sent_again() {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(any())
        .respond_with(stream(events(&[finish("stop")])))
        .mount(&server)
        .await;
    ask(&model(&server), &hello(), TOOLS).await.answer();
    assert_eq!(requests(&server).await.len(), 2);

    for (status, wait, tries) in [
        (503, "1", 3),
        (429, "3600", 1),
        (429, "soon", 1),
        (500, "1", 1),
    ] {
        let server = serve(ResponseTemplate::new(status).insert_header("retry-after", wait)).await;
        ask(&model(&server), &hello(), TOOLS).await.error();
        assert_eq!(requests(&server).await.len(), tries, "{status} {wait}");
    }
}

#[tokio::test]
async fn a_redirect_and_a_dead_server_are_reported() {
    let server =
        serve(ResponseTemplate::new(307).insert_header("location", "https://elsewhere.example/"))
            .await;
    let outcome = ask(&model(&server), &hello(), TOOLS).await;
    assert_eq!(outcome.error(), ProviderError::Blocked);

    // A port with nobody behind it.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let proof = PolicyConfig::open_for_tests(false).open_mode().unwrap();
    let client = OpenHttpClient::for_loopback(proof, &format!("http://127.0.0.1:{port}")).unwrap();
    let gone = OpenAiModel::new(client, key(), "model-a").unwrap();
    let outcome = ask(&gone, &hello(), TOOLS).await;
    assert_eq!(outcome.error(), ProviderError::Unreachable);
}

#[tokio::test]
async fn models_are_listed_within_limits_and_model_ids_are_checked() {
    let mut data: Vec<Value> = vec![
        json!({"id": "bad id"}),
        json!({"id": "x".repeat(300)}),
        json!({"id": 5}),
    ];
    data.extend((0..600).map(|i| json!({"id": format!("m{i}")})));
    let server = serve(ResponseTemplate::new(200).set_body_json(json!({"data": data}))).await;
    let ids = list_models(&client(&server), &key()).await.unwrap();
    assert_eq!((ids.len(), ids[0].as_str()), (500, "m0"));
    assert_eq!(requests(&server).await[0].url.path(), "/models");

    let huge = json!({"data": [], "pad": "a".repeat(2 * 1024 * 1024)});
    let server = serve(ResponseTemplate::new(200).set_body_json(huge)).await;
    assert_eq!(
        list_models(&client(&server), &key()).await,
        Err(ProviderError::BadAnswer)
    );
    for id in ["", "two words", "line\nbreak"] {
        assert!(OpenAiModel::new(client(&server), key(), id).is_err());
    }
}
