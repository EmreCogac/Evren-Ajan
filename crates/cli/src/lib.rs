#![forbid(unsafe_code)]

pub mod chat;
pub mod console;
pub mod eval;
pub mod login;
pub mod proxy;

use std::{ffi::OsStr, fmt, path::PathBuf};

pub const PROGRAM: &str = "evren-ajan";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Help,
    Version,
    Login,
    /// Keep the proxy user name and password, or with `remove` delete them.
    Proxy {
        remove: bool,
    },
    /// With the folder to work in, or `None` to be asked.
    Chat(Option<PathBuf>),
    Eval(eval::EvalCommand),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    MissingCommand,
    UnknownCommand,
    UnknownOption,
    UnexpectedArgument,
    InvalidArgumentEncoding,
    Eval(eval::ArgError),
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
            CliError::Eval(error) => write!(f, "{error}"),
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
  login    EVREN anahtarını doğrular, kullanım şartlarını gösterir ve anahtarı saklar
  proxy    Kurum proxy'sinin kullanıcı adı ve parolasını saklar; silmek için: proxy sil
  chat     Seçtiğin klasörde ajanla sohbet eder: chat [klasör]
  eval     Modellerin araç çağrısı başarısını ölçer; ayrıntı için: eval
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

    if first == "chat" {
        let folder = args.next().map(|arg| PathBuf::from(arg.as_ref()));
        return match args.next() {
            Some(_) => Err(CliError::UnexpectedArgument),
            None => Ok(Action::Chat(folder)),
        };
    }

    if first == "proxy" {
        let remove = match args.next() {
            None => false,
            Some(word) if word.as_ref() == "sil" => true,
            Some(_) => return Err(CliError::UnexpectedArgument),
        };
        return match args.next() {
            Some(_) => Err(CliError::UnexpectedArgument),
            None => Ok(Action::Proxy { remove }),
        };
    }

    if first == "eval" {
        return eval::parse(args).map(Action::Eval).map_err(CliError::Eval);
    }

    let action = match first {
        "-h" | "--help" | "help" => Action::Help,
        "-V" | "--version" | "version" => Action::Version,
        "login" => Action::Login,
        other if other.starts_with('-') => return Err(CliError::UnknownOption),
        _ => return Err(CliError::UnknownCommand),
    };

    if args.next().is_some() {
        return Err(CliError::UnexpectedArgument);
    }

    Ok(action)
}

fn dispatch(action: Action) -> anyhow::Result<()> {
    match action {
        Action::Login => login::run_native(),
        Action::Proxy { remove } => proxy::run_native(remove),
        Action::Chat(folder) => chat::run_native(folder.as_deref()),
        Action::Eval(command) => eval::run(command),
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
        assert_eq!(parse(["chat"]).unwrap(), Action::Chat(None));
        assert_eq!(
            parse(["chat", "Belgeler"]).unwrap(),
            Action::Chat(Some("Belgeler".into()))
        );
        assert_eq!(parse(["chat", "a", "b"]), Err(CliError::UnexpectedArgument));
    }

    #[test]
    fn proxy_takes_only_the_word_for_delete() {
        assert_eq!(parse(["proxy"]).unwrap(), Action::Proxy { remove: false });
        assert_eq!(
            parse(["proxy", "sil"]).unwrap(),
            Action::Proxy { remove: true }
        );
        // A password typed on the command line would stay in the history.
        assert_eq!(parse(["proxy", "gizli"]), Err(CliError::UnexpectedArgument));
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
    fn eval_is_parsed_and_bad_input_stops_before_anything_starts() {
        assert!(help_text().contains("eval"));
        assert_eq!(
            parse(["eval"]).unwrap(),
            Action::Eval(eval::EvalCommand::Help)
        );
        assert_eq!(run(["eval"]), 0);
        assert_eq!(run(["eval", "senaryolar"]), 0);
        assert_eq!(run(["eval", "canli"]), 2);
        assert_eq!(run(["eval", "canli", "--tekrar", "9"]), 2);
        let secret = "evren_llm_example_token";
        let error = parse(["eval", "canli", secret]).unwrap_err();
        assert!(!format!("{error:?} {error}").contains(secret));
    }

    #[test]
    fn run_returns_exit_codes() {
        assert_eq!(run(["--help"]), 0);
        assert_eq!(run(["bilinmeyen"]), 2);
    }
}
