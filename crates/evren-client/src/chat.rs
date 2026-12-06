//! Streaming `POST /v1/chat/completions` client.
//!
//! [`crate::client::EvrenClient::chat_stream`] sends the request through the
//! same policy-backed transport as every other call and returns a
//! [`ChatStream`]. The stream reads the response incrementally (bounded SSE
//! parser, see [`crate::sse`]) and yields one [`ChatDelta`] per chunk.
//!
//! Behaviour that follows `AGENTS.md` §6:
//! - `delta.reasoning` and `delta.reasoning_content` are both read.
//! - `:` keep-alive comment lines are skipped by the SSE parser.
//! - A single read may wait at least [`READ_TIMEOUT`] (120 s) for new bytes.
//! - Unless the caller turns thinking off, `max_tokens` is at least 2048.
//! - `<think>` / `</think>` in outgoing message text is escaped with
//!   [`crate::escape::escape_think_tags`].
//!
//! A stream only ends cleanly when the `[DONE]` sentinel arrives. A closed
//! connection, a read error, or a timeout before that is reported as an error,
//! never as a normal end, so a cut-off answer cannot be mistaken for a full
//! one. Tool call fragments are passed through untouched; they are put
//! together by [`crate::tool_calls`]. A fragment without an `index` is a
//! malformed stream, because the position in a chunk cannot identify a call.
//!
//! No `Debug` or error output contains message text, stream content, or the
//! API key.

use std::{collections::VecDeque, fmt, time::Duration};

use evren_policy::http::header::{ACCEPT, CONTENT_TYPE, HeaderValue, RETRY_AFTER};
use evren_policy::http::{HeaderMap, Method};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::value::RawValue;
use thiserror::Error;
use tokio::time::timeout;

use crate::client::error_code;
use crate::error::{EvrenError, RetryAfter};
use crate::escape::escape_think_tags;
use crate::quota::{DAILY_REMAINING_TOKENS_HEADER, remaining_tokens};
use crate::retry::{BodyRead, read_limited};
use crate::sse::{SseEvent, SseParser};
use crate::transport::{BodyStream, Transport, TransportRequest};

/// Longest time one read may wait for bytes. Keep-alive comments count as bytes.
pub const READ_TIMEOUT: Duration = Duration::from_secs(120);
/// Smallest `max_tokens` sent for thinking models.
pub const MIN_THINKING_MAX_TOKENS: u32 = 2048;
/// `max_tokens` used when the caller sets none and thinking is not disabled.
pub const DEFAULT_MAX_TOKENS: u32 = 4096;
/// Most bytes accepted from one stream before it is treated as malformed.
pub const MAX_STREAM_BYTES: usize = 32 * 1024 * 1024;
/// Most bytes read from an error response body, which is only searched for a code.
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ChatError {
    /// The gateway or the connection failed before or while answering.
    #[error(transparent)]
    Api(#[from] EvrenError),
    /// The connection closed or failed before the stream was complete.
    #[error("chat stream ended before it was complete")]
    Interrupted,
    /// No bytes arrived within [`READ_TIMEOUT`].
    #[error("chat stream read timed out")]
    TimedOut,
    /// The stream broke the expected format or a size limit.
    #[error("chat stream was malformed")]
    Malformed,
    /// The request could not be built from the given values.
    #[error("invalid chat request")]
    InvalidRequest,
}

impl ChatError {
    /// Returns a short, plain Turkish message that is safe to show to a user.
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Api(error) => error.user_message(),
            Self::Interrupted => {
                "EVREN ile bağlantı yanıt bitmeden koptu. Yanıt eksik kalmış olabilir; lütfen tekrar deneyin."
            }
            Self::TimedOut => {
                "EVREN uzun süre yanıt vermedi. Lütfen bağlantını kontrol edip tekrar dene."
            }
            Self::Malformed => {
                "EVREN beklenmeyen bir yanıt akışı gönderdi. Lütfen daha sonra tekrar deneyin."
            }
            Self::InvalidRequest => {
                "İstek hazırlanamadı. Lütfen girdiyi kontrol edip tekrar deneyin."
            }
        }
    }
}

/// A tool invocation the assistant made in an earlier turn.
#[derive(Clone, PartialEq, Eq)]
pub struct ChatToolCall {
    pub id: String,
    pub name: String,
    /// The arguments as JSON text, exactly as sent on the wire.
    pub arguments: String,
}

impl Serialize for ChatToolCall {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Function<'a> {
            name: &'a str,
            arguments: &'a str,
        }

        #[derive(Serialize)]
        struct Wire<'a> {
            id: &'a str,
            #[serde(rename = "type")]
            kind: &'static str,
            function: Function<'a>,
        }

        Wire {
            id: &self.id,
            kind: "function",
            function: Function {
                name: &self.name,
                arguments: &self.arguments,
            },
        }
        .serialize(serializer)
    }
}

impl fmt::Debug for ChatToolCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatToolCall")
            .field("arguments_len", &self.arguments.len())
            .finish_non_exhaustive()
    }
}

/// One conversation entry in OpenAI-compatible wire form.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum ChatMessage {
    System {
        content: String,
    },
    User {
        content: String,
    },
    Assistant {
        content: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<ChatToolCall>,
    },
    Tool {
        tool_call_id: String,
        content: String,
    },
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self::System {
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self::User {
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self::Assistant {
            content: Some(content.into()),
            tool_calls: Vec::new(),
        }
    }

    pub fn tool_result(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self::Tool {
            tool_call_id: tool_call_id.into(),
            content: content.into(),
        }
    }

    /// Returns a copy whose free text has `<think>` tags escaped.
    fn escaped(&self) -> Self {
        match self {
            Self::System { content } => Self::System {
                content: escape_think_tags(content),
            },
            Self::User { content } => Self::User {
                content: escape_think_tags(content),
            },
            Self::Assistant {
                content,
                tool_calls,
            } => Self::Assistant {
                content: content.as_deref().map(escape_think_tags),
                tool_calls: tool_calls
                    .iter()
                    .map(|call| ChatToolCall {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        arguments: escape_think_tags(&call.arguments),
                    })
                    .collect(),
            },
            Self::Tool {
                tool_call_id,
                content,
            } => Self::Tool {
                tool_call_id: tool_call_id.clone(),
                content: escape_think_tags(content),
            },
        }
    }
}

impl fmt::Debug for ChatMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System { content } => f
                .debug_struct("System")
                .field("content_len", &content.len())
                .finish(),
            Self::User { content } => f
                .debug_struct("User")
                .field("content_len", &content.len())
                .finish(),
            Self::Assistant {
                content,
                tool_calls,
            } => f
                .debug_struct("Assistant")
                .field("content_len", &content.as_ref().map(String::len))
                .field("tool_calls", &tool_calls.len())
                .finish(),
            Self::Tool { content, .. } => f
                .debug_struct("Tool")
                .field("content_len", &content.len())
                .finish_non_exhaustive(),
        }
    }
}

/// A streaming chat completion request.
pub struct ChatRequest {
    model: String,
    messages: Vec<ChatMessage>,
    tools: Option<Box<RawValue>>,
    max_tokens: Option<u32>,
    thinking: Option<bool>,
}

impl ChatRequest {
    pub fn new(model: impl Into<String>, messages: Vec<ChatMessage>) -> Self {
        Self {
            model: model.into(),
            messages,
            tools: None,
            max_tokens: None,
            thinking: None,
        }
    }

    /// Sets the tool definitions from a JSON array, kept byte for byte.
    ///
    /// The bytes are not re-serialized, so identical definitions stay
    /// identical in every request and the server-side cache keeps working.
    /// An empty array means no tools.
    pub fn with_tools_json(mut self, json: &[u8]) -> Result<Self, ChatError> {
        let text = std::str::from_utf8(json).map_err(|_| ChatError::InvalidRequest)?;
        let trimmed = text.trim();
        if !trimmed.starts_with('[') {
            return Err(ChatError::InvalidRequest);
        }
        let raw = RawValue::from_string(text.to_owned()).map_err(|_| ChatError::InvalidRequest)?;
        let is_empty_array = trimmed[1..].trim_start().starts_with(']');
        self.tools = (!is_empty_array).then_some(raw);
        Ok(self)
    }

    /// Caps the answer length. Raised to [`MIN_THINKING_MAX_TOKENS`] unless
    /// thinking is turned off.
    pub fn with_max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = Some(max_tokens);
        self
    }

    /// `false` sends `thinking: false`. Without a call the model may think, so
    /// the larger `max_tokens` floor applies.
    pub fn with_thinking(mut self, enabled: bool) -> Self {
        self.thinking = Some(enabled);
        self
    }

    /// The `max_tokens` value that goes on the wire.
    pub fn effective_max_tokens(&self) -> Option<u32> {
        match self.thinking {
            Some(false) => self.max_tokens,
            _ => Some(self.max_tokens.map_or(DEFAULT_MAX_TOKENS, |value| {
                value.max(MIN_THINKING_MAX_TOKENS)
            })),
        }
    }

    fn to_body(&self) -> Result<Vec<u8>, ChatError> {
        if self.model.is_empty()
            || self.model.chars().any(char::is_control)
            || self.messages.is_empty()
        {
            return Err(ChatError::InvalidRequest);
        }

        #[derive(Serialize)]
        struct Wire<'a> {
            model: &'a str,
            messages: Vec<ChatMessage>,
            #[serde(skip_serializing_if = "Option::is_none")]
            tools: Option<&'a RawValue>,
            #[serde(skip_serializing_if = "Option::is_none")]
            max_tokens: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            thinking: Option<bool>,
            stream: bool,
        }

        serde_json::to_vec(&Wire {
            model: &self.model,
            messages: self.messages.iter().map(ChatMessage::escaped).collect(),
            tools: self.tools.as_deref(),
            max_tokens: self.effective_max_tokens(),
            thinking: (self.thinking == Some(false)).then_some(false),
            stream: true,
        })
        .map_err(|_| ChatError::InvalidRequest)
    }
}

impl fmt::Debug for ChatRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatRequest")
            .field("messages", &self.messages.len())
            .field("max_tokens", &self.effective_max_tokens())
            .finish_non_exhaustive()
    }
}

/// A fragment of a tool call, exactly as the server sent it.
#[derive(Clone, PartialEq, Eq)]
pub struct ToolCallDelta {
    pub index: u32,
    pub id: Option<String>,
    pub name: Option<String>,
    pub arguments: Option<String>,
}

impl fmt::Debug for ToolCallDelta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolCallDelta")
            .field("index", &self.index)
            .field("arguments_len", &self.arguments.as_ref().map(String::len))
            .finish_non_exhaustive()
    }
}

/// What one streamed chunk added to the answer.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ChatDelta {
    pub content: Option<String>,
    /// Thinking text from `reasoning` or `reasoning_content`.
    pub reasoning: Option<String>,
    pub tool_calls: Vec<ToolCallDelta>,
    pub finish_reason: Option<String>,
}

impl fmt::Debug for ChatDelta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatDelta")
            .field("content_len", &self.content.as_ref().map(String::len))
            .field("reasoning_len", &self.reasoning.as_ref().map(String::len))
            .field("tool_calls", &self.tool_calls.len())
            .field("has_finish_reason", &self.finish_reason.is_some())
            .finish()
    }
}

enum State {
    Open,
    Done,
    Failed(ChatError),
}

/// A live chat completion. Dropping it closes the connection.
pub struct ChatStream {
    /// Released as soon as the stream is done or failed.
    body: Option<Box<dyn BodyStream>>,
    parser: SseParser,
    events: VecDeque<SseEvent>,
    deferred: Option<ChatError>,
    state: State,
    received: usize,
    remaining_tokens: Option<u64>,
}

impl ChatStream {
    /// The daily token quota the server reported when the stream opened.
    pub fn remaining_tokens(&self) -> Option<u64> {
        self.remaining_tokens
    }

    /// True once the `[DONE]` sentinel was read. A failed or cut-off stream is
    /// never done.
    pub fn is_done(&self) -> bool {
        matches!(self.state, State::Done)
    }

    /// Returns the next chunk, `Ok(None)` after the `[DONE]` sentinel, or an
    /// error. After an error every further call returns the same error.
    pub async fn next_delta(&mut self) -> Result<Option<ChatDelta>, ChatError> {
        loop {
            match &self.state {
                State::Done => return Ok(None),
                State::Failed(error) => return Err(error.clone()),
                State::Open => {}
            }

            if let Some(event) = self.events.pop_front() {
                match interpret(&event.data) {
                    Ok(Parsed::Done) => {
                        self.state = State::Done;
                        self.events.clear();
                        self.body = None;
                        return Ok(None);
                    }
                    Ok(Parsed::Skip) => continue,
                    Ok(Parsed::Delta(delta)) => return Ok(Some(delta)),
                    Err(error) => return Err(self.fail(error)),
                }
            }
            if let Some(error) = self.deferred.take() {
                return Err(self.fail(error));
            }

            let Some(body) = self.body.as_mut() else {
                return Err(self.fail(ChatError::Interrupted));
            };
            let chunk = match timeout(READ_TIMEOUT, body.next_chunk()).await {
                Err(_) => return Err(self.fail(ChatError::TimedOut)),
                Ok(Err(_)) | Ok(Ok(None)) => return Err(self.fail(ChatError::Interrupted)),
                Ok(Ok(Some(chunk))) => chunk,
            };

            self.received = self.received.saturating_add(chunk.len());
            if self.received > MAX_STREAM_BYTES {
                return Err(self.fail(ChatError::Malformed));
            }
            if self.parser.push(&chunk, &mut self.events).is_err() {
                // Events completed before the bad bytes are still delivered.
                self.deferred = Some(ChatError::Malformed);
            }
        }
    }

    fn fail(&mut self, error: ChatError) -> ChatError {
        self.state = State::Failed(error.clone());
        self.events.clear();
        self.body = None;
        error
    }
}

impl fmt::Debug for ChatStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatStream")
            .field("received_bytes", &self.received)
            .finish_non_exhaustive()
    }
}

enum Parsed {
    Done,
    Skip,
    Delta(ChatDelta),
}

#[derive(Deserialize)]
struct WireChunk {
    #[serde(default)]
    choices: Vec<WireChoice>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct WireChoice {
    #[serde(default)]
    delta: Option<WireDelta>,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Default, Deserialize)]
struct WireDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<WireToolCall>>,
}

#[derive(Deserialize)]
struct WireToolCall {
    #[serde(default)]
    index: Option<u32>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<WireFunction>,
}

#[derive(Deserialize)]
struct WireFunction {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

fn non_empty(text: Option<String>) -> Option<String> {
    text.filter(|value| !value.is_empty())
}

fn interpret(data: &str) -> Result<Parsed, ChatError> {
    if data.trim() == "[DONE]" {
        return Ok(Parsed::Done);
    }

    let chunk: WireChunk = serde_json::from_str(data).map_err(|_| ChatError::Malformed)?;
    if let Some(error) = chunk.error {
        let code = error.get("code").and_then(serde_json::Value::as_str);
        return Err(EvrenError::classify(200, code, None).into());
    }

    let Some(choice) = chunk.choices.into_iter().next() else {
        return Ok(Parsed::Skip);
    };
    let delta = choice.delta.unwrap_or_default();

    // The index is the only thing that ties a fragment to its call. Guessing
    // it from the position in the chunk could glue two calls together, so a
    // fragment without one makes the stream malformed.
    let tool_calls = delta
        .tool_calls
        .unwrap_or_default()
        .into_iter()
        .map(|call| {
            let index = call.index.ok_or(ChatError::Malformed)?;
            let function = call.function;
            Ok(ToolCallDelta {
                index,
                id: non_empty(call.id),
                name: non_empty(function.as_ref().and_then(|function| function.name.clone())),
                arguments: non_empty(function.and_then(|function| function.arguments)),
            })
        })
        .collect::<Result<Vec<_>, ChatError>>()?;

    let parsed = ChatDelta {
        content: non_empty(delta.content),
        reasoning: non_empty(delta.reasoning).or_else(|| non_empty(delta.reasoning_content)),
        tool_calls,
        finish_reason: non_empty(choice.finish_reason),
    };
    if parsed == ChatDelta::default() {
        return Ok(Parsed::Skip);
    }
    Ok(Parsed::Delta(parsed))
}

/// Sends the request and returns a stream once the server accepted it.
pub(crate) async fn open_stream(
    transport: &dyn Transport,
    url: String,
    mut headers: HeaderMap,
    request: &ChatRequest,
) -> Result<ChatStream, ChatError> {
    let body = request.to_body()?;
    headers.insert(ACCEPT, HeaderValue::from_static("text/event-stream"));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

    let mut response = transport
        .send_stream(TransportRequest {
            method: Method::POST,
            url,
            headers,
            body: Some(body),
        })
        .await
        .map_err(|_| EvrenError::Connection)?;

    if !(200..300).contains(&response.status) {
        let status = response.status;
        let BodyRead::Complete(body) =
            read_limited(response.body.as_mut(), MAX_ERROR_BODY_BYTES).await
        else {
            return Err(EvrenError::Unexpected { status }.into());
        };
        let retry_after = response
            .headers
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(RetryAfter::parse);
        let code = error_code(&body);
        // An unreadable gateway error must not be promoted to a safe retry
        // because its status happens to be 429. A bare 429 remains usable.
        if status == 429 && code.is_none() && !body.is_empty() {
            return Err(EvrenError::Unexpected { status }.into());
        }
        return Err(EvrenError::classify(status, code.as_deref(), retry_after).into());
    }

    if !is_event_stream(&response.headers) {
        return Err(ChatError::Malformed);
    }

    Ok(ChatStream {
        remaining_tokens: remaining_tokens(
            response
                .headers
                .get(DAILY_REMAINING_TOKENS_HEADER)
                .map(HeaderValue::as_bytes),
        ),
        body: Some(response.body),
        parser: SseParser::new(),
        events: VecDeque::new(),
        deferred: None,
        state: State::Open,
        received: 0,
    })
}

/// True only when `Content-Type` names exactly `text/event-stream`. Parameters
/// such as `charset` are ignored and the media type is case-insensitive; a
/// missing header or a similar-looking type does not count.
fn is_event_stream(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("text/event-stream"))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::{Value, json};
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::auth::ApiKey;
    use crate::client::EvrenClient;
    use crate::transport::test_support::{ReqwestTransport, ScriptedBody, ScriptedTransport, Step};

    const SECRET: &str = "evren_llm_test-secret_123";
    const BASE: &str = "https://evren.test/v1";

    fn key() -> ApiKey {
        ApiKey::new(SECRET).expect("valid test key")
    }

    fn request() -> ChatRequest {
        ChatRequest::new("model-a", vec![ChatMessage::user("Merhaba")])
    }

    fn sse(data: &str) -> Vec<u8> {
        format!("data: {data}\n\n").into_bytes()
    }

    fn chunk(delta: Value) -> Vec<u8> {
        sse(
            &json!({ "choices": [{ "index": 0, "delta": delta, "finish_reason": null }] })
                .to_string(),
        )
    }

    fn scripted(steps: Vec<Step>) -> (EvrenClient, Arc<ScriptedTransport>) {
        let transport = Arc::new(ScriptedTransport::new(200, steps));
        let client = EvrenClient::for_test(transport.clone(), BASE, key());
        (client, transport)
    }

    async fn collect(stream: &mut ChatStream) -> (Vec<ChatDelta>, Result<(), ChatError>) {
        let mut deltas = Vec::new();
        loop {
            match stream.next_delta().await {
                Ok(Some(delta)) => deltas.push(delta),
                Ok(None) => return (deltas, Ok(())),
                Err(error) => return (deltas, Err(error)),
            }
        }
    }

    #[tokio::test]
    async fn reads_reasoning_reasoning_content_and_content() {
        let (client, _) = scripted(vec![
            Step::Chunk(chunk(json!({ "role": "assistant" }))),
            Step::Chunk(chunk(json!({ "reasoning": "önce düşün" }))),
            Step::Chunk(chunk(json!({ "reasoning_content": "sonra düşün" }))),
            Step::Chunk(chunk(json!({ "content": "Merhaba!" }))),
            Step::Chunk(sse("[DONE]")),
        ]);

        let mut stream = client.chat_stream(&request()).await.expect("stream opens");
        let (deltas, end) = collect(&mut stream).await;

        assert_eq!(end, Ok(()));
        assert_eq!(deltas.len(), 3);
        assert_eq!(deltas[0].reasoning.as_deref(), Some("önce düşün"));
        assert_eq!(deltas[1].reasoning.as_deref(), Some("sonra düşün"));
        assert_eq!(deltas[2].content.as_deref(), Some("Merhaba!"));
        assert_eq!(stream.next_delta().await, Ok(None));
    }

    #[tokio::test]
    async fn reasoning_wins_when_both_fields_are_present() {
        let (client, _) = scripted(vec![
            Step::Chunk(chunk(json!({ "reasoning": "a", "reasoning_content": "b" }))),
            Step::Chunk(sse("[DONE]")),
        ]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let (deltas, _) = collect(&mut stream).await;
        assert_eq!(deltas[0].reasoning.as_deref(), Some("a"));
    }

    #[tokio::test]
    async fn keep_alive_comments_are_skipped() {
        let (client, _) = scripted(vec![
            Step::Chunk(b": keep-alive\n\n".to_vec()),
            Step::Chunk(b": keep-alive\r\n\r\n".to_vec()),
            Step::Chunk(chunk(json!({ "content": "x" }))),
            Step::Chunk(b":\n".to_vec()),
            Step::Chunk(sse("[DONE]")),
        ]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let (deltas, end) = collect(&mut stream).await;
        assert_eq!(end, Ok(()));
        assert_eq!(deltas.len(), 1);
    }

    #[tokio::test]
    async fn chunks_split_anywhere_give_the_same_deltas() {
        let mut whole = Vec::new();
        whole.extend(chunk(json!({ "content": "Türkçe: ğüşıöç İ 🙂" })));
        whole.extend(b": keep-alive\r\n\r\n".to_vec());
        whole.extend(chunk(json!({ "reasoning_content": "düşünce" })));
        whole.extend(sse("[DONE]"));

        for split in 0..=whole.len() {
            let (head, tail) = whole.split_at(split);
            let (client, _) =
                scripted(vec![Step::Chunk(head.to_vec()), Step::Chunk(tail.to_vec())]);
            let mut stream = client.chat_stream(&request()).await.unwrap();
            let (deltas, end) = collect(&mut stream).await;
            assert_eq!(end, Ok(()), "split at {split}");
            assert_eq!(deltas.len(), 2, "split at {split}");
            assert_eq!(deltas[0].content.as_deref(), Some("Türkçe: ğüşıöç İ 🙂"));
        }
    }

    #[tokio::test]
    async fn tool_call_fragments_are_passed_through_unassembled() {
        let (client, _) = scripted(vec![
            Step::Chunk(chunk(json!({ "tool_calls": [
                { "index": 0, "id": "call_1", "type": "function", "function": { "name": "read", "arguments": "" } }
            ] }))),
            Step::Chunk(chunk(json!({ "tool_calls": [
                { "index": 0, "function": { "arguments": "{\"pa" } },
                { "index": 1, "id": "call_2", "function": { "name": "list", "arguments": "{}" } }
            ] }))),
            Step::Chunk(sse(
                &json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] }).to_string(),
            )),
            Step::Chunk(sse("[DONE]")),
        ]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let (deltas, end) = collect(&mut stream).await;

        assert_eq!(end, Ok(()));
        assert_eq!(deltas.len(), 3);
        assert_eq!(deltas[0].tool_calls[0].name.as_deref(), Some("read"));
        assert_eq!(deltas[0].tool_calls[0].arguments, None);
        assert_eq!(deltas[1].tool_calls[0].arguments.as_deref(), Some("{\"pa"));
        assert_eq!(deltas[1].tool_calls[1].index, 1);
        assert_eq!(deltas[2].finish_reason.as_deref(), Some("tool_calls"));
    }

    #[tokio::test]
    async fn usage_only_chunks_are_skipped() {
        let (client, _) = scripted(vec![
            Step::Chunk(sse(
                &json!({ "choices": [], "usage": { "total_tokens": 3 } }).to_string(),
            )),
            Step::Chunk(sse("[DONE]")),
        ]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let (deltas, end) = collect(&mut stream).await;
        assert!(deltas.is_empty());
        assert_eq!(end, Ok(()));
    }

    #[tokio::test]
    async fn clean_close_is_told_apart_from_a_dropped_connection() {
        // Closed after [DONE]: normal end.
        let (client, _) = scripted(vec![
            Step::Chunk(chunk(json!({ "content": "a" }))),
            Step::Chunk(sse("[DONE]")),
        ]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(collect(&mut stream).await.1, Ok(()));

        // Closed without [DONE]: the answer may be cut off.
        let (client, _) = scripted(vec![Step::Chunk(chunk(json!({ "content": "a" })))]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let (deltas, end) = collect(&mut stream).await;
        assert_eq!(deltas.len(), 1);
        assert_eq!(end, Err(ChatError::Interrupted));
        assert_eq!(stream.next_delta().await, Err(ChatError::Interrupted));

        // A read error is also a drop.
        let (client, _) = scripted(vec![
            Step::Chunk(chunk(json!({ "content": "a" }))),
            Step::Fail,
        ]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(collect(&mut stream).await.1, Err(ChatError::Interrupted));
    }

    #[tokio::test]
    async fn close_in_the_middle_of_an_event_is_a_drop() {
        let (client, _) = scripted(vec![Step::Chunk(b"data: {\"choices\":[{\"del".to_vec())]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let (deltas, end) = collect(&mut stream).await;
        assert!(deltas.is_empty());
        assert_eq!(end, Err(ChatError::Interrupted));
    }

    #[tokio::test]
    async fn done_without_the_final_blank_line_is_not_a_clean_end() {
        let (client, _) = scripted(vec![Step::Chunk(b"data: [DONE]\n".to_vec())]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(collect(&mut stream).await.1, Err(ChatError::Interrupted));
    }

    #[tokio::test]
    async fn malformed_json_is_reported_without_the_content() {
        let (client, _) = scripted(vec![Step::Chunk(sse("{gizli-veri"))]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let error = stream.next_delta().await.unwrap_err();
        assert_eq!(error, ChatError::Malformed);
        assert!(!format!("{error:?}").contains("gizli"));
        assert!(!format!("{error}").contains("gizli"));
    }

    #[tokio::test]
    async fn events_before_bad_bytes_are_delivered_first() {
        let mut bytes = chunk(json!({ "content": "iyi" }));
        bytes.extend_from_slice(b"data: \xFF\xFE\n\n");
        let (client, _) = scripted(vec![Step::Chunk(bytes)]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let (deltas, end) = collect(&mut stream).await;
        assert_eq!(deltas.len(), 1);
        assert_eq!(end, Err(ChatError::Malformed));
    }

    #[tokio::test]
    async fn an_error_object_inside_the_stream_is_classified_by_code() {
        let (client, _) = scripted(vec![Step::Chunk(sse(
            &json!({ "error": { "code": "execution_unknown", "message": "leaky-secret-value" } })
                .to_string(),
        ))]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let error = stream.next_delta().await.unwrap_err();
        assert_eq!(error, ChatError::Api(EvrenError::ExecutionUnknown));
        assert!(!format!("{error:?}").contains("leaky"));
    }

    #[tokio::test]
    async fn an_endless_stream_of_comments_is_cut_off() {
        let comment = vec![b':'; 64 * 1024];
        let mut steps = Vec::new();
        for _ in 0..(MAX_STREAM_BYTES / comment.len() + 2) {
            let mut piece = comment.clone();
            piece.push(b'\n');
            steps.push(Step::Chunk(piece));
        }
        let (client, _) = scripted(steps);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(collect(&mut stream).await.1, Err(ChatError::Malformed));
    }

    #[tokio::test]
    async fn an_overlong_line_stops_the_stream() {
        let (client, _) = scripted(vec![Step::Chunk(vec![
            b'a';
            crate::sse::MAX_LINE_BYTES + 1
        ])]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(collect(&mut stream).await.1, Err(ChatError::Malformed));
    }

    #[tokio::test(start_paused = true)]
    async fn waits_at_least_120_seconds_for_bytes() {
        assert!(READ_TIMEOUT >= Duration::from_secs(120));

        let (client, _) = scripted(vec![Step::Hang]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let early = timeout(Duration::from_secs(119), stream.next_delta()).await;
        assert!(early.is_err(), "must still be waiting after 119 s");

        let (client, _) = scripted(vec![Step::Hang]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let started = tokio::time::Instant::now();
        assert_eq!(stream.next_delta().await, Err(ChatError::TimedOut));
        assert!(started.elapsed() >= Duration::from_secs(120));
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_but_alive_stream_is_not_timed_out() {
        // Each wait is shorter than the limit, together they are far longer.
        let (client, _) = scripted(vec![
            Step::Delay(Duration::from_secs(100)),
            Step::Chunk(b": keep-alive\n\n".to_vec()),
            Step::Delay(Duration::from_secs(100)),
            Step::Chunk(chunk(json!({ "content": "geç ama geldi" }))),
            Step::Chunk(sse("[DONE]")),
        ]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let (deltas, end) = collect(&mut stream).await;
        assert_eq!(end, Ok(()));
        assert_eq!(deltas[0].content.as_deref(), Some("geç ama geldi"));
    }

    #[test]
    fn debug_output_hides_text() {
        let delta = ChatDelta {
            content: Some("gizli-icerik".to_owned()),
            reasoning: Some("gizli-dusunce".to_owned()),
            tool_calls: vec![ToolCallDelta {
                index: 0,
                id: Some("gizli-kimlik".to_owned()),
                name: Some("gizli-ad".to_owned()),
                arguments: Some("gizli-arguman".to_owned()),
            }],
            finish_reason: None,
        };
        let request = ChatRequest::new("m", vec![ChatMessage::user("gizli-mesaj")]);
        let call = ChatToolCall {
            id: "gizli-kimlik".to_owned(),
            name: "gizli-ad".to_owned(),
            arguments: "gizli-arguman".to_owned(),
        };
        for text in [
            format!("{delta:?}"),
            format!("{request:?}"),
            format!("{:?}", request.messages),
            format!("{call:?}"),
        ] {
            assert!(!text.contains("gizli"), "{text}");
        }
    }

    // --- request building -------------------------------------------------

    fn body_of(request: &ChatRequest) -> Value {
        serde_json::from_slice(&request.to_body().expect("body builds")).expect("valid JSON")
    }

    #[test]
    fn thinking_models_get_at_least_2048_max_tokens() {
        assert_eq!(body_of(&request())["max_tokens"], DEFAULT_MAX_TOKENS);
        assert_eq!(body_of(&request().with_max_tokens(100))["max_tokens"], 2048);
        assert_eq!(
            body_of(&request().with_max_tokens(2048))["max_tokens"],
            2048
        );
        assert_eq!(
            body_of(&request().with_max_tokens(9000))["max_tokens"],
            9000
        );
        assert_eq!(
            body_of(&request().with_thinking(true).with_max_tokens(5))["max_tokens"],
            2048
        );
        assert!(body_of(&request())["stream"].as_bool().unwrap());
        assert!(body_of(&request()).get("thinking").is_none());
    }

    #[test]
    fn thinking_false_is_sent_and_lifts_the_floor() {
        let body = body_of(&request().with_thinking(false).with_max_tokens(100));
        assert_eq!(body["thinking"], json!(false));
        assert_eq!(body["max_tokens"], 100);

        let body = body_of(&request().with_thinking(false));
        assert!(body.get("max_tokens").is_none());
    }

    #[test]
    fn think_tags_are_escaped_in_every_outgoing_text() {
        let messages = vec![
            ChatMessage::system("s <think>x</think>"),
            ChatMessage::user("u <think>x</think>"),
            ChatMessage::assistant("a <think>x</think>"),
            ChatMessage::Assistant {
                content: None,
                tool_calls: vec![ChatToolCall {
                    id: "c1".to_owned(),
                    name: "write".to_owned(),
                    arguments: r#"{"text":"<think>x</think>"}"#.to_owned(),
                }],
            },
            ChatMessage::tool_result("c1", "t <think>x</think>"),
        ];
        let body = body_of(&ChatRequest::new("model-a", messages));
        let text = body.to_string();
        assert!(!text.contains("<think>"));
        assert!(!text.contains("</think>"));

        let sent = body["messages"].as_array().unwrap();
        assert_eq!(sent[1]["content"], "u &lt;think&gt;x<\\/think>");
        let arguments = sent[3]["tool_calls"][0]["function"]["arguments"]
            .as_str()
            .unwrap();
        let inner: Value = serde_json::from_str(arguments).expect("arguments stay valid JSON");
        assert_eq!(inner["text"], "&lt;think&gt;x</think>");
    }

    #[test]
    fn assistant_tool_calls_use_the_openai_wire_shape() {
        let message = ChatMessage::Assistant {
            content: None,
            tool_calls: vec![ChatToolCall {
                id: "c1".to_owned(),
                name: "read".to_owned(),
                arguments: "{}".to_owned(),
            }],
        };
        assert_eq!(
            serde_json::to_value(&message).unwrap(),
            json!({
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "c1",
                    "type": "function",
                    "function": { "name": "read", "arguments": "{}" }
                }]
            })
        );
    }

    #[test]
    fn tool_definitions_keep_their_exact_bytes() {
        let tools = br#"[{"function":{"name":"b"},"type":"function"},{"type":"function","function":{"name":"a"}}]"#;
        let body = request().with_tools_json(tools).unwrap().to_body().unwrap();
        let text = String::from_utf8(body).unwrap();
        assert!(text.contains(std::str::from_utf8(tools).unwrap()));

        let again = request().with_tools_json(tools).unwrap().to_body().unwrap();
        assert_eq!(text.as_bytes(), again.as_slice());
    }

    #[test]
    fn invalid_tool_json_and_empty_arrays_are_handled() {
        assert_eq!(
            request().with_tools_json(b"{}").err(),
            Some(ChatError::InvalidRequest)
        );
        assert_eq!(
            request().with_tools_json(b"[{").err(),
            Some(ChatError::InvalidRequest)
        );
        assert_eq!(
            request().with_tools_json(&[0xFF]).err(),
            Some(ChatError::InvalidRequest)
        );
        let body = body_of(&request().with_tools_json(b" [ ] ").unwrap());
        assert!(body.get("tools").is_none());
    }

    #[test]
    fn invalid_requests_are_rejected_before_any_network_use() {
        for bad in [
            ChatRequest::new("", vec![ChatMessage::user("x")]),
            ChatRequest::new("bad\nmodel", vec![ChatMessage::user("x")]),
            ChatRequest::new("model-a", Vec::new()),
        ] {
            assert_eq!(bad.to_body().err(), Some(ChatError::InvalidRequest));
        }
    }

    #[tokio::test]
    async fn an_invalid_request_never_reaches_the_transport() {
        let (client, transport) = scripted(vec![]);
        let error = client
            .chat_stream(&ChatRequest::new("", vec![ChatMessage::user("x")]))
            .await
            .unwrap_err();
        assert_eq!(error, ChatError::InvalidRequest);
        assert!(transport.seen().is_empty());
    }

    #[tokio::test]
    async fn the_request_goes_to_the_chat_completions_url_through_the_transport() {
        let (client, transport) = scripted(vec![Step::Chunk(sse("[DONE]"))]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(collect(&mut stream).await.1, Ok(()));

        let seen = transport.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].url, "https://evren.test/v1/chat/completions");
        let sent: Value = serde_json::from_slice(seen[0].body.as_ref().unwrap()).unwrap();
        assert_eq!(sent["stream"], true);
    }

    #[tokio::test]
    async fn a_failed_connection_is_a_connection_error() {
        let transport = Arc::new(ScriptedTransport::failing());
        let client = EvrenClient::for_test(transport, BASE, key());
        let error = client.chat_stream(&request()).await.unwrap_err();
        assert_eq!(error, ChatError::Api(EvrenError::Connection));
        assert_eq!(error.user_message(), EvrenError::Connection.user_message());
    }

    #[tokio::test]
    async fn a_non_streaming_content_type_is_rejected() {
        let transport = Arc::new(
            ScriptedTransport::new(200, vec![Step::Chunk(b"{}".to_vec())])
                .with_content_type("application/json"),
        );
        let client = EvrenClient::for_test(transport, BASE, key());
        assert_eq!(
            client.chat_stream(&request()).await.unwrap_err(),
            ChatError::Malformed
        );
    }

    async fn open_with(transport: ScriptedTransport) -> Result<ChatStream, ChatError> {
        EvrenClient::for_test(Arc::new(transport), BASE, key())
            .chat_stream(&request())
            .await
    }

    #[tokio::test]
    async fn only_the_exact_event_stream_media_type_is_accepted() {
        for accepted in [
            "text/event-stream",
            "TEXT/Event-Stream",
            "  text/event-stream  ",
            "text/event-stream; charset=utf-8",
            "text/event-stream ;charset=utf-8",
        ] {
            let transport = ScriptedTransport::new(200, vec![Step::Chunk(sse("[DONE]"))])
                .with_content_type(accepted);
            assert!(open_with(transport).await.is_ok(), "{accepted}");
        }
        for rejected in [
            "text/event-stream-bad",
            "text/event-streams",
            "xtext/event-stream",
            "application/json; text/event-stream",
            "application/json; charset=text/event-stream",
            "text/plain",
            "",
        ] {
            let transport = ScriptedTransport::new(200, vec![Step::Chunk(sse("[DONE]"))])
                .with_content_type(rejected);
            assert_eq!(
                open_with(transport).await.unwrap_err(),
                ChatError::Malformed,
                "{rejected:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_missing_content_type_is_rejected() {
        let transport =
            ScriptedTransport::new(200, vec![Step::Chunk(sse("[DONE]"))]).without_content_type();
        assert_eq!(
            open_with(transport).await.unwrap_err(),
            ChatError::Malformed
        );
    }

    #[tokio::test]
    async fn a_look_alike_media_type_over_http_is_rejected() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(sse("[DONE]"), "text/event-stream-bad"),
            )
            .mount(&server)
            .await;
        let error = mock_client(&server)
            .await
            .chat_stream(&request())
            .await
            .unwrap_err();
        assert_eq!(error, ChatError::Malformed);
    }

    #[tokio::test]
    async fn an_error_body_is_copied_only_up_to_the_limit() {
        let huge = vec![b'a'; 1024 * 1024];
        let mut body = ScriptedBody::new(vec![Step::Chunk(huge)], Default::default());
        let BodyRead::TooLarge(collected) = read_limited(&mut body, MAX_ERROR_BODY_BYTES).await
        else {
            panic!("expected truncated error body");
        };
        assert_eq!(collected.len(), MAX_ERROR_BODY_BYTES);
        assert!(collected.capacity() < 2 * MAX_ERROR_BODY_BYTES);

        let mut body = ScriptedBody::new(
            vec![
                Step::Chunk(vec![b'a'; MAX_ERROR_BODY_BYTES - 10]),
                Step::Chunk(vec![b'b'; 1024 * 1024]),
                Step::Chunk(vec![b'c'; 10]),
            ],
            Default::default(),
        );
        let BodyRead::TooLarge(collected) = read_limited(&mut body, MAX_ERROR_BODY_BYTES).await
        else {
            panic!("expected truncated error body");
        };
        assert_eq!(collected.len(), MAX_ERROR_BODY_BYTES);
        assert!(collected.capacity() < 2 * MAX_ERROR_BODY_BYTES);
        assert_eq!(collected[MAX_ERROR_BODY_BYTES - 11], b'a');
        assert!(
            collected[MAX_ERROR_BODY_BYTES - 10..]
                .iter()
                .all(|b| *b == b'b')
        );
    }

    #[tokio::test]
    async fn a_huge_error_chunk_still_ends_in_the_status_classification() {
        let transport = ScriptedTransport::new(500, vec![Step::Chunk(vec![b'x'; 1024 * 1024])]);
        assert_eq!(
            open_with(transport).await.unwrap_err(),
            ChatError::Api(EvrenError::Unexpected { status: 500 })
        );
    }

    #[tokio::test]
    async fn an_unreadable_429_is_not_classified_as_retryable() {
        for steps in [
            vec![Step::Chunk(b"{".to_vec())],
            vec![Step::Chunk(vec![b'x'; MAX_ERROR_BODY_BYTES + 1])],
            vec![Step::Fail],
        ] {
            let transport = ScriptedTransport::new(429, steps);
            assert_eq!(
                open_with(transport).await.unwrap_err(),
                ChatError::Api(EvrenError::Unexpected { status: 429 })
            );
        }
    }

    #[test]
    fn debug_output_hides_the_raw_finish_reason() {
        let delta = ChatDelta {
            finish_reason: Some("sahte-sir-bitis".to_owned()),
            ..ChatDelta::default()
        };
        let text = format!("{delta:?}");
        assert!(!text.contains("sahte"), "{text}");
        assert!(text.contains("has_finish_reason: true"), "{text}");
        assert!(format!("{:?}", ChatDelta::default()).contains("has_finish_reason: false"));
    }

    #[tokio::test]
    async fn the_body_is_released_once_the_stream_is_done() {
        let transport = Arc::new(ScriptedTransport::new(
            200,
            vec![Step::Chunk(sse("[DONE]")), Step::Hang],
        ));
        let dropped = transport.body_dropped();
        let client = EvrenClient::for_test(transport, BASE, key());
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert!(!dropped.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(stream.next_delta().await, Ok(None));
        assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(stream.next_delta().await, Ok(None));
    }

    #[tokio::test]
    async fn the_body_is_released_once_the_stream_failed() {
        let transport = Arc::new(ScriptedTransport::new(200, vec![Step::Fail, Step::Hang]));
        let dropped = transport.body_dropped();
        let client = EvrenClient::for_test(transport, BASE, key());
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(stream.next_delta().await, Err(ChatError::Interrupted));
        assert!(dropped.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(stream.next_delta().await, Err(ChatError::Interrupted));
    }

    #[tokio::test]
    async fn only_the_done_sentinel_makes_a_stream_done() {
        let (client, _) = scripted(vec![
            Step::Chunk(chunk(json!({ "content": "x" }))),
            Step::Chunk(sse("[DONE]")),
        ]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert!(!stream.is_done());
        assert!(stream.next_delta().await.unwrap().is_some());
        assert!(!stream.is_done());
        assert_eq!(stream.next_delta().await, Ok(None));
        assert!(stream.is_done());

        let (client, _) = scripted(vec![Step::Chunk(chunk(json!({ "content": "x" })))]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        let (_, end) = collect(&mut stream).await;
        assert_eq!(end, Err(ChatError::Interrupted));
        assert!(!stream.is_done());
    }

    #[tokio::test]
    async fn a_tool_call_fragment_without_an_index_is_malformed() {
        let (client, _) = scripted(vec![
            Step::Chunk(chunk(json!({ "tool_calls": [
                { "id": "call_1", "function": { "name": "read", "arguments": "{}" } }
            ] }))),
            Step::Chunk(sse("[DONE]")),
        ]);
        let mut stream = client.chat_stream(&request()).await.unwrap();
        assert_eq!(stream.next_delta().await, Err(ChatError::Malformed));
    }

    #[test]
    fn every_error_has_a_turkish_message_without_content() {
        for error in [
            ChatError::Interrupted,
            ChatError::TimedOut,
            ChatError::Malformed,
            ChatError::InvalidRequest,
            ChatError::Api(EvrenError::InsufficientCredits),
        ] {
            let message = error.user_message();
            assert!(!message.is_empty());
            assert!(!message.contains(SECRET));
        }
        assert!(
            ChatError::Api(EvrenError::InsufficientCredits)
                .user_message()
                .contains("Kredi Merkezi")
        );
    }

    // --- end to end against a local mock server -------------------------

    async fn mock_client(server: &MockServer) -> EvrenClient {
        EvrenClient::for_test(
            Arc::new(ReqwestTransport::new()),
            &format!("{}/v1", server.uri()),
            key(),
        )
    }

    #[tokio::test]
    async fn posts_one_identity_header_and_streams_the_answer() {
        let server = MockServer::start().await;
        let body = [
            chunk(json!({ "reasoning_content": "düşünüyor" })),
            b": keep-alive\n\n".to_vec(),
            chunk(json!({ "content": "Selam" })),
            sse("[DONE]"),
        ]
        .concat();
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(header("authorization", format!("Bearer {SECRET}")))
            .and(header("content-type", "application/json"))
            .and(header("accept", "text/event-stream"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("x-evren-daily-remaining-tokens", "777")
                    .set_body_raw(body, "text/event-stream"),
            )
            .expect(1)
            .mount(&server)
            .await;

        let client = mock_client(&server).await;
        let mut stream = client
            .chat_stream(
                &ChatRequest::new("model-a", vec![ChatMessage::user("Selam <think>")])
                    .with_max_tokens(10),
            )
            .await
            .expect("stream opens");
        assert_eq!(stream.remaining_tokens(), Some(777));

        let (deltas, end) = collect(&mut stream).await;
        assert_eq!(end, Ok(()));
        assert_eq!(deltas[0].reasoning.as_deref(), Some("düşünüyor"));
        assert_eq!(deltas[1].content.as_deref(), Some("Selam"));

        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].headers.get_all("authorization").iter().count(),
            1
        );
        assert!(requests[0].headers.get("x-api-key").is_none());
        let sent: Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(sent["model"], "model-a");
        assert_eq!(sent["stream"], true);
        assert_eq!(sent["max_tokens"], 2048);
        assert_eq!(sent["messages"][0]["content"], "Selam &lt;think&gt;");
    }

    #[tokio::test]
    async fn classifies_failures_by_code_without_leaking_the_body() {
        let cases = [
            (402, "insufficient_credits", EvrenError::InsufficientCredits),
            (403, "terms_not_accepted", EvrenError::TermsNotAccepted),
            (503, "execution_unknown", EvrenError::ExecutionUnknown),
            (500, "something_new", EvrenError::Unexpected { status: 500 }),
        ];
        for (status, code, expected) in cases {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/v1/chat/completions"))
                .respond_with(ResponseTemplate::new(status).set_body_json(json!({
                    "error": { "code": code, "message": "leaky-secret-value" }
                })))
                .expect(1)
                .mount(&server)
                .await;

            let error = mock_client(&server)
                .await
                .chat_stream(&request())
                .await
                .unwrap_err();
            assert_eq!(error, ChatError::Api(expected), "{code}");
            assert!(!format!("{error:?}").contains("leaky"));
            assert!(!format!("{error}").contains("leaky"));
            assert!(!error.user_message().contains("leaky"));
        }
    }

    #[tokio::test]
    async fn rate_limits_carry_the_retry_after_hint() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(
                ResponseTemplate::new(429)
                    .insert_header("retry-after", "7")
                    .set_body_json(json!({ "error": { "code": "rate_limited" } })),
            )
            .mount(&server)
            .await;

        let error = mock_client(&server)
            .await
            .chat_stream(&request())
            .await
            .unwrap_err();
        let ChatError::Api(api) = error else {
            panic!("expected an API error");
        };
        assert_eq!(
            api.retry_after()
                .map(|value| value.wait_duration(std::time::UNIX_EPOCH)),
            Some(Duration::from_secs(7))
        );
    }
}
