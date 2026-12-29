//! A new spreadsheet from one description, as `.xlsx` or `.ods`.
//!
//! Every sheet gets a bold, frozen header row, thin borders and a print setup
//! that fits its width on one page.

use std::{collections::HashSet, io::Write};

use thiserror::Error;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::{
    excel::ExcelError,
    limits::{self, LimitError},
    ods::OdsError,
};

pub(crate) const MAX_SHEETS: usize = 20;
pub(crate) const MAX_COLUMNS: usize = 100;
pub(crate) const MAX_ROWS: usize = 5_000;
/// Header cells and rows times columns, over all sheets.
pub(crate) const MAX_CELLS: usize = 20_000;
pub(crate) const MAX_CHARS: usize = 80_000;
const MIN_WIDTH: f64 = 9.0;
const MAX_AUTO_WIDTH: f64 = 50.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Xlsx,
    Ods,
}

/// What one cell holds. The type is kept: text such as `00123` stays text.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    Date(i32, u32, u32),
    /// English function names, comma separators, with or without `=`.
    Formula(String),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sheet {
    pub name: String,
    /// Row 1.
    pub header: Vec<Value>,
    /// Row 2 onwards, each no longer than the header.
    pub rows: Vec<Vec<Value>>,
    /// In characters, one for each column from A; `None` sizes it to fit.
    pub widths: Vec<Option<f64>>,
    /// Number format codes, one for each column from A.
    pub formats: Vec<Option<String>>,
    pub landscape: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CreateError {
    #[error("{0}")]
    Refused(&'static str),
    #[error(transparent)]
    Excel(#[from] ExcelError),
    #[error(transparent)]
    Ods(#[from] OdsError),
    #[error(transparent)]
    Limit(#[from] LimitError),
    #[error("Dosya oluşturulamadı.")]
    Zip,
}

use CreateError::Refused;

const BAD_FORMAT: &str = "Sayı biçimi desteklenmiyor. Şunlardan biri olsun: 0, 0.00, #,##0, \
                          #,##0.00, 0%, 0.00%, dd.mm.yyyy; sonuna \" TL\" gibi tırnaklı bir ek \
                          gelebilir.";

/// A format code both file types can express.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NumberFormat {
    Date,
    Number {
        decimals: usize,
        grouping: bool,
        percent: bool,
        suffix: Option<String>,
    },
}

impl NumberFormat {
    pub fn parse(code: &str) -> Result<Self, CreateError> {
        if code == "dd.mm.yyyy" {
            return Ok(Self::Date);
        }
        let (mut body, suffix) = match code.split_once(" \"") {
            Some((body, rest)) => {
                let suffix = rest.strip_suffix('"').ok_or(Refused(BAD_FORMAT))?;
                if suffix.is_empty()
                    || suffix.chars().count() > 10
                    || suffix.contains(|c: char| c == '"' || c.is_control())
                {
                    return Err(Refused(BAD_FORMAT));
                }
                (body, Some(suffix.to_owned()))
            }
            None => (code, None),
        };
        let percent = body.ends_with('%');
        body = body.strip_suffix('%').unwrap_or(body);
        let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
        let grouping = whole == "#,##0";
        if !(grouping || whole == "0")
            || (body.contains('.') && fraction.is_empty())
            || fraction.len() > 10
            || !fraction.bytes().all(|b| b == b'0')
        {
            return Err(Refused(BAD_FORMAT));
        }
        Ok(Self::Number {
            decimals: fraction.len(),
            grouping,
            percent,
            suffix,
        })
    }

    /// The code as an `.xlsx` file stores it.
    pub fn code(&self) -> String {
        match self {
            Self::Date => "dd.mm.yyyy".to_owned(),
            Self::Number {
                decimals,
                grouping,
                percent,
                suffix,
            } => {
                let mut code = if *grouping { "#,##0" } else { "0" }.to_owned();
                if *decimals > 0 {
                    code.push('.');
                    code.push_str(&"0".repeat(*decimals));
                }
                if *percent {
                    code.push('%');
                }
                if let Some(suffix) = suffix {
                    code.push_str(&format!(" \"{suffix}\""));
                }
                code
            }
        }
    }
}

/// Whether XML 1.0 has no way to carry the character.
pub(crate) fn unwritable(c: char) -> bool {
    (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{FFFE}' | '\u{FFFF}')
}

pub(crate) fn escaped(text: &str) -> String {
    quick_xml::escape::escape(text).into_owned()
}

fn check_name(name: &str) -> Result<(), CreateError> {
    // Excel keeps the name "History" for itself.
    if name.trim().is_empty()
        || name.eq_ignore_ascii_case("history")
        || name.encode_utf16().count() > 31
        || name.starts_with('\'')
        || name.ends_with('\'')
        || name.contains(|c: char| "[]:*?/\\".contains(c) || c.is_control() || unwritable(c))
    {
        return Err(Refused(
            "Sayfa adı 1-31 karakter olmalı ve [ ] : * ? / \\ içermemeli.",
        ));
    }
    Ok(())
}

/// Refuses what neither format can take, before anything is built.
fn check(sheets: &[Sheet]) -> Result<(), CreateError> {
    if sheets.is_empty() || sheets.len() > MAX_SHEETS {
        return Err(Refused("En az 1, en çok 20 sayfa olabilir."));
    }
    let mut names = HashSet::new();
    let (mut cells, mut chars) = (0usize, 0usize);
    for sheet in sheets {
        check_name(&sheet.name)?;
        if !names.insert(sheet.name.to_lowercase()) {
            return Err(Refused("İki sayfanın adı aynı olamaz."));
        }
        let columns = sheet.header.len();
        if columns == 0 || columns > MAX_COLUMNS {
            return Err(Refused(
                "Her sayfanın 1 ile 100 arasında sütun başlığı olmalı.",
            ));
        }
        if sheet.rows.len() > MAX_ROWS {
            return Err(Refused("Bir sayfada en çok 5000 satır olabilir."));
        }
        if sheet.rows.iter().any(|row| row.len() > columns)
            || sheet.widths.len() > columns
            || sheet.formats.len() > columns
        {
            return Err(Refused(
                "Satır, genişlik ve biçim listeleri sütun başlığı sayısından uzun olamaz.",
            ));
        }
        if sheet
            .widths
            .iter()
            .flatten()
            .any(|w| !(*w > 0.0 && *w <= 255.0))
        {
            return Err(Refused("Sütun genişliği 0 ile 255 arasında olmalı."));
        }
        cells = cells.saturating_add((sheet.rows.len() + 1).saturating_mul(columns));
        for value in sheet.header.iter().chain(sheet.rows.iter().flatten()) {
            match value {
                Value::Number(n) if !n.is_finite() => return Err(Refused("Sayı geçersiz.")),
                Value::Text(text) | Value::Formula(text) => {
                    chars = chars.saturating_add(text.chars().count());
                    // XML readers turn a lone carriage return into a line break.
                    if text.contains(unwritable) || text.replace("\r\n", "").contains('\r') {
                        return Err(Refused("Metinde yazılamayan görünmez karakterler var."));
                    }
                }
                _ => {}
            }
        }
    }
    if cells > MAX_CELLS || chars > MAX_CHARS {
        return Err(Refused(
            "Çizelge tek seferde oluşturulamayacak kadar büyük. Daha az satırla oluşturup kalanını \
             table_write_cells ile ekle.",
        ));
    }
    Ok(())
}

impl Sheet {
    pub(crate) fn format(&self, column: usize) -> Result<Option<NumberFormat>, CreateError> {
        match self.formats.get(column) {
            Some(Some(code)) if !code.is_empty() => NumberFormat::parse(code).map(Some),
            _ => Ok(None),
        }
    }

    pub(crate) fn width(&self, column: usize) -> f64 {
        if let Some(Some(width)) = self.widths.get(column) {
            return *width;
        }
        let longest = std::iter::once(&self.header)
            .chain(&self.rows)
            .filter_map(|row| row.get(column))
            .map(|value| match value {
                Value::Text(text) => text.lines().map(|l| l.chars().count()).max().unwrap_or(0),
                Value::Date(..) => 10,
                Value::Number(n) => n.to_string().len(),
                _ => 0,
            })
            .max()
            .unwrap_or(0);
        (longest as f64 + 3.0).clamp(MIN_WIDTH, MAX_AUTO_WIDTH)
    }
}

/// Zips the parts; `stored` ones go first and uncompressed.
pub(crate) fn package(
    stored: &[(&str, &str)],
    parts: &[(String, String)],
) -> Result<Vec<u8>, CreateError> {
    let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let plain = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let all = stored
        .iter()
        .map(|(n, c)| (*n, *c, plain))
        .chain(parts.iter().map(|(n, c)| (n.as_str(), c.as_str(), packed)));
    for (name, content, options) in all {
        zip.start_file(name, options)
            .and_then(|()| Ok(zip.write_all(content.as_bytes())?))
            .map_err(|_| CreateError::Zip)?;
    }
    Ok(zip.finish().map_err(|_| CreateError::Zip)?.into_inner())
}

/// The new file. Nothing is written when any part of the description is wrong.
pub fn create(format: Format, sheets: &[Sheet]) -> Result<Vec<u8>, CreateError> {
    check(sheets)?;
    let bytes = match format {
        Format::Xlsx => crate::excel::create::create(sheets)?,
        Format::Ods => crate::ods::create::create(sheets)?,
    };
    // The result must pass the same gate as any file that is opened.
    limits::inspect(&bytes)?;
    Ok(bytes)
}
