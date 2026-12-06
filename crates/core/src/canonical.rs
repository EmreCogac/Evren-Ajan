//! Canonical JSON serialization for tool definitions.
//!
//! Object keys are written in byte order and arrays keep their order, so equal
//! values always produce equal bytes no matter how the objects were built.
//! This keeps the tool block of every request identical for prompt caching.

use serde_json::Value;
use thiserror::Error;

const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CanonicalError {
    #[error("JSON değeri çok derin iç içe geçmiş.")]
    TooDeep,
    #[error("JSON değeri yazılamadı.")]
    Unserializable,
}

pub fn canonical_json(value: &Value) -> Result<Vec<u8>, CanonicalError> {
    let mut out = Vec::new();
    write_value(value, &mut out, 0)?;
    Ok(out)
}

fn write_value(value: &Value, out: &mut Vec<u8>, depth: usize) -> Result<(), CanonicalError> {
    if depth > MAX_DEPTH {
        return Err(CanonicalError::TooDeep);
    }
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(true) => out.extend_from_slice(b"true"),
        Value::Bool(false) => out.extend_from_slice(b"false"),
        Value::Number(number) => out.extend_from_slice(number.to_string().as_bytes()),
        Value::String(text) => write_string(text, out)?,
        Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_value(item, out, depth + 1)?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
            out.push(b'{');
            for (index, (key, item)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_string(key, out)?;
                out.push(b':');
                write_value(item, out, depth + 1)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

fn write_string(text: &str, out: &mut Vec<u8>) -> Result<(), CanonicalError> {
    serde_json::to_writer(out, text).map_err(|_| CanonicalError::Unserializable)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn text(value: &Value) -> String {
        String::from_utf8(canonical_json(value).unwrap()).unwrap()
    }

    #[test]
    fn object_keys_are_sorted_at_every_level() {
        let a: Value = serde_json::from_str(r#"{"b":{"y":1,"x":2},"a":[{"d":1,"c":2}]}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"a":[{"c":2,"d":1}],"b":{"x":2,"y":1}}"#).unwrap();

        assert_eq!(canonical_json(&a).unwrap(), canonical_json(&b).unwrap());
        assert_eq!(text(&a), r#"{"a":[{"c":2,"d":1}],"b":{"x":2,"y":1}}"#);
    }

    #[test]
    fn array_order_is_preserved() {
        assert_eq!(
            text(&json!({ "required": ["b", "a", "c"] })),
            r#"{"required":["b","a","c"]}"#
        );
    }

    #[test]
    fn scalars_and_escapes_are_written_compactly() {
        let value =
            json!({ "s": "ç\"\n\u{1}", "n": -1.5, "i": 7, "t": true, "f": false, "z": null });

        assert_eq!(
            text(&value),
            r#"{"f":false,"i":7,"n":-1.5,"s":"ç\"\n\u0001","t":true,"z":null}"#
        );
    }

    #[test]
    fn excessive_nesting_is_rejected() {
        let mut value = json!(1);
        for _ in 0..=MAX_DEPTH + 1 {
            value = json!([value]);
        }

        assert_eq!(canonical_json(&value), Err(CanonicalError::TooDeep));
    }
}
