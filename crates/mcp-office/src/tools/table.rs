//! Spreadsheets, `.xlsx` and `.ods` alike.

use serde_json::{Value, json};

use super::{
    Tool, failure, one_line, optional_bool, optional_number, optional_text, read_file, text,
};
use crate::{
    excel,
    limits::{self, Kind},
    ods,
    server::{Failure, OfficeFiles, OfficeTool},
};

const NOT_A_TABLE: &str = "Bu dosya bir hesap tablosu (.xlsx ya da .ods) değil.";
const NO_FILE: &str = "Bu adda bir dosya yok. Önce list_files ile dosya adını kontrol et.";
const NO_ODS_FORMAT: &str =
    "ODS dosyalarında biçim verilemiyor (kalın, sayı biçimi, genişlik). Biçimsiz dene.";

/// A value as the model may write it, before it becomes a cell of either kind.
enum Cell {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    Date(i32, u32, u32),
    Formula(String),
}

/// `2026-09-14` or `14.09.2026`.
fn date(text: &str) -> Option<(i32, u32, u32)> {
    let digits = |part: &str, length: usize| {
        (part.len() == length && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u32>().ok())?
    };
    let (year, month, day) = if let Some((year, rest)) = text.split_once('-') {
        let (month, day) = rest.split_once('-')?;
        (digits(year, 4)?, digits(month, 2)?, digits(day, 2)?)
    } else {
        let (day, rest) = text.split_once('.')?;
        let (month, year) = rest.split_once('.')?;
        (digits(year, 4)?, digits(month, 2)?, digits(day, 2)?)
    };
    ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some((
        i32::try_from(year).ok()?,
        month,
        day,
    ))
}

fn cell(value: &Value) -> Result<Cell, Failure> {
    Ok(match value {
        Value::Null => Cell::Empty,
        Value::Bool(flag) => Cell::Bool(*flag),
        Value::Number(number) => Cell::Number(
            number
                .as_f64()
                .filter(|number| number.is_finite())
                .ok_or("Sayı geçersiz.")?,
        ),
        Value::String(text) => match text.strip_prefix('\'') {
            Some(literal) => Cell::Text(literal.to_owned()),
            None if text.starts_with('=') => Cell::Formula(text.clone()),
            None => match date(text) {
                Some((year, month, day)) => Cell::Date(year, month, day),
                None => Cell::Text(text.clone()),
            },
        },
        _ => return Err("Hücre değeri sayı, metin, true/false ya da null olmalı.".into()),
    })
}

/// How a value reads in the approval question.
fn shown(value: &Cell) -> String {
    match value {
        Cell::Empty => "(boşaltılacak)".to_owned(),
        Cell::Number(number) => number.to_string(),
        Cell::Text(text) => format!("\"{}\"", one_line(text)),
        Cell::Bool(flag) => if *flag { "DOĞRU" } else { "YANLIŞ" }.to_owned(),
        Cell::Date(year, month, day) => format!("{day:02}.{month:02}.{year} (tarih)"),
        Cell::Formula(text) => format!("{} (formül)", one_line(text)),
    }
}

impl From<Cell> for excel::write::CellValue {
    fn from(value: Cell) -> Self {
        match value {
            Cell::Empty => Self::Empty,
            Cell::Number(number) => Self::Number(number),
            Cell::Text(text) => Self::Text(text),
            Cell::Bool(flag) => Self::Bool(flag),
            Cell::Date(year, month, day) => Self::Date { year, month, day },
            Cell::Formula(text) => Self::Formula(text),
        }
    }
}

impl From<Cell> for ods::CellValue {
    fn from(value: Cell) -> Self {
        match value {
            Cell::Empty => Self::Empty,
            Cell::Number(number) => Self::Number(number),
            Cell::Text(text) => Self::Text(text),
            Cell::Bool(flag) => Self::Bool(flag),
            Cell::Date(year, month, day) => Self::Date { year, month, day },
            Cell::Formula(text) => Self::Formula(text),
        }
    }
}

/// A change named the same way for both formats.
enum Change {
    Cells {
        sheet: String,
        cells: Vec<(String, Value)>,
        format: Option<String>,
    },
    Column {
        sheet: String,
        header_row: u32,
        header: String,
        values: Vec<Value>,
        format: Option<String>,
    },
    Format {
        sheet: String,
        range: Option<String>,
        bold: Option<bool>,
        format: Option<String>,
        column: Option<String>,
        width: Option<f64>,
    },
    AddSheet(String),
    RenameSheet(String, String),
    DeleteSheet(String),
}

fn sheet(arguments: &Value) -> Result<String, Failure> {
    Ok(text(arguments, "sheet")?.to_owned())
}

fn format_code(arguments: &Value) -> Result<Option<String>, Failure> {
    Ok(optional_text(arguments, "number_format")?.map(str::to_owned))
}

fn write_cells(arguments: &Value) -> Result<Change, Failure> {
    const HINT: &str = "\"cells\" şöyle olmalı: [{\"cell\":\"B3\",\"value\":85}].";
    let list = arguments["cells"].as_array().ok_or(HINT)?;
    let cells = list
        .iter()
        .map(|item| {
            let object = item.as_object().ok_or(HINT)?;
            if object.keys().any(|key| key != "cell" && key != "value") {
                return Err(HINT.into());
            }
            let cell_name = item["cell"].as_str().ok_or(HINT)?;
            let value = object.get("value").ok_or(HINT)?;
            cell(value)?;
            Ok((cell_name.to_owned(), value.clone()))
        })
        .collect::<Result<Vec<_>, Failure>>()?;
    if cells.is_empty() {
        return Err("Yazılacak bir hücre yok.".into());
    }
    Ok(Change::Cells {
        sheet: sheet(arguments)?,
        cells,
        format: format_code(arguments)?,
    })
}

fn add_column(arguments: &Value) -> Result<Change, Failure> {
    let header_row = optional_number(arguments, "header_row")?
        .and_then(|row| u32::try_from(row).ok())
        .filter(|row| *row > 0)
        .ok_or("\"header_row\" sütun başlıklarının olduğu satır numarası olmalı.")?;
    let values = arguments["values"]
        .as_array()
        .ok_or("\"values\" bir liste olmalı.")?;
    for value in values {
        cell(value)?;
    }
    Ok(Change::Column {
        sheet: sheet(arguments)?,
        header_row,
        header: text(arguments, "header")?.to_owned(),
        values: values.clone(),
        format: format_code(arguments)?,
    })
}

fn format_cells(arguments: &Value) -> Result<Change, Failure> {
    let width = match &arguments["width"] {
        Value::Null => None,
        value => Some(value.as_f64().ok_or("\"width\" sayı olmalı.")?),
    };
    let change = Change::Format {
        sheet: sheet(arguments)?,
        range: optional_text(arguments, "range")?.map(str::to_owned),
        bold: optional_bool(arguments, "bold")?,
        format: format_code(arguments)?,
        column: optional_text(arguments, "column")?.map(str::to_owned),
        width,
    };
    if let Change::Format {
        range,
        bold,
        format,
        column,
        width,
        ..
    } = &change
    {
        let styles = bold.is_some() || format.is_some();
        if range.is_some() != styles
            || column.is_some() != width.is_some()
            || (!styles && width.is_none())
        {
            return Err(
                "Biçim için range ile bold ya da number_format, genişlik için column ile width ver."
                    .into(),
            );
        }
    }
    Ok(change)
}

fn add_sheet(arguments: &Value) -> Result<Change, Failure> {
    Ok(Change::AddSheet(text(arguments, "name")?.to_owned()))
}

fn rename_sheet(arguments: &Value) -> Result<Change, Failure> {
    Ok(Change::RenameSheet(
        sheet(arguments)?,
        text(arguments, "name")?.to_owned(),
    ))
}

fn delete_sheet(arguments: &Value) -> Result<Change, Failure> {
    Ok(Change::DeleteSheet(sheet(arguments)?))
}

/// Everything the change would write, one item a line.
fn describe(change: &Change, arguments: &Value, exists: bool) -> Result<String, Failure> {
    if !exists {
        return Err(NO_FILE.into());
    }
    let path = text(arguments, "path")?;
    let ods = path.to_lowercase().ends_with(".ods");
    let mut lines = vec![format!("Var olan dosya değiştirilecek: {}", one_line(path))];
    match change {
        Change::Cells {
            sheet,
            cells,
            format,
        } => {
            if ods && format.is_some() {
                return Err(NO_ODS_FORMAT.into());
            }
            lines.push(format!(
                "\"{}\" sayfasında {} hücre yazılacak:",
                one_line(sheet),
                cells.len()
            ));
            for (name, value) in cells {
                lines.push(format!("{} = {}", one_line(name), shown(&cell(value)?)));
            }
            lines.extend(
                format
                    .iter()
                    .map(|f| format!("Sayı biçimi: {}", one_line(f))),
            );
        }
        Change::Column {
            sheet,
            header_row,
            header,
            values,
            format,
        } => {
            if ods && format.is_some() {
                return Err(NO_ODS_FORMAT.into());
            }
            lines.push(format!(
                "\"{}\" sayfasına yeni sütun eklenecek. Başlık ({header_row}. satır): \"{}\"",
                one_line(sheet),
                one_line(header)
            ));
            for (row, value) in (u64::from(*header_row) + 1..).zip(values) {
                lines.push(format!("{row}. satır: {}", shown(&cell(value)?)));
            }
            lines.extend(
                format
                    .iter()
                    .map(|f| format!("Sayı biçimi: {}", one_line(f))),
            );
        }
        Change::Format {
            sheet,
            range,
            bold,
            format,
            column,
            width,
        } => {
            if ods {
                return Err(NO_ODS_FORMAT.into());
            }
            lines.push(format!(
                "\"{}\" sayfasında biçim değişecek:",
                one_line(sheet)
            ));
            if let Some(range) = range {
                let mut what = Vec::new();
                match bold {
                    Some(true) => what.push("kalın yapılacak".to_owned()),
                    Some(false) => what.push("kalınlık kaldırılacak".to_owned()),
                    None => {}
                }
                what.extend(
                    format
                        .iter()
                        .map(|f| format!("sayı biçimi {}", one_line(f))),
                );
                lines.push(format!("{} aralığı: {}", one_line(range), what.join(", ")));
            }
            if let (Some(column), Some(width)) = (column, width) {
                lines.push(format!("{} sütununun genişliği: {width}", one_line(column)));
            }
        }
        Change::AddSheet(name) => {
            lines.push(format!("Yeni sayfa eklenecek: \"{}\"", one_line(name)));
        }
        Change::RenameSheet(sheet, name) => lines.push(format!(
            "\"{}\" sayfasının adı \"{}\" olacak.",
            one_line(sheet),
            one_line(name)
        )),
        Change::DeleteSheet(sheet) => lines.push(format!(
            "\"{}\" SAYFASI İÇİNDEKİ HER ŞEYLE SİLİNECEK.",
            one_line(sheet)
        )),
    }
    Ok(lines.join("\n"))
}

fn excel_changes(change: Change) -> Result<Vec<excel::write::Change>, Failure> {
    use excel::write::Change as To;
    Ok(match change {
        Change::Cells {
            sheet,
            cells,
            format,
        } => cells
            .into_iter()
            .map(|(name, value)| {
                Ok(To::SetCell {
                    sheet: sheet.clone(),
                    cell: name,
                    value: cell(&value)?.into(),
                    number_format: format.clone(),
                })
            })
            .collect::<Result<_, Failure>>()?,
        Change::Column {
            sheet,
            header_row,
            header,
            values,
            format,
        } => vec![To::AddColumn {
            sheet,
            header_row,
            header,
            values: values
                .iter()
                .map(|value| Ok(cell(value)?.into()))
                .collect::<Result<_, Failure>>()?,
            number_format: format,
        }],
        Change::Format {
            sheet,
            range,
            bold,
            format,
            column,
            width,
        } => {
            let mut changes = Vec::new();
            if let Some(range) = range {
                changes.push(To::SetFormat {
                    sheet: sheet.clone(),
                    range,
                    bold,
                    number_format: format,
                });
            }
            if let (Some(column), Some(width)) = (column, width) {
                changes.push(To::SetColumnWidth {
                    sheet,
                    column,
                    width,
                });
            }
            changes
        }
        Change::AddSheet(name) => vec![To::AddSheet { name }],
        Change::RenameSheet(sheet, name) => vec![To::RenameSheet { sheet, name }],
        Change::DeleteSheet(sheet) => vec![To::DeleteSheet { sheet }],
    })
}

fn ods_changes(change: Change) -> Result<Vec<ods::Change>, Failure> {
    use ods::Change as To;
    Ok(match change {
        Change::Cells {
            format: Some(_), ..
        }
        | Change::Column {
            format: Some(_), ..
        }
        | Change::Format { .. } => return Err(NO_ODS_FORMAT.into()),
        Change::Cells { sheet, cells, .. } => cells
            .into_iter()
            .map(|(name, value)| {
                Ok(To::SetCell {
                    sheet: sheet.clone(),
                    cell: name,
                    value: cell(&value)?.into(),
                })
            })
            .collect::<Result<_, Failure>>()?,
        Change::Column {
            sheet,
            header_row,
            header,
            values,
            ..
        } => vec![To::AddColumn {
            sheet,
            header_row,
            header,
            values: values
                .iter()
                .map(|value| Ok(cell(value)?.into()))
                .collect::<Result<_, Failure>>()?,
        }],
        Change::AddSheet(name) => vec![To::AddSheet { name }],
        Change::RenameSheet(sheet, name) => vec![To::RenameSheet { sheet, name }],
        Change::DeleteSheet(sheet) => vec![To::DeleteSheet { sheet }],
    })
}

fn kind(bytes: &[u8]) -> Result<Kind, Failure> {
    let kind = limits::inspect(bytes).map_err(failure)?.kind;
    match kind {
        Kind::Xlsx | Kind::Ods => Ok(kind),
        _ => Err(NOT_A_TABLE.into()),
    }
}

/// Reads the file, applies the change in its own format and writes it back.
fn apply(
    change: Change,
    arguments: &Value,
    files: &mut dyn OfficeFiles,
) -> Result<String, Failure> {
    let bytes = read_file(arguments, files)?;
    let (bytes, summary) = if kind(&bytes)? == Kind::Xlsx {
        let written = excel::write::apply(&bytes, &excel_changes(change)?).map_err(failure)?;
        (written.bytes, written.summary)
    } else {
        let written = ods::apply(&bytes, &ods_changes(change)?).map_err(failure)?;
        (written.bytes, written.summary)
    };
    files.write(text(arguments, "path")?, &bytes)?;
    Ok(format!("Kaydedildi. {summary}"))
}

fn read(arguments: &Value, files: &mut dyn OfficeFiles) -> Result<String, Failure> {
    let bytes = read_file(arguments, files)?;
    let sheet = optional_text(arguments, "sheet")?.map(str::to_owned);
    let range = optional_text(arguments, "range")?.map(str::to_owned);
    let formulas = optional_bool(arguments, "formulas")?.unwrap_or(false);
    // Without a sheet or range, the list comes first so the others are known.
    let overview = sheet.is_none() && range.is_none();
    let text = if kind(&bytes)? == Kind::Xlsx {
        let mut out = if overview {
            excel::read::list_sheets(&bytes).map_err(failure)?
        } else {
            String::new()
        };
        let request = excel::read::ReadRequest {
            sheet,
            range,
            formulas,
        };
        out.push_str(&excel::read::read_range(&bytes, &request).map_err(failure)?);
        out
    } else {
        let mut out = if overview {
            ods::list_sheets(&bytes).map_err(failure)?
        } else {
            String::new()
        };
        let request = ods::ReadRequest {
            sheet,
            range,
            formulas,
        };
        out.push_str(&ods::read_range(&bytes, &request).map_err(failure)?);
        out
    };
    Ok(text)
}

fn sheet_property() -> Value {
    json!({ "type": "string", "description": "Sayfa adı." })
}

fn value_type() -> Value {
    json!({ "type": ["string", "number", "boolean", "null"] })
}

fn format_property() -> Value {
    json!({ "type": "string", "description": "Sayı biçimi, örn. 0.00 (yalnız .xlsx)." })
}

macro_rules! changing {
    ($build:ident) => {
        (
            (|arguments, exists| describe(&$build(arguments)?, arguments, exists))
                as super::Summary,
            (|arguments, files| apply($build(arguments)?, arguments, files)) as super::Call,
        )
    };
}

pub(super) fn tools() -> Vec<Box<dyn OfficeTool>> {
    let table = |name, description, properties, required, (summary, call)| {
        Box::new(Tool {
            name,
            description,
            properties,
            required,
            summary,
            call,
        }) as Box<dyn OfficeTool>
    };
    vec![
        table(
            "table_read",
            "Excel (.xlsx) ya da .ods tablosunu okur. sheet ve range verilmezse sayfaları listeler ve ilk sayfayı gösterir.",
            || {
                json!({
                    "sheet": sheet_property(),
                    "range": { "type": "string", "description": "Örn. A1:H20." },
                    "formulas": { "type": "boolean", "description": "Formülleri de göster." }
                })
            },
            &[],
            (
                (|_, _| Ok(String::new())) as super::Summary,
                read as super::Call,
            ),
        ),
        table(
            "table_write_cells",
            "Tabloda bir ya da çok hücreye yazar. = ile başlayan metin formüldür (İngilizce ad, virgül: =AVERAGE(C3:D3)). 2026-09-14 gibi yazılan tarihtir.",
            || {
                json!({
                    "sheet": sheet_property(),
                    "cells": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "cell": { "type": "string", "description": "Örn. B3." },
                                "value": value_type()
                            },
                            "required": ["cell", "value"],
                            "additionalProperties": false
                        }
                    },
                    "number_format": format_property()
                })
            },
            &["sheet", "cells"],
            changing!(write_cells),
        ),
        table(
            "table_add_column",
            "Son dolu sütunun sağına yeni sütun ekler. values, başlık satırının altındaki satırlara sırayla yazılır (= ile formül olabilir).",
            || {
                json!({
                    "sheet": sheet_property(),
                    "header_row": { "type": "integer", "description": "Sütun başlıklarının satırı." },
                    "header": { "type": "string" },
                    "values": { "type": "array", "items": value_type() },
                    "number_format": format_property()
                })
            },
            &["sheet", "header_row", "header", "values"],
            changing!(add_column),
        ),
        table(
            "table_format",
            "Yalnız .xlsx: bir aralığı kalın yapar ya da sayı biçimi verir (range), ya da sütun genişliğini ayarlar (column, width).",
            || {
                json!({
                    "sheet": sheet_property(),
                    "range": { "type": "string", "description": "Örn. A2:H2." },
                    "bold": { "type": "boolean" },
                    "number_format": format_property(),
                    "column": { "type": "string", "description": "Örn. B." },
                    "width": { "type": "number" }
                })
            },
            &["sheet"],
            changing!(format_cells),
        ),
        table(
            "table_add_sheet",
            "Tabloya yeni sayfa ekler.",
            || json!({ "name": { "type": "string" } }),
            &["name"],
            changing!(add_sheet),
        ),
        table(
            "table_rename_sheet",
            "Bir sayfanın adını değiştirir.",
            || json!({ "sheet": sheet_property(), "name": { "type": "string" } }),
            &["sheet", "name"],
            changing!(rename_sheet),
        ),
        table(
            "table_delete_sheet",
            "Bir sayfayı içindekilerle siler.",
            || json!({ "sheet": sheet_property() }),
            &["sheet"],
            changing!(delete_sheet),
        ),
    ]
}
