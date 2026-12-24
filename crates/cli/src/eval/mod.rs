//! Turkish tool-calling measurement (`evren-ajan eval`).
//!
//! Each synthetic scenario is one request made exactly as `chat` makes it:
//! same system prompt, same tool definitions, same model client. Only the
//! tool calls the model proposes are scored; none of them is run.
//!
//! A real measurement starts only when the user runs `evren-ajan eval canli`
//! and agrees to the notice.

mod report;
mod run;
mod scenarios;
mod score;

use std::{ffi::OsStr, fmt, fmt::Write as _, path::PathBuf};

use scenarios::{Expect, SCENARIOS};

/// Most repeats of each scenario.
const MAX_REPEAT: u8 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalCommand {
    Help,
    /// Lists the scenarios. Works offline.
    Scenarios,
    /// The live measurement, which the user has to start explicitly.
    Live(LiveOptions),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveOptions {
    /// Models named by the user; empty means every model that supports tools.
    pub models: Vec<String>,
    pub repeat: u8,
    pub report_path: Option<PathBuf>,
}

/// Errors never repeat what the user typed, so a pasted key stays off screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgError {
    Unknown,
    MissingValue,
    NoModel,
    ConflictingModelOptions,
    InvalidRepeat,
    DuplicateOption,
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "Bilinmeyen ölçüm komutu ya da seçeneği.",
            Self::MissingValue => "Seçeneğin değeri eksik.",
            Self::NoModel => "Ölçülecek modeli belirtmelisiniz: --model <ad> veya --tum-modeller.",
            Self::ConflictingModelOptions => "--model ile --tum-modeller birlikte kullanılamaz.",
            Self::InvalidRepeat => "--tekrar değeri 1 ile 5 arasında bir sayı olmalıdır.",
            Self::DuplicateOption => "Aynı seçenek birden fazla kez verilemez.",
        })
    }
}

impl std::error::Error for ArgError {}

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
    let command = match first.as_ref().to_str() {
        Some("help" | "-h" | "--help") => EvalCommand::Help,
        Some("senaryolar") => EvalCommand::Scenarios,
        Some("canli" | "canlı") => return parse_live(args).map(EvalCommand::Live),
        _ => return Err(ArgError::Unknown),
    };
    match args.next() {
        Some(_) => Err(ArgError::Unknown),
        None => Ok(command),
    }
}

fn parse_live<S: AsRef<OsStr>>(mut args: impl Iterator<Item = S>) -> Result<LiveOptions, ArgError> {
    let mut models: Vec<String> = Vec::new();
    let mut all_models = false;
    let mut repeat = None;
    let mut report_path = None;

    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .filter(|value| {
                    let value = value.as_ref().as_encoded_bytes();
                    !value.is_empty() && !value.starts_with(b"-")
                })
                .ok_or(ArgError::MissingValue)
        };
        match arg.as_ref().to_str() {
            Some("--model") => {
                let id = value()?;
                let id = id.as_ref().to_str().ok_or(ArgError::Unknown)?;
                if !models.iter().any(|known| known == id) {
                    models.push(id.to_owned());
                }
            }
            Some("--tum-modeller") if !all_models => all_models = true,
            Some("--tekrar") if repeat.is_none() => {
                let number = value()?
                    .as_ref()
                    .to_str()
                    .and_then(|text| text.parse::<u8>().ok())
                    .filter(|number| (1..=MAX_REPEAT).contains(number))
                    .ok_or(ArgError::InvalidRepeat)?;
                repeat = Some(number);
            }
            Some("--rapor") if report_path.is_none() => {
                report_path = Some(PathBuf::from(value()?.as_ref()));
            }
            Some("--tum-modeller" | "--tekrar" | "--rapor") => {
                return Err(ArgError::DuplicateOption);
            }
            _ => return Err(ArgError::Unknown),
        }
    }

    match (models.is_empty(), all_models) {
        (true, false) => Err(ArgError::NoModel),
        (false, true) => Err(ArgError::ConflictingModelOptions),
        _ => Ok(LiveOptions {
            models,
            repeat: repeat.unwrap_or(1),
            report_path,
        }),
    }
}

fn help_text() -> String {
    format!(
        "\
{program} eval — Türkçe araç çağrısı ölçümü

Kurgusal ofis örnekleriyle, bir modelin doğru aracı doğru bilgilerle çağırıp
çağırmadığını ölçer. Modelin önerdiği araçlar çalıştırılmaz; dosyalarınıza
erişilmez.

Kullanım
  {program} eval senaryolar
  {program} eval canli --model <ad> [--model <ad> ...] [--tekrar <1-5>] [--rapor <dosya>]
  {program} eval canli --tum-modeller [--tekrar <1-5>] [--rapor <dosya>]

Komutlar
  senaryolar  Ölçüm örneklerini listeler (EVREN'e bağlanmaz)
  canli       Gerçek ölçümü başlatır. EVREN'e istek gönderir ve günlük token
              kotanızı harcar. Başlamadan önce onayınızı ister; kayıtlı EVREN
              anahtarınız kullanılır. Kullanım şartları sizin yerinize kabul edilmez

Seçenekler (canli)
  --model <ad>     Ölçülecek model; birden fazla kez verilebilir
  --tum-modeller   Araç çağrısını destekleyen her modeli ölçer
  --tekrar <n>     Her örneği n kez sorar (1-5, varsayılan 1)
  --rapor <dosya>  Raporu bu dosyaya da yazar; var olan dosyanın üzerine yazılmaz
",
        program = crate::PROGRAM
    )
}

fn scenarios_text() -> String {
    let mut out = String::from("Ölçüm örnekleri (tamamen kurgusaldır)\n\n");
    for (number, scenario) in SCENARIOS.iter().enumerate() {
        let expected = match scenario.expect {
            Expect::NoCall => "araç çağrılmamalı".to_owned(),
            Expect::Calls(calls) => calls
                .iter()
                .map(|call| call.name)
                .collect::<Vec<_>>()
                .join(" + "),
        };
        let _ = writeln!(
            out,
            "{:>2}. {} ({})\n    İstek: {}\n    Beklenen: {expected}",
            number + 1,
            scenario.title,
            scenario.id,
            scenario.prompt
        );
    }
    out
}

pub fn run(command: EvalCommand) -> anyhow::Result<()> {
    match command {
        EvalCommand::Help => print!("{}", help_text()),
        EvalCommand::Scenarios => print!("{}", scenarios_text()),
        EvalCommand::Live(options) => return run::run_native(&options),
    }
    Ok(())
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
    fn options_are_read() {
        let options = live(&[
            "--model", "a", "--model", "b", "--model", "a", "--tekrar", "3", "--rapor", "r.md",
        ])
        .unwrap();
        assert_eq!(options.models, ["a", "b"]);
        assert_eq!(options.repeat, 3);
        assert_eq!(options.report_path, Some("r.md".into()));
        assert!(live(&["--tum-modeller"]).unwrap().models.is_empty());
    }

    #[test]
    fn bad_input_is_refused() {
        use ArgError::*;
        for (args, expected) in [
            (&[][..], NoModel),
            (&["--tekrar", "2"], NoModel),
            (&["--model"], MissingValue),
            (&["--model", ""], MissingValue),
            (&["--model", "--tum-modeller"], MissingValue),
            (&["--model", "a", "--rapor"], MissingValue),
            (&["--model", "a", "--tekrar", "0"], InvalidRepeat),
            (&["--model", "a", "--tekrar", "6"], InvalidRepeat),
            (&["--model", "a", "--tekrar", "x"], InvalidRepeat),
            (&["--tum-modeller", "--tum-modeller"], DuplicateOption),
            (&["--tum-modeller", "--model", "a"], ConflictingModelOptions),
            (&["--model", "a", "evren_llm_example"], Unknown),
        ] {
            assert_eq!(live(args), Err(expected), "{args:?}");
        }
        assert_eq!(parse(["senaryolar", "x"]), Err(Unknown));
        assert_eq!(parse(["yok"]), Err(Unknown));
    }

    #[test]
    fn scenario_list_shows_every_scenario() {
        let text = scenarios_text();
        for scenario in SCENARIOS {
            assert!(text.contains(scenario.prompt), "{}", scenario.id);
        }
    }
}
