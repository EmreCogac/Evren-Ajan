//! Command line of `evren-ajan eval`.
//!
//! Errors never repeat what the user typed, so a pasted key cannot end up on screen.

use std::{ffi::OsStr, fmt, path::PathBuf};

/// Most repeats of each scenario.
pub const MAX_REPEAT: u8 = 5;
/// Most models named on the command line.
pub const MAX_MODELS: usize = 20;
const MAX_MODEL_ID_BYTES: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalCommand {
    Help,
    /// Lists the scenarios and tools. Works offline.
    Scenarios,
    /// The live measurement, which the user has to start explicitly.
    Live(LiveOptions),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveOptions {
    pub models: ModelSelection,
    pub repeat: u8,
    pub report_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelSelection {
    Named(Vec<String>),
    /// Every model the gateway lists with `capabilities.tools == true`.
    AllToolCapable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgError {
    UnknownSubcommand,
    UnknownOption,
    UnexpectedArgument,
    MissingValue,
    InvalidEncoding,
    NoModel,
    ConflictingModelOptions,
    TooManyModels,
    InvalidModel,
    InvalidRepeat,
    DuplicateOption,
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnknownSubcommand => "Bilinmeyen ölçüm komutu.",
            Self::UnknownOption => "Bilinmeyen ölçüm seçeneği.",
            Self::UnexpectedArgument => "Beklenmeyen argüman.",
            Self::MissingValue => "Seçeneğin değeri eksik.",
            Self::InvalidEncoding => "Komut satırı geçerli metin içermiyor.",
            Self::NoModel => "Ölçülecek modeli belirtmelisiniz: --model <ad> veya --tum-modeller.",
            Self::ConflictingModelOptions => "--model ile --tum-modeller birlikte kullanılamaz.",
            Self::TooManyModels => "Bir seferde en fazla 20 model ölçülebilir.",
            Self::InvalidModel => {
                "Model adı geçersiz. Yalnızca harf, rakam ve . _ - : / karakterleri kullanılabilir."
            }
            Self::InvalidRepeat => "--tekrar değeri 1 ile 5 arasında bir sayı olmalıdır.",
            Self::DuplicateOption => "Aynı seçenek birden fazla kez verilemez.",
        })
    }
}

impl std::error::Error for ArgError {}

fn text(value: &OsStr) -> Result<&str, ArgError> {
    value.to_str().ok_or(ArgError::InvalidEncoding)
}

fn check_model(id: &str) -> Result<(), ArgError> {
    let first_ok = id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    let rest_ok = id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/'));
    if first_ok && rest_ok && id.len() <= MAX_MODEL_ID_BYTES && !id.contains("..") {
        Ok(())
    } else {
        Err(ArgError::InvalidModel)
    }
}

/// Parses what follows `eval`.
pub fn parse<I, S>(args: I) -> Result<EvalCommand, ArgError>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut args = args.into_iter();
    let Some(first) = args.next() else {
        return Ok(EvalCommand::Help);
    };
    let command = match text(first.as_ref())? {
        "help" | "-h" | "--help" => EvalCommand::Help,
        "senaryolar" => EvalCommand::Scenarios,
        "canli" | "canlı" => return parse_live(args).map(EvalCommand::Live),
        other if other.starts_with('-') => return Err(ArgError::UnknownOption),
        _ => return Err(ArgError::UnknownSubcommand),
    };
    if args.next().is_some() {
        return Err(ArgError::UnexpectedArgument);
    }
    Ok(command)
}

fn parse_live<I, S>(mut args: I) -> Result<LiveOptions, ArgError>
where
    I: Iterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut models: Vec<String> = Vec::new();
    let mut all_models = false;
    let mut repeat = None;
    let mut report_path = None;

    while let Some(arg) = args.next() {
        match text(arg.as_ref())? {
            "--model" => {
                let value = args.next().ok_or(ArgError::MissingValue)?;
                let id = text(value.as_ref())?;
                check_model(id)?;
                if !models.iter().any(|known| known == id) {
                    models.push(id.to_owned());
                }
                if models.len() > MAX_MODELS {
                    return Err(ArgError::TooManyModels);
                }
            }
            "--tum-modeller" => {
                if std::mem::replace(&mut all_models, true) {
                    return Err(ArgError::DuplicateOption);
                }
            }
            "--tekrar" => {
                if repeat.is_some() {
                    return Err(ArgError::DuplicateOption);
                }
                let value = args.next().ok_or(ArgError::MissingValue)?;
                let number: u8 = text(value.as_ref())?
                    .parse()
                    .map_err(|_| ArgError::InvalidRepeat)?;
                if !(1..=MAX_REPEAT).contains(&number) {
                    return Err(ArgError::InvalidRepeat);
                }
                repeat = Some(number);
            }
            "--rapor" => {
                if report_path.is_some() {
                    return Err(ArgError::DuplicateOption);
                }
                let value = args.next().ok_or(ArgError::MissingValue)?;
                let path = value.as_ref();
                if path.is_empty() || path.to_str().is_some_and(|text| text.starts_with('-')) {
                    return Err(ArgError::MissingValue);
                }
                report_path = Some(PathBuf::from(path));
            }
            other if other.starts_with('-') => return Err(ArgError::UnknownOption),
            _ => return Err(ArgError::UnexpectedArgument),
        }
    }

    let models = match (models.is_empty(), all_models) {
        (false, true) => return Err(ArgError::ConflictingModelOptions),
        (true, false) => return Err(ArgError::NoModel),
        (true, true) => ModelSelection::AllToolCapable,
        (false, false) => ModelSelection::Named(models),
    };
    Ok(LiveOptions {
        models,
        repeat: repeat.unwrap_or(1),
        report_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(args: &[&str]) -> Result<LiveOptions, ArgError> {
        let mut all = vec!["canli"];
        all.extend_from_slice(args);
        match parse(all)? {
            EvalCommand::Live(options) => Ok(options),
            other => panic!("not live: {other:?}"),
        }
    }

    #[test]
    fn no_arguments_and_help_show_the_help() {
        assert_eq!(parse(std::iter::empty::<&str>()), Ok(EvalCommand::Help));
        for word in ["help", "-h", "--help"] {
            assert_eq!(parse([word]), Ok(EvalCommand::Help));
        }
        assert_eq!(parse(["help", "x"]), Err(ArgError::UnexpectedArgument));
    }

    #[test]
    fn the_scenario_list_needs_no_options() {
        assert_eq!(parse(["senaryolar"]), Ok(EvalCommand::Scenarios));
        assert_eq!(
            parse(["senaryolar", "--model", "a"]),
            Err(ArgError::UnexpectedArgument)
        );
    }

    #[test]
    fn live_never_starts_without_naming_the_models() {
        assert_eq!(live(&[]), Err(ArgError::NoModel));
        assert_eq!(live(&["--tekrar", "2"]), Err(ArgError::NoModel));
    }

    #[test]
    fn named_models_repeat_and_report_path_are_read() {
        let options = live(&[
            "--model",
            "glm-5.3",
            "--model",
            "qwen3.8-flash-next",
            "--model",
            "glm-5.3",
            "--tekrar",
            "3",
            "--rapor",
            "rapor.md",
        ])
        .unwrap();
        assert_eq!(
            options.models,
            ModelSelection::Named(vec!["glm-5.3".to_owned(), "qwen3.8-flash-next".to_owned()])
        );
        assert_eq!(options.repeat, 3);
        assert_eq!(options.report_path, Some(PathBuf::from("rapor.md")));
    }

    #[test]
    fn all_models_option_stands_alone() {
        let options = live(&["--tum-modeller"]).unwrap();
        assert_eq!(options.models, ModelSelection::AllToolCapable);
        assert_eq!(options.repeat, 1);
        assert_eq!(options.report_path, None);
        assert_eq!(
            live(&["--tum-modeller", "--model", "a"]),
            Err(ArgError::ConflictingModelOptions)
        );
        assert_eq!(
            live(&["--tum-modeller", "--tum-modeller"]),
            Err(ArgError::DuplicateOption)
        );
        assert!(parse(["canlı", "--tum-modeller"]).is_ok());
    }

    #[test]
    fn repeat_must_be_between_one_and_five() {
        for value in ["0", "6", "-1", "x", "", "256"] {
            assert_eq!(
                live(&["--model", "a", "--tekrar", value]),
                Err(ArgError::InvalidRepeat),
                "{value:?}"
            );
        }
        assert_eq!(live(&["--model", "a", "--tekrar", "5"]).unwrap().repeat, 5);
        assert_eq!(
            live(&["--model", "a", "--tekrar", "1", "--tekrar", "2"]),
            Err(ArgError::DuplicateOption)
        );
    }

    #[test]
    fn model_ids_are_checked_and_values_cannot_be_options() {
        for id in [
            "",
            "-x",
            "--tum-modeller",
            "a b",
            "a\nb",
            "a..b",
            "ç",
            &"a".repeat(101),
        ] {
            assert_eq!(
                live(&["--model", id]),
                Err(ArgError::InvalidModel),
                "{id:?}"
            );
        }
        assert!(live(&["--model", "org/model:v1.2_x-y"]).is_ok());
        assert_eq!(live(&["--model"]), Err(ArgError::MissingValue));
        assert_eq!(
            live(&["--model", "a", "--rapor"]),
            Err(ArgError::MissingValue)
        );
        assert_eq!(
            live(&["--model", "a", "--rapor", "--tum-modeller"]),
            Err(ArgError::MissingValue)
        );
    }

    #[test]
    fn too_many_models_are_refused() {
        let ids: Vec<String> = (0..=MAX_MODELS).map(|n| format!("m{n}")).collect();
        let mut args = Vec::new();
        for id in &ids {
            args.push("--model");
            args.push(id.as_str());
        }
        assert_eq!(live(&args), Err(ArgError::TooManyModels));
    }

    #[test]
    fn unknown_things_are_refused_without_echoing_them() {
        let secret = "evren_llm_example_token";
        let option = format!("--{secret}");
        for args in [
            vec!["canli", "--model", "a", secret],
            vec!["canli", "--model", "a", option.as_str()],
            vec![secret],
            vec![option.as_str()],
        ] {
            let error = parse(args).unwrap_err();
            assert!(!format!("{error:?} {error}").contains(secret));
        }
        assert_eq!(parse(["bilinmeyen"]), Err(ArgError::UnknownSubcommand));
        assert_eq!(parse(["--yok"]), Err(ArgError::UnknownOption));
        assert_eq!(live(&["--yok"]), Err(ArgError::UnknownOption));
    }

    #[test]
    fn errors_are_turkish() {
        assert!(ArgError::NoModel.to_string().contains("--model"));
        assert!(ArgError::InvalidRepeat.to_string().contains("1 ile 5"));
    }
}
