//! Helpers for the two protocol test files.
#![allow(dead_code)]

use evren_policy::{config::PolicyConfig, http::open::OpenHttpClient};
use evren_providers::{
    Answer, Delta, Message, ProviderError, ProviderKey, ProviderModel, ToolCall,
};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers::any};

pub const KEY: &str = "sk-test-secret-value";

pub const TOOLS: &[u8] = br#"[{"function":{"description":"Reads a file.","name":"read_file","parameters":{"properties":{"path":{"type":"string"}},"type":"object"}},"type":"function"},{"function":{"description":"Lists a folder.","name":"list_dir","parameters":{"type":"object"}},"type":"function"}]"#;

pub fn client(server: &MockServer) -> OpenHttpClient {
    let proof = PolicyConfig::open_for_tests(false).open_mode().unwrap();
    OpenHttpClient::for_loopback(proof, &server.uri()).unwrap()
}

pub fn key() -> ProviderKey {
    ProviderKey::new(KEY).unwrap()
}

pub fn stream(body: impl Into<Vec<u8>>) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.into(), "text/event-stream")
}

/// A server that always answers with `response`.
pub async fn serve(response: ResponseTemplate) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(response)
        .mount(&server)
        .await;
    server
}

pub async fn requests(server: &MockServer) -> Vec<Request> {
    server.received_requests().await.unwrap()
}

pub fn body(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

/// What one request gave: the result, the shown text and the reasoning.
pub struct Outcome {
    pub result: Result<Answer, ProviderError>,
    pub text: String,
    pub reasoning: String,
}

impl Outcome {
    pub fn answer(self) -> Answer {
        match self.result {
            Ok(answer) => answer,
            Err(error) => panic!("{error:?}"),
        }
    }

    pub fn error(&self) -> ProviderError {
        match &self.result {
            Ok(_) => panic!("the request should have failed"),
            Err(error) => *error,
        }
    }
}

pub async fn ask(model: &dyn ProviderModel, messages: &[Message], tools: &[u8]) -> Outcome {
    let (mut text, mut reasoning) = (String::new(), String::new());
    let result = model
        .complete(messages, tools, &mut |delta| match delta {
            Delta::Text(piece) => text.push_str(piece),
            Delta::Reasoning(piece) => reasoning.push_str(piece),
        })
        .await;
    Outcome {
        result,
        text,
        reasoning,
    }
}

pub fn hello() -> Vec<Message> {
    vec![
        Message::System("Kısa yaz.".into()),
        Message::User("Merhaba".into()),
    ]
}

pub fn call(id: &str, name: &str, arguments: Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments,
    }
}

/// A conversation with two tool calls and their results.
pub fn after_tools() -> Vec<Message> {
    let mut messages = hello();
    messages.extend([
        Message::Assistant {
            content: Some("Bakıyorum.".into()),
            tool_calls: vec![
                call("c1", "read_file", json!({"path": "a.txt"})),
                call("c2", "list_dir", json!({})),
            ],
        },
        Message::Tool {
            tool_call_id: "c1".into(),
            content: "içerik".into(),
        },
        Message::Tool {
            tool_call_id: "c2".into(),
            content: "a.txt".into(),
        },
    ]);
    messages
}
