#![forbid(unsafe_code)]

fn main() {
    // Documents are parsed, and windows read, in a second copy of the program.
    if let Some(code) = evren_core::helper_main(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    evren_cli::init_logging();
    std::process::exit(evren_cli::run(std::env::args_os().skip(1)));
}
