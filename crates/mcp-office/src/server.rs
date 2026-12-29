//! A minimal MCP server for the built-in office tools.
//!
//! It speaks JSON-RPC 2.0 through [`Server::handle`]: one message in as bytes,
//! one reply out. There is no port, pipe or process behind it, and nothing is
//! read from a configuration file or the environment.
//!
//! The server has no file or network access. Tools reach documents only
//! through the [`OfficeFiles`] the host passes in with each message.
//!
//! The host calls `handle` inside [`crate::limits::run_bounded`], so a tool
//! does not have to guard its own parser against panics and hangs.

use std::fmt;

use serde_json::{Value, json};

const PROTOCOL_VERSION: &str = "2025-06-18";

/// Why a tool could not do its work, worded in Turkish for the model. It must
/// never quote the content of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

/// The documents of the host. The host decides which paths are allowed and
/// whether writing is.
pub trait OfficeFiles {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, Failure>;

    /// Creates or replaces the whole file.
    fn write(&mut self, path: &str, content: &[u8]) -> Result<(), Failure>;
}

/// One tool of the server. Every tool takes a `path` argument naming the one
/// document it works on.
pub trait OfficeTool: Send + Sync {
    fn name(&self) -> &'static str;

    fn description(&self) -> &'static str;

    /// JSON Schema of the arguments, `path` included.
    fn input_schema(&self) -> Value;

    /// Turkish text saying what a call would change, shown to the user before
    /// they approve. It is made from the arguments, quickly, and names every
    /// value that would be written, one item a line: the host refuses a call
    /// whose summary is too long to show in full and never cuts it. `files`
    /// gives the file as it is now, for a change that depends on it. `exists`
    /// says whether the file is there. An error stops the call before the user
    /// is asked, and its text goes to the model.
    fn summary(
        &self,
        arguments: &Value,
        exists: bool,
        files: &mut dyn OfficeFiles,
    ) -> Result<String, Failure>;

    /// Does the work and returns the text for the model.
    fn call(&self, arguments: &Value, files: &mut dyn OfficeFiles) -> Result<String, Failure>;
}

pub struct Server {
    tools: Vec<Box<dyn OfficeTool>>,
}

impl Server {
    /// `tools` are listed in the given order.
    pub fn new(tools: Vec<Box<dyn OfficeTool>>) -> Self {
        Self { tools }
    }

    /// The tools this program ships. Office tools are added here.
    pub fn builtin() -> Self {
        Self::new(crate::tools::builtin())
    }

    /// Answers one JSON-RPC message. `None` for a notification.
    pub fn handle(&self, message: &[u8], files: &mut dyn OfficeFiles) -> Option<Vec<u8>> {
        let (id, outcome) = match serde_json::from_slice::<Value>(message) {
            Err(_) => (Value::Null, Err((-32700, "Parse error"))),
            Ok(request) => {
                let method = request.get("method").and_then(Value::as_str);
                let version = request.get("jsonrpc").and_then(Value::as_str);
                match (version, method, request.get("id")) {
                    (Some("2.0"), Some(_), None) => return None,
                    (Some("2.0"), Some(method), Some(id)) => {
                        let params = request.get("params").unwrap_or(&Value::Null);
                        (id.clone(), self.dispatch(method, params, files))
                    }
                    _ => (Value::Null, Err((-32600, "Invalid request"))),
                }
            }
        };
        let reply = match outcome {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": code, "message": message },
            }),
        };
        Some(reply.to_string().into_bytes())
    }

    fn dispatch(
        &self,
        method: &str,
        params: &Value,
        files: &mut dyn OfficeFiles,
    ) -> Result<Value, (i32, &'static str)> {
        match method {
            "initialize" => Ok(json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "evren-office", "version": env!("CARGO_PKG_VERSION") },
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({
                "tools": self.tools.iter().map(|tool| json!({
                    "name": tool.name(),
                    "description": tool.description(),
                    "inputSchema": tool.input_schema(),
                })).collect::<Vec<_>>(),
            })),
            "tools/call" => {
                let (tool, arguments) = self.requested(params)?;
                Ok(tool_result(tool.call(arguments, files)))
            }
            // Our own extension, for the approval prompt.
            "evren/summary" => {
                let (tool, arguments) = self.requested(params)?;
                let exists = params["exists"].as_bool().unwrap_or(false);
                Ok(tool_result(tool.summary(arguments, exists, files)))
            }
            _ => Err((-32601, "Method not found")),
        }
    }

    fn requested<'a>(
        &self,
        params: &'a Value,
    ) -> Result<(&dyn OfficeTool, &'a Value), (i32, &'static str)> {
        let name = params.get("name").and_then(Value::as_str);
        let tool = self.tools.iter().find(|tool| Some(tool.name()) == name);
        let arguments = params.get("arguments").filter(|value| value.is_object());
        match (tool, arguments) {
            (Some(tool), Some(arguments)) => Ok((tool.as_ref(), arguments)),
            _ => Err((-32602, "Invalid params")),
        }
    }
}

fn tool_result(outcome: Result<String, Failure>) -> Value {
    let (text, is_error) = match outcome {
        Ok(text) => (text, false),
        Err(Failure(message)) => (message, true),
    };
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoFiles;

    impl OfficeFiles for NoFiles {
        fn read(&mut self, _path: &str) -> Result<Vec<u8>, Failure> {
            Err("yok".into())
        }

        fn write(&mut self, _path: &str, _content: &[u8]) -> Result<(), Failure> {
            Err("yok".into())
        }
    }

    struct Fake(&'static str);

    impl OfficeTool for Fake {
        fn name(&self) -> &'static str {
            self.0
        }

        fn description(&self) -> &'static str {
            "Deneme."
        }

        fn input_schema(&self) -> Value {
            json!({ "type": "object", "properties": { "path": { "type": "string" } } })
        }

        fn summary(
            &self,
            _arguments: &Value,
            _exists: bool,
            _files: &mut dyn OfficeFiles,
        ) -> Result<String, Failure> {
            Ok("özet".to_owned())
        }

        fn call(&self, _arguments: &Value, files: &mut dyn OfficeFiles) -> Result<String, Failure> {
            files.read("a")?;
            Ok("tamam".to_owned())
        }
    }

    fn server() -> Server {
        Server::new(vec![Box::new(Fake("zeta")), Box::new(Fake("alpha"))])
    }

    fn send(message: &str) -> Value {
        serde_json::from_slice(&server().handle(message.as_bytes(), &mut NoFiles).unwrap()).unwrap()
    }

    #[test]
    fn initialize_and_list_keep_the_table_order_and_the_same_bytes() {
        let init = send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert!(init["result"]["capabilities"]["tools"].is_object());

        let list = br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let first = server().handle(list, &mut NoFiles).unwrap();
        assert_eq!(first, server().handle(list, &mut NoFiles).unwrap());
        let value: Value = serde_json::from_slice(&first).unwrap();
        assert_eq!(value["result"]["tools"][0]["name"], "zeta");
        assert_eq!(value["result"]["tools"][1]["name"], "alpha");
    }

    #[test]
    fn a_tool_failure_is_a_result_not_a_protocol_error() {
        let reply = send(
            r#"{"jsonrpc":"2.0","id":"x","method":"tools/call",
                "params":{"name":"alpha","arguments":{}}}"#,
        );
        assert_eq!(reply["id"], "x");
        assert_eq!(reply["result"]["isError"], true);
        assert_eq!(reply["result"]["content"][0]["text"], "yok");
    }

    #[test]
    fn hostile_messages_get_protocol_errors() {
        let code = |message: &str| send(message)["error"]["code"].as_i64().unwrap();
        assert_eq!(code("{"), -32700);
        assert_eq!(code(&"[".repeat(100_000)), -32700);
        assert_eq!(code("[]"), -32600);
        assert_eq!(code(r#"{"id":1,"method":"ping"}"#), -32600);
        assert_eq!(code(r#"{"jsonrpc":"2.0","id":1,"method":"x"}"#), -32601);
        for params in [
            "null",
            r#"{"name":"nope","arguments":{}}"#,
            r#"{"name":"alpha"}"#,
            r#"{"name":"alpha","arguments":[1]}"#,
        ] {
            let message =
                format!(r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{params}}}"#);
            assert_eq!(code(&message), -32602, "{params}");
        }
    }

    #[test]
    fn notifications_are_not_answered() {
        let message = br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(server().handle(message, &mut NoFiles), None);
    }
}
