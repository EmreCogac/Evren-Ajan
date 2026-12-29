//! The only place that uses `uiautomation`; nothing of it leaves this module.
//!
//! The crate can be made unsound from safe code (`SafeArray::from`,
//! `get_element`, `Handle::free`) and can simulate input. None of that is used.
//!
//! One cached request gets the shape of the window: kind, name, owner and
//! whether it is a password box. No content is cached; it is asked element by
//! element, only of those the walk found not to be password boxes.

use std::time::Instant;

use uiautomation::{
    UIAutomation, UIElement,
    patterns::UITextPattern,
    types::{ControlType, Handle, TreeScope, UIProperty},
};

use crate::tree::{self, Node, Role, Snapshot, States};

pub(crate) fn read(window: i64, process: u32, deadline: Instant) -> Option<Snapshot> {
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
    Some(tree::walk(&Element(root), process, deadline))
}

struct Element(UIElement);

impl Element {
    fn number(&self, property: UIProperty) -> Option<i32> {
        self.0.get_property_value(property).ok()?.try_into().ok()
    }

    fn flag(&self, property: UIProperty) -> Option<bool> {
        self.0.get_property_value(property).ok()?.try_into().ok()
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
        let Ok(kind) = self.0.get_cached_control_type() else {
            return Role::Other;
        };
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
