//! Creating and editing documents.
//!
//! An edit replaces only the bytes it must inside one XML part; every other
//! part is copied as stored. Where that would drop or move something the user
//! has in the file, nothing is produced.

mod create;
mod edit;

pub use create::{Align, Block, NewDocument, PageNumbers, Table, create};
pub use edit::{Edit, Edited, LOOKS_LOST, edit, edit_described, loses_looks, target_source};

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

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self::Plain(text)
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

/// A table cell: a plain text or runs, or `{"text": ..., "align": ...}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "CellInput")]
pub struct Cell {
    pub text: Text,
    pub align: Option<Align>,
}

impl Default for Text {
    fn default() -> Self {
        Self::Plain(String::new())
    }
}

impl<T: Into<Text>> From<T> for Cell {
    fn from(text: T) -> Self {
        Self {
            text: text.into(),
            align: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CellInput {
    Text(Text),
    Aligned(AlignedCell),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AlignedCell {
    text: Text,
    #[serde(default)]
    align: Option<Align>,
}

impl From<CellInput> for Cell {
    fn from(input: CellInput) -> Self {
        match input {
            CellInput::Text(text) => text.into(),
            CellInput::Aligned(cell) => Self {
                text: cell.text,
                align: cell.align,
            },
        }
    }
}

/// A number from JSON, kept as a whole count of the unit Word uses.
macro_rules! measure {
    ($(#[$doc:meta])* $name:ident, $method:ident, $scale:expr, $range:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
        #[serde(try_from = "f64")]
        pub struct $name(u32);

        impl $name {
            pub fn new(value: f64) -> Option<Self> {
                // Rounded down, so that 1.5 cm is 850 twips as word processors write it.
                $range
                    .contains(&value)
                    .then(|| Self((value * $scale) as u32))
            }

            pub(super) fn $method(self) -> u32 {
                self.0
            }
        }

        impl TryFrom<f64> for $name {
            type Error = WordError;

            fn try_from(value: f64) -> Result<Self, WordError> {
                Self::new(value).ok_or(WordError::BadInput)
            }
        }
    };
}

measure!(
    /// A length in centimetres, up to ten.
    Cm,
    twips,
    566.93,
    (0.0..=10.0)
);
measure!(
    /// A length in points, up to 72.
    Points,
    twips,
    20.0,
    (0.0..=72.0)
);
measure!(
    /// Line spacing as a multiple of single spacing, from 0.8 to 3.
    LineSpacing,
    units,
    240.0,
    (0.8..=3.0)
);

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
