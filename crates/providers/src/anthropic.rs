//! Any server that speaks the Anthropic Messages protocol.
//!
//! `POST {address}/messages`, streamed, with `x-api-key` and
//! `anthropic-version`. No field names the user or this program.
//!
//! Thinking blocks are shown as reasoning and not sent back: the protocol
//! accepts an assistant turn without any of them.

use std::collections::{HashMap, HashSet};

use evren_policy::http::{
    HeaderMap,
    header::{ACCEPT, CONTENT_TYPE, HeaderName, HeaderValue},
    open::OpenHttpClient,
};
use serde_json::{Value, json};

use crate::{
    Answer, Completion, Delta, Message, ProviderError, ProviderKey, ProviderModel,
    net::{self, Calls, Events, Tool},
};

const VERSION: &str = "2023-06-01";
/// The protocol requires a limit on the answer.
const DEFAULT_MAX_TOKENS: u32 = 8192;

/// One model on one Anthropic-compatible server.
pub struct AnthropicModel {
    client: OpenHttpClient,
    key: ProviderKey,
    model: String,
    max_tokens: u32,
}

fn headers(key: &ProviderKey) -> Result<HeaderMap, ProviderError> {
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("x-api-key"),
        net::secret_header(key.expose())?,
    );
    headers.insert(
        HeaderName::from_static("anthropic-version"),
        HeaderValue::from_static(VERSION),
    );
    Ok(headers)
}

/// The model ids the server offers, at most 500 (the first page).
pub async fn list_models(
    client: &OpenHttpClient,
    key: &ProviderKey,
) -> Result<Vec<String>, ProviderError> {
    net::models(client, "models?limit=500", headers(key)?).await
}

impl AnthropicModel {
    pub fn new(
        client: OpenHttpClient,
        key: ProviderKey,
        model: impl Into<String>,
    ) -> Result<Self, ProviderError> {
        let model = model.into();
        if !net::valid_model(&model) {
            return Err(ProviderError::ModelNotFound);
        }
        Ok(Self {
            client,
            key,
            model,
            max_tokens: DEFAULT_MAX_TOKENS,
        })
    }

    /// For a model that allows fewer or more tokens in one answer.
    pub fn with_max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = max_tokens;
        self
    }

    fn body(&self, messages: &[Message], tools: &[Tool]) -> Vec<u8> {
        let (system, messages) = conversation(messages);
        let mut body = json!({
            "model": self.model,
            "max_tokens": self.max_tokens,
            "messages": messages,
            "stream": true,
        });
        if !system.is_empty() {
            body["system"] = Value::String(system);
        }
        if !tools.is_empty() {
            body["tools"] = tools
                .iter()
                .map(|tool| {
                    json!({
                        "name": tool.name,
                        "description": tool.description,
                        "input_schema": tool.parameters,
                    })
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
        let mut events = Events::open(&self.client, "messages", headers, body).await?;

        let mut turn = Turn::default();
        loop {
            let event: Value = serde_json::from_str(&events.next().await?)
                .map_err(|_| ProviderError::BadAnswer)?;
            match event["type"].as_str() {
                Some("message_stop") => break,
                Some("error") => return Err(net::in_stream(&event["error"])),
                Some(kind) => turn.apply(kind, &event, on_delta)?,
                None => return Err(ProviderError::BadAnswer),
            }
        }
        turn.finish(&offered)
    }
}

impl ProviderModel for AnthropicModel {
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

/// The answer as it arrives.
#[derive(Default)]
struct Turn {
    text: String,
    calls: Calls,
    /// Tool blocks that are not closed yet.
    open: HashSet<u64>,
    /// The `input` a tool block started with, used if no pieces follow.
    start_input: HashMap<u64, String>,
    stop_reason: Option<String>,
}

impl Turn {
    /// One event. Unknown events, blocks and deltas are ignored.
    fn apply(
        &mut self,
        kind: &str,
        event: &Value,
        on_delta: &mut (dyn FnMut(Delta<'_>) + Send),
    ) -> Result<(), ProviderError> {
        let index = || event["index"].as_u64().ok_or(ProviderError::BadAnswer);
        match kind {
            "content_block_start" => {
                let block = &event["content_block"];
                match block["type"].as_str() {
                    Some("text") => self.show(&block["text"], on_delta),
                    Some("thinking") => think(&block["thinking"], on_delta),
                    Some("tool_use") => {
                        let index = index()?;
                        if self.calls.contains(index) {
                            return Err(ProviderError::BadAnswer);
                        }
                        self.calls.add(
                            index,
                            block["id"].as_str(),
                            block["name"].as_str(),
                            None,
                        )?;
                        self.open.insert(index);
                        let input = &block["input"];
                        if input.as_object().is_some_and(|input| !input.is_empty()) {
                            self.start_input.insert(index, input.to_string());
                        }
                    }
                    _ => {}
                }
            }
            "content_block_delta" => {
                let delta = &event["delta"];
                match delta["type"].as_str() {
                    Some("text_delta") => self.show(&delta["text"], on_delta),
                    Some("thinking_delta") => think(&delta["thinking"], on_delta),
                    Some("input_json_delta") => {
                        let index = index()?;
                        // Other kinds of block stream input too; those are not ours.
                        if self.calls.contains(index) {
                            if !self.open.contains(&index) {
                                return Err(ProviderError::BadAnswer);
                            }
                            let piece = delta["partial_json"]
                                .as_str()
                                .ok_or(ProviderError::BadAnswer)?;
                            self.calls.add(index, None, None, Some(piece))?;
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let index = index()?;
                if self.open.remove(&index)
                    && self.calls.has_no_arguments(index)
                    && let Some(input) = self.start_input.remove(&index)
                {
                    self.calls.add(index, None, None, Some(&input))?;
                }
            }
            "message_delta" => {
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    self.stop_reason = Some(reason.to_owned());
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn show(&mut self, piece: &Value, on_delta: &mut (dyn FnMut(Delta<'_>) + Send)) {
        if let Some(piece) = piece.as_str().filter(|piece| !piece.is_empty()) {
            on_delta(Delta::Text(piece));
            self.text.push_str(piece);
        }
    }

    fn finish(self, offered: &[Tool]) -> Result<Answer, ProviderError> {
        let complete = match self.stop_reason.as_deref() {
            None => return Err(ProviderError::BadAnswer),
            Some("tool_use") if self.calls.is_empty() => return Err(ProviderError::BadAnswer),
            Some("tool_use") if self.open.is_empty() => true,
            Some("end_turn" | "stop_sequence") if self.calls.is_empty() => true,
            Some("tool_use" | "end_turn" | "stop_sequence") => {
                return Err(ProviderError::BadAnswer);
            }
            // `max_tokens`, `refusal`, `pause_turn` and anything newer.
            Some(_) => false,
        };
        net::answer(self.text, self.calls, offered, complete)
    }
}

fn think(piece: &Value, on_delta: &mut (dyn FnMut(Delta<'_>) + Send)) {
    if let Some(piece) = piece.as_str().filter(|piece| !piece.is_empty()) {
        on_delta(Delta::Reasoning(piece));
    }
}

/// The system prompt, and the messages with alternating roles: what follows a
/// message of the same role joins it, so tool results share one user message.
fn conversation(messages: &[Message]) -> (String, Vec<Value>) {
    let mut system: Vec<&str> = Vec::new();
    let mut turns: Vec<(&str, Vec<Value>)> = Vec::new();
    for message in messages {
        let (role, blocks) = match message {
            Message::System(content) => {
                system.push(content);
                continue;
            }
            Message::User(content) => ("user", text_block(content).into_iter().collect()),
            Message::Assistant {
                content,
                tool_calls,
            } => {
                let mut blocks: Vec<Value> = content
                    .as_deref()
                    .and_then(text_block)
                    .into_iter()
                    .collect();
                blocks.extend(tool_calls.iter().map(|call| {
                    json!({
                        "type": "tool_use",
                        "id": call.id,
                        "name": call.name,
                        "input": call.arguments,
                    })
                }));
                ("assistant", blocks)
            }
            Message::Tool {
                tool_call_id,
                content,
            } => (
                "user",
                vec![json!({
                    "type": "tool_result",
                    "tool_use_id": tool_call_id,
                    "content": content,
                })],
            ),
        };
        match turns.last_mut() {
            _ if blocks.is_empty() => {}
            Some((last, content)) if *last == role => content.extend(blocks),
            _ => turns.push((role, blocks)),
        }
    }
    let messages = turns
        .into_iter()
        .map(|(role, content)| json!({"role": role, "content": content}))
        .collect();
    (system.join("\n\n"), messages)
}

/// The protocol refuses a text block with nothing but white space.
fn text_block(text: &str) -> Option<Value> {
    (!text.trim().is_empty()).then(|| json!({"type": "text", "text": text}))
}
