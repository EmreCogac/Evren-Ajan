//! Picks the protocol of a saved provider.

use evren_policy::{http::open::OpenHttpClient, provider::ProviderKind};

use crate::{
    ProviderError, ProviderKey, ProviderModel, anthropic::AnthropicModel, net, openai::OpenAiModel,
};

/// The model of a provider of the given kind.
pub fn connect(
    kind: ProviderKind,
    client: OpenHttpClient,
    key: ProviderKey,
    model: &str,
) -> Result<Box<dyn ProviderModel>, ProviderError> {
    Ok(match kind {
        ProviderKind::OpenAi => Box::new(OpenAiModel::new(client, key, model)?),
        ProviderKind::Anthropic => Box::new(AnthropicModel::new(client, key, model)?),
    })
}

/// The model ids the provider offers. Sends the key and nothing of the user's.
pub async fn list_models(
    kind: ProviderKind,
    client: &OpenHttpClient,
    key: &ProviderKey,
) -> Result<Vec<String>, ProviderError> {
    match kind {
        ProviderKind::OpenAi => crate::openai::list_models(client, key).await,
        ProviderKind::Anthropic => crate::anthropic::list_models(client, key).await,
    }
}

/// Whether `id` can be sent as a model name.
pub fn valid_model(id: &str) -> bool {
    net::valid_model(id)
}
