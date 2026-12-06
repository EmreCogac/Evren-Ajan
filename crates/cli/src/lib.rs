use std::{ffi::OsStr, fmt};

use anyhow::anyhow;

pub const PROGRAM: &str = "evren-ajan";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Help,
    Version,
    Login,
    Chat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    MissingCommand,
    UnknownCommand,
    UnknownOption,
    UnexpectedArgument,
    InvalidArgumentEncoding,
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CliError::MissingCommand => write!(f, "Bir komut belirtmelisiniz."),
            CliError::UnknownCommand => f.write_str("Bilinmeyen komut."),
            CliError::UnknownOption => f.write_str("Bilinmeyen seçenek."),
            CliError::UnexpectedArgument => f.write_str("Beklenmeyen argüman."),
            CliError::InvalidArgumentEncoding => {
                f.write_str("Komut satırı geçerli metin içermiyor.")
            }
        }
    }
}

impl std::error::Error for CliError {}

pub fn help_text() -> String {
    format!(
        "\
{PROGRAM} — Evren AI Ajan komut satırı aracı

Kullanım
  {PROGRAM} [komut]

Komutlar
  login    EVREN anahtarını doğrular ve kullanım şartlarını gösterir (henüz hazır değil)
  chat     Modelle sohbet eder (henüz hazır değil)
  help     Bu yardım metnini gösterir

Seçenekler
  -h, --help     Bu yardım metnini gösterir
  -V, --version  Sürüm bilgisini gösterir
"
    )
}

pub fn parse<I, S>(args: I) -> Result<Action, CliError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut args = args.into_iter();

    let Some(first) = args.next() else {
        return Err(CliError::MissingCommand);
    };
    let first = first
        .as_ref()
        .to_str()
        .ok_or(CliError::InvalidArgumentEncoding)?;

    let action = match first {
        "-h" | "--help" | "help" => Action::Help,
        "-V" | "--version" | "version" => Action::Version,
        "login" => Action::Login,
        "chat" => Action::Chat,
        other if other.starts_with('-') => return Err(CliError::UnknownOption),
        _ => return Err(CliError::UnknownCommand),
    };

    if args.next().is_some() {
        return Err(CliError::UnexpectedArgument);
    }

    Ok(action)
}

fn dispatch(action: Action) -> anyhow::Result<()> {
    tracing::debug!(?action, "komut işleniyor");

    match action {
        Action::Login => Err(anyhow!("`login` komutu henüz hazır değil.")),
        Action::Chat => Err(anyhow!("`chat` komutu henüz hazır değil.")),
        Action::Help | Action::Version => Ok(()),
    }
}

pub fn run<I, S>(args: I) -> i32
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    match parse(args) {
        Ok(Action::Help) => {
            print!("{}", help_text());
            0
        }
        Ok(Action::Version) => {
            println!("{PROGRAM} {VERSION}");
            0
        }
        Ok(action) => match dispatch(action) {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("{error}");
                1
            }
        },
        Err(error) => {
            eprintln!("{error}");
            eprintln!();
            eprintln!("Yardım için {PROGRAM} --help komutunu kullanın.");
            2
        }
    }
}

pub fn init_logging() {
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_target(false)
        .with_max_level(tracing::Level::WARN)
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_is_turkish_and_lists_subcommands() {
        let help = help_text();
        assert!(help.contains("Kullanım"));
        assert!(help.contains("login"));
        assert!(help.contains("chat"));
        assert!(help.contains("henüz hazır değil"));
    }

    #[test]
    fn help_flags_and_command_are_recognized() {
        assert_eq!(parse(["--help"]).unwrap(), Action::Help);
        assert_eq!(parse(["-h"]).unwrap(), Action::Help);
        assert_eq!(parse(["help"]).unwrap(), Action::Help);
    }

    #[test]
    fn version_flags_and_command_are_recognized() {
        assert_eq!(parse(["--version"]).unwrap(), Action::Version);
        assert_eq!(parse(["-V"]).unwrap(), Action::Version);
        assert_eq!(parse(["version"]).unwrap(), Action::Version);
    }

    #[test]
    fn subcommands_are_recognized() {
        assert_eq!(parse(["login"]).unwrap(), Action::Login);
        assert_eq!(parse(["chat"]).unwrap(), Action::Chat);
    }

    #[test]
    fn missing_command_fails_in_turkish() {
        let error = parse(std::iter::empty::<&str>()).unwrap_err();
        assert_eq!(error, CliError::MissingCommand);
        assert!(error.to_string().contains("komut"));
    }

    #[test]
    fn unknown_command_fails_in_turkish() {
        let error = parse(["bilinmeyen"]).unwrap_err();
        assert_eq!(error, CliError::UnknownCommand);
        assert!(error.to_string().contains("Bilinmeyen komut"));
    }

    #[test]
    fn unknown_option_fails_in_turkish() {
        let error = parse(["--yok"]).unwrap_err();
        assert_eq!(error, CliError::UnknownOption);
        assert!(error.to_string().contains("Bilinmeyen seçenek"));
    }

    #[test]
    fn unexpected_argument_fails_in_turkish() {
        let error = parse(["login", "fazla"]).unwrap_err();
        assert_eq!(error, CliError::UnexpectedArgument);
        assert!(error.to_string().contains("Beklenmeyen argüman"));
    }

    #[test]
    fn errors_do_not_echo_arguments() {
        let secret = "evren_llm_example_token";
        let option = format!("--{secret}");
        for args in [vec![secret], vec![&option], vec!["login", secret]] {
            let error = parse(args).unwrap_err();
            assert!(!format!("{error:?} {error}").contains(secret));
        }
    }

    #[cfg(unix)]
    #[test]
    fn invalid_argument_encoding_is_handled() {
        use std::os::unix::ffi::OsStrExt;

        let bytes = OsStr::from_bytes(b"\xff");
        assert_eq!(parse([bytes]), Err(CliError::InvalidArgumentEncoding));
    }

    #[test]
    fn subcommands_report_not_ready() {
        assert!(
            dispatch(Action::Login)
                .unwrap_err()
                .to_string()
                .contains("henüz hazır değil")
        );
        assert!(
            dispatch(Action::Chat)
                .unwrap_err()
                .to_string()
                .contains("henüz hazır değil")
        );
    }

    #[test]
    fn run_returns_exit_codes() {
        assert_eq!(run(["--help"]), 0);
        assert_eq!(run(["login"]), 1);
        assert_eq!(run(["chat"]), 1);
        assert_eq!(run(["bilinmeyen"]), 2);
    }
}
