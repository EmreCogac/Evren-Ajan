//! The office tools of the built-in server.
//!
//! Excel and OpenDocument share one `table_*` set: the format comes from the
//! content of the file, so a model has seven table tools to learn instead of
//! two nearly equal sets, and the definitions sent on every request stay
//! small. A value beginning with `=` is a formula, so there is no separate
//! formula tool.

mod pdf;
mod table;
mod word;

use serde_json::{Map, Value, json};

use crate::server::{Failure, OfficeFiles, OfficeTool};

/// The tools this program ships, always in this order.
pub(crate) fn builtin() -> Vec<Box<dyn OfficeTool>> {
    let mut tools = table::tools();
    tools.extend(word::tools());
    tools.extend(pdf::tools());
    tools
}

type Summary = fn(&Value, bool, &mut dyn OfficeFiles) -> Result<String, Failure>;
type Call = fn(&Value, &mut dyn OfficeFiles) -> Result<String, Failure>;

struct Tool {
    name: &'static str,
    description: &'static str,
    /// The arguments besides `path`, and which of them must be given.
    properties: fn() -> Value,
    required: &'static [&'static str],
    summary: Summary,
    call: Call,
}

impl OfficeTool for Tool {
    fn name(&self) -> &'static str {
        self.name
    }

    fn description(&self) -> &'static str {
        self.description
    }

    fn input_schema(&self) -> Value {
        let mut properties = Map::new();
        properties.insert(
            "path".to_owned(),
            json!({ "type": "string", "description": "Çalışma klasöründeki dosya yolu." }),
        );
        if let Value::Object(more) = (self.properties)() {
            properties.extend(more);
        }
        let required: Vec<&str> = ["path"]
            .into_iter()
            .chain(self.required.iter().copied())
            .collect();
        json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        })
    }

    fn summary(
        &self,
        arguments: &Value,
        exists: bool,
        files: &mut dyn OfficeFiles,
    ) -> Result<String, Failure> {
        self.check(arguments)?;
        (self.summary)(arguments, exists, files)
    }

    fn call(&self, arguments: &Value, files: &mut dyn OfficeFiles) -> Result<String, Failure> {
        self.check(arguments)?;
        (self.call)(arguments, files)
    }
}

impl Tool {
    /// A mistyped or missing argument is named, so the call can be corrected.
    fn check(&self, arguments: &Value) -> Result<(), Failure> {
        let schema = self.input_schema();
        let allowed: Vec<&String> = schema["properties"]
            .as_object()
            .map(|properties| properties.keys().collect())
            .unwrap_or_default();
        let given = arguments.as_object().ok_or("Argümanlar nesne olmalı.")?;
        if given.keys().any(|key| !allowed.contains(&key)) {
            let names: Vec<&str> = allowed.iter().map(|name| name.as_str()).collect();
            return Err(Failure(format!(
                "Tanınmayan bir argüman var. Bu araç yalnızca şunları alır: {}.",
                names.join(", ")
            )));
        }
        for name in ["path"].into_iter().chain(self.required.iter().copied()) {
            if given.get(name).is_none_or(Value::is_null) {
                return Err(Failure(format!("\"{name}\" eksik.")));
            }
        }
        Ok(())
    }
}

fn text<'a>(arguments: &'a Value, name: &str) -> Result<&'a str, Failure> {
    arguments[name]
        .as_str()
        .ok_or_else(|| Failure(format!("\"{name}\" metin olmalı.")))
}

fn optional_text<'a>(arguments: &'a Value, name: &str) -> Result<Option<&'a str>, Failure> {
    match &arguments[name] {
        Value::Null => Ok(None),
        _ => text(arguments, name).map(Some),
    }
}

fn optional_bool(arguments: &Value, name: &str) -> Result<Option<bool>, Failure> {
    match &arguments[name] {
        Value::Null => Ok(None),
        value => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| Failure(format!("\"{name}\" true ya da false olmalı."))),
    }
}

fn optional_number(arguments: &Value, name: &str) -> Result<Option<usize>, Failure> {
    match &arguments[name] {
        Value::Null => Ok(None),
        value => value
            .as_u64()
            .and_then(|number| usize::try_from(number).ok())
            .map(Some)
            .ok_or_else(|| Failure(format!("\"{name}\" pozitif bir tam sayı olmalı."))),
    }
}

/// One item of the approval question stays on one line.
fn one_line(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace(['\n', '\r'], " ⏎ ")
        .replace('\t', " ⇥ ")
}

fn read_file(arguments: &Value, files: &mut dyn OfficeFiles) -> Result<Vec<u8>, Failure> {
    files.read(text(arguments, "path")?)
}

fn failure(error: impl std::fmt::Display) -> Failure {
    Failure(error.to_string())
}
