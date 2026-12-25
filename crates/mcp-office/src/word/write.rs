//! Creating and editing documents.
//!
//! An edit replaces only the bytes it must inside one XML part; every other
//! part is copied as stored. Where that would drop or move something the user
//! has in the file, nothing is produced.

mod create;
mod edit;

pub use create::{Align, Block, NewDocument, create};
pub use edit::{Edit, edit};

use serde::Deserialize;

use super::WordError;

const MAX_INPUT_CHARS: usize = 500_000;

/// A piece of text with its own formatting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub text: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
}

/// Either a plain string or formatted runs. Tabs and newlines are kept.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Text {
    Plain(String),
    Runs(Vec<Run>),
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self::Plain(text.to_owned())
    }
}

impl Text {
    fn pieces(&self) -> Vec<&str> {
        match self {
            Self::Plain(text) => vec![text],
            Self::Runs(runs) => runs.iter().map(|r| r.text.as_str()).collect(),
        }
    }
}

/// Refuses oversized input and characters XML cannot carry.
fn check_input<'a>(pieces: impl IntoIterator<Item = &'a str>) -> Result<(), WordError> {
    let mut total = 0;
    for piece in pieces {
        total += piece.chars().count();
        let bad = |c: char| {
            (c < ' ' && !matches!(c, '\t' | '\n')) || ('\u{fffc}'..='\u{ffff}').contains(&c)
        };
        if total > MAX_INPUT_CHARS || piece.contains(bad) {
            return Err(WordError::BadInput);
        }
    }
    Ok(())
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn text_element(out: &mut String, text: &str) {
    if !text.is_empty() {
        out.push_str(r#"<w:t xml:space="preserve">"#);
        out.push_str(&escaped(text));
        out.push_str("</w:t>");
    }
}

/// Run content for `middle`, with its tabs and newlines as elements, between
/// two pieces of existing text that are kept as they are.
fn run_content(before: &str, middle: &str, after: &str) -> String {
    let mut out = String::new();
    let mut pending = before.to_owned();
    for c in middle.chars() {
        let element = match c {
            '\t' => "<w:tab/>",
            '\n' => "<w:br/>",
            c => {
                pending.push(c);
                continue;
            }
        };
        text_element(&mut out, &pending);
        pending.clear();
        out.push_str(element);
    }
    pending.push_str(after);
    text_element(&mut out, &pending);
    out
}

/// The runs of a paragraph. `properties` are the run properties to start from,
/// as the parts before and after the place where bold and italic belong.
fn runs(text: &Text, properties: (&str, &str, &str)) -> String {
    let (head, emphasis, tail) = properties;
    let one = |content: &str, emphasis: &str| {
        let all = format!("{head}{emphasis}{tail}");
        let properties = match all.is_empty() {
            true => String::new(),
            false => format!("<w:rPr>{all}</w:rPr>"),
        };
        format!("<w:r>{properties}{}</w:r>", run_content("", content, ""))
    };
    match text {
        // Plain text keeps whatever emphasis was there.
        Text::Plain(content) => one(content, emphasis),
        Text::Runs(list) => list
            .iter()
            .map(|run| {
                let mut emphasis = String::new();
                if run.bold {
                    emphasis.push_str("<w:b/><w:bCs/>");
                }
                if run.italic {
                    emphasis.push_str("<w:i/><w:iCs/>");
                }
                one(&run.text, &emphasis)
            })
            .collect(),
    }
}
