//! The only place that uses `uiautomation`; nothing of it leaves this module.
//!
//! The crate can be made unsound from safe code (`SafeArray::from`,
//! `get_element`, `Handle::free`) and can simulate input. None of that is used.
//!
//! One cached request gets the shape of the window: kind, name, owner and
//! whether it is a password box. No content is cached; it is asked element by
//! element, only of those the walk found not to be password boxes.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use uiautomation::{
    UIAutomation, UIElement,
    patterns::{
        UIInvokePattern, UISelectionItemPattern, UITextPattern, UITogglePattern, UIValuePattern,
    },
    types::{ControlType, Handle, ToggleState, TreeScope, UIProperty},
};
use winsafe::{self as w, co};

use crate::{
    act::{self, ActError, Action, Answer, Described, Done, Shown},
    tree::{self, Node, Role, Snapshot, States},
};

fn root(window: i64) -> Option<Element> {
    let automation = UIAutomation::new().ok()?;
    let request = automation.create_cache_request().ok()?;
    for property in [
        UIProperty::IsPassword,
        UIProperty::ControlType,
        UIProperty::Name,
        UIProperty::ProcessId,
        UIProperty::IsEnabled,
    ] {
        request.add_property(property).ok()?;
    }
    request.set_tree_scope(TreeScope::Subtree).ok()?;
    request
        .set_tree_filter(automation.get_control_view_condition().ok()?)
        .ok()?;
    let root = automation
        .element_from_handle_build_cache(Handle::from(window as isize), &request)
        .ok()?;
    Some(Element(root))
}

pub(crate) fn read(window: i64, process: u32, deadline: Instant) -> Option<Snapshot> {
    Some(tree::walk(&root(window)?, process, deadline))
}

/// The element the user approved, found again in a fresh reading.
pub(crate) struct Prepared {
    element: Element,
    process: u32,
    wanted: Described,
}

/// Also refuses if the window no longer shows the record `record` was taken
/// from; see [`act::record_digest`].
pub(crate) fn prepare(
    window: i64,
    process: u32,
    title: &str,
    wanted: &Described,
    record: u64,
    deadline: Instant,
) -> Result<Prepared, ActError> {
    let root = root(window).ok_or(ActError::Failed)?;
    let mut nodes = Vec::new();
    let (snapshot, complete) = tree::walk_with(&root, process, deadline, &mut |node: &Element| {
        nodes.push(node.clone());
    });
    let index = act::pick(&snapshot, complete, wanted)?;
    if act::record_digest(&snapshot, title, wanted) != record {
        return Err(ActError::Changed);
    }
    Ok(Prepared {
        element: nodes.swap_remove(index),
        process,
        wanted: wanted.clone(),
    })
}

impl Prepared {
    /// Looks at the element once more and does the one thing asked. Anything
    /// that fails before the pattern call certainly did nothing.
    pub(crate) fn perform(&self, action: &Action, stop: &StopWatch) -> Answer {
        let element = &self.element.0;
        let gone = |_| ActError::Missing;
        if element.get_process_id().ok() != Some(self.process) {
            return Err(ActError::Missing);
        }
        if element.is_password().map_err(gone)? {
            return Err(ActError::Password);
        }
        if element.get_name().map_err(gone)? != self.wanted.name
            || self.element.live_role() != Some(self.wanted.role)
        {
            return Err(ActError::Missing);
        }
        if !element.is_enabled().map_err(gone)? {
            return Err(ActError::Disabled);
        }
        if !action.fits(self.wanted.role) {
            return Err(ActError::Unsupported);
        }
        let no = |_| ActError::Unsupported;
        let go = || {
            if stop.taken_over() {
                Err(ActError::Stopped)
            } else {
                Ok(())
            }
        };
        let sent = |result: uiautomation::Result<()>| match result {
            Ok(()) => Ok(Done::Sent),
            Err(_) => Err(ActError::Unclear),
        };
        let confirmed = |look: &dyn Fn() -> Option<Shown>| {
            act::confirmed(action, look, || thread::sleep(act::LOOK_PAUSE))
        };
        match action {
            Action::Press => {
                let pattern: UIInvokePattern = element.get_pattern().map_err(no)?;
                go()?;
                sent(pattern.invoke())
            }
            Action::Choose => {
                let pattern: UISelectionItemPattern = element.get_pattern().map_err(no)?;
                go()?;
                sent(pattern.select())?;
                confirmed(&|| pattern.is_selected().ok().map(Shown::Selected))
            }
            Action::Tick | Action::Untick => {
                let wanted = if *action == Action::Tick {
                    ToggleState::On
                } else {
                    ToggleState::Off
                };
                let pattern: UITogglePattern = element.get_pattern().map_err(no)?;
                if pattern.get_toggle_state().map_err(no)? == wanted {
                    return Ok(Done::Already);
                }
                go()?;
                sent(pattern.toggle())?;
                // A three state box may need another step, which is not taken.
                confirmed(&|| {
                    let state = pattern.get_toggle_state().ok()?;
                    Some(Shown::Checked(match state {
                        ToggleState::On => Some(true),
                        ToggleState::Off => Some(false),
                        ToggleState::Indeterminate => None,
                    }))
                })
            }
            Action::Write(text) => {
                let pattern: UIValuePattern = element.get_pattern().map_err(no)?;
                if pattern.is_readonly().map_err(no)? {
                    return Err(ActError::Unsupported);
                }
                // Windows edit boxes show a line break only with both.
                let text = text.replace('\n', "\r\n");
                go()?;
                sent(pattern.set_value(&text))?;
                confirmed(&|| {
                    // Asked again first: a box can turn into a password box,
                    // whose content is never read.
                    if element.is_password().ok()? {
                        return None;
                    }
                    pattern.get_value().ok().map(Shown::Value)
                })
            }
        }
    }
}

/// Esc or a moved pointer, looked at every few milliseconds. No hook: what
/// happens and ends between two looks is missed, and nothing can stop a call
/// that already reached the program.
pub(crate) struct StopWatch {
    start: (i32, i32),
    seen: Arc<AtomicBool>,
}

fn button_down() -> bool {
    [
        co::VK::LBUTTON,
        co::VK::RBUTTON,
        co::VK::MBUTTON,
        co::VK::XBUTTON1,
        co::VK::XBUTTON2,
    ]
    .into_iter()
    .any(w::GetAsyncKeyState)
}

fn pointer() -> Option<(i32, i32)> {
    w::GetCursorPos().ok().map(|at| (at.x, at.y))
}

impl StopWatch {
    /// Waits for the pointer to rest with Space, Enter and the mouse buttons up,
    /// and watches from there. `None` if the user stops meanwhile, that does not happen in time
    /// or the pointer cannot be read.
    pub(crate) fn once_rested() -> Option<Self> {
        let began = Instant::now();
        let mut still = None;
        loop {
            let escape = w::GetAsyncKeyState(co::VK::ESCAPE);
            let held = w::GetAsyncKeyState(co::VK::SPACE)
                || w::GetAsyncKeyState(co::VK::RETURN)
                || button_down();
            match act::rest(&mut still, pointer(), escape, held, began.elapsed()) {
                act::Rest::At(start) => return Some(Self::start(start)),
                act::Rest::Moving => thread::sleep(Duration::from_millis(10)),
                act::Rest::Stop => return None,
            }
        }
    }

    fn start(start: (i32, i32)) -> Self {
        let seen = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&seen);
        thread::spawn(move || {
            loop {
                if Self::now(start) {
                    flag.store(true, Ordering::SeqCst);
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
        });
        Self { start, seen }
    }

    /// A pointer that cannot be asked for, as on a locked screen, counts as
    /// taken over, and so does a click where it rests.
    fn now(start: (i32, i32)) -> bool {
        let escape = w::GetAsyncKeyState(co::VK::ESCAPE);
        button_down() || pointer().is_none_or(|at| act::took_over(start, at, escape))
    }

    pub(crate) fn taken_over(&self) -> bool {
        self.seen.load(Ordering::SeqCst) || Self::now(self.start)
    }
}

#[derive(Clone)]
struct Element(UIElement);

fn role_of(kind: ControlType) -> Role {
    match kind {
        ControlType::Window => Role::Window,
        ControlType::Button | ControlType::SplitButton => Role::Button,
        ControlType::CheckBox => Role::CheckBox,
        ControlType::RadioButton => Role::RadioButton,
        ControlType::ComboBox => Role::ComboBox,
        ControlType::Edit | ControlType::Spinner => Role::Edit,
        ControlType::Document => Role::Document,
        ControlType::Text => Role::Text,
        ControlType::Hyperlink => Role::Link,
        ControlType::Image => Role::Image,
        ControlType::List => Role::List,
        ControlType::ListItem => Role::ListItem,
        ControlType::Menu | ControlType::MenuBar => Role::Menu,
        ControlType::MenuItem => Role::MenuItem,
        ControlType::Tab => Role::Tab,
        ControlType::TabItem => Role::TabItem,
        ControlType::Table | ControlType::DataGrid => Role::Table,
        ControlType::DataItem => Role::Cell,
        ControlType::Header | ControlType::HeaderItem => Role::Header,
        ControlType::Tree => Role::Tree,
        ControlType::TreeItem => Role::TreeItem,
        ControlType::Slider => Role::Slider,
        ControlType::ProgressBar => Role::Progress,
        ControlType::ToolBar => Role::Toolbar,
        ControlType::StatusBar => Role::StatusBar,
        ControlType::TitleBar => Role::TitleBar,
        ControlType::Group | ControlType::Pane => Role::Group,
        _ => Role::Other,
    }
}

impl Element {
    fn number(&self, property: UIProperty) -> Option<i32> {
        self.0.get_property_value(property).ok()?.try_into().ok()
    }

    fn flag(&self, property: UIProperty) -> Option<bool> {
        self.0.get_property_value(property).ok()?.try_into().ok()
    }

    fn live_role(&self) -> Option<Role> {
        self.0.get_control_type().ok().map(role_of)
    }
}

impl Node for Element {
    fn process_id(&self) -> Option<u32> {
        u32::try_from(self.0.get_cached_process_id().ok()?).ok()
    }

    fn is_password(&self) -> Option<bool> {
        self.0.is_cached_password().ok()
    }

    fn role(&self) -> Role {
        self.0
            .get_cached_control_type()
            .map_or(Role::Other, role_of)
    }

    fn name(&self) -> String {
        self.0.get_cached_name().unwrap_or_default()
    }

    fn value(&self, max_chars: usize) -> Option<String> {
        // Asked again just before: a box can turn into a password box.
        if self.0.is_password().ok()? {
            return None;
        }
        let value = self
            .0
            .get_property_value(UIProperty::ValueValue)
            .ok()
            .and_then(|value| value.get_string().ok())
            .filter(|value| !value.is_empty());
        if value.is_some() || !matches!(self.role(), Role::Edit | Role::Document) {
            return value;
        }
        let pattern: UITextPattern = self.0.get_pattern().ok()?;
        let max = i32::try_from(max_chars).ok()?;
        pattern.get_document_range().ok()?.get_text(max).ok()
    }

    fn states(&self) -> States {
        let role = self.role();
        let checked = (role == Role::CheckBox)
            .then(|| self.number(UIProperty::ToggleToggleState))
            .flatten()
            .map(|state| state == 1);
        let chosen = matches!(
            role,
            Role::RadioButton | Role::ListItem | Role::TabItem | Role::TreeItem
        ) && self.flag(UIProperty::SelectionItemIsSelected) == Some(true);
        let expanded = matches!(role, Role::ComboBox | Role::TreeItem)
            .then(|| self.number(UIProperty::ExpandCollapseExpandCollapseState))
            .flatten()
            .and_then(|state| match state {
                0 => Some(false),
                1 | 2 => Some(true),
                _ => None,
            });
        States {
            disabled: self.0.is_cached_enabled() == Ok(false),
            checked,
            selected: chosen,
            expanded,
        }
    }

    fn children(&self, max: usize) -> Vec<Self> {
        // An element without children answers with an error.
        self.0
            .get_cached_children()
            .unwrap_or_default()
            .into_iter()
            .take(max)
            .map(Element)
            .collect()
    }
}
