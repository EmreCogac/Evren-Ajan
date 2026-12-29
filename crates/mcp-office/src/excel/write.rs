//! Changing cells, columns, formulas, formats and sheets.
//!
//! Changes apply to a copy of the workbook: either all of them succeed or the
//! caller gets an error and keeps the original bytes. The caller asks for
//! approval (write level) and takes the undo snapshot.

use std::collections::BTreeMap;

use super::{
    CellRef, ExcelError,
    ExcelError::{BadRange, Refused},
    MAX_COL, MAX_ROW, Range,
    book::{Book, leading_escape, rels_name},
    bounded,
    format::{Shape, serial},
    formula,
    sheet::SheetDoc,
    styles::Styles,
    unwritable,
    xml::{Element, local},
};
use crate::limits;

const MAX_CELLS: usize = 20_000;
/// Excel's limit on the text of one cell, in UTF-16 units.
const MAX_TEXT: usize = 32_767;
const DATE_FORMAT: &str = "dd.mm.yyyy";

/// What to put in a cell. The type is kept: text such as `00123` stays text.
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    /// Clears the value and keeps the style.
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    Date {
        year: i32,
        month: u32,
        day: u32,
    },
    /// English function names, comma separators, with or without `=`.
    Formula(String),
}

/// One change to a workbook. Cells are named like `B3`.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    SetCell {
        sheet: String,
        cell: String,
        value: CellValue,
        /// A format code such as `0.00`, `0%` or `dd.mm.yyyy`.
        number_format: Option<String>,
    },
    /// A column after the last used one: `header` in `header_row` and
    /// `values` in the rows below it.
    AddColumn {
        sheet: String,
        header_row: u32,
        header: String,
        values: Vec<CellValue>,
        number_format: Option<String>,
    },
    /// Bold and number format for a range such as `A2:H2`.
    SetFormat {
        sheet: String,
        range: String,
        bold: Option<bool>,
        number_format: Option<String>,
    },
    /// The width of a column such as `B`, in characters.
    SetColumnWidth {
        sheet: String,
        column: String,
        width: f64,
    },
    AddSheet {
        name: String,
    },
    RenameSheet {
        sheet: String,
        name: String,
    },
    DeleteSheet {
        sheet: String,
    },
}

/// The new workbook and what the person should be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub bytes: Vec<u8>,
    pub summary: String,
}

/// Applies `changes` in order to a copy of the workbook.
pub fn apply(bytes: &[u8], changes: &[Change]) -> Result<Written, ExcelError> {
    let count: usize = changes
        .iter()
        .map(|change| match change {
            Change::AddColumn { values, .. } => values.len() + 1,
            Change::SetFormat { range, .. } => Range::parse(range).map_or(1, |r| {
                let rows = (r.end.row - r.start.row + 1) as usize;
                rows.saturating_mul((r.end.col - r.start.col + 1) as usize)
            }),
            _ => 1,
        })
        .fold(0, usize::saturating_add);
    if count == 0 {
        return Err(Refused("Yapılacak bir değişiklik yok."));
    }
    if count > MAX_CELLS {
        return Err(Refused(
            "Tek seferde çok fazla hücre isteniyor. Daha küçük parçalara böl.",
        ));
    }
    let changes = changes.to_vec();
    let written = bounded(bytes, move |bytes, info| {
        if info.has_macros {
            return Err(Refused(
                "Dosyada makro var, bu yüzden değiştirmiyorum. Makrosuz bir .xlsx kopyası kaydedip \
                 onunla dene.",
            ));
        }
        let book = Book::open(bytes)?;
        let signed = book
            .package
            .names()
            .iter()
            .any(|n| n.to_ascii_lowercase().starts_with("_xmlsignatures/"));
        if signed {
            return Err(Refused(
                "Dosya elektronik imzalı. Değiştirirsem imza geçersiz olur, bu yüzden dokunmadım.",
            ));
        }
        let mut editor = Editor::new(book)?;
        for change in &changes {
            editor.change(change)?;
        }
        editor.finish()
    })?;
    // The result must pass the same gate as any file that is opened.
    limits::inspect(&written.bytes)?;
    Ok(written)
}

pub(super) fn check_text(text: &str) -> Result<String, ExcelError> {
    let text = text.replace("\r\n", "\n");
    if text.encode_utf16().count() > MAX_TEXT {
        return Err(Refused("Metin bir hücreye sığmayacak kadar uzun."));
    }
    if text.contains(|c| c == '\r' || unwritable(c)) {
        return Err(Refused("Metinde yazılamayan görünmez karakterler var."));
    }
    // `_x0041_` in a file means the letter A, so a literal one is escaped.
    let mut escaped = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        if leading_escape(&text[at..]).is_some() {
            escaped.push_str("_x005F_");
        } else {
            escaped.push(c);
        }
    }
    Ok(escaped)
}

fn check_format(code: &str) -> Result<(), ExcelError> {
    let valid = !code.is_empty()
        && code.chars().count() <= 100
        && !code.contains(|c: char| c.is_control() || unwritable(c))
        && code.matches('"').count().is_multiple_of(2);
    valid.then_some(()).ok_or(Refused(
        "Sayı biçimi geçersiz. Örnekler: 0, 0.00, 0%, #,##0.00, dd.mm.yyyy",
    ))
}

pub(super) struct Editor {
    pub book: Book,
    pub sheets: BTreeMap<usize, SheetDoc>,
    styles: Option<Styles>,
    /// Some value changed, so stored formula results are stale.
    pub recalculate: bool,
    /// The sheet list or names changed.
    pub workbook_changed: bool,
    pub notes: Vec<String>,
    cells_written: usize,
}

impl Editor {
    fn new(mut book: Book) -> Result<Self, ExcelError> {
        let styles = match book.related_part("styles") {
            Some(part) => Some(Styles {
                doc: book.package.xml(&part)?,
                part,
                changed: false,
            }),
            None => None,
        };
        Ok(Self {
            book,
            sheets: BTreeMap::new(),
            styles,
            recalculate: false,
            workbook_changed: false,
            notes: Vec::new(),
            cells_written: 0,
        })
    }

    pub fn load(&mut self, index: usize) -> Result<&mut SheetDoc, ExcelError> {
        if !self.sheets.contains_key(&index) {
            let part = self.book.worksheet(index)?.part.clone();
            let sheet = SheetDoc::open(&mut self.book.package, &part)?;
            self.sheets.insert(index, sheet);
        }
        self.sheets.get_mut(&index).ok_or(ExcelError::Corrupt)
    }

    /// A worksheet whose cells may be changed.
    fn editable(&mut self, name: &str) -> Result<usize, ExcelError> {
        let index = self.book.sheet_index(name)?;
        if self.load(index)?.protected() {
            return Err(Refused(
                "Bu sayfa korumalı. Excel'de korumayı kaldırdıktan sonra tekrar dene.",
            ));
        }
        Ok(index)
    }

    fn styles(&mut self) -> Result<&mut Styles, ExcelError> {
        self.styles.as_mut().ok_or(Refused(
            "Dosyada biçim bilgisi yok, bu yüzden biçim veremiyorum.",
        ))
    }

    fn change(&mut self, change: &Change) -> Result<(), ExcelError> {
        match change {
            Change::SetCell {
                sheet,
                cell,
                value,
                number_format,
            } => {
                let at = CellRef::parse(cell).ok_or(BadRange)?;
                let index = self.editable(sheet)?;
                self.set(index, at, value, number_format.as_deref())
            }
            Change::AddColumn {
                sheet,
                header_row,
                header,
                values,
                number_format,
            } => {
                let index = self.editable(sheet)?;
                self.add_column(index, *header_row, header, values, number_format.as_deref())
            }
            Change::SetFormat {
                sheet,
                range,
                bold,
                number_format,
            } => {
                let range = Range::parse(range).ok_or(BadRange)?;
                let index = self.editable(sheet)?;
                self.format(index, range, *bold, number_format.as_deref())
            }
            Change::SetColumnWidth {
                sheet,
                column,
                width,
            } => {
                let col = super::column_number(column).ok_or(BadRange)?;
                if !(*width > 0.0 && *width <= 255.0) {
                    return Err(Refused("Sütun genişliği 0 ile 255 arasında olmalı."));
                }
                let index = self.editable(sheet)?;
                self.load(index)?.set_width(col, *width);
                self.notes.push("Sütun genişliği ayarlandı.".to_owned());
                Ok(())
            }
            Change::AddSheet { name } => self.add_sheet(name),
            Change::RenameSheet { sheet, name } => self.rename_sheet(sheet, name),
            Change::DeleteSheet { sheet } => self.delete_sheet(sheet),
        }
    }

    fn set(
        &mut self,
        index: usize,
        at: CellRef,
        value: &CellValue,
        number_format: Option<&str>,
    ) -> Result<(), ExcelError> {
        if let Some(code) = number_format {
            check_format(code)?;
        }
        let date_1904 = self.book.date_1904;
        let formula = match value {
            CellValue::Formula(text) => {
                let names: Vec<String> = self.book.sheets.iter().map(|s| s.name.clone()).collect();
                Some(formula::check(text, &names).map_err(Refused)?)
            }
            _ => None,
        };
        let sheet = self.load(index)?;
        if *value != CellValue::Empty
            && sheet.merges.iter().any(|m| m.contains(at) && m.start != at)
        {
            return Err(Refused(
                "Hedef hücre birleştirilmiş bir alanın içinde, yazılan görünmez. Alanın sol üst \
                 hücresine yaz.",
            ));
        }
        if sheet.arrays.iter().any(|a| a.contains(at)) {
            return Err(Refused(
                "Hedef hücre bir dizi formülünün parçası. Bunu Excel'de değiştirmelisin.",
            ));
        }
        if sheet.pivots.iter().any(|p| p.contains(at)) {
            return Err(Refused(
                "Hedef hücre bir özet tablonun içinde. Özet tabloyu Excel'de değiştirmelisin.",
            ));
        }
        let header = |t: &super::sheet::Table| {
            t.range.contains(at) && at.row < t.range.start.row + t.header_rows
        };
        if sheet.tables.iter().any(header) {
            return Err(Refused(
                "Hedef hücre bir Excel tablosunun başlığı. Tablo başlıklarını Excel'de değiştir.",
            ));
        }
        if *value == CellValue::Empty && sheet.cell(at).is_none() && number_format.is_none() {
            return Ok(());
        }

        let mut style = sheet.style(at);
        let number = match value {
            CellValue::Number(n) if n.is_finite() => Some(*n),
            CellValue::Number(_) => return Err(Refused("Sayı geçersiz.")),
            CellValue::Date { year, month, day } => {
                Some(serial(*year, *month, *day, date_1904).ok_or(Refused(
                    "Tarih geçersiz. Mart 1900 ile 9999 arasında gerçek bir gün yaz.",
                ))?)
            }
            _ => None,
        };
        let text = match value {
            CellValue::Text(text) => Some(check_text(text)?),
            _ => None,
        };
        if let Some(code) = number_format {
            style = self.styles()?.derive(style, Some(code), None)?;
        } else if matches!(value, CellValue::Date { .. })
            && !matches!(self.styles()?.shape(style), Shape::Date { .. })
        {
            style = self.styles()?.derive(style, Some(DATE_FORMAT), None)?;
        }

        let sheet = self.load(index)?;
        sheet.unshare(at);
        let cell = sheet.cell_mut(at);
        cell.children.clear();
        cell.unset("t");
        cell.unset("cm");
        cell.unset("vm");
        if style != 0 {
            cell.set("s", style.to_string());
        }
        match (value, number, text) {
            (_, Some(number), _) => push_value(cell, &number.to_string()),
            (_, _, Some(text)) => {
                cell.set("t", "inlineStr");
                let mut is = Element::new(cell.child_name("is"));
                let mut t = Element::new(cell.child_name("t"));
                t.set("xml:space", "preserve");
                t.set_text(&text);
                is.push(t);
                cell.push(is);
            }
            (CellValue::Bool(flag), ..) => {
                cell.set("t", "b");
                push_value(cell, if *flag { "1" } else { "0" });
            }
            _ => {
                if let Some(formula) = formula {
                    let mut f = Element::new(cell.child_name("f"));
                    f.set_text(&formula);
                    cell.push(f);
                }
            }
        }
        self.recalculate = true;
        self.cells_written += 1;
        Ok(())
    }

    fn add_column(
        &mut self,
        index: usize,
        header_row: u32,
        header: &str,
        values: &[CellValue],
        number_format: Option<&str>,
    ) -> Result<(), ExcelError> {
        let rows = u32::try_from(values.len()).unwrap_or(u32::MAX);
        if header_row == 0 || header_row.saturating_add(rows) > MAX_ROW {
            return Err(BadRange);
        }
        if header.trim().is_empty() {
            return Err(Refused("Yeni sütun için bir başlık yaz."));
        }
        let sheet = self.load(index)?;
        let has_value = |c: &Element| {
            c.elements()
                .any(|child| matches!(local(&child.name), "v" | "f" | "is"))
        };
        let filled = |row: &super::sheet::Row| {
            row.cells
                .iter()
                .rev()
                .find(|(_, c)| has_value(c))
                .map(|(&col, _)| col)
        };
        if !sheet.rows.is_empty() && sheet.rows.get(&header_row).and_then(filled).is_none() {
            return Err(Refused(
                "Başlık satırı boş görünüyor. Sayfayı okuyup sütun başlıklarının olduğu satırı ver.",
            ));
        }
        // A title merged above the header does not count.
        let last_of = |areas: &mut dyn Iterator<Item = &Range>| {
            areas
                .filter(|a| a.end.row >= header_row)
                .map(|a| a.end.col)
                .max()
                .unwrap_or(0)
        };
        let last = sheet
            .rows
            .range(header_row..)
            .filter_map(|(_, row)| filled(row))
            .max()
            .unwrap_or(0)
            .max(last_of(&mut sheet.merges.iter()))
            .max(last_of(&mut sheet.tables.iter().map(|t| &t.range)))
            .max(last_of(&mut sheet.pivots.iter()));
        let col = last + 1;
        if col > MAX_COL {
            return Err(Refused("Sayfada yeni sütun için yer kalmamış."));
        }

        let neighbor = |sheet: &SheetDoc, row| {
            sheet.style(CellRef {
                row,
                col: col.saturating_sub(1).max(1),
            })
        };
        let header_style = neighbor(sheet, header_row);
        let target = CellRef {
            row: header_row,
            col,
        };
        self.restyle(index, target, header_style)?;
        self.set(index, target, &CellValue::Text(header.to_owned()), None)?;

        for (offset, value) in (1..).zip(values) {
            let at = CellRef {
                row: header_row + offset,
                col,
            };
            // Borders and fill follow the row; the number format must not.
            let mut style = neighbor(self.load(index)?, at.row);
            if style != 0 && self.styles.is_some() {
                style = self.styles()?.derive(style, Some("General"), None)?;
            }
            if *value != CellValue::Empty || style != 0 {
                self.restyle(index, at, style)?;
            }
            self.set(index, at, value, number_format)?;
        }

        let sheet = self.load(index)?;
        if !sheet.has_width(col) {
            let chars = u32::try_from(header.chars().count()).unwrap_or(40);
            sheet.set_width(col, f64::from(chars.saturating_add(3).clamp(10, 40)));
        }
        self.notes.push(format!(
            "Yeni sütun {} olarak eklendi; başlık {header_row}. satırda.",
            super::column_name(col)
        ));
        Ok(())
    }

    fn format(
        &mut self,
        index: usize,
        range: Range,
        bold: Option<bool>,
        number_format: Option<&str>,
    ) -> Result<(), ExcelError> {
        if bold.is_none() && number_format.is_none() {
            return Err(Refused("Kalın ya da sayı biçimi belirtmelisin."));
        }
        if let Some(code) = number_format {
            check_format(code)?;
        }
        for row in range.start.row..=range.end.row {
            for col in range.start.col..=range.end.col {
                let at = CellRef { row, col };
                let style = self.load(index)?.style(at);
                let style = self.styles()?.derive(style, number_format, bold)?;
                self.restyle(index, at, style)?;
            }
        }
        self.notes
            .push(format!("{} aralığının biçimi ayarlandı.", range.name()));
        Ok(())
    }

    fn restyle(&mut self, index: usize, at: CellRef, style: u32) -> Result<(), ExcelError> {
        if style != 0 {
            self.load(index)?.cell_mut(at).set("s", style.to_string());
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Written, ExcelError> {
        if self.recalculate {
            self.invalidate()?;
        }
        self.flush();
        if let Some(styles) = self.styles
            && styles.changed
        {
            self.book.package.write(&styles.part, styles.doc.bytes());
        }
        let part = self.book.part.clone();
        let workbook = self.book.doc.bytes();
        if self.recalculate || self.workbook_changed {
            self.book.package.write(&part, workbook);
        }
        let mut summary = format!("{} hücre yazıldı.\n", self.cells_written);
        for note in self.notes {
            summary.push_str(&note);
            summary.push('\n');
        }
        Ok(Written {
            bytes: self.book.package.finish()?,
            summary,
        })
    }

    /// Writes the opened sheets back into the package.
    pub fn flush(&mut self) {
        for sheet in std::mem::take(&mut self.sheets).into_values() {
            if sheet.changed {
                let part = sheet.part.clone();
                self.book.package.write(&part, sheet.into_bytes());
            }
        }
    }

    /// Drops every stored formula result and asks Excel to calculate on open.
    fn invalidate(&mut self) -> Result<(), ExcelError> {
        let mut forgotten = false;
        for index in 0..self.book.sheets.len() {
            if !self.book.sheets[index].is_worksheet {
                continue;
            }
            let loaded = self.sheets.contains_key(&index);
            forgotten |= self.load(index)?.forget_results();
            // Keeps memory flat for sheets that nothing else touches.
            if !loaded && !self.sheets[&index].changed {
                self.sheets.remove(&index);
            }
        }
        if forgotten {
            self.notes.push(
                "Formüllerin eski sonuçları silindi; dosya Excel veya LibreOffice'te açılınca \
                 yeniden hesaplanır. O zamana kadar bu sonuçlar okunamaz."
                    .to_owned(),
            );
        }

        let pivots = self.book.package.names().iter().any(|n| {
            n.to_ascii_lowercase()
                .starts_with("xl/pivotcache/pivotcachedefinition")
        });
        if pivots {
            self.notes.push(
                "Dosyadaki özet tablolar kendiliğinden güncellenmez; Excel'de 'Tümünü Yenile' \
                 demelisin."
                    .to_owned(),
            );
        }

        let root = &mut self.book.doc.root;
        root.child_or_insert(
            "calcPr",
            &[
                "sheets",
                "functionGroups",
                "externalReferences",
                "definedNames",
            ],
        )
        .set("fullCalcOnLoad", "1");
        self.drop_calc_chain()
    }

    /// The calculation order cache goes stale with the formulas; Excel
    /// rebuilds it.
    pub(super) fn drop_calc_chain(&mut self) -> Result<(), ExcelError> {
        let Some(chain) = self.book.related_part("calcChain") else {
            return Ok(());
        };
        let package = &mut self.book.package;
        package.remove(&chain);
        let rels = rels_name(&self.book.part);
        let mut doc = package.xml(&rels)?;
        doc.root.children.retain(|node| {
            !matches!(node, super::xml::Node::Element(e)
                if e.attr("Type").is_some_and(|t| t.ends_with("/calcChain")))
        });
        package.write(&rels, doc.bytes());
        let mut types = package.xml("[Content_Types].xml")?;
        types.root.children.retain(|node| {
            !matches!(node, super::xml::Node::Element(e)
                if e.attr("PartName").is_some_and(|p| p.trim_start_matches('/') == chain))
        });
        package.write("[Content_Types].xml", types.bytes());
        Ok(())
    }
}

fn push_value(cell: &mut Element, value: &str) {
    let mut v = Element::new(cell.child_name("v"));
    v.set_text(value);
    cell.push(v);
}
