//! What a window holds, and how its accessibility tree is walked.
//!
//! Nothing here is platform specific: a system gives a [`Node`], and the walk
//! decides what is asked of it. The rule that matters most is here, so that
//! every system follows it: an element is a password box until it says it is
//! not, and nothing that could hold its content is ever asked of one.

use std::time::Instant;

use serde::{Deserialize, Serialize};

pub const MAX_DEPTH: usize = 40;
/// Elements looked at, including those with nothing to report.
pub const MAX_VISITED: usize = 3000;
/// Elements reported.
pub const MAX_ELEMENTS: usize = 1200;
/// Bytes of names and values together.
pub const MAX_TEXT_BYTES: usize = 40_000;
pub const MAX_NAME_CHARS: usize = 200;
pub const MAX_VALUE_CHARS: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    Window,
    Button,
    CheckBox,
    RadioButton,
    ComboBox,
    Edit,
    Document,
    Text,
    Link,
    Image,
    List,
    ListItem,
    Menu,
    MenuItem,
    Tab,
    TabItem,
    Table,
    Row,
    Cell,
    Header,
    Tree,
    TreeItem,
    Slider,
    Progress,
    Toolbar,
    StatusBar,
    TitleBar,
    Group,
    Other,
}

impl Role {
    /// Whether an element of this kind can hold text the user entered.
    fn has_value(self) -> bool {
        matches!(
            self,
            Self::Edit
                | Self::Document
                | Self::ComboBox
                | Self::Cell
                | Self::ListItem
                | Self::TreeItem
                | Self::Slider
                | Self::Progress
                | Self::Other
        )
    }

    /// Whether it says nothing unless it has a name, a value or a state.
    fn is_frame(self) -> bool {
        matches!(self, Self::Group | Self::Other)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct States {
    pub disabled: bool,
    pub checked: Option<bool>,
    pub selected: bool,
    pub expanded: Option<bool>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Element {
    pub depth: u8,
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    pub password: bool,
    pub states: States,
}

/// What was read. `Debug` output never shows the window's text.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub elements: Vec<Element>,
    /// A limit was reached: there is more than this.
    pub cut: bool,
    /// Parts that belong to another program were left out.
    pub foreign: bool,
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("elements", &self.elements.len())
            .field("cut", &self.cut)
            .field("foreign", &self.foreign)
            .finish()
    }
}

/// One element of a window, as a system's accessibility interface shows it.
pub trait Node: Sized {
    /// The process that owns the element, `None` if it does not say.
    fn process_id(&self) -> Option<u32>;
    /// `None` when that cannot be told, which counts as yes.
    fn is_password(&self) -> Option<bool>;
    fn role(&self) -> Role;
    fn name(&self) -> String;
    /// Its content. Never called for a password box.
    fn value(&self, max_chars: usize) -> Option<String>;
    /// Never called for a password box.
    fn states(&self) -> States;
    /// At most `max` of them.
    fn children(&self, max: usize) -> Vec<Self>;
}

/// Reads the tree below `root`, a window of the process `process`, until
/// `deadline` or a limit.
pub fn walk<N: Node>(root: &N, process: u32, deadline: Instant) -> Snapshot {
    walk_with(root, process, deadline, &mut |_| {}).0
}

/// [`walk`] that also hands out each reported node, in the order of
/// [`Snapshot::elements`], and says whether every element was looked at and
/// the text budget was enough for all of them. A single content that is longer
/// than a value may be is clipped without that.
pub(crate) fn walk_with<N: Node>(
    root: &N,
    process: u32,
    deadline: Instant,
    keep: &mut dyn FnMut(&N),
) -> (Snapshot, bool) {
    let mut walk = Walk {
        process,
        deadline,
        keep,
        missed: false,
        visited: 0,
        bytes: 0,
        snapshot: Snapshot::default(),
    };
    walk.node(root, 0);
    let complete = !walk.missed && walk.bytes < MAX_TEXT_BYTES;
    (walk.snapshot, complete)
}

struct Walk<'a, N> {
    keep: &'a mut dyn FnMut(&N),
    /// Elements were left unseen.
    missed: bool,
    process: u32,
    deadline: Instant,
    visited: usize,
    bytes: usize,
    snapshot: Snapshot,
}

impl<N: Node> Walk<'_, N> {
    fn full(&self) -> bool {
        self.visited >= MAX_VISITED
            || self.snapshot.elements.len() >= MAX_ELEMENTS
            || self.bytes >= MAX_TEXT_BYTES
            || Instant::now() >= self.deadline
    }

    fn leave_out(&mut self) {
        self.missed = true;
        self.snapshot.cut = true;
    }

    fn node(&mut self, node: &N, depth: usize) {
        if self.full() {
            self.leave_out();
            return;
        }
        self.visited += 1;
        // Asked first: it decides what else may be asked.
        let password = node.is_password().unwrap_or(true);
        // Content shown by another program, such as an embedded web page, is
        // not the program the user allowed.
        if node.process_id() != Some(self.process) {
            self.snapshot.foreign = true;
            return;
        }
        let role = node.role();
        let name = self.clip(node.name(), MAX_NAME_CHARS);
        let name = if looks_hidden(&name, 3) {
            String::new()
        } else {
            name
        };
        let (value, states) = if password {
            (None, States::default())
        } else {
            let value = role
                .has_value()
                .then(|| node.value(MAX_VALUE_CHARS + 1))
                .flatten()
                .map(|value| self.clip(value, MAX_VALUE_CHARS))
                .filter(|value| !value.is_empty() && !looks_hidden(value, 1));
            (value, node.states())
        };
        let says_nothing = name.is_empty()
            && value.is_none()
            && !password
            && states == States::default()
            && role.is_frame();
        if !says_nothing {
            (self.keep)(node);
            self.snapshot.elements.push(Element {
                depth: depth as u8,
                role,
                name,
                value,
                password,
                states,
            });
        }
        // Whatever is inside a password box is its content.
        if password {
            return;
        }
        let room = MAX_VISITED - self.visited;
        let mut children = node.children(room + 1);
        if children.len() > room {
            children.truncate(room);
            self.leave_out();
        }
        if children.is_empty() {
            return;
        }
        if depth == MAX_DEPTH {
            self.leave_out();
            return;
        }
        for (index, child) in children.iter().enumerate() {
            self.node(child, depth + 1);
            if self.full() && index + 1 < children.len() {
                self.leave_out();
                break;
            }
        }
        if self.full() {
            self.snapshot.cut = true;
        }
    }

    /// The first `max` characters, within what is left of the text budget,
    /// which they are taken from.
    fn clip(&mut self, mut text: String, max: usize) -> String {
        let left = MAX_TEXT_BYTES.saturating_sub(self.bytes);
        let end = text
            .char_indices()
            .enumerate()
            .find(|(count, (at, c))| *count >= max || at + c.len_utf8() > left)
            .map(|(_, (at, _))| at);
        if let Some(end) = end {
            // Cut by the budget, not by the length of this one.
            self.missed |= text[..end].chars().count() < max;
            text.truncate(end);
            self.snapshot.cut = true;
        }
        self.bytes += text.len();
        text
    }
}

/// Only dots or stars, at least `min` of them: how a hidden password is drawn.
pub fn looks_hidden(text: &str, min: usize) -> bool {
    let mask = |c: char| {
        matches!(
            c,
            '*' | '.' | '·' | '•' | '‧' | '∙' | '●' | '⬤' | '⚫' | '∗' | '＊' | '◦' | '○'
        )
    };
    let text = text.trim();
    // Buttons named "..." are common and are not passwords.
    if min > 1 && text.chars().all(|c| c == '.') {
        return false;
    }
    text.chars().count() >= min && text.chars().all(|c| mask(c) || c.is_whitespace())
}

impl Snapshot {
    /// Whether this is something [`walk`] could have produced. What comes from
    /// another process is only taken if it is.
    pub fn is_within_limits(&self) -> bool {
        let text: usize = self
            .elements
            .iter()
            .map(|e| e.name.len() + e.value.as_ref().map_or(0, String::len))
            .sum();
        self.elements.len() <= MAX_ELEMENTS
            && text <= MAX_TEXT_BYTES
            && self.elements.iter().all(|e| {
                usize::from(e.depth) <= MAX_DEPTH
                    && e.name.chars().count() <= MAX_NAME_CHARS
                    && !looks_hidden(&e.name, 3)
                    && e.value.as_ref().is_none_or(|value| {
                        value.chars().count() <= MAX_VALUE_CHARS && !looks_hidden(value, 1)
                    })
                    && (!e.password || (e.value.is_none() && e.states == States::default()))
            })
    }
}

#[cfg(test)]
mod tests;
