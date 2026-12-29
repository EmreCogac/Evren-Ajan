//! What the user sees before and while the agent works: the approval question
//! and the progress lines.

use std::sync::Arc;

use evren_core::{agent::AgentEvent, session::tool_title, tools::write::NEW_FILE};
use evren_policy::approval::{ApprovalRequest, ApprovalUnavailable, Approver, UserDecision};

use super::Input;
use crate::console::{Console, printable};

const PAGE_LINES: usize = 30;
const PAGE_CHARS: usize = 2000;
/// Columns of content per line, so an 80 column terminal never wraps one onto
/// a line that lacks its mark.
const FOLD_COLUMNS: usize = 76;

/// Asks in the terminal before anything is changed.
pub(super) struct Ask<C, I> {
    pub(super) console: Arc<C>,
    pub(super) input: Arc<I>,
}

impl<C: Console, I: Input> Ask<C, I> {
    async fn answer(&self, prompt: &str) -> Option<String> {
        self.input.discard_pending();
        self.console.show(prompt);
        self.input.line().await
    }

    /// Shows all of `text`, a page at a time, and waits for Enter even after
    /// the last one. That Enter also takes whatever was half typed before the
    /// question appeared, so it cannot end up as a yes. `None` when the input
    /// ended, `false` when the user gave up.
    async fn read_through(&self, text: &str) -> Option<bool> {
        let mut pages = pages(text).into_iter();
        let mut page = pages.next();
        while let Some(shown) = page {
            self.console.show(&shown);
            if !shown.is_empty() && !shown.ends_with('\n') {
                self.console.show("\n");
            }
            let rest = pages.as_slice().concat();
            if rest.is_empty() {
                break;
            }
            let prompt = format!(
                "… {} satır ({} karakter) daha var. Devam: Enter · tamamı: t · vazgeç: h: ",
                rest.lines().count(),
                rest.chars().count()
            );
            loop {
                match self.answer(&prompt).await?.as_str() {
                    "" => break,
                    "h" | "H" => return Some(false),
                    "t" | "T" => {
                        self.console.say(&rest);
                        pages.by_ref().for_each(drop);
                        break;
                    }
                    _ => {}
                }
            }
            page = pages.next();
        }
        let answer = self
            .answer("Onay sorusuna geçmek için Enter'a bas (vazgeçmek için h): ")
            .await?;
        Some(!matches!(answer.as_str(), "h" | "H"))
    }
}

impl<C: Console, I: Input> Approver for Ask<C, I> {
    async fn request_approval(
        &self,
        request: ApprovalRequest<'_>,
    ) -> Result<Option<UserDecision>, ApprovalUnavailable> {
        let text = request.details.map_or_else(String::new, |details| {
            format!("--- Yapılacak değişiklik ---{}", detailed(details))
        });
        match self.read_through(&text).await {
            None => return Ok(None),
            Some(false) => return Ok(Some(UserDecision::Denied)),
            Some(true) => {}
        }
        let question = format!(
            "Onaylıyor musun? {} → {}{} [e/h]: ",
            tool_title(request.tool),
            printable(request.target).replace('\n', "<U+000A>"),
            note(&request)
        );
        Ok(self.answer(&question).await.map(|answer| {
            if is_yes(&answer) {
                UserDecision::Approved
            } else {
                UserDecision::Denied
            }
        }))
    }
}

/// Says in the question itself whether a text file is replaced.
fn note(request: &ApprovalRequest<'_>) -> &'static str {
    match (request.tool, request.details) {
        ("write_file" | "edit_file", Some(details)) if details.starts_with(NEW_FILE) => {
            " (yeni dosya)"
        }
        ("write_file" | "edit_file", Some(_)) => " (var olan dosyanın üzerine yazılacak)",
        _ => "",
    }
}

/// Splits `text` into screenfuls at line ends. Joined together they are
/// `text` again.
fn pages(text: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut page = String::new();
    let (mut lines, mut chars) = (0, 0);
    for line in text.split_inclusive('\n') {
        let length = line.chars().count();
        if lines > 0 && (lines == PAGE_LINES || chars + length > PAGE_CHARS) {
            pages.push(std::mem::take(&mut page));
            (lines, chars) = (0, 0);
        }
        page.push_str(line);
        chars += length;
        lines += 1;
    }
    pages.push(page);
    pages
}

/// Marks every line of `text`, so that nothing in it can pass for a line of
/// this program. `│` starts a line of the text, `┆` continues one longer than
/// `columns`.
fn marked(text: &str, columns: usize) -> String {
    let text = printable(text);
    let mut shown = String::with_capacity(text.len() + 8);
    for line in text.split('\n') {
        shown.push_str("\n│ ");
        let mut used = 0;
        for c in line.chars() {
            let width = columns_of(c);
            if used + width > columns {
                shown.push_str("\n┆ ");
                used = 0;
            }
            shown.push(c);
            used += width;
        }
    }
    shown
}

/// Marks file content.
pub(super) fn quoted(text: &str) -> String {
    marked(text, FOLD_COLUMNS)
}

/// A tool's own description of its change, with every line marked. Tools mark
/// quoted lines of their own, which need the extra columns (their mark counts
/// as three).
fn detailed(text: &str) -> String {
    marked(text, FOLD_COLUMNS + 3)
}

/// Tabs and East Asian or emoji characters take more room.
fn columns_of(c: char) -> usize {
    match c {
        '\t' => 8,
        '\u{1100}'.. => 2,
        _ => 1,
    }
}

/// Only a clear yes counts.
pub(crate) fn is_yes(answer: &str) -> bool {
    matches!(answer, "e" | "E" | "evet" | "Evet" | "EVET")
}

pub(super) fn show_event(console: &impl Console, event: AgentEvent<'_>) {
    match event {
        AgentEvent::Text(text) => console.show(&printable(text)),
        AgentEvent::ToolStarted { name, target, .. } => {
            let target = printable(target).replace('\n', "<U+000A>");
            console.say(&format!("\n[{}: {target}]", tool_title(name)));
        }
        AgentEvent::ToolFinished {
            result: Err(error), ..
        } => console.say(&format!("[Yapılamadı: {error}]")),
        AgentEvent::CutOff => console.say("\n[Yanıt uzunluk sınırında kesildi.]"),
        AgentEvent::SaveFailed(error) => {
            console.say(&format!("\n[Sohbet kaydedilemedi: {error}]"));
        }
        AgentEvent::ToolFinished { .. } | AgentEvent::Reasoning(_) | AgentEvent::History(_) => {}
    }
}

#[cfg(test)]
mod tests;
