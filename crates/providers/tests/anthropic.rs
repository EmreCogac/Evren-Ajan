mod common;

use common::*;
use evren_providers::{
    BUILD_STRINGS, Message, ProviderError, ProviderModel,
    anthropic::{AnthropicModel, list_models},
};
use serde_json::{Value, json};
use wiremock::{MockServer, ResponseTemplate};

fn model(server: &MockServer) -> AnthropicModel {
    AnthropicModel::new(client(server), key(), "model-b").unwrap()
}

fn events(events: &[Value]) -> String {
    events
        .iter()
        .map(|e| {
            format!(
                "event: {}\ndata: {e}\n\n",
                e["type"].as_str().unwrap_or("x")
            )
        })
        .collect()
}

fn start(index: u64, block: Value) -> Value {
    json!({"type": "content_block_start", "index": index, "content_block": block})
}

fn tool(index: u64, id: &str, name: &str) -> Value {
    start(
        index,
        json!({"type": "tool_use", "id": id, "name": name, "input": {}}),
    )
}

fn delta(index: u64, delta: Value) -> Value {
    json!({"type": "content_block_delta", "index": index, "delta": delta})
}

fn input(index: u64, partial: &str) -> Value {
    delta(
        index,
        json!({"type": "input_json_delta", "partial_json": partial}),
    )
}

fn stop(index: u64) -> Value {
    json!({"type": "content_block_stop", "index": index})
}

fn end(reason: &str) -> [Value; 2] {
    [
        json!({"type": "message_delta", "delta": {"stop_reason": reason}, "usage": {}}),
        json!({"type": "message_stop"}),
    ]
}

async fn outcome(body: impl Into<Vec<u8>>) -> Outcome {
    let server = serve(stream(body)).await;
    ask(&model(&server), &hello(), TOOLS).await
}

#[tokio::test]
async fn text_and_thinking_are_streamed_and_the_request_is_exact() {
    let mut all = vec![
        json!({"type": "message_start", "message": {"id": "m", "content": []}}),
        json!({"type": "ping"}),
        start(
            0,
            json!({"type": "thinking", "thinking": "", "signature": ""}),
        ),
        delta(0, json!({"type": "thinking_delta", "thinking": "düşünce"})),
        delta(0, json!({"type": "signature_delta", "signature": "abc"})),
        stop(0),
        start(1, json!({"type": "text", "text": ""})),
        delta(1, json!({"type": "text_delta", "text": "Mer"})),
        delta(1, json!({"type": "text_delta", "text": "haba 🙂"})),
        stop(1),
        json!({"type": "something_new", "delta": "not an object"}),
        start(
            2,
            json!({"type": "server_tool_use", "id": "s", "name": "web", "input": {}}),
        ),
        input(2, "{"),
    ];
    all.extend(end("end_turn"));
    let server = serve(stream(format!(": keep-alive\n\n{}", events(&all)))).await;
    let model = model(&server);
    assert_eq!(model.model_id(), "model-b");

    let outcome = ask(&model, &hello(), TOOLS).await;
    assert_eq!(outcome.text, "Merhaba 🙂");
    assert_eq!(outcome.reasoning, "düşünce");
    let answer = outcome.answer();
    assert_eq!(answer.text, "Merhaba 🙂");
    assert!(answer.tool_calls.is_empty() && !answer.cut_off);

    let request = &requests(&server).await[0];
    assert_eq!(request.url.path(), "/messages");
    assert_eq!(request.headers["x-api-key"].to_str().unwrap(), KEY);
    assert_eq!(
        request.headers["anthropic-version"].to_str().unwrap(),
        "2023-06-01"
    );
    assert!(!request.headers.contains_key("authorization"));
    assert!(!request.headers.contains_key("user-agent"));
    assert!(!String::from_utf8_lossy(&request.body).contains(KEY));
    assert_eq!(
        common::body(request),
        json!({
            "model": "model-b",
            "max_tokens": 8192,
            "system": "Kısa yaz.",
            "messages": [
                {"role": "user", "content": [{"type": "text", "text": "Merhaba"}]},
            ],
            "tools": [
                {"name": "read_file", "description": "Reads a file.",
                 "input_schema": {"type": "object", "properties": {"path": {"type": "string"}}}},
                {"name": "list_dir", "description": "Lists a folder.",
                 "input_schema": {"type": "object"}},
            ],
            "stream": true,
        })
    );
}

#[tokio::test]
async fn several_tool_calls_and_a_round_trip_keep_the_roles_alternating() {
    let mut all = vec![
        tool(0, "c1", "read_file"),
        input(0, ""),
        input(0, "{\"path\":"),
        input(0, " \"a.txt\"}"),
        stop(0),
        tool(1, "c2", "list_dir"),
        stop(1),
        // Some servers put the whole input in the start event.
        start(
            2,
            json!({"type": "tool_use", "id": "c3", "name": "read_file",
                        "input": {"path": "b"}}),
        ),
        stop(2),
    ];
    all.extend(end("tool_use"));
    let server = serve(stream(events(&all))).await;
    let model = model(&server).with_max_tokens(100);
    let answer = ask(&model, &hello(), TOOLS).await.answer();
    assert!(!answer.cut_off);
    assert!(
        answer.tool_calls
            == [
                call("c1", "read_file", json!({"path": "a.txt"})),
                call("c2", "list_dir", json!({})),
                call("c3", "read_file", json!({"path": "b"})),
            ]
    );

    let mut messages = after_tools();
    messages.extend([
        Message::User("devam".into()),
        Message::Assistant {
            content: Some("  ".into()),
            tool_calls: Vec::new(),
        },
        Message::User("lütfen".into()),
    ]);
    ask(&model, &messages, TOOLS).await.answer();
    let sent = common::body(&requests(&server).await[1]);
    assert_eq!(sent["max_tokens"], 100);
    assert_eq!(
        sent["messages"],
        json!([
            {"role": "user", "content": [{"type": "text", "text": "Merhaba"}]},
            {"role": "assistant", "content": [
                {"type": "text", "text": "Bakıyorum."},
                {"type": "tool_use", "id": "c1", "name": "read_file", "input": {"path": "a.txt"}},
                {"type": "tool_use", "id": "c2", "name": "list_dir", "input": {}},
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "c1", "content": "içerik"},
                {"type": "tool_result", "tool_use_id": "c2", "content": "a.txt"},
                {"type": "text", "text": "devam"},
                {"type": "text", "text": "lütfen"},
            ]},
        ])
    );
}

#[tokio::test]
async fn an_answer_that_stopped_early_runs_no_tool() {
    for reason in [
        "max_tokens",
        "refusal",
        "pause_turn",
        "model_context_window_exceeded",
    ] {
        let mut all = vec![
            start(0, json!({"type": "text", "text": "yarım"})),
            stop(0),
            tool(1, "c1", "list_dir"),
            stop(1),
            tool(2, "c2", "read_file"),
            input(2, "{\"pa"),
        ];
        all.extend(end(reason));
        let answer = outcome(events(&all)).await.answer();
        assert!(answer.cut_off && answer.tool_calls.is_empty(), "{reason}");
        assert_eq!(answer.text, "yarım");
    }
}

#[tokio::test]
async fn a_broken_stream_gives_no_call() {
    let whole = [tool(0, "c1", "list_dir"), stop(0)];
    // The connection ends in the middle of a call, or before `message_stop`.
    for body in [
        events(&[tool(0, "c1", "read_file"), input(0, "{\"pa")]),
        events(&[whole.as_slice(), &end("tool_use")[..1]].concat()),
        String::new(),
    ] {
        assert_eq!(outcome(body).await.error(), ProviderError::Interrupted);
    }

    let with_end = |events: &[Value], reason| [events, &end(reason)].concat();
    let many: Vec<Value> = (0..33)
        .flat_map(|i| [tool(i, &format!("c{i}"), "list_dir"), stop(i)])
        .collect();
    let half = "a".repeat(600 * 1024);
    for all in [
        with_end(&whole, "end_turn"),
        with_end(&[], "tool_use"),
        vec![json!({"type": "message_stop"})],
        vec![json!({"no_type": true})],
        with_end(&[tool(0, "c1", "list_dir")], "tool_use"),
        with_end(&[tool(0, "c1", "format_disk"), stop(0)], "tool_use"),
        with_end(
            &[tool(0, "c1", "read_file"), input(0, "{\"pa"), stop(0)],
            "tool_use",
        ),
        with_end(
            &[tool(0, "c1", "list_dir"), stop(0), input(0, "{}")],
            "tool_use",
        ),
        with_end(
            &[
                tool(0, "c1", "list_dir"),
                tool(0, "c1", "list_dir"),
                stop(0),
            ],
            "tool_use",
        ),
        with_end(
            &[whole.as_slice(), &[tool(1, "c1", "list_dir"), stop(1)]].concat(),
            "tool_use",
        ),
        with_end(&many, "tool_use"),
        with_end(
            &[tool(0, "c1", "read_file"), input(0, &half), input(0, &half)],
            "tool_use",
        ),
    ] {
        assert_eq!(
            outcome(events(&all)).await.error(),
            ProviderError::BadAnswer
        );
    }

    for body in [
        "data: {not json}\n\n".to_owned(),
        "data: [DONE]\n\n".to_owned(),
        format!("data: {}", "a".repeat(2 * 1024 * 1024)),
    ] {
        assert_eq!(outcome(body).await.error(), ProviderError::BadAnswer);
    }
}

#[tokio::test]
async fn errors_in_the_stream_and_refusals_are_classified() {
    for (kind, expected) in [
        ("overloaded_error", ProviderError::ServerTrouble),
        ("rate_limit_error", ProviderError::TooManyRequests),
        ("billing_error", ProviderError::NoCredit),
        ("authentication_error", ProviderError::Key),
        ("brand_new_error", ProviderError::ServerTrouble),
    ] {
        let body = events(&[json!({"type": "error", "error": {"type": kind, "message": "x"}})]);
        assert_eq!(outcome(body).await.error(), expected, "{kind}");
    }

    let invalid = "invalid_request_error";
    for (status, kind, message, expected) in [
        (400, invalid, "secret", ProviderError::Refused(400)),
        (
            400,
            invalid,
            "prompt is too long: 9 > 8",
            ProviderError::TooLong,
        ),
        (401, "authentication_error", "secret", ProviderError::Key),
        (402, "billing_error", "secret", ProviderError::NoCredit),
        (
            404,
            "not_found_error",
            "secret",
            ProviderError::ModelNotFound,
        ),
        (413, "request_too_large", "secret", ProviderError::TooLong),
        (
            429,
            "rate_limit_error",
            "secret",
            ProviderError::TooManyRequests,
        ),
        (
            529,
            "overloaded_error",
            "secret",
            ProviderError::ServerTrouble,
        ),
    ] {
        let server =
            serve(ResponseTemplate::new(status).set_body_json(
                json!({"type": "error", "error": {"type": kind, "message": message}}),
            ))
            .await;
        let got = ask(&model(&server), &hello(), TOOLS).await.error();
        assert_eq!(got, expected, "{status}");
        assert!(BUILD_STRINGS.contains(&got.user_message()));
        assert!(!format!("{got} {got:?}").contains("secret"));
        assert_eq!(requests(&server).await.len(), 1, "{status}");
    }
}

#[tokio::test]
async fn models_are_listed() {
    let server = serve(
        ResponseTemplate::new(200)
            .set_body_json(json!({"data": [{"id": "one"}, {"id": "two"}], "has_more": false})),
    )
    .await;
    let ids = list_models(&client(&server), &key()).await.unwrap();
    assert_eq!(ids, ["one", "two"]);
    let request = &requests(&server).await[0];
    assert_eq!(request.url.path(), "/models");
    assert_eq!(request.url.query(), Some("limit=500"));
    assert_eq!(request.headers["x-api-key"].to_str().unwrap(), KEY);
    assert!(AnthropicModel::new(client(&server), key(), "a b").is_err());
}
