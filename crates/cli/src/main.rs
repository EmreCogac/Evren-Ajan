fn main() {
    evren_cli::init_logging();
    std::process::exit(evren_cli::run(std::env::args_os().skip(1)));
}
