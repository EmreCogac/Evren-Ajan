//! How stored notes are given to the model.
//!
//! Note text is untrusted. Every record is one line of JSON with `<` and hidden
//! characters escaped, so it cannot end the block, forge a heading or close a
//! tag.

use std::fmt::Write as _;

use serde_json::json;

use super::MemoryRecord;
use crate::text::is_hidden;

/// One record as a single line of quoted data.
pub(crate) fn record_line(record: &MemoryRecord) -> String {
    let line = json!({"id": record.id().as_str(), "text": record.text()}).to_string();
    let mut safe = String::with_capacity(line.len());
    for c in line.chars() {
        // Outside its strings JSON has none of these, so escaping keeps it valid.
        if c == '<' || is_hidden(c) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                // Writing to a String cannot fail.
                let _ = write!(safe, "\\u{unit:04x}");
            }
        } else {
            safe.push(c);
        }
    }
    safe
}
