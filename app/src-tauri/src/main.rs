#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(error) = evren_app::run() {
        eprintln!("Uygulama açılamadı: {error}");
        std::process::exit(1);
    }
}
