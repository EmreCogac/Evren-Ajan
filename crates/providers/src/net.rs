//! What both protocols need: sending, reading a stream within limits, putting
//! tool calls together and turning a failure into a [`ProviderError`].
//!
//! Everything a server sends is treated as hostile.

use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    time::Duration,
};

use evren_policy::http::{
    HeaderMap, HttpResponse, Method,
    header::{CONTENT_TYPE, HeaderValue, RETRY_AFTER},
    open::OpenHttpClient,
};
use serde_json::{Map, Value};
use tokio::time::{sleep, timeout};

use crate::{Answer, ProviderError, ProviderKey, ToolCall, sse::SseParser};

/// Longest wait for the response headers or for the next bytes.
const IDLE_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_STREAM_BYTES: usize = 16 * 1024 * 1024;
const MAX_ERROR_BYTES: usize = 64 * 1024;
const MAX_MODELS_BYTES: usize = 1024 * 1024;
const MAX_MODELS: usize = 500;
const MAX_ID_BYTES: usize = 256;
const MAX_TOOL_CALLS: usize = 32;
const MAX_ARGUMENT_BYTES: usize = 1024 * 1024;
const MAX_TOTAL_ARGUMENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_RETRIES: u32 = 2;
/// A server that asks for a longer wait is not asked again.
const MAX_RETRY_SECONDS: u64 = 30;

/// A header value that holds a secret.
pub(crate) fn secret_header(value: &str) -> Result<HeaderValue, ProviderError> {
    let mut header = HeaderValue::from_str(value).map_err(|_| ProviderError::Key)?;
    header.set_sensitive(true);
    Ok(header)
}

pub(crate) fn bearer(key: &ProviderKey) -> Result<HeaderValue, ProviderError> {
    secret_header(&zeroize::Zeroizing::new(format!("Bearer {}", key.expose())))
}

/// A model id the caller may send: short, no spaces or control characters.
pub(crate) fn valid_model(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_BYTES
        && !id.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Sends once. A connection failure is never retried: the request may already
/// have been processed.
async fn send(
    client: &OpenHttpClient,
    method: Method,
    path: &str,
    headers: HeaderMap,
    body: Option<Vec<u8>>,
) -> Result<HttpResponse, ProviderError> {
    let url = client.address().join(path);
    match timeout(IDLE_TIMEOUT, client.send(method, &url, headers, body)).await {
        Ok(response) => Ok(response?),
        Err(_) => Err(ProviderError::Interrupted),
    }
}

/// The body up to `limit`; `None` if it is longer or cannot be read.
async fn read_body(response: &mut HttpResponse, limit: usize) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        match timeout(IDLE_TIMEOUT, response.chunk()).await {
            Ok(Ok(Some(chunk))) if chunk.len() <= limit - body.len() => {
                body.extend_from_slice(&chunk);
            }
            Ok(Ok(None)) => return Some(body),
            _ => return None,
        }
    }
}

/// An error the server named, by its `code` or `type`.
fn named(name: &str) -> Option<ProviderError> {
    Some(match name {
        "insufficient_quota" | "insufficient_credits" | "billing_error" => ProviderError::NoCredit,
        "model_not_found" | "not_found_error" => ProviderError::ModelNotFound,
        "context_length_exceeded" | "request_too_large" => ProviderError::TooLong,
        "rate_limit_error" | "rate_limit_exceeded" => ProviderError::TooManyRequests,
        "authentication_error" | "invalid_api_key" | "permission_error" => ProviderError::Key,
        "overloaded_error" | "api_error" | "timeout_error" | "server_error" => {
            ProviderError::ServerTrouble
        }
        _ => return None,
    })
}

/// The server's `error` object. Its text is only compared, never passed on.
fn by_error_object(error: &Value) -> Option<ProviderError> {
    let known = ["code", "type"]
        .iter()
        .find_map(|field| named(error.get(field)?.as_str()?));
    known.or_else(|| {
        let message = error.get("message")?.as_str()?.to_ascii_lowercase();
        ["prompt is too long", "maximum context length"]
            .iter()
            .any(|text| message.contains(text))
            .then_some(ProviderError::TooLong)
    })
}

/// An error event inside a stream that started well.
pub(crate) fn in_stream(error: &Value) -> ProviderError {
    by_error_object(error).unwrap_or(ProviderError::ServerTrouble)
}

fn refused(status: u16, body: &[u8]) -> ProviderError {
    let error = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|mut body| body.get_mut("error").map(Value::take));
    let said = error.as_ref().and_then(by_error_object);
    if let Some(
        said @ (ProviderError::NoCredit | ProviderError::ModelNotFound | ProviderError::TooLong),
    ) = said
    {
        return said;
    }
    match status {
        401 | 403 => ProviderError::Key,
        402 => ProviderError::NoCredit,
        404 => ProviderError::ModelNotFound,
        413 => ProviderError::TooLong,
        429 => ProviderError::TooManyRequests,
        500..=599 => ProviderError::ServerTrouble,
        _ => said.unwrap_or(ProviderError::Refused(status)),
    }
}

/// How long the server asked to wait, if that is a small number of seconds.
fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds: u64 = headers.get(RETRY_AFTER)?.to_str().ok()?.parse().ok()?;
    (seconds <= MAX_RETRY_SECONDS).then(|| Duration::from_secs(seconds.max(1)))
}

/// The events of one streamed answer.
pub(crate) struct Events {
    response: HttpResponse,
    parser: SseParser,
    ready: VecDeque<String>,
    received: usize,
}

impl Events {
    /// Posts `body` and waits for the stream. Only a `429` or `503` with a
    /// `Retry-After` is sent again: the server says it did nothing.
    pub(crate) async fn open(
        client: &OpenHttpClient,
        path: &str,
        headers: HeaderMap,
        body: Vec<u8>,
    ) -> Result<Self, ProviderError> {
        let mut retries = 0;
        loop {
            let mut response = send(
                client,
                Method::POST,
                path,
                headers.clone(),
                Some(body.clone()),
            )
            .await?;
            let status = response.status().as_u16();
            if response.status().is_success() {
                let streamed = response
                    .headers()
                    .get(CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|text| text.split(';').next())
                    .is_some_and(|media| media.trim().eq_ignore_ascii_case("text/event-stream"));
                if !streamed {
                    return Err(ProviderError::BadAnswer);
                }
                return Ok(Self {
                    response,
                    parser: SseParser::default(),
                    ready: VecDeque::new(),
                    received: 0,
                });
            }
            let wait = retry_after(response.headers());
            let error = refused(
                status,
                &read_body(&mut response, MAX_ERROR_BYTES)
                    .await
                    .unwrap_or_default(),
            );
            match wait {
                Some(wait)
                    if matches!(status, 429 | 503)
                        && error != ProviderError::NoCredit
                        && retries < MAX_RETRIES =>
                {
                    sleep(wait).await;
                    retries += 1;
                }
                _ => return Err(error),
            }
        }
    }

    /// The next event. The end of the body is an error: a caller stops asking
    /// once it has seen its protocol's last event.
    pub(crate) async fn next(&mut self) -> Result<String, ProviderError> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Ok(event);
            }
            let Ok(Ok(Some(chunk))) = timeout(IDLE_TIMEOUT, self.response.chunk()).await else {
                return Err(ProviderError::Interrupted);
            };
            self.received = self.received.saturating_add(chunk.len());
            if self.received > MAX_STREAM_BYTES
                || self.parser.push(&chunk, &mut self.ready).is_err()
            {
                return Err(ProviderError::BadAnswer);
            }
        }
    }
}

/// The ids of the server's models, from `GET {address}/{path}`.
pub(crate) async fn models(
    client: &OpenHttpClient,
    path: &str,
    headers: HeaderMap,
) -> Result<Vec<String>, ProviderError> {
    let mut response = send(client, Method::GET, path, headers, None).await?;
    let status = response.status();
    let body = read_body(&mut response, MAX_MODELS_BYTES).await;
    if !status.is_success() {
        return Err(refused(status.as_u16(), &body.unwrap_or_default()));
    }
    let body: Value = serde_json::from_slice(&body.ok_or(ProviderError::BadAnswer)?)
        .map_err(|_| ProviderError::BadAnswer)?;
    let list = body["data"].as_array().ok_or(ProviderError::BadAnswer)?;
    Ok(list
        .iter()
        .filter_map(|model| model["id"].as_str())
        .filter(|id| valid_model(id))
        .take(MAX_MODELS)
        .map(str::to_owned)
        .collect())
}

/// One tool we offered.
pub(crate) struct Tool {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) parameters: Value,
}

/// Reads the OpenAI-shaped definitions, keeping their order.
pub(crate) fn tools(tools_json: &[u8]) -> Result<Vec<Tool>, ProviderError> {
    if tools_json.is_empty() {
        return Ok(Vec::new());
    }
    let list: Vec<Value> =
        serde_json::from_slice(tools_json).map_err(|_| ProviderError::BadAnswer)?;
    list.into_iter()
        .map(|mut tool| {
            let function = &mut tool["function"];
            Ok(Tool {
                name: function["name"]
                    .as_str()
                    .ok_or(ProviderError::BadAnswer)?
                    .to_owned(),
                description: function["description"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                parameters: function["parameters"].take(),
            })
        })
        .collect()
}

#[derive(Default)]
struct Partial {
    id: String,
    name: String,
    arguments: String,
}

/// Tool calls that arrive in pieces, keyed by the server's index.
#[derive(Default)]
pub(crate) struct Calls {
    calls: BTreeMap<u64, Partial>,
    bytes: usize,
}

/// Sets an id or name once; the server may repeat it but not change it.
fn set_once(known: &mut String, piece: Option<&str>) -> Result<(), ProviderError> {
    match piece {
        None | Some("") => Ok(()),
        Some(piece) if piece.len() > MAX_ID_BYTES => Err(ProviderError::BadAnswer),
        Some(piece) if known.is_empty() => {
            known.push_str(piece);
            Ok(())
        }
        Some(piece) if known == piece => Ok(()),
        Some(_) => Err(ProviderError::BadAnswer),
    }
}

impl Calls {
    pub(crate) fn is_empty(&self) -> bool {
        self.calls.is_empty()
    }

    pub(crate) fn contains(&self, index: u64) -> bool {
        self.calls.contains_key(&index)
    }

    /// True if no argument text arrived for this call yet.
    pub(crate) fn has_no_arguments(&self, index: u64) -> bool {
        self.calls
            .get(&index)
            .is_some_and(|call| call.arguments.is_empty())
    }

    pub(crate) fn add(
        &mut self,
        index: u64,
        id: Option<&str>,
        name: Option<&str>,
        arguments: Option<&str>,
    ) -> Result<(), ProviderError> {
        if !self.calls.contains_key(&index) && self.calls.len() == MAX_TOOL_CALLS {
            return Err(ProviderError::BadAnswer);
        }
        let call = self.calls.entry(index).or_default();
        set_once(&mut call.id, id)?;
        set_once(&mut call.name, name)?;
        if let Some(part) = arguments {
            self.bytes = self.bytes.saturating_add(part.len());
            if call.arguments.len().saturating_add(part.len()) > MAX_ARGUMENT_BYTES
                || self.bytes > MAX_TOTAL_ARGUMENT_BYTES
            {
                return Err(ProviderError::BadAnswer);
            }
            call.arguments.push_str(part);
        }
        Ok(())
    }

    /// Every call, or an error: nothing is returned if one of them is unsound.
    fn finish(self, offered: &[Tool]) -> Result<Vec<ToolCall>, ProviderError> {
        let mut ids = HashSet::new();
        self.calls
            .into_values()
            .map(|call| {
                let sound_id = !call.id.is_empty()
                    && call.id.bytes().all(|byte| byte.is_ascii_graphic())
                    && ids.insert(call.id.clone());
                if !sound_id || !offered.iter().any(|tool| tool.name == call.name) {
                    return Err(ProviderError::BadAnswer);
                }
                let arguments = if call.arguments.trim().is_empty() {
                    Value::Object(Map::new())
                } else {
                    serde_json::from_str(&call.arguments).map_err(|_| ProviderError::BadAnswer)?
                };
                if !arguments.is_object() {
                    return Err(ProviderError::BadAnswer);
                }
                Ok(ToolCall {
                    id: call.id,
                    name: call.name,
                    arguments,
                })
            })
            .collect()
    }
}

/// The finished answer. One that stopped early runs no tool at all, because
/// there is no telling which of its calls are whole.
pub(crate) fn answer(
    text: String,
    calls: Calls,
    offered: &[Tool],
    complete: bool,
) -> Result<Answer, ProviderError> {
    Ok(Answer {
        text,
        tool_calls: if complete {
            calls.finish(offered)?
        } else {
            Vec::new()
        },
        cut_off: !complete,
    })
}
