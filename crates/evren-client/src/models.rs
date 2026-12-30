//! Model list types parsed from the EVREN/OpenAI `GET /v1/models` response.
//!
//! Only the fields required by the client are modelled; unknown fields are
//! ignored. A model is considered tool-capable only when `capabilities.tools`
//! is present and exactly `true`.

use serde::Deserialize;

/// Top-level `GET /v1/models` response envelope.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct ModelList {
    pub data: Vec<Model>,
}

/// A single model entry.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    #[serde(default)]
    pub capabilities: Option<Capabilities>,
}

impl Model {
    /// Returns `true` only when `capabilities.tools` is present and `true`.
    ///
    /// A missing `capabilities` object, a missing `tools` field, or a `null`
    /// value all mean the model does not support tool calls.
    pub fn supports_tools(&self) -> bool {
        self.capabilities
            .as_ref()
            .and_then(|capabilities| capabilities.tools)
            .unwrap_or(false)
    }
}

/// Capability flags reported for a model.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct Capabilities {
    #[serde(default)]
    pub tools: Option<bool>,
}

/// Parses a `GET /v1/models` response body.
///
/// Unknown fields are ignored. The response must include a `data` array.
pub fn parse_models(body: &str) -> Result<Vec<Model>, serde_json::Error> {
    let list: ModelList = serde_json::from_str(body)?;
    Ok(list.data)
}

/// Parses a `GET /v1/models/{id}` response body, a single model object.
///
/// Unknown fields are ignored and the object must include an `id`.
pub fn parse_model(body: &str) -> Result<Model, serde_json::Error> {
    serde_json::from_str(body)
}

/// Returns the models that support tool calls.
pub fn tool_capable_models(models: &[Model]) -> Vec<&Model> {
    models
        .iter()
        .filter(|model| model.supports_tools())
        .collect()
}

/// What "automatic" tries, in this order. These are the candidates that
/// docs/PLAN.md names; none has been measured with the real service yet.
const AUTOMATIC_MODELS: [&str; 3] = ["glm-5.3", "deepseek-v4.1-flash", "qwen3.8-flash-next"];

/// The model used when the user has not picked one: the first candidate the
/// list really has with tool calls, otherwise the first that can use tools.
pub fn automatic_model(models: &[Model]) -> Option<&str> {
    let usable = tool_capable_models(models);
    AUTOMATIC_MODELS
        .iter()
        .find_map(|wanted| usable.iter().copied().find(|model| model.id == *wanted))
        .or_else(|| usable.first().copied())
        .map(|model| model.id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openai_data_list_with_ids() {
        let body = r#"
        {
            "object": "list",
            "data": [
                { "id": "model-a", "object": "model", "owned_by": "evren" },
                { "id": "model-b", "object": "model" }
            ]
        }
        "#;

        let models = parse_models(body).expect("valid body should parse");

        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "model-a");
        assert_eq!(models[1].id, "model-b");
    }

    #[test]
    fn ignores_unknown_fields() {
        let body = r#"
        {
            "object": "list",
            "data": [
                {
                    "id": "model-a",
                    "capabilities": { "tools": true, "vision": true, "extra": 1 },
                    "pricing": { "input": 0.0 },
                    "unknown_top_level": [1, 2, 3]
                }
            ]
        }
        "#;

        let models = parse_models(body).expect("unknown fields should be ignored");

        assert_eq!(models.len(), 1);
        assert!(models[0].supports_tools());
    }

    #[test]
    fn missing_capabilities_means_no_tools() {
        let body = r#"{ "data": [ { "id": "model-a" } ] }"#;

        let models = parse_models(body).unwrap();

        assert!(!models[0].supports_tools());
    }

    #[test]
    fn missing_tools_field_means_no_tools() {
        let body = r#"{ "data": [ { "id": "model-a", "capabilities": {} } ] }"#;

        let models = parse_models(body).unwrap();

        assert!(!models[0].supports_tools());
    }

    #[test]
    fn null_tools_means_no_tools() {
        let body = r#"{ "data": [ { "id": "model-a", "capabilities": { "tools": null } } ] }"#;

        let models = parse_models(body).unwrap();

        assert!(!models[0].supports_tools());
    }

    #[test]
    fn null_capabilities_means_no_tools() {
        let body = r#"{ "data": [ { "id": "model-a", "capabilities": null } ] }"#;

        let models = parse_models(body).unwrap();

        assert!(!models[0].supports_tools());
    }

    #[test]
    fn false_tools_means_no_tools() {
        let body = r#"{ "data": [ { "id": "model-a", "capabilities": { "tools": false } } ] }"#;

        let models = parse_models(body).unwrap();

        assert!(!models[0].supports_tools());
    }

    #[test]
    fn true_tools_means_tool_capable() {
        let body = r#"{ "data": [ { "id": "model-a", "capabilities": { "tools": true } } ] }"#;

        let models = parse_models(body).unwrap();

        assert!(models[0].supports_tools());
    }

    #[test]
    fn filters_tool_capable_models() {
        let body = r#"
        {
            "data": [
                { "id": "tools-yes", "capabilities": { "tools": true } },
                { "id": "tools-no", "capabilities": { "tools": false } },
                { "id": "tools-missing" },
                { "id": "tools-null", "capabilities": { "tools": null } }
            ]
        }
        "#;

        let models = parse_models(body).unwrap();
        let capable = tool_capable_models(&models);

        assert_eq!(capable.len(), 1);
        assert_eq!(capable[0].id, "tools-yes");
    }

    #[test]
    fn automatic_takes_the_first_candidate_that_can_use_tools() {
        let model = |id: &str, tools: bool| Model {
            id: id.into(),
            capabilities: Some(Capabilities { tools: Some(tools) }),
        };
        let mut models = vec![
            model("other", true),
            model("glm-5.3", false),
            model("qwen3.8-flash-next", true),
            model("deepseek-v4.1-flash", true),
        ];
        assert_eq!(automatic_model(&models), Some("deepseek-v4.1-flash"));
        models.push(model("glm-5.3", true));
        assert_eq!(automatic_model(&models), Some("glm-5.3"));
        assert_eq!(automatic_model(&models[..2]), Some("other"));
        assert_eq!(automatic_model(&models[1..2]), None);
        assert_eq!(automatic_model(&[]), None);
    }

    #[test]
    fn missing_data_is_invalid() {
        assert!(parse_models("{}").is_err());
    }

    #[test]
    fn empty_data_yields_empty_list() {
        assert!(parse_models(r#"{ "data": [] }"#).unwrap().is_empty());
    }
}
