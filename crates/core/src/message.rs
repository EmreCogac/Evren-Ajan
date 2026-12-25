//! Conversation message types shared by the agent loop and the model client.
//!
//! `Debug` output never includes message text, tool arguments or tool output.

use std::fmt;

use serde::{Serialize, Serializer};
use serde_json::Value;

/// A tool invocation requested by the model.
///
/// `arguments` is kept as a parsed value in the program. On the wire it is
/// the OpenAI-compatible form `{"id", "type": "function", "function":
/// {"name", "arguments": "<JSON text>"}}`.
#[derive(Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

impl Serialize for ToolCall {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Function<'a> {
            name: &'a str,
            arguments: String,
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
                arguments: self.arguments.to_string(),
            },
        }
        .serialize(serializer)
    }
}

impl fmt::Debug for ToolCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolCall")
            .field("id_len", &self.id.len())
            .field("name_len", &self.name.len())
            .finish_non_exhaustive()
    }
}

/// One entry of the conversation sent to or received from the model.
#[derive(Clone, PartialEq, Serialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum Message {
    System {
        content: String,
    },
    /// Background data for one session, sent in the user role. It is not part
    /// of the conversation: never saved, trimmed or taken for a question.
    #[serde(rename = "user")]
    Context {
        content: String,
    },
    User {
        content: String,
    },
    Assistant {
        content: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<ToolCall>,
    },
    Tool {
        tool_call_id: String,
        content: String,
    },
}

impl Message {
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

    pub fn assistant_tool_calls(tool_calls: Vec<ToolCall>) -> Self {
        Self::Assistant {
            content: None,
            tool_calls,
        }
    }

    pub fn tool_result(tool_call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self::Tool {
            tool_call_id: tool_call_id.into(),
            content: content.into(),
        }
    }
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System { content } => f
                .debug_struct("System")
                .field("content_len", &content.len())
                .finish(),
            Self::Context { content } => f
                .debug_struct("Context")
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
            Self::Tool {
                tool_call_id,
                content,
            } => f
                .debug_struct("Tool")
                .field("tool_call_id_len", &tool_call_id.len())
                .field("content_len", &content.len())
                .finish(),
        }
    }
}

/// Text a tool hands back to the model after it ran.
#[derive(Clone, PartialEq, Eq)]
pub struct ToolOutput {
    content: String,
    failed: bool,
}

impl ToolOutput {
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            failed: false,
        }
    }

    /// The tool ran and reports that it could not do the work. The model still
    /// gets the text, so that it can correct the call.
    pub fn failure(content: impl Into<String>) -> Self {
        Self {
            failed: true,
            ..Self::new(content)
        }
    }

    pub fn is_failure(&self) -> bool {
        self.failed
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    /// Wrap the output as the tool message answering `tool_call_id`.
    pub fn into_message(self, tool_call_id: impl Into<String>) -> Message {
        Message::tool_result(tool_call_id, self.content)
    }
}

impl fmt::Debug for ToolOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolOutput")
            .field("content_len", &self.content.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const SECRET: &str = "12345678901 TR330006100519786457841326";

    fn secret_call() -> ToolCall {
        ToolCall {
            id: "call_secret_id".to_owned(),
            name: "secret_name".to_owned(),
            arguments: json!({ "path": SECRET }),
        }
    }

    #[test]
    fn messages_serialize_with_role_tags() {
        let messages = vec![
            Message::system("s"),
            Message::user("u"),
            Message::assistant("a"),
            Message::assistant_tool_calls(vec![ToolCall {
                id: "c1".to_owned(),
                name: "read_file".to_owned(),
                arguments: json!({ "path": "a.txt" }),
            }]),
            Message::tool_result("c1", "ok"),
        ];

        let value = serde_json::to_value(&messages).unwrap();

        assert_eq!(
            value,
            json!([
                { "role": "system", "content": "s" },
                { "role": "user", "content": "u" },
                { "role": "assistant", "content": "a" },
                {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [
                        {
                            "id": "c1",
                            "type": "function",
                            "function": {
                                "name": "read_file",
                                "arguments": "{\"path\":\"a.txt\"}"
                            }
                        }
                    ]
                },
                { "role": "tool", "tool_call_id": "c1", "content": "ok" },
            ])
        );
    }

    #[test]
    fn tool_call_arguments_go_on_the_wire_as_json_text() {
        let calls = [
            json!({}),
            json!({ "text": "quote \" and \\ and \n and ş", "n": [1, 2.5, null] }),
        ];
        for arguments in calls {
            let call = ToolCall {
                id: "c1".to_owned(),
                name: "t".to_owned(),
                arguments: arguments.clone(),
            };

            let wire = serde_json::to_value(&call).unwrap();

            let text = wire["function"]["arguments"].as_str().expect("a string");
            assert_eq!(serde_json::from_str::<Value>(text).unwrap(), arguments);
            assert_eq!(wire["type"], "function");
            let keys: Vec<_> = wire.as_object().unwrap().keys().collect();
            assert_eq!(keys.len(), 3, "{keys:?}");
            assert_eq!(call.arguments, arguments);
        }
    }

    #[test]
    fn debug_output_never_contains_raw_content() {
        let all = [
            Message::system(SECRET),
            Message::user(SECRET),
            Message::assistant(SECRET),
            Message::assistant_tool_calls(vec![secret_call()]),
            Message::tool_result("call_secret_id", SECRET),
        ];
        for message in &all {
            let debug = format!("{message:?} {message:#?}");
            assert!(!debug.contains(SECRET), "{debug}");
            assert!(!debug.contains("TR33"), "{debug}");
            assert!(!debug.contains("call_secret_id"), "{debug}");
            assert!(!debug.contains("secret_name"), "{debug}");
        }

        let call = format!("{:?}", secret_call());
        assert!(
            !call.contains(SECRET) && !call.contains("secret_name"),
            "{call}"
        );

        let output = format!("{:?}", ToolOutput::new(SECRET));
        assert!(!output.contains(SECRET), "{output}");
    }

    #[test]
    fn tool_output_becomes_tool_message() {
        let message = ToolOutput::new("done").into_message("c9");

        assert_eq!(message, Message::tool_result("c9", "done"));
    }
}
