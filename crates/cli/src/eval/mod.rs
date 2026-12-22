//! Turkish tool-calling measurement (`evren-ajan eval`).
//!
//! The scenarios are synthetic office tasks. Each one is sent to a model with
//! a set of fake tool definitions, and the tool calls that come back are
//! compared with what a correct answer looks like: the tool name and its
//! arguments. The proposed calls are only scored. They are never run, and no
//! user file is read.
//!
//! Automatic tests use a `wiremock` server. A real measurement starts only
//! when the user runs `evren-ajan eval canli` and confirms the notice; it
//! then uses the key in the credential store and the policy HTTP client.

mod args;
mod live;
mod report;
mod runner;
mod scenarios;
mod score;

use std::fmt::Write as _;

pub use args::{ArgError, EvalCommand, LiveOptions, ModelSelection, parse};

use scenarios::{Expect, SCENARIOS};

pub fn help_text() -> String {
    format!(
        "\
{program} eval — Türkçe araç çağrısı ölçümü

Kurgusal ofis örnekleriyle, bir modelin doğru aracı doğru argümanlarla çağırıp
çağırmadığını ölçer. Modelin önerdiği araçlar çalıştırılmaz; dosyalarınıza
erişilmez.

Kullanım
  {program} eval senaryolar
  {program} eval canli --model <ad> [--model <ad> ...] [--tekrar <1-5>] [--rapor <dosya>]
  {program} eval canli --tum-modeller [--tekrar <1-5>] [--rapor <dosya>]

Komutlar
  senaryolar  Ölçüm senaryolarını ve sahte araçları listeler (EVREN'e bağlanmaz)
  canli       Gerçek ölçümü başlatır. EVREN'e istek gönderir ve günlük token
              kotanızı harcar. Başlamadan önce sizden onay ister; kayıtlı EVREN
              anahtarınız kullanılır ve kullanım şartları sizin yerinize kabul edilmez

Seçenekler (canli)
  --model <ad>     Ölçülecek model; birden fazla kez verilebilir
  --tum-modeller   EVREN'in araç çağrısını desteklediğini bildirdiği her modeli ölç
  --tekrar <n>     Her senaryoyu n kez sor (1-5, varsayılan 1); tutarlılığı gösterir
  --rapor <dosya>  Raporu bu dosyaya da yaz; var olan bir dosyanın üzerine yazılmaz
",
        program = crate::PROGRAM
    )
}

/// The scenario list shown by `eval senaryolar`.
pub fn scenarios_text() -> String {
    let mut out = String::from("Ölçüm senaryoları (tamamen kurgusaldır)\n\n");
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
    out.push_str("\nSahte araçlar (yalnızca modele tanıtılır, çalıştırılmaz)\n");
    if let Ok(tools) = serde_json::from_str::<serde_json::Value>(scenarios::TOOLS_JSON) {
        for tool in tools.as_array().into_iter().flatten() {
            let _ = writeln!(
                out,
                "  {} — {}",
                tool["function"]["name"].as_str().unwrap_or("?"),
                tool["function"]["description"].as_str().unwrap_or("")
            );
        }
    }
    out
}

pub fn run(command: EvalCommand) -> anyhow::Result<()> {
    match command {
        EvalCommand::Help => {
            print!("{}", help_text());
            Ok(())
        }
        EvalCommand::Scenarios => {
            print!("{}", scenarios_text());
            Ok(())
        }
        EvalCommand::Live(options) => live::run_live(&options, &mut live::TerminalEnv),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_is_turkish_and_states_the_safety_promises() {
        let help = help_text();
        assert!(help.contains("Kullanım"));
        assert!(help.contains("eval canli --model"));
        assert!(help.contains("eval senaryolar"));
        assert!(help.contains("onay ister"));
        assert!(help.contains("çalıştırılmaz"));
        assert!(help.contains("sizin yerinize kabul edilmez"));
    }

    #[test]
    fn scenario_list_shows_every_scenario_and_tool_without_network() {
        let text = scenarios_text();
        for scenario in SCENARIOS {
            assert!(text.contains(scenario.id), "{}", scenario.id);
            assert!(text.contains(scenario.prompt), "{}", scenario.id);
        }
        assert!(text.contains("list_files — "));
        assert!(text.contains("araç çağrılmamalı"));
        assert!(text.contains("read_file + read_file"));
        assert!(run(EvalCommand::Scenarios).is_ok());
    }
}
