//! The model a session talks to. A public build knows only EVREN.

use crate::{
    agent::{ChatModel, Delta, ModelError, ModelTurn},
    evren::EvrenModel,
    message::Message,
};

pub(crate) enum SessionModel {
    Evren(EvrenModel),
    #[cfg(feature = "open-providers")]
    Other(Box<dyn evren_providers::ProviderModel>),
}

impl SessionModel {
    /// What only EVREN offers (OCR, quota, its error kinds) goes through here.
    pub(crate) fn evren(&self) -> Option<&EvrenModel> {
        match self {
            Self::Evren(model) => Some(model),
            #[cfg(feature = "open-providers")]
            Self::Other(_) => None,
        }
    }

    pub(crate) fn evren_mut(&mut self) -> Option<&mut EvrenModel> {
        match self {
            Self::Evren(model) => Some(model),
            #[cfg(feature = "open-providers")]
            Self::Other(_) => None,
        }
    }

    pub(crate) fn model_id(&self) -> &str {
        match self {
            Self::Evren(model) => model.model_id(),
            #[cfg(feature = "open-providers")]
            Self::Other(model) => model.model_id(),
        }
    }
}

impl ChatModel for SessionModel {
    async fn complete<'a>(
        &'a self,
        messages: &'a [Message],
        tools_json: &'a [u8],
        on_delta: &'a mut (dyn FnMut(Delta<'_>) + Send),
    ) -> Result<ModelTurn, ModelError> {
        match self {
            Self::Evren(model) => model.complete(messages, tools_json, on_delta).await,
            #[cfg(feature = "open-providers")]
            Self::Other(model) => other(model.as_ref(), messages, tools_json, on_delta).await,
        }
    }
}

#[cfg(feature = "open-providers")]
async fn other(
    model: &dyn evren_providers::ProviderModel,
    messages: &[Message],
    tools_json: &[u8],
    on_delta: &mut (dyn FnMut(Delta<'_>) + Send),
) -> Result<ModelTurn, ModelError> {
    use evren_providers as wire;

    use crate::message::ToolCall;

    let messages: Vec<wire::Message> = messages
        .iter()
        .map(|message| match message {
            Message::System { content } => wire::Message::System(content.clone()),
            Message::Context { content } | Message::User { content } => {
                wire::Message::User(content.clone())
            }
            Message::Assistant {
                content,
                tool_calls,
            } => wire::Message::Assistant {
                content: content.clone(),
                tool_calls: tool_calls
                    .iter()
                    .map(|call| wire::ToolCall {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        arguments: call.arguments.clone(),
                    })
                    .collect(),
            },
            Message::Tool {
                tool_call_id,
                content,
            } => wire::Message::Tool {
                tool_call_id: tool_call_id.clone(),
                content: content.clone(),
            },
        })
        .collect();
    let mut forward = |delta: wire::Delta<'_>| {
        on_delta(match delta {
            wire::Delta::Text(text) => Delta::Text(text),
            wire::Delta::Reasoning(text) => Delta::Reasoning(text),
        });
    };
    let answer = model
        .complete(&messages, tools_json, &mut forward)
        .await
        .map_err(|error| ModelError(error.user_message()))?;
    Ok(ModelTurn {
        text: answer.text,
        tool_calls: answer
            .tool_calls
            .into_iter()
            .map(|call| ToolCall {
                id: call.id,
                name: call.name,
                arguments: call.arguments,
            })
            .collect(),
        cut_off: answer.cut_off,
    })
}
