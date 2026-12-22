//! Per-model results and their Turkish text report.
//!
//! The report holds scenario ids, tool names, argument keys and counts. It
//! never holds a prompt, an argument value or an API key.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::score::{AttemptResult, IssueKind, Status};

/// Longest model id kept in a report.
const MAX_MODEL_CHARS: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenarioRun {
    pub id: &'static str,
    pub title: &'static str,
    pub attempts: Vec<AttemptResult>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelReport {
    pub model: String,
    pub runs: Vec<ScenarioRun>,
    /// The last daily token quota the gateway reported while measuring.
    pub remaining_tokens: Option<u64>,
}

/// Counts over every attempt of one model. One attempt can add to several of
/// the problem counts when it had several kinds of mistakes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub attempts: u32,
    /// Attempts that got an answer, so request failures are left out.
    pub measured: u32,
    pub correct: u32,
    pub names_ok: u32,
    pub arg_checks: u32,
    pub arg_ok: u32,
    pub wrong_tool: u32,
    pub missing_call: u32,
    pub extra_call: u32,
    pub wrong_arguments: u32,
    pub invalid_call: u32,
    pub request_failed: u32,
}

impl ModelReport {
    pub fn new(model: &str) -> Self {
        Self {
            model: model.to_owned(),
            runs: Vec::new(),
            remaining_tokens: None,
        }
    }

    pub fn summary(&self) -> Summary {
        let mut summary = Summary::default();
        for attempt in self.runs.iter().flat_map(|run| &run.attempts) {
            summary.attempts += 1;
            match attempt.status {
                Status::RequestFailed => {
                    summary.request_failed += 1;
                    continue;
                }
                Status::InvalidCall => summary.invalid_call += 1,
                Status::Correct => summary.correct += 1,
                Status::Incorrect => {}
            }
            summary.measured += 1;
            summary.arg_checks += attempt.arg_checks;
            summary.arg_ok += attempt.arg_ok;
            if attempt.names_ok() {
                summary.names_ok += 1;
            }
            let has = |kinds: &[IssueKind]| attempt.issues.iter().any(|i| kinds.contains(&i.kind));
            summary.wrong_tool += u32::from(has(&[IssueKind::WrongTool]));
            summary.missing_call += u32::from(has(&[IssueKind::MissingCall]));
            summary.extra_call += u32::from(has(&[IssueKind::ExtraCall]));
            summary.wrong_arguments += u32::from(has(&[
                IssueKind::MissingArgument,
                IssueKind::WrongArgument,
                IssueKind::UnexpectedArgument,
            ]));
        }
        summary
    }
}

impl Summary {
    /// Tenths of a percent of correct attempts, or `None` when nothing was measured.
    pub fn score_tenths(&self) -> Option<u32> {
        tenths(self.correct, self.measured)
    }
}

fn tenths(part: u32, whole: u32) -> Option<u32> {
    (whole > 0).then(|| ((u64::from(part) * 1000 + u64::from(whole) / 2) / u64::from(whole)) as u32)
}

/// Turkish style percentage, for example `%86,7`; `—` when there is nothing to divide.
pub fn percent(part: u32, whole: u32) -> String {
    match tenths(part, whole) {
        Some(value) => format!("%{},{}", value / 10, value % 10),
        None => "—".to_owned(),
    }
}

/// Keeps a model id safe to print: letters, digits and `. _ - : /` only, shortened.
pub fn clean_model(model: &str) -> String {
    model
        .chars()
        .take(MAX_MODEL_CHARS)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/') {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// Everything a report needs to say besides the model results.
#[derive(Debug, Clone, Copy)]
pub struct ReportMeta {
    pub scenarios: usize,
    pub repeat: u8,
    /// A reason the measurement ended early, if it did.
    pub stopped: Option<&'static str>,
}

pub fn render(reports: &[ModelReport], meta: &ReportMeta) -> String {
    let mut out = String::new();
    out.push_str("# Araç çağrısı ölçüm raporu\n\n");
    out.push_str(
        "Bu rapor yalnızca kurgusal örnek verilerle hazırlandı. Modelin önerdiği araçlar \
         çalıştırılmadı ve hiçbir kullanıcı dosyasına erişilmedi. Ölçüm, aracın adını ve \
         argümanlarını denetler; sonuçlar modelin o anki davranışını gösterir ve yeniden \
         ölçülünce değişebilir.\n\n",
    );
    let _ = writeln!(
        out,
        "Senaryo: {} · Tekrar: {} · Model: {}\n",
        meta.scenarios,
        meta.repeat,
        reports.len()
    );
    if let Some(reason) = meta.stopped {
        let _ = writeln!(
            out,
            "**Ölçüm yarıda kesildi:** {reason} Aşağıdaki sonuçlar eksiktir.\n"
        );
    }
    if reports.is_empty() {
        out.push_str("Hiçbir model ölçülemedi.\n");
        return out;
    }

    let mut ranked: Vec<(&ModelReport, Summary)> =
        reports.iter().map(|r| (r, r.summary())).collect();
    ranked.sort_by_key(|(_, summary)| std::cmp::Reverse(summary.score_tenths()));

    out.push_str("## Özet\n\n");
    out.push_str(
        "| Model | Puan | Araç adı | Argüman | Yanlış araç | Eksik çağrı | Fazla çağrı | Yanlış argüman | Bozuk çağrı | İstek hatası |\n",
    );
    out.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
    for (report, s) in &ranked {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            clean_model(&report.model),
            percent(s.correct, s.measured),
            percent(s.names_ok, s.measured),
            percent(s.arg_ok, s.arg_checks),
            s.wrong_tool,
            s.missing_call,
            s.extra_call,
            s.wrong_arguments,
            s.invalid_call,
            s.request_failed,
        );
    }
    out.push_str(
        "\nPuan: tamamen doğru yanıtların oranı. Araç adı: doğru araçların, fazla ya da eksik \
         çağrı olmadan çağrıldığı yanıtların oranı. Argüman: beklenen argüman denetimlerinden \
         geçenlerin oranı. İstek hatası alan denemeler orana katılmaz.\n",
    );

    for (report, s) in &ranked {
        render_model(&mut out, report, s);
    }
    out
}

fn render_model(out: &mut String, report: &ModelReport, s: &Summary) {
    let _ = write!(out, "\n## {}\n\n", clean_model(&report.model));
    if s.measured == 0 {
        out.push_str("Bu model için ölçüm yapılamadı.\n");
    } else {
        let _ = writeln!(
            out,
            "Puan: {} ({}/{} doğru)",
            percent(s.correct, s.measured),
            s.correct,
            s.measured
        );
    }
    if s.request_failed > 0 {
        let _ = writeln!(out, "İstek hatası alan deneme: {}", s.request_failed);
    }
    if let Some(tokens) = report.remaining_tokens {
        let _ = writeln!(out, "Kalan günlük token: {tokens}");
    }

    let mut wrote_header = false;
    for run in &report.runs {
        let total = run.attempts.len();
        let correct = run
            .attempts
            .iter()
            .filter(|a| a.status == Status::Correct)
            .count();
        if correct == total {
            continue;
        }
        if !wrote_header {
            out.push_str("\nHatalı senaryolar:\n");
            wrote_header = true;
        }
        let mut problems: BTreeSet<String> = BTreeSet::new();
        for attempt in &run.attempts {
            match attempt.status {
                Status::InvalidCall => {
                    problems.insert("bozuk çağrı".to_owned());
                }
                Status::RequestFailed => {
                    problems.insert("istek başarısız".to_owned());
                }
                Status::Correct | Status::Incorrect => {
                    problems.extend(attempt.issues.iter().map(ToString::to_string));
                }
            }
        }
        let _ = writeln!(
            out,
            "- {} ({}): {correct}/{total} doğru — {}",
            run.title,
            run.id,
            problems.into_iter().collect::<Vec<_>>().join("; ")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::score::{Issue, IssueKind};

    fn attempt(status: Status, issues: Vec<Issue>, checks: u32, ok: u32) -> AttemptResult {
        AttemptResult {
            status,
            issues,
            arg_checks: checks,
            arg_ok: ok,
        }
    }

    fn issue(kind: IssueKind, tool: &str, detail: Option<&str>) -> Issue {
        Issue {
            kind,
            tool: tool.to_owned(),
            detail: detail.map(str::to_owned),
        }
    }

    fn sample() -> ModelReport {
        ModelReport {
            model: "model-a".to_owned(),
            remaining_tokens: Some(4242),
            runs: vec![
                ScenarioRun {
                    id: "read_text",
                    title: "Metin dosyası okuma",
                    attempts: vec![attempt(Status::Correct, vec![], 1, 1)],
                },
                ScenarioRun {
                    id: "edit_text",
                    title: "Dosyadaki metni değiştirme",
                    attempts: vec![attempt(
                        Status::Incorrect,
                        vec![issue(
                            IssueKind::WrongArgument,
                            "edit_file",
                            Some("new_text"),
                        )],
                        3,
                        2,
                    )],
                },
                ScenarioRun {
                    id: "two_reads",
                    title: "İki dosyayı birlikte okuma",
                    attempts: vec![attempt(
                        Status::Incorrect,
                        vec![issue(IssueKind::MissingCall, "read_file", None)],
                        2,
                        1,
                    )],
                },
                ScenarioRun {
                    id: "word_document",
                    title: "Word belgesi oluşturma",
                    attempts: vec![AttemptResult {
                        status: Status::InvalidCall,
                        issues: vec![],
                        arg_checks: 3,
                        arg_ok: 0,
                    }],
                },
                ScenarioRun {
                    id: "list_folder",
                    title: "Klasör içeriğini listeleme",
                    attempts: vec![AttemptResult::request_failed()],
                },
            ],
        }
    }

    #[test]
    fn summary_counts_each_kind_once_per_attempt_and_skips_failed_requests() {
        let summary = sample().summary();
        assert_eq!(summary.attempts, 5);
        assert_eq!(summary.measured, 4);
        assert_eq!(summary.correct, 1);
        assert_eq!(summary.names_ok, 2); // the correct one and the argument-only mistake
        assert_eq!((summary.arg_ok, summary.arg_checks), (4, 9));
        assert_eq!(summary.wrong_arguments, 1);
        assert_eq!(summary.missing_call, 1);
        assert_eq!(summary.invalid_call, 1);
        assert_eq!(summary.request_failed, 1);
        assert_eq!(summary.score_tenths(), Some(250));
    }

    #[test]
    fn percent_uses_turkish_style_and_handles_zero() {
        assert_eq!(percent(13, 15), "%86,7");
        assert_eq!(percent(1, 4), "%25,0");
        assert_eq!(percent(15, 15), "%100,0");
        assert_eq!(percent(0, 0), "—");
        assert_eq!(percent(0, 3), "%0,0");
    }

    #[test]
    fn report_is_turkish_per_model_and_lists_the_mistakes() {
        let text = render(
            &[sample()],
            &ReportMeta {
                scenarios: 5,
                repeat: 1,
                stopped: None,
            },
        );
        assert!(text.contains("# Araç çağrısı ölçüm raporu"));
        assert!(text.contains("kurgusal örnek verilerle"));
        assert!(text.contains("| model-a | %25,0 | %50,0 | %44,4 | 0 | 1 | 0 | 1 | 1 | 1 |"));
        assert!(text.contains("## model-a"));
        assert!(text.contains("Puan: %25,0 (1/4 doğru)"));
        assert!(text.contains("Kalan günlük token: 4242"));
        assert!(text.contains("yanlış argüman (edit_file.new_text)"));
        assert!(text.contains("eksik çağrı (read_file)"));
        assert!(text.contains("bozuk çağrı"));
        assert!(text.contains("istek başarısız"));
        assert!(!text.contains("Metin dosyası okuma (read_text)"));
    }

    #[test]
    fn models_are_ranked_by_score_and_unmeasured_ones_come_last() {
        let perfect = ModelReport {
            model: "model-b".to_owned(),
            remaining_tokens: None,
            runs: vec![ScenarioRun {
                id: "read_text",
                title: "Metin dosyası okuma",
                attempts: vec![attempt(Status::Correct, vec![], 1, 1)],
            }],
        };
        let unmeasured = ModelReport {
            model: "model-c".to_owned(),
            remaining_tokens: None,
            runs: vec![ScenarioRun {
                id: "read_text",
                title: "Metin dosyası okuma",
                attempts: vec![AttemptResult::request_failed()],
            }],
        };
        let text = render(
            &[unmeasured, sample(), perfect],
            &ReportMeta {
                scenarios: 5,
                repeat: 1,
                stopped: None,
            },
        );
        let position = |needle: &str| text.find(needle).expect(needle);
        assert!(position("| model-b |") < position("| model-a |"));
        assert!(position("| model-a |") < position("| model-c |"));
        assert!(text.contains("Bu model için ölçüm yapılamadı."));
    }

    #[test]
    fn an_interrupted_run_is_announced() {
        let text = render(
            &[],
            &ReportMeta {
                scenarios: 15,
                repeat: 1,
                stopped: Some("Kredi yetersiz."),
            },
        );
        assert!(text.contains("Ölçüm yarıda kesildi:** Kredi yetersiz."));
        assert!(text.contains("Hiçbir model ölçülemedi."));
    }

    #[test]
    fn model_ids_are_cleaned_for_printing() {
        assert_eq!(clean_model("glm-5.3"), "glm-5.3");
        assert_eq!(clean_model("a|b\n\u{1b}[0m"), "a?b???0m");
        assert_eq!(clean_model(&"x".repeat(200)).len(), MAX_MODEL_CHARS);
    }
}
