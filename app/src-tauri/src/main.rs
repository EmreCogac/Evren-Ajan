#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Documents are parsed, and windows read, in a second copy of the program,
    // which must do nothing else: no window, no logging.
    if let Some(code) = evren_core::helper_main(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    evren_app::run();
}
