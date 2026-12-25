//! What the user sees before and while the agent works: the approval question
//! and the progress lines.

use std::sync::{Arc, Mutex, PoisonError};

use evren_core::{agent::AgentEvent, session::FilePreview};
use evren_policy::approval::{ApprovalRequest, ApprovalUnavailable, Approver, UserDecision};
use serde_json::Value;

use super::Input;
use crate::console::{Console, printable};

const PAGE_LINES: usize = 30;
const PAGE_CHARS: usize = 2000;
/// Columns of content per line, so an 80 column terminal never wraps one onto
/// a line that lacks its mark.
const FOLD_COLUMNS: usize = 76;

/// What the next approval question is about, set when the tool starts.
#[derive(Default)]
pub(super) struct Pending {
    /// Whether an existing file is replaced, for the question itself.
    pub(super) note: Option<&'static str>,
    pub(super) text: String,
}

/// Asks in the terminal before anything is changed.
pub(super) struct Ask<C, I> {
    pub(super) console: Arc<C>,
    pub(super) input: Arc<I>,
    pub(super) pending: Arc<Mutex<Pending>>,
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
        let pending = std::mem::take(&mut *lock(&self.pending));
        let mut text = pending.text;
        if let Some(details) = request.details {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str("--- Yapılacak değişiklik ---");
            text.push_str(&detailed(details));
        }
        match self.read_through(&text).await {
            None => return Ok(None),
            Some(false) => return Ok(Some(UserDecision::Denied)),
            Some(true) => {}
        }
        let question = format!(
            "Onaylıyor musun? {} → {}{} [e/h]: ",
            action_name(request.tool),
            printable(request.target).replace('\n', "<U+000A>"),
            pending.note.unwrap_or_default()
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

pub(super) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

/// The Turkish name of a tool, for the screen. Every registered tool has one.
pub(super) fn action_name(tool: &str) -> &str {
    match tool {
        "list_files" => "Klasör listeleme",
        "read_file" => "Dosya okuma",
        "write_file" => "Dosya yazma",
        "edit_file" => "Dosya düzenleme",
        "ocr" => "Resimden yazı okuma",
        "skill" => "İş kalıbı yükleme",
        "table_read" => "Çizelge okuma",
        "table_write_cells" => "Çizelgede hücre yazma",
        "table_add_column" => "Çizelgeye sütun ekleme",
        "table_format" => "Çizelge biçimlendirme",
        "table_add_sheet" => "Sayfa ekleme",
        "table_rename_sheet" => "Sayfa adını değiştirme",
        "table_delete_sheet" => "Sayfa silme",
        "word_read" => "Word belgesi okuma",
        "word_create" => "Word belgesi oluşturma",
        "word_edit" => "Word belgesi düzenleme",
        "pdf_read" => "PDF okuma",
        "read_memory" => "Hafıza okuma",
        "search_memory" => "Hafızada arama",
        "save_memory" => "Hafızaya kaydetme",
        "replace_memory" => "Hafıza kaydını değiştirme",
        "delete_memory" => "Hafıza kaydını silme",
        other => other,
    }
}

/// Everything a write is about to put in the file, shown before the question.
pub(super) fn preview(writes: &FilePreview, tool: &str, arguments: &Value) -> Pending {
    let text = |name: &str| arguments.get(name).and_then(Value::as_str).map(quoted);
    let body = match tool {
        "write_file" => text("content").map(|content| format!("--- Yazılacak içerik ---{content}")),
        "edit_file" => text("old_text")
            .zip(text("new_text"))
            .map(|(old, new)| format!("--- Eski ---{old}\n--- Yeni ---{new}")),
        _ => None,
    };
    let Some(body) = body else {
        return Pending::default();
    };
    let (note, size) = match writes.size_change(tool, arguments) {
        Some((Some(old), new)) => (
            Some(" (var olan dosyanın üzerine yazılacak)"),
            format!("Var olan dosyanın üzerine yazılacak: {old} bayt → {new} bayt.\n"),
        ),
        Some((None, new)) => (
            Some(" (yeni dosya)"),
            format!("Yeni dosya oluşturulacak: {new} bayt.\n"),
        ),
        None => (Some(" (dosyanın şu anki durumu okunamadı)"), String::new()),
    };
    Pending {
        note,
        text: format!("{size}{body}"),
    }
}

pub(super) fn show_event(console: &impl Console, event: AgentEvent<'_>) {
    match event {
        AgentEvent::Text(text) => console.show(&printable(text)),
        AgentEvent::ToolStarted { name, target, .. } => {
            let target = printable(target).replace('\n', "<U+000A>");
            console.say(&format!("\n[{}: {target}]", action_name(name)));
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
