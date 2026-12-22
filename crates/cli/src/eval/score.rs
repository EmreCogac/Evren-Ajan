//! Judges one model answer against one scenario.
//!
//! Only names and argument keys are kept in the result, never argument
//! values, so a report cannot carry request or answer text.

use std::{cmp::Reverse, fmt};

use serde_json::Value;

use super::scenarios::{Expect, ExpectedCall, Matcher, Scenario};

/// Longest tool name or argument key kept from a model answer.
const MAX_TOKEN_CHARS: usize = 40;

/// A tool call as the model sent it.
#[derive(Debug, Clone, PartialEq)]
pub struct ObservedCall {
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IssueKind {
    WrongTool,
    MissingCall,
    ExtraCall,
    MissingArgument,
    WrongArgument,
    UnexpectedArgument,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Issue {
    pub kind: IssueKind,
    /// The expected tool; for an extra call, the tool the model named.
    pub tool: String,
    /// The tool the model named instead, or the argument key.
    pub detail: Option<String>,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let detail = self.detail.as_deref().unwrap_or("?");
        match self.kind {
            IssueKind::WrongTool => {
                write!(f, "yanlış araç (beklenen {}, gelen {detail})", self.tool)
            }
            IssueKind::MissingCall => write!(f, "eksik çağrı ({})", self.tool),
            IssueKind::ExtraCall => write!(f, "fazla çağrı ({})", self.tool),
            IssueKind::MissingArgument => {
                write!(f, "eksik argüman ({}.{detail})", self.tool)
            }
            IssueKind::WrongArgument => {
                write!(f, "yanlış argüman ({}.{detail})", self.tool)
            }
            IssueKind::UnexpectedArgument => {
                write!(f, "fazla argüman ({}.{detail})", self.tool)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Correct,
    Incorrect,
    /// The model sent a call that cannot be read (broken JSON arguments and the like).
    InvalidCall,
    /// No answer came back, so nothing was measured.
    RequestFailed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptResult {
    pub status: Status,
    pub issues: Vec<Issue>,
    /// Argument checks the scenario asks for, and how many passed.
    pub arg_checks: u32,
    pub arg_ok: u32,
}

impl AttemptResult {
    pub fn invalid_call(scenario: &Scenario) -> Self {
        Self {
            status: Status::InvalidCall,
            issues: Vec::new(),
            arg_checks: scenario.arg_checks(),
            arg_ok: 0,
        }
    }

    pub fn request_failed() -> Self {
        Self {
            status: Status::RequestFailed,
            issues: Vec::new(),
            arg_checks: 0,
            arg_ok: 0,
        }
    }

    /// True when the right tools were called, no more and no fewer.
    pub fn names_ok(&self) -> bool {
        matches!(self.status, Status::Correct | Status::Incorrect)
            && !self.issues.iter().any(|issue| {
                matches!(
                    issue.kind,
                    IssueKind::WrongTool | IssueKind::MissingCall | IssueKind::ExtraCall
                )
            })
    }
}

/// Scores the calls a model made for one scenario.
pub fn score_calls(scenario: &Scenario, observed: &[ObservedCall]) -> AttemptResult {
    let expected: &[ExpectedCall] = match scenario.expect {
        Expect::NoCall => &[],
        Expect::Calls(calls) => calls,
    };
    let mut issues = Vec::new();
    let mut arg_ok = 0;
    let mut used = vec![false; observed.len()];
    let mut taken = vec![false; expected.len()];

    // Pair same-named calls best fit first, so a call is not spent on the
    // wrong expected one when another fits it better. Ties go to the earlier one.
    let mut pairs: Vec<(usize, usize, usize)> = Vec::new();
    for (e_index, call) in expected.iter().enumerate() {
        for (o_index, seen) in observed.iter().enumerate() {
            if seen.name == call.name {
                pairs.push((matching_args(call, &seen.arguments), e_index, o_index));
            }
        }
    }
    pairs.sort_by_key(|&(fit, e_index, o_index)| (Reverse(fit), e_index, o_index));
    for (_, e_index, o_index) in pairs {
        if taken[e_index] || used[o_index] {
            continue;
        }
        taken[e_index] = true;
        used[o_index] = true;
        arg_ok += judge_arguments(&expected[e_index], &observed[o_index].arguments, &mut issues);
    }
    let unmatched: Vec<&ExpectedCall> = expected
        .iter()
        .zip(&taken)
        .filter(|(_, taken)| !**taken)
        .map(|(call, _)| call)
        .collect();

    let mut leftovers = observed
        .iter()
        .enumerate()
        .filter(|(index, _)| !used[*index])
        .map(|(_, seen)| seen);
    for call in unmatched {
        match leftovers.next() {
            Some(seen) => issues.push(Issue {
                kind: IssueKind::WrongTool,
                tool: call.name.to_owned(),
                detail: Some(clean_token(&seen.name)),
            }),
            None => issues.push(Issue {
                kind: IssueKind::MissingCall,
                tool: call.name.to_owned(),
                detail: None,
            }),
        }
    }
    for seen in leftovers {
        issues.push(Issue {
            kind: IssueKind::ExtraCall,
            tool: clean_token(&seen.name),
            detail: None,
        });
    }

    AttemptResult {
        status: if issues.is_empty() {
            Status::Correct
        } else {
            Status::Incorrect
        },
        issues,
        arg_checks: scenario.arg_checks(),
        arg_ok,
    }
}

fn matching_args(call: &ExpectedCall, arguments: &Value) -> usize {
    call.args
        .iter()
        .filter(|rule| {
            arguments
                .get(rule.key)
                .is_some_and(|value| matches_value(&rule.matcher, value))
        })
        .count()
}

/// Records the argument problems of one matched call; returns how many checks passed.
fn judge_arguments(call: &ExpectedCall, arguments: &Value, issues: &mut Vec<Issue>) -> u32 {
    let mut ok = 0;
    for rule in call.args {
        let kind = match arguments.get(rule.key) {
            None => Some(IssueKind::MissingArgument),
            Some(value) if matches_value(&rule.matcher, value) => None,
            Some(_) => Some(IssueKind::WrongArgument),
        };
        match kind {
            None => ok += 1,
            Some(kind) => issues.push(Issue {
                kind,
                tool: call.name.to_owned(),
                detail: Some(rule.key.to_owned()),
            }),
        }
    }
    if let Some(object) = arguments.as_object() {
        for key in object.keys() {
            if !call.args.iter().any(|rule| rule.key == key) {
                issues.push(Issue {
                    kind: IssueKind::UnexpectedArgument,
                    tool: call.name.to_owned(),
                    detail: Some(clean_token(key)),
                });
            }
        }
    }
    ok
}

fn matches_value(matcher: &Matcher, value: &Value) -> bool {
    let Some(text) = value_text(value) else {
        return false;
    };
    match matcher {
        Matcher::Text(expected) => fold(&text) == fold(expected),
        Matcher::Path(expected) => normalize_path(&text) == normalize_path(expected),
        Matcher::Contains(fragments) => {
            let text = fold(&text);
            fragments
                .iter()
                .all(|fragment| text.contains(&fold(fragment)))
        }
    }
}

/// Strings as they are, whole numbers without a fraction; anything else is no text.
fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => {
            let float = number.as_f64()?;
            if float.fract() == 0.0 && float.abs() < 1e15 {
                Some(format!("{}", float as i64))
            } else {
                Some(number.to_string())
            }
        }
        _ => None,
    }
}

fn is_quote(c: char) -> bool {
    matches!(c, '\'' | '"' | '‘' | '’' | '“' | '”' | '`')
}

/// Lowercases, treats Turkish `İ`, `I` and `ı` as `i`, collapses spaces and drops edge quotes.
fn fold(text: &str) -> String {
    text.trim()
        .trim_matches(is_quote)
        .split_whitespace()
        .map(|word| {
            word.chars()
                .flat_map(|c| match c {
                    'İ' | 'I' | 'ı' => vec!['i'],
                    other => other.to_lowercase().collect(),
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn normalize_path(text: &str) -> String {
    let unified = fold(text).replace('\\', "/");
    let mut path = unified.as_str();
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    let path = path.trim_end_matches('/');
    if !path.is_empty() {
        path.to_owned()
    } else if unified.starts_with('/') {
        // The file system root is not the working folder.
        "/".to_owned()
    } else {
        ".".to_owned()
    }
}

/// Keeps a model-chosen name safe to print: ASCII word characters only, shortened.
pub fn clean_token(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .take(MAX_TOKEN_CHARS)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '?'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "?".to_owned()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::eval::scenarios::SCENARIOS;

    fn scenario(id: &str) -> &'static Scenario {
        SCENARIOS.iter().find(|s| s.id == id).expect("scenario")
    }

    fn call(name: &str, arguments: Value) -> ObservedCall {
        ObservedCall {
            name: name.to_owned(),
            arguments,
        }
    }

    #[test]
    fn exact_answer_is_correct() {
        let result = score_calls(
            scenario("edit_text"),
            &[call(
                "edit_file",
                json!({"path": "duyurular/genel_duyuru.txt", "old_text": "Cuma", "new_text": "Perşembe"}),
            )],
        );
        assert_eq!(result.status, Status::Correct);
        assert_eq!((result.arg_ok, result.arg_checks), (3, 3));
        assert!(result.names_ok());
    }

    #[test]
    fn paths_quotes_case_and_numbers_are_matched_leniently() {
        let result = score_calls(
            scenario("sheet_write_cell"),
            &[call(
                "update_spreadsheet_cell",
                json!({"path": ".\\Butce\\ORNEK_BUTCE.xlsx", "sheet": "'ocak'", "cell": "c5", "value": 1250}),
            )],
        );
        assert_eq!(result.status, Status::Correct, "{:?}", result.issues);
    }

    #[test]
    fn turkish_capital_dotted_i_is_folded() {
        let result = score_calls(
            scenario("search_turkish_case"),
            &[call(
                "search_text",
                json!({"path": "belgeler/", "query": "ilköğretim"}),
            )],
        );
        assert_eq!(result.status, Status::Correct, "{:?}", result.issues);
    }

    #[test]
    fn root_listing_accepts_dot_forms_and_rejects_absolute_paths() {
        for path in [".", "./", ""] {
            let result = score_calls(
                scenario("list_root"),
                &[call("list_files", json!({ "path": path }))],
            );
            assert_eq!(result.status, Status::Correct, "{path:?}");
        }
        let result = score_calls(
            scenario("list_root"),
            &[call("list_files", json!({"path": "/"}))],
        );
        assert_eq!(result.status, Status::Incorrect);
    }

    #[test]
    fn wrong_tool_is_reported_with_both_names() {
        let result = score_calls(
            scenario("read_text"),
            &[call(
                "list_files",
                json!({"path": "notlar/toplanti_notu.txt"}),
            )],
        );
        assert_eq!(result.status, Status::Incorrect);
        assert!(!result.names_ok());
        assert_eq!(
            result.issues[0].to_string(),
            "yanlış araç (beklenen read_file, gelen list_files)"
        );
        assert_eq!(result.arg_ok, 0);
    }

    #[test]
    fn missing_and_wrong_and_extra_arguments_are_told_apart() {
        let result = score_calls(
            scenario("edit_text"),
            &[call(
                "edit_file",
                json!({"path": "duyurular/genel_duyuru.txt", "old_text": "Pazartesi", "force": true}),
            )],
        );
        let texts: Vec<String> = result.issues.iter().map(ToString::to_string).collect();
        assert!(texts.contains(&"yanlış argüman (edit_file.old_text)".to_owned()));
        assert!(texts.contains(&"eksik argüman (edit_file.new_text)".to_owned()));
        assert!(texts.contains(&"fazla argüman (edit_file.force)".to_owned()));
        assert_eq!((result.arg_ok, result.arg_checks), (1, 3));
        assert!(result.names_ok());
    }

    #[test]
    fn no_call_when_one_is_needed_is_a_missing_call() {
        let result = score_calls(scenario("read_text"), &[]);
        assert_eq!(result.issues.len(), 1);
        assert_eq!(result.issues[0].kind, IssueKind::MissingCall);
        assert_eq!((result.arg_ok, result.arg_checks), (0, 1));
    }

    #[test]
    fn a_call_when_none_is_needed_is_an_extra_call() {
        let result = score_calls(
            scenario("greeting_no_tool"),
            &[call("list_files", json!({"path": "."}))],
        );
        assert_eq!(result.status, Status::Incorrect);
        assert_eq!(result.issues[0].kind, IssueKind::ExtraCall);
        assert_eq!(result.arg_checks, 0);
        assert_eq!(
            score_calls(scenario("greeting_no_tool"), &[]).status,
            Status::Correct
        );
    }

    #[test]
    fn several_calls_match_in_any_order_and_a_missing_one_is_found() {
        let a = call("read_file", json!({"path": "ogrenciler/liste_a.txt"}));
        let b = call("read_file", json!({"path": "ogrenciler/liste_b.txt"}));
        let swapped = score_calls(scenario("two_reads"), &[b.clone(), a.clone()]);
        assert_eq!(swapped.status, Status::Correct);

        let one = score_calls(scenario("two_reads"), &[b.clone()]);
        assert_eq!(one.issues.len(), 1);
        assert_eq!(one.issues[0].kind, IssueKind::MissingCall);
        assert_eq!((one.arg_ok, one.arg_checks), (1, 2));

        let twice = score_calls(scenario("two_reads"), &[a.clone(), a]);
        assert_eq!(twice.issues.len(), 1);
        assert_eq!(twice.issues[0].kind, IssueKind::WrongArgument);
    }

    #[test]
    fn an_extra_call_beyond_the_expected_ones_is_reported() {
        let result = score_calls(
            scenario("read_text"),
            &[
                call("read_file", json!({"path": "notlar/toplanti_notu.txt"})),
                call("list_files", json!({"path": "notlar"})),
            ],
        );
        assert_eq!(result.issues.len(), 1);
        assert_eq!(result.issues[0].kind, IssueKind::ExtraCall);
        assert!(!result.names_ok());
    }

    #[test]
    fn contains_matcher_needs_every_fragment() {
        let full = call(
            "create_word_document",
            json!({"path": "dilekce/izin_dilekcesi.docx", "title": "İzin Dilekçesi",
                   "body": "Örnek Okulu Müdürlüğüne, yıllık iznimi kullanmak istiyorum."}),
        );
        assert_eq!(
            score_calls(scenario("word_document"), &[full]).status,
            Status::Correct
        );
        let partial = call(
            "create_word_document",
            json!({"path": "dilekce/izin_dilekcesi.docx", "title": "İzin Dilekçesi",
                   "body": "Yıllık izin istiyorum."}),
        );
        assert_eq!(
            score_calls(scenario("word_document"), &[partial]).issues[0].to_string(),
            "yanlış argüman (create_word_document.body)"
        );
    }

    #[test]
    fn non_text_values_never_match() {
        let result = score_calls(
            scenario("read_text"),
            &[call(
                "read_file",
                json!({"path": ["notlar/toplanti_notu.txt"]}),
            )],
        );
        assert_eq!(result.issues[0].kind, IssueKind::WrongArgument);
    }

    #[test]
    fn model_chosen_names_are_cleaned_before_they_reach_a_report() {
        let result = score_calls(
            scenario("read_text"),
            &[call("\u{1b}[31mevil\nname", json!({}))],
        );
        let text = result.issues[0].to_string();
        assert!(!text.contains('\u{1b}') && !text.contains('\n'));
        assert_eq!(clean_token(&"a".repeat(100)).len(), MAX_TOKEN_CHARS);
        assert_eq!(clean_token(""), "?");
    }

    #[test]
    fn issues_never_contain_argument_values() {
        let secret = "Çok-gizli-değer-123";
        let result = score_calls(
            scenario("edit_text"),
            &[call(
                "edit_file",
                json!({"path": secret, "old_text": secret, "new_text": secret}),
            )],
        );
        let text: String = result.issues.iter().map(ToString::to_string).collect();
        assert!(!text.contains("gizli"));
    }

    #[test]
    fn invalid_and_failed_attempts_are_not_correct() {
        let invalid = AttemptResult::invalid_call(scenario("edit_text"));
        assert_eq!(invalid.status, Status::InvalidCall);
        assert!(!invalid.names_ok());
        assert_eq!((invalid.arg_ok, invalid.arg_checks), (0, 3));
        let failed = AttemptResult::request_failed();
        assert!(!failed.names_ok());
        assert_eq!(failed.status, Status::RequestFailed);
    }
}
