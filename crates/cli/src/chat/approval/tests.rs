use std::sync::{Arc, Mutex};

use evren_policy::approval::{ApprovalRequest, Approver, UserDecision};

use super::*;
use crate::{chat::tests::Typed, console::testing::Script};

#[test]
fn pages_hold_all_of_the_text() {
    let text = quoted(&format!("{}{}", "satır\n".repeat(100), "a".repeat(5000)));
    let shown = pages(&text);
    assert!(shown.len() > 3);
    assert_eq!(shown.concat(), text);
    assert!(
        shown.iter().all(|page| {
            page.lines().count() <= PAGE_LINES && page.chars().count() <= PAGE_CHARS
        })
    );
}

async fn ask(text: &str, typed: &[&str]) -> (Option<UserDecision>, String) {
    let console = Arc::new(Script::new(&[]));
    let approver = Ask {
        console: Arc::clone(&console),
        input: Arc::new(Typed(Mutex::new(
            typed.iter().map(|&line| line.to_owned()).collect(),
        ))),
        pending: Arc::new(Mutex::new(Pending {
            note: None,
            text: text.to_owned(),
        })),
    };
    let decision = approver
        .request_approval(ApprovalRequest {
            level: evren_policy::approval::ApprovalLevel::Write,
            tool: "write_file",
            target: "a.txt",
            details: None,
        })
        .await
        .unwrap();
    (decision, console.shown())
}

#[tokio::test]
async fn no_question_comes_before_the_whole_text_was_offered() {
    let text = format!("{}SON-SATIR", "satır\n".repeat(70));
    // A yes typed early does not skip the pages.
    let (decision, shown) = ask(&text, &["e"]).await;
    assert_eq!(decision, None);
    assert!(!shown.contains("Onaylıyor musun?"), "{shown}");
    assert!(shown.contains("41 satır"), "{shown}");

    for typed in [&["", "", "", "e"][..], &["t", "", "e"]] {
        let (decision, shown) = ask(&text, typed).await;
        assert_eq!(decision, Some(UserDecision::Approved), "{typed:?}");
        let question = shown.find("Onaylıyor musun?").unwrap();
        assert!(shown.find("SON-SATIR").unwrap() < question);
    }
    assert_eq!(ask(&text, &["h"]).await.0, Some(UserDecision::Denied));
}

#[tokio::test]
async fn a_tools_own_description_is_shown_whole_before_the_question() {
    let long = format!("│ {}", "a".repeat(76));
    let details = format!(
        "--- Eski ---\n{}{}Onaylıyor musun? [e/h]: \nSON-SATIR",
        format!("{long}\n").repeat(120),
        " ".repeat(300)
    );
    let console = Arc::new(Script::new(&[]));
    let approver = Ask {
        console: Arc::clone(&console),
        input: Arc::new(Typed(Mutex::new(["t", "", "e"].map(str::to_owned).into()))),
        pending: Arc::default(),
    };
    let decision = approver
        .request_approval(ApprovalRequest {
            level: evren_policy::approval::ApprovalLevel::Write,
            tool: "replace_memory",
            target: "hafıza kaydı",
            details: Some(&details),
        })
        .await
        .unwrap();
    assert_eq!(decision, Some(UserDecision::Approved));
    let shown = console.shown();
    let question = shown.rfind("Onaylıyor musun?").unwrap();
    assert!(shown.find("SON-SATIR").unwrap() < question);
    // A line a tool marked itself fits, with the second mark, without folding.
    assert_eq!(shown.matches(&format!("│ {long}\n")).count(), 120);
    // The padded line cannot wrap into one that looks like the question.
    // Every line is marked, so the padded one cannot pass for the question.
    assert!(detailed(&details).lines().skip(1).all(|line| {
        (line.starts_with("│ ") || line.starts_with("┆ "))
            && line.chars().count() <= FOLD_COLUMNS + 5
    }));
}

#[test]
fn content_cannot_pass_for_a_line_of_the_program() {
    let forged = format!(
        "x\nYeni dosya oluşturulacak: 1 bayt.\r\n--- Yeni ---\r{}Onaylıyor musun? [e/h]: ",
        " ".repeat(200)
    );
    let shown = quoted(&forged);
    for line in shown.lines().skip(1) {
        assert!(line.starts_with("│ ") || line.starts_with("┆ "), "{line:?}");
        assert!(line.chars().count() <= FOLD_COLUMNS + 2, "{line:?}");
    }
    assert!(!shown.contains('\r'));
    let unfolded = shown.replace("\n┆ ", "").replace("\n│ ", "\n");
    assert_eq!(unfolded, format!("\n{}", printable(&forged)));
}

#[tokio::test]
async fn text_half_typed_before_the_question_is_not_a_yes() {
    // "e" was typed while the model answered; Enter now completes it.
    let (decision, _) = ask("x", &["e", ""]).await;
    assert_eq!(decision, Some(UserDecision::Denied));
}
