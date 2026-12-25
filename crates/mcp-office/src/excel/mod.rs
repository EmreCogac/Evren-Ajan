//! Excel workbooks (.xlsx).
//!
//! The XML parts are read and patched directly. A part that a change does not
//! touch is copied byte for byte, so charts, images, comments, validation and
//! parts this code does not know survive a write.

mod book;
pub(crate) mod create;
mod format;
mod formula;
pub mod read;
mod sheet;
mod styles;
mod tabs;
pub mod write;
mod xml;

use std::time::Duration;

use thiserror::Error;

use crate::limits::{self, FileInfo, Kind, LimitError, RunError};

const MAX_ROW: u32 = 1_048_576;
const MAX_COL: u32 = 16_384;
const PARSE_TIMEOUT: Duration = Duration::from_secs(60);

/// Why a workbook could not be read or changed. Messages never repeat anything
/// from the file.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExcelError {
    #[error(transparent)]
    Limit(#[from] LimitError),
    #[error(transparent)]
    Run(#[from] RunError),
    #[error("Bu dosya bir Excel (.xlsx) dosyası değil.")]
    NotExcel,
    #[error("Dosyanın iç yapısı okunamadı. Dosya bozuk olabilir.")]
    Corrupt,
    #[error("Dosya bu işlem için çok büyük.")]
    TooBig,
    #[error("O adda bir sayfa yok. Önce sayfaları listele ve adını kontrol et.")]
    NoSheet,
    #[error("Bu sayfa bir grafik sayfası; hücresi yok.")]
    NotWorksheet,
    #[error("Hücre veya aralık anlaşılamadı. A1 veya A1:H20 gibi yaz.")]
    BadRange,
    /// A change that was refused, with what to do about it.
    #[error("{0}")]
    Refused(&'static str),
}

/// Whether XML 1.0 has no way to carry the character.
fn unwritable(c: char) -> bool {
    (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{FFFE}' | '\u{FFFF}')
}

/// A cell position, both numbers counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CellRef {
    row: u32,
    col: u32,
}

impl CellRef {
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix('$').unwrap_or(text);
        let letters = text.bytes().take_while(u8::is_ascii_alphabetic).count();
        let (letters, digits) = text.split_at(letters);
        let digits = digits.strip_prefix('$').unwrap_or(digits);
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let row = digits.parse().ok()?;
        let col = column_number(letters)?;
        (1..=MAX_ROW).contains(&row).then_some(Self { row, col })
    }

    fn name(self) -> String {
        format!("{}{}", column_name(self.col), self.row)
    }
}

fn column_number(letters: &str) -> Option<u32> {
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let mut col = 0;
    for b in letters.bytes() {
        if !b.is_ascii_alphabetic() {
            return None;
        }
        col = col * 26 + u32::from(b.to_ascii_uppercase() - b'A' + 1);
    }
    (col <= MAX_COL).then_some(col)
}

fn column_name(mut col: u32) -> String {
    let mut name = Vec::new();
    while col > 0 {
        col -= 1;
        name.push(b'A' + (col % 26) as u8);
        col /= 26;
    }
    name.reverse();
    String::from_utf8_lossy(&name).into_owned()
}

/// An inclusive rectangle of cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range {
    start: CellRef,
    end: CellRef,
}

impl Range {
    fn parse(text: &str) -> Option<Self> {
        let (first, second) = text.split_once(':').unwrap_or((text, text));
        let (a, b) = (CellRef::parse(first)?, CellRef::parse(second)?);
        Some(Self {
            start: CellRef {
                row: a.row.min(b.row),
                col: a.col.min(b.col),
            },
            end: CellRef {
                row: a.row.max(b.row),
                col: a.col.max(b.col),
            },
        })
    }

    fn contains(self, cell: CellRef) -> bool {
        (self.start.row..=self.end.row).contains(&cell.row)
            && (self.start.col..=self.end.col).contains(&cell.col)
    }

    fn include(self, cell: CellRef) -> Self {
        Self {
            start: CellRef {
                row: self.start.row.min(cell.row),
                col: self.start.col.min(cell.col),
            },
            end: CellRef {
                row: self.end.row.max(cell.row),
                col: self.end.col.max(cell.col),
            },
        }
    }

    fn name(self) -> String {
        if self.start == self.end {
            self.start.name()
        } else {
            format!("{}:{}", self.start.name(), self.end.name())
        }
    }
}

/// Checks the bytes, then runs `work` on the parser thread.
fn bounded<T: Send + 'static>(
    bytes: &[u8],
    work: impl FnOnce(Vec<u8>, FileInfo) -> Result<T, ExcelError> + Send + 'static,
) -> Result<T, ExcelError> {
    let info = limits::inspect(bytes)?;
    if info.kind != Kind::Xlsx {
        return Err(ExcelError::NotExcel);
    }
    let bytes = bytes.to_vec();
    limits::run_bounded(PARSE_TIMEOUT, move || work(bytes, info))?
}
