//! Which windows there are and which program owns each, on Windows.

use std::path::PathBuf;

use evren_policy::screen::Elevation;
use winsafe::{self as w, co};

use crate::{Desktop, Window};

pub(crate) struct SystemDesktop;

fn handles() -> Vec<w::HWND> {
    let mut handles = Vec::new();
    // A failure leaves what was collected, which is safe to offer.
    let _ = w::EnumWindows(|window| {
        handles.push(window);
        true
    });
    handles
}

fn id_of(window: &w::HWND) -> i64 {
    window.ptr() as isize as i64
}

/// `None` for a window that is not shown, has no title, belongs to this
/// process or whose program cannot be told.
fn describe(window: &w::HWND) -> Option<Window> {
    if !window.IsWindowVisible() {
        return None;
    }
    let (_, process) = window.GetWindowThreadProcessId();
    if process == 0 || process == std::process::id() {
        return None;
    }
    let handle =
        w::HPROCESS::OpenProcess(co::PROCESS::QUERY_LIMITED_INFORMATION, false, process).ok()?;
    let program = PathBuf::from(
        handle
            .QueryFullProcessImageName(co::PROCESS_NAME::WIN32)
            .ok()?,
    );
    let title = window.GetWindowText().ok()?;
    if title.trim().is_empty() {
        return None;
    }
    Some(Window {
        id: id_of(window),
        process,
        program,
        elevation: elevation(&handle),
        title,
    })
}

fn elevation(process: &w::HPROCESS) -> Elevation {
    let elevated = process
        .OpenProcessToken(co::TOKEN::QUERY)
        .and_then(|token| {
            match token.GetTokenInformation(co::TOKEN_INFORMATION_CLASS::Elevation)? {
                w::TokenInfo::Elevation(information) => Ok(Some(information.TokenIsElevated())),
                _ => Ok(None),
            }
        });
    match elevated {
        Ok(Some(false)) => Elevation::Normal,
        Ok(Some(true)) => Elevation::Elevated,
        Ok(None) | Err(_) => Elevation::Unknown,
    }
}

impl Desktop for SystemDesktop {
    fn windows(&self) -> Vec<Window> {
        handles().iter().filter_map(describe).collect()
    }

    fn window(&self, id: i64) -> Option<Window> {
        // Only the one asked for is looked at.
        handles()
            .iter()
            .find(|window| id_of(window) == id)
            .and_then(describe)
    }
}
