#![forbid(unsafe_code)]

pub mod agent;
pub mod canonical;
pub mod context;
pub mod evren;
pub mod history;
pub mod masked;
pub mod mcp;
pub mod memory;
pub mod message;
mod model;
pub mod output;
pub mod parser;
pub mod paths;
pub mod prompt;
pub mod registry;
mod retry;
mod sealed;
pub mod session;
pub mod skills;
pub mod snapshot;
pub mod text;
pub mod tool;
pub mod tools;

/// Call this first thing in `main`, before logging or a window, with the
/// arguments after the program name. `Some` means this process was started to
/// read a window or to parse a document: exit with that code at once.
pub fn helper_main(arguments: impl Iterator<Item = std::ffi::OsString>) -> Option<i32> {
    let arguments: Vec<_> = arguments.collect();
    // Both are called, so that both know this program can act as their child.
    let screen = evren_screen::helper_main(arguments.clone().into_iter());
    let parser = parser::helper_main(arguments.into_iter());
    screen.or(parser)
}
