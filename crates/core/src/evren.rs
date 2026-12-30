//! [`ChatModel`] on top of the EVREN gateway.

use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicU64, Ordering},
};

use evren_client::{
    chat::{ChatError, ChatMessage, ChatRequest, ChatToolCall},
    client::EvrenClient,
    retry::RetryPolicy,
    tool_calls::{FinishKind, ToolCallError, collect_turn_with},
};

use crate::{
    agent::{ChatModel, Delta, ModelError, ModelTurn},
    message::{Message, ToolCall},
};

const UNKNOWN_QUOTA: u64 = u64::MAX;
const BAD_REQUEST: &str = "İstek hazırlanamadı. Lütfen tekrar deneyin.";
const FILTERED: &str = "EVREN içerik kuralları nedeniyle yanıtı durdurdu.";

pub struct EvrenModel {
    client: Arc<EvrenClient>,
    model: String,
    remaining_tokens: AtomicU64,
    failure: Mutex<Option<ChatError>>,
}

impl EvrenModel {
    /// Takes a client or a shared one, which the `ocr` tool also uses.
    pub fn new(client: impl Into<Arc<EvrenClient>>, model: impl Into<String>) -> Self {
        Self {
            client: client.into(),
            model: model.into(),
            remaining_tokens: AtomicU64::new(UNKNOWN_QUOTA),
            failure: Mutex::default(),
        }
    }

    /// Why the latest request failed, for an interface that decides by the
    /// kind of error and not by its words. `None` when the gateway answered.
    pub fn take_failure(&self) -> Option<ChatError> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn failed(&self, error: ChatError) -> ModelError {
        let message = error.user_message();
        *self.failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
        ModelError(message)
    }

    /// Sends every request from now on through `client`.
    pub fn set_client(&mut self, client: Arc<EvrenClient>) {
        self.client = client;
    }

    /// Asks another model from the next request on.
    pub fn set_model_id(&mut self, model: impl Into<String>) {
        self.model = model.into();
    }

    pub fn model_id(&self) -> &str {
        &self.model
    }

    /// The daily quota reported with the latest answer.
    pub fn remaining_tokens(&self) -> Option<u64> {
        Some(self.remaining_tokens.load(Ordering::Relaxed)).filter(|value| *value != UNKNOWN_QUOTA)
    }
}

fn wire(message: &Message) -> ChatMessage {
    match message {
        Message::System { content } => ChatMessage::system(content),
        Message::Context { content } | Message::User { content } => ChatMessage::user(content),
        Message::Assistant {
            content,
            tool_calls,
        } => ChatMessage::Assistant {
            content: content.clone(),
            tool_calls: tool_calls
                .iter()
                .map(|call| ChatToolCall {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    arguments: call.arguments.to_string(),
                })
                .collect(),
        },
        Message::Tool {
            tool_call_id,
            content,
        } => ChatMessage::tool_result(tool_call_id, content),
    }
}

impl ChatModel for EvrenModel {
    async fn complete<'a>(
        &'a self,
        messages: &'a [Message],
        tools_json: &'a [u8],
        on_delta: &'a mut (dyn FnMut(Delta<'_>) + Send),
    ) -> Result<ModelTurn, ModelError> {
        self.take_failure();
        let request = ChatRequest::new(&self.model, messages.iter().map(wire).collect())
            .with_tools_json(tools_json)
            .map_err(|_| ModelError(BAD_REQUEST))?;
        let mut stream = self
            .client
            .chat_stream_with_retry(&request, &RetryPolicy::default())
            .await
            .map_err(|error| self.failed(error))?;
        if let Some(remaining) = stream.remaining_tokens() {
            self.remaining_tokens.store(remaining, Ordering::Relaxed);
        }

        let mut text = String::new();
        let assembled = collect_turn_with(&mut stream, |delta| {
            if let Some(reasoning) = &delta.reasoning {
                on_delta(Delta::Reasoning(reasoning));
            }
            if let Some(content) = &delta.content {
                text.push_str(content);
                on_delta(Delta::Text(content));
            }
        })
        .await
        .map_err(|error| match error {
            ToolCallError::Stream(error) => self.failed(error),
            other => ModelError(other.user_message()),
        })?;

        if assembled.finish == FinishKind::ContentFilter {
            return Err(ModelError(FILTERED));
        }
        let tool_calls = assembled
            .calls
            .into_iter()
            .map(|call| ToolCall {
                id: call.id().to_owned(),
                name: call.name().to_owned(),
                arguments: call.arguments().clone(),
            })
            .collect();
        Ok(ModelTurn {
            text,
            tool_calls,
            cut_off: assembled.finish == FinishKind::Length,
        })
    }
}
