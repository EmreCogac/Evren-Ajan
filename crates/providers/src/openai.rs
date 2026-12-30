//! Any server that speaks the OpenAI chat completions protocol.
//!
//! `POST {address}/chat/completions`, streamed, with `Authorization: Bearer`
//! and `store: false`. No field names the user or this program.

use evren_policy::http::{
    HeaderMap,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue},
    open::OpenHttpClient,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    Answer, Completion, Delta, Message, ProviderError, ProviderKey, ProviderModel,
    net::{self, Calls, Events, Tool},
};

/// One model on one OpenAI-compatible server.
pub struct OpenAiModel {
    client: OpenHttpClient,
    key: ProviderKey,
    model: String,
}

fn headers(key: &ProviderKey) -> Result<HeaderMap, ProviderError> {
    let mut headers = HeaderMap::new();
    headers.insert(AUTHORIZATION, net::bearer(key)?);
    Ok(headers)
}

/// The model ids the server offers, at most 500.
pub async fn list_models(
    client: &OpenHttpClient,
    key: &ProviderKey,
) -> Result<Vec<String>, ProviderError> {
    net::models(client, "models", headers(key)?).await
}

impl OpenAiModel {
    pub fn new(
        client: OpenHttpClient,
        key: ProviderKey,
        model: impl Into<String>,
    ) -> Result<Self, ProviderError> {
        let model = model.into();
        if !net::valid_model(&model) {
            return Err(ProviderError::ModelNotFound);
        }
        Ok(Self { client, key, model })
    }

    fn body(&self, messages: &[Message], tools: &[Tool]) -> Vec<u8> {
        let mut body = json!({
            "model": self.model,
            "messages": messages.iter().map(wire).collect::<Vec<_>>(),
            "stream": true,
            "store": false,
        });
        if !tools.is_empty() {
            body["tools"] = tools
                .iter()
                .map(|tool| {
                    json!({"type": "function", "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.parameters,
                    }})
                })
                .collect();
        }
        body.to_string().into_bytes()
    }

    async fn ask(
        &self,
        messages: &[Message],
        tools_json: &[u8],
        on_delta: &mut (dyn FnMut(Delta<'_>) + Send),
    ) -> Result<Answer, ProviderError> {
        let offered = net::tools(tools_json)?;
        let mut headers = headers(&self.key)?;
        headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let body = self.body(messages, &offered);
        let mut events = Events::open(&self.client, "chat/completions", headers, body).await?;

        let mut text = String::new();
        let mut calls = Calls::default();
        let mut finish: Option<String> = None;
        loop {
            let data = events.next().await?;
            if data.trim() == "[DONE]" {
                break;
            }
            let chunk: Chunk = serde_json::from_str(&data).map_err(|_| ProviderError::BadAnswer)?;
            if let Some(error) = chunk.error {
                return Err(net::in_stream(&error));
            }
            let Some(choice) = chunk.choices.unwrap_or_default().into_iter().next() else {
                continue;
            };
            let delta = choice.delta.unwrap_or_default();
            if let Some(reasoning) =
                non_empty(delta.reasoning).or_else(|| non_empty(delta.reasoning_content))
            {
                on_delta(Delta::Reasoning(&reasoning));
            }
            for piece in [delta.content, delta.refusal]
                .into_iter()
                .filter_map(non_empty)
            {
                on_delta(Delta::Text(&piece));
                text.push_str(&piece);
            }
            for call in delta.tool_calls.unwrap_or_default() {
                if finish.is_some() {
                    return Err(ProviderError::BadAnswer);
                }
                // Without the index two calls could be glued together.
                let index = call.index.ok_or(ProviderError::BadAnswer)?;
                let function = call.function.unwrap_or_default();
                calls.add(
                    index,
                    call.id.as_deref(),
                    function.name.as_deref(),
                    function.arguments.as_deref(),
                )?;
            }
            if let Some(reason) = non_empty(choice.finish_reason) {
                if finish.as_ref().is_some_and(|known| *known != reason) {
                    return Err(ProviderError::BadAnswer);
                }
                finish = Some(reason);
            }
        }

        // Some compatible servers end a turn with tool calls with `stop`.
        let complete = match finish.as_deref() {
            None => return Err(ProviderError::BadAnswer),
            Some("tool_calls") if calls.is_empty() => return Err(ProviderError::BadAnswer),
            Some("tool_calls" | "stop") => true,
            Some(_) => false,
        };
        net::answer(text, calls, &offered, complete)
    }
}

impl ProviderModel for OpenAiModel {
    fn model_id(&self) -> &str {
        &self.model
    }

    fn complete<'a>(
        &'a self,
        messages: &'a [Message],
        tools_json: &'a [u8],
        on_delta: &'a mut (dyn FnMut(Delta<'_>) + Send),
    ) -> Completion<'a> {
        Box::pin(self.ask(messages, tools_json, on_delta))
    }
}

fn wire(message: &Message) -> Value {
    match message {
        Message::System(content) => json!({"role": "system", "content": content}),
        Message::User(content) => json!({"role": "user", "content": content}),
        Message::Assistant {
            content,
            tool_calls,
        } if tool_calls.is_empty() => {
            // Without calls the protocol wants a string.
            json!({"role": "assistant", "content": content.as_deref().unwrap_or_default()})
        }
        Message::Assistant {
            content,
            tool_calls,
        } => json!({
            "role": "assistant",
            "content": content,
            "tool_calls": tool_calls
                .iter()
                .map(|call| json!({"id": call.id, "type": "function", "function": {
                    "name": call.name,
                    "arguments": call.arguments.to_string(),
                }}))
                .collect::<Vec<_>>(),
        }),
        Message::Tool {
            tool_call_id,
            content,
        } => json!({"role": "tool", "tool_call_id": tool_call_id, "content": content}),
    }
}

fn non_empty(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.is_empty())
}

#[derive(Deserialize)]
struct Chunk {
    choices: Option<Vec<Choice>>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct Choice {
    delta: Option<ChoiceDelta>,
    finish_reason: Option<String>,
}

#[derive(Default, Deserialize)]
struct ChoiceDelta {
    content: Option<String>,
    refusal: Option<String>,
    reasoning: Option<String>,
    reasoning_content: Option<String>,
    tool_calls: Option<Vec<CallPiece>>,
}

#[derive(Deserialize)]
struct CallPiece {
    index: Option<u64>,
    id: Option<String>,
    function: Option<FunctionPiece>,
}

#[derive(Default, Deserialize)]
struct FunctionPiece {
    name: Option<String>,
    arguments: Option<String>,
}
