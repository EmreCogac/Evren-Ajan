//! Changing cells, columns, formulas and sheets.
//!
//! Changes apply to a copy of the file: either all of them succeed or the
//! caller gets an error and keeps the original bytes. The caller asks for
//! approval (write level) and takes the undo snapshot.

use std::collections::BTreeSet;

use super::{
    CellRef, MAX_COL, MAX_ROW,
    OdsError::{self, BadRange, Corrupt, NoSheet, Refused},
    bounded, column_name, formula,
    grid::{self, CELL, COLUMN_GROUPS, COVERED, ROW},
    package::{Package, spreadsheet, spreadsheet_mut},
    read::{has_content, sheet_name, tables},
    xml::{Document, Element, Node},
};
use crate::limits;

const MAX_CELLS: usize = 20_000;
/// The same limit as Excel, so that one request works for both formats.
const MAX_TEXT: usize = 32_767;
const MAX_SHEETS: usize = 200;
const TABLE: &str = "table:table";
const SPREADSHEET_NS: &str = "urn:oasis:names:tc:opendocument:xmlns:";
const DATE_STYLE: &str = "evren-date-format";

/// Attributes of a cell that hold its value or stored formula result.
const VALUE_ATTRS: [&str; 8] = [
    "office:value-type",
    "office:value",
    "office:date-value",
    "office:time-value",
    "office:boolean-value",
    "office:string-value",
    "office:currency",
    "calcext:value-type",
];

/// Attributes holding a formula, with references in `[...]`.
const FORMULA_ATTRS: [&str; 5] = [
    "table:formula",
    "table:expression",
    "table:condition",
    "calcext:value",
    "style:condition",
];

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

/// One change to a spreadsheet. Cells are named like `B3`.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    SetCell {
        sheet: String,
        cell: String,
        value: CellValue,
    },
    /// A column after the last used one: `header` in `header_row` and
    /// `values` in the rows below it.
    AddColumn {
        sheet: String,
        header_row: u32,
        header: String,
        values: Vec<CellValue>,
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

/// The new file and what the person should be told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub bytes: Vec<u8>,
    pub summary: String,
}

/// Applies `changes` in order to a copy of the file.
pub fn apply(bytes: &[u8], changes: &[Change]) -> Result<Written, OdsError> {
    let count = changes
        .iter()
        .map(|change| match change {
            Change::AddColumn { values, .. } => values.len() + 1,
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
                "Dosyada makro var, bu yüzden değiştirmiyorum. Makrosuz bir kopya kaydedip \
                 onunla dene.",
            ));
        }
        let mut editor = Editor::new(Package::open(bytes)?)?;
        for change in &changes {
            editor.change(change)?;
        }
        editor.finish()
    })?;
    // The result must pass the same gate as any file that is opened.
    limits::inspect(&written.bytes)?;
    Ok(written)
}

struct Editor {
    package: Package,
    doc: Document,
    /// Names a formula may use, and where pivot tables put their output.
    named: Vec<String>,
    pivots: Vec<String>,
    /// Some value changed, so stored formula results are stale.
    recalculate: bool,
    notes: Vec<String>,
}

fn attr_is(element: &Element, name: &str, value: &str) -> bool {
    element.attr(name).as_deref() == Some(value)
}

fn number(element: &Element, name: &str) -> u32 {
    element.attr(name).and_then(|n| n.parse().ok()).unwrap_or(1)
}

/// Every element under `element`, itself included.
fn walk<'a>(element: &'a Element, visit: &mut impl FnMut(&'a Element)) {
    visit(element);
    for child in element.elements() {
        walk(child, visit);
    }
}

fn is_address(name: &str) -> bool {
    name.ends_with("-address") || name.ends_with("-ranges")
}

/// The value with sheet `old` replaced, if it refers to that sheet.
fn renamed(key: &str, value: &str, old: &str, new: &str) -> Option<String> {
    let out = if FORMULA_ATTRS.contains(&key) {
        formula::rename_sheet(value, old, new, true)
    } else if is_address(key) {
        formula::rename_sheet(value, old, new, false)
    } else if key == "xlink:href" {
        let target = value.strip_prefix('#')?;
        if target.to_lowercase() == old.to_lowercase() {
            format!("#{new}")
        } else {
            format!("#{}", formula::rename_sheet(target, old, new, false))
        }
    } else {
        return None;
    };
    (out != value).then_some(out)
}

fn rename_references(element: &mut Element, old: &str, new: &str) -> bool {
    let changes: Vec<_> = element
        .attrs
        .iter()
        .filter_map(|(key, _)| {
            let value = element.attr(key)?;
            renamed(key, &value, old, new).map(|out| (key.clone(), out))
        })
        .collect();
    let mut changed = !changes.is_empty();
    for (key, value) in changes {
        element.set(&key, value);
    }
    for child in element.elements_mut() {
        changed |= rename_references(child, old, new);
    }
    changed
}

fn refers_to(element: &Element, sheet: &str) -> bool {
    let mut found = false;
    walk(element, &mut |e| {
        found |= e.attrs.iter().any(|(key, _)| {
            e.attr(key)
                .is_some_and(|value| renamed(key, &value, sheet, "\u{1}").is_some())
        });
    });
    found
}

/// Whether any formula builds a reference from text, which renaming would break.
fn builds_references(element: &Element) -> bool {
    let mut found = false;
    walk(element, &mut |e| {
        found |= FORMULA_ATTRS.iter().any(|key| {
            e.attr(key)
                .is_some_and(|f| f.to_ascii_uppercase().contains("INDIRECT("))
        });
    });
    found
}

fn pivot_targets(root: &Element) -> Vec<String> {
    let mut targets = Vec::new();
    walk(root, &mut |e| {
        if e.name == "table:data-pilot-table" {
            targets.extend(e.attr("table:target-range-address"));
        }
    });
    targets
}

fn check_name(name: &str) -> Result<(), OdsError> {
    let bad = |c: char| c.is_control() || "[]:*?/\\".contains(c);
    // Excel reserves this name, so a sheet with it could not be opened there.
    if name.trim().is_empty()
        || name.encode_utf16().count() > 31
        || name.contains(bad)
        || name.starts_with('\'')
        || name.ends_with('\'')
        || name.eq_ignore_ascii_case("history")
    {
        return Err(Refused(
            "Sayfa adı 1-31 karakter olmalı ve [ ] : * ? / \\ içermemeli.",
        ));
    }
    Ok(())
}

fn check_text(text: &str) -> Result<String, OdsError> {
    let text = text.replace("\r\n", "\n");
    if text.encode_utf16().count() > MAX_TEXT {
        return Err(Refused("Metin bir hücreye sığmayacak kadar uzun."));
    }
    let illegal =
        |c: char| (c < ' ' && c != '\t' && c != '\n') || c == '\u{FFFE}' || c == '\u{FFFF}';
    if text.contains(illegal) {
        return Err(Refused("Metinde yazılamayan görünmez karakterler var."));
    }
    Ok(text)
}

pub(super) fn days_in(year: i32, month: u32) -> u32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// One paragraph per line. Spaces that XML readers would drop or merge are
/// written as `text:s`.
fn paragraphs(text: &str) -> Vec<Element> {
    text.split('\n')
        .map(|line| {
            let mut p = Element::new("text:p");
            let mut plain = String::new();
            let mut chars = line.chars().peekable();
            let mut at_start = true;
            while let Some(c) = chars.next() {
                match c {
                    ' ' => {
                        let mut count = 1;
                        while chars.next_if_eq(&' ').is_some() {
                            count += 1;
                        }
                        let literal = !at_start && chars.peek().is_some_and(|&c| c != '\t');
                        if literal {
                            plain.push(' ');
                            count -= 1;
                        }
                        if count > 0 {
                            flush(&mut p, &mut plain);
                            let mut space = Element::new("text:s");
                            space.set("text:c", count.to_string());
                            p.push(space);
                        }
                    }
                    '\t' => {
                        flush(&mut p, &mut plain);
                        p.push(Element::new("text:tab"));
                    }
                    c => plain.push(c),
                }
                at_start = c == '\t';
            }
            flush(&mut p, &mut plain);
            p
        })
        .collect()
}

fn flush(p: &mut Element, plain: &mut String) {
    if !plain.is_empty() {
        p.push_text(plain);
        plain.clear();
    }
}

fn is_paragraph(node: &Node) -> bool {
    matches!(node, Node::Element(e) if e.name == "text:p" || e.name == "text:list")
}

/// Removes the value. Comments, drawings and styles of the cell stay.
fn clear(cell: &mut Element) {
    for key in VALUE_ATTRS {
        cell.unset(key);
    }
    cell.children.retain(|node| !is_paragraph(node));
}

/// Puts the paragraphs where the schema wants them: after the comment, before
/// any drawing.
fn set_paragraphs(cell: &mut Element, content: Vec<Element>) {
    let at = cell
        .children
        .iter()
        .rposition(|node| {
            matches!(node, Node::Element(e) if matches!(
                e.name.as_str(),
                "table:cell-range-source" | "office:annotation" | "table:detective"
            ))
        })
        .map_or(0, |at| at + 1);
    cell.children
        .splice(at..at, content.into_iter().map(Node::Element));
}

/// The style a cell is drawn with: its own, or its column's default.
fn effective_style(table: &Element, row: u32, col: u32) -> Option<String> {
    let rows = grid::rows(table);
    if let Some(style) = grid::cell(&rows, row, col).and_then(|c| c.attr("table:style-name")) {
        return Some(style);
    }
    fn find(parent: &Element, col: u32, next: &mut u64) -> Option<Option<String>> {
        for child in parent.elements() {
            if child.name == "table:table-column" {
                *next += u64::from(number(child, "table:number-columns-repeated"));
                if u64::from(col) < *next {
                    return Some(child.attr("table:default-cell-style-name"));
                }
            } else if COLUMN_GROUPS.contains(&child.name.as_str())
                && let Some(found) = find(child, col, next)
            {
                return Some(found);
            }
        }
        None
    }
    find(table, col, &mut 1).flatten()
}

impl Editor {
    fn new(mut package: Package) -> Result<Self, OdsError> {
        let names = package.names();
        if names.iter().any(|n| {
            let lower = n.to_ascii_lowercase();
            lower.starts_with("meta-inf/") && lower.contains("signature")
        }) {
            return Err(Refused(
                "Dosya elektronik imzalı. Değiştirirsem imza geçersiz olur, bu yüzden dokunmadım.",
            ));
        }
        let doc = package.content()?;
        let sheets = spreadsheet(&doc.root).ok_or(Corrupt)?;
        if sheets.child("table:tracked-changes").is_some() {
            return Err(Refused(
                "Dosyada değişiklik izleme açık. LibreOffice'te değişiklikleri kabul edip \
                 kapattıktan sonra tekrar dene.",
            ));
        }
        let mut array = false;
        walk(sheets, &mut |e| {
            array |= number(e, "table:number-matrix-columns-spanned") > 1
                || number(e, "table:number-matrix-rows-spanned") > 1;
        });
        if array {
            return Err(Refused(
                "Dosyada birkaç hücreye yayılan dizi formülü var; sonuçlarını güvenle \
                 güncelleyemem. Bu dosyayı LibreOffice'te değiştir.",
            ));
        }
        let mut named = Vec::new();
        walk(&doc.root, &mut |e| {
            if e.name == "table:named-range" || e.name == "table:named-expression" {
                named.extend(e.attr("table:name"));
            }
        });
        let pivots = pivot_targets(&doc.root);
        Ok(Self {
            package,
            doc,
            named,
            pivots,
            recalculate: false,
            notes: Vec::new(),
        })
    }

    fn change(&mut self, change: &Change) -> Result<(), OdsError> {
        match change {
            Change::SetCell { sheet, cell, value } => {
                let at = CellRef::parse(cell).ok_or(BadRange)?;
                let index = self.editable(sheet)?;
                self.set(index, at, value)
            }
            Change::AddColumn {
                sheet,
                header_row,
                header,
                values,
            } => {
                let index = self.editable(sheet)?;
                self.add_column(index, *header_row, header, values)
            }
            Change::AddSheet { name } => self.add_sheet(name),
            Change::RenameSheet { sheet, name } => self.rename_sheet(sheet, name),
            Change::DeleteSheet { sheet } => self.delete_sheet(sheet),
        }
    }

    fn sheet_names(&self) -> Vec<String> {
        tables(&self.doc.root).map(sheet_name).collect()
    }

    /// The position of a sheet among the children of the spreadsheet.
    fn sheet_index(&self, name: &str) -> Result<usize, OdsError> {
        spreadsheet(&self.doc.root)
            .ok_or(Corrupt)?
            .children
            .iter()
            .position(|n| matches!(n, Node::Element(e) if e.name == TABLE && sheet_name(e) == name))
            .ok_or(NoSheet)
    }

    fn table(&self, index: usize) -> Result<&Element, OdsError> {
        match spreadsheet(&self.doc.root).and_then(|s| s.children.get(index)) {
            Some(Node::Element(e)) => Ok(e),
            _ => Err(Corrupt),
        }
    }

    fn table_mut(&mut self, index: usize) -> Result<&mut Element, OdsError> {
        match spreadsheet_mut(&mut self.doc.root)?.children.get_mut(index) {
            Some(Node::Element(e)) => Ok(e),
            _ => Err(Corrupt),
        }
    }

    /// A sheet whose cells may be changed.
    fn editable(&mut self, name: &str) -> Result<usize, OdsError> {
        let index = self.sheet_index(name)?;
        let table = self.table(index)?;
        if attr_is(table, "table:protected", "true") {
            return Err(Refused(
                "Bu sayfa korumalı. LibreOffice'te korumayı kaldırdıktan sonra tekrar dene.",
            ));
        }
        if table.child("table:table-source").is_some() {
            return Err(Refused(
                "Bu sayfa başka bir dosyaya bağlı; yazdıklarım bağlantı yenilenince kaybolur.",
            ));
        }
        Ok(index)
    }

    fn in_pivot(&self, sheet: &str, at: CellRef) -> bool {
        self.pivots.iter().any(|target| {
            if renamed("table:target-range-address", target, sheet, "\u{1}").is_none() {
                return false;
            }
            let mut cells = target
                .split(':')
                .filter_map(|part| CellRef::parse(part.rsplit_once('.')?.1));
            cells.next().is_some_and(|first| {
                let last = cells.next().unwrap_or(first);
                (first.row..=last.row).contains(&at.row) && (first.col..=last.col).contains(&at.col)
            })
        })
    }

    fn set(&mut self, index: usize, at: CellRef, value: &CellValue) -> Result<(), OdsError> {
        let formula = match value {
            CellValue::Formula(text) => {
                Some(formula::to_open(text, &self.sheet_names(), &self.named)?)
            }
            _ => None,
        };
        let sheet = sheet_name(self.table(index)?);
        if self.in_pivot(&sheet, at) {
            return Err(Refused(
                "Hedef hücre bir özet tablonun içinde. Özet tabloyu LibreOffice'te değiştir.",
            ));
        }
        let table = self.table(index)?;
        let existing = grid::cell(&grid::rows(table), at.row, at.col);
        if *value == CellValue::Empty && existing.is_none_or(|c| !has_content(c)) {
            return Ok(());
        }
        if *value != CellValue::Empty && existing.is_some_and(|c| c.name == COVERED) {
            return Err(Refused(
                "Hedef hücre birleştirilmiş bir alanın içinde, yazılan görünmez. Alanın sol üst \
                 hücresine yaz.",
            ));
        }

        let mut attrs: Vec<(&str, String)> = Vec::new();
        let mut text = None;
        match value {
            CellValue::Empty | CellValue::Formula(_) => {}
            CellValue::Number(n) => {
                if !n.is_finite() {
                    return Err(Refused("Sayı geçersiz."));
                }
                attrs.push(("office:value-type", "float".to_owned()));
                attrs.push(("office:value", n.to_string()));
                text = Some(n.to_string().replace('.', ","));
            }
            CellValue::Text(t) => {
                attrs.push(("office:value-type", "string".to_owned()));
                text = Some(check_text(t)?);
            }
            CellValue::Bool(flag) => {
                attrs.push(("office:value-type", "boolean".to_owned()));
                attrs.push(("office:boolean-value", flag.to_string()));
                text = Some(if *flag { "DOĞRU" } else { "YANLIŞ" }.to_owned());
            }
            &CellValue::Date { year, month, day } => {
                if !(1..=9999).contains(&year)
                    || !(1..=12).contains(&month)
                    || !(1..=days_in(year, month)).contains(&day)
                {
                    return Err(Refused("Tarih geçersiz. Gerçek bir gün yaz."));
                }
                attrs.push(("office:value-type", "date".to_owned()));
                attrs.push((
                    "office:date-value",
                    format!("{year:04}-{month:02}-{day:02}"),
                ));
                text = Some(format!("{day:02}.{month:02}.{year:04}"));
            }
        }
        let date_style = match value {
            CellValue::Date { .. } => self.date_style(index, at)?,
            _ => None,
        };

        let cell = grid::cell_mut(self.table_mut(index)?, at.row, at.col)?;
        clear(cell);
        cell.unset("table:formula");
        if let Some(formula) = formula {
            cell.set("table:formula", format!("of:={formula}"));
        }
        if let Some(style) = date_style {
            cell.set("table:style-name", style);
        }
        for (key, value) in attrs {
            cell.set(key, value);
        }
        if let Some(text) = text {
            set_paragraphs(cell, paragraphs(&text));
        }
        self.recalculate = true;
        Ok(())
    }

    fn declare(&mut self, prefix: &str, urn: &str) {
        let key = format!("xmlns:{prefix}");
        if self.doc.root.attr(&key).is_none() {
            self.doc.root.set(&key, urn);
        }
    }

    fn automatic_styles(&mut self) -> Result<&mut Element, OdsError> {
        let root = &mut self.doc.root;
        if root.child("office:automatic-styles").is_none() {
            let at = root
                .children
                .iter()
                .position(|n| matches!(n, Node::Element(e) if e.name == "office:body"))
                .ok_or(Corrupt)?;
            root.children
                .insert(at, Node::Element(Element::new("office:automatic-styles")));
        }
        root.child_mut("office:automatic-styles").ok_or(Corrupt)
    }

    fn style(&self, name: &str) -> Option<&Element> {
        self.doc
            .root
            .child("office:automatic-styles")?
            .elements()
            .find(|e| attr_is(e, "style:name", name))
    }

    /// Adds a copy of the cell style `base` with another data format, or
    /// reuses the one added before.
    fn derived_style(
        &mut self,
        base: Option<&str>,
        data_style: Option<&str>,
    ) -> Result<String, OdsError> {
        self.declare("style", &format!("{SPREADSHEET_NS}style:1.0"));
        let suffix = if data_style.is_some() {
            "date"
        } else {
            "plain"
        };
        let name = format!("evren-{suffix}-{}", base.unwrap_or("default"));
        if self.style(&name).is_some() {
            return Ok(name);
        }
        let mut style = match base.and_then(|b| self.style(b)) {
            Some(style) => style.clone(),
            None => {
                let mut style = Element::new("style:style");
                style.set("style:family", "table-cell");
                style.set("style:parent-style-name", base.unwrap_or("Default"));
                style
            }
        };
        style.set("style:name", &name);
        // Conditional formats would apply the old data style again.
        style
            .children
            .retain(|n| !matches!(n, Node::Element(e) if e.name == "style:map"));
        match data_style {
            Some(data) => style.set("style:data-style-name", data),
            None => style.unset("style:data-style-name"),
        }
        self.automatic_styles()?.push(style);
        Ok(name)
    }

    /// The style a date needs so that it is shown as a date, if the cell does
    /// not have one already.
    fn date_style(&mut self, index: usize, at: CellRef) -> Result<Option<String>, OdsError> {
        let base = effective_style(self.table(index)?, at.row, at.col);
        let data = base
            .as_deref()
            .and_then(|b| self.style(b))
            .and_then(|s| s.attr("style:data-style-name"));
        let is_date = data
            .and_then(|d| self.style(&d))
            .is_some_and(|s| s.name == "number:date-style");
        if is_date {
            return Ok(None);
        }
        if self.style(DATE_STYLE).is_none() {
            self.declare("number", &format!("{SPREADSHEET_NS}datastyle:1.0"));
            self.declare("style", &format!("{SPREADSHEET_NS}style:1.0"));
            let mut format = Element::new("number:date-style");
            format.set("style:name", DATE_STYLE);
            for (part, separator) in [
                ("number:day", "."),
                ("number:month", "."),
                ("number:year", ""),
            ] {
                let mut e = Element::new(part);
                e.set("number:style", "long");
                format.push(e);
                if !separator.is_empty() {
                    let mut text = Element::new("number:text");
                    text.push_text(separator);
                    format.push(text);
                }
            }
            self.automatic_styles()?.push(format);
        }
        self.derived_style(base.as_deref(), Some(DATE_STYLE))
            .map(Some)
    }

    fn add_column(
        &mut self,
        index: usize,
        header_row: u32,
        header: &str,
        values: &[CellValue],
    ) -> Result<(), OdsError> {
        let rows = u32::try_from(values.len()).unwrap_or(u32::MAX);
        if header_row == 0 || header_row.saturating_add(rows) > MAX_ROW {
            return Err(BadRange);
        }
        if header.trim().is_empty() {
            return Err(Refused("Yeni sütun için bir başlık yaz."));
        }
        let table = self.table(index)?;
        let (mut last, mut header_filled, mut any) = (0, false, false);
        for row in grid::rows(table) {
            for cell in grid::cells(row.element) {
                if !has_content(cell.element) {
                    continue;
                }
                any = true;
                header_filled |= (row.start..=row.end()).contains(&header_row);
                // A title merged above the header does not count.
                let bottom = row
                    .end()
                    .saturating_add(number(cell.element, "table:number-rows-spanned") - 1);
                if bottom >= header_row {
                    let span = number(cell.element, "table:number-columns-spanned");
                    last = last.max(cell.end().saturating_add(span.saturating_sub(1)));
                }
            }
        }
        if any && !header_filled {
            return Err(Refused(
                "Başlık satırı boş görünüyor. Sayfayı okuyup sütun başlıklarının olduğu satırı ver.",
            ));
        }
        let sheet = sheet_name(table);
        while last < MAX_COL
            && (header_row..=header_row + rows)
                .any(|row| self.in_pivot(&sheet, CellRef { row, col: last + 1 }))
        {
            last += 1;
        }
        let col = last + 1;
        if col > MAX_COL {
            return Err(Refused("Sayfada yeni sütun için yer kalmamış."));
        }
        let neighbor = col.saturating_sub(1).max(1);

        let header_style = effective_style(self.table(index)?, header_row, neighbor);
        let cells = std::iter::once(CellValue::Text(header.to_owned())).chain(values.to_vec());
        for (offset, value) in (0..).zip(cells) {
            let at = CellRef {
                row: header_row + offset,
                col,
            };
            // Borders and fill follow the row; the number format must not.
            let style = if offset == 0 {
                header_style.clone()
            } else {
                match effective_style(self.table(index)?, at.row, neighbor) {
                    Some(base)
                        if self
                            .style(&base)
                            .is_some_and(|s| s.attr("style:data-style-name").is_some()) =>
                    {
                        Some(self.derived_style(Some(&base), None)?)
                    }
                    other => other,
                }
            };
            if let Some(style) = style {
                grid::cell_mut(self.table_mut(index)?, at.row, at.col)?
                    .set("table:style-name", style);
            }
            self.set(index, at, &value)?;
        }
        self.notes.push(format!(
            "Yeni sütun {} olarak eklendi; başlık {header_row}. satırda.",
            column_name(col)
        ));
        Ok(())
    }

    fn structure_is_open(&self) -> Result<(), OdsError> {
        let sheets = spreadsheet(&self.doc.root).ok_or(Corrupt)?;
        if attr_is(sheets, "table:structure-protected", "true") {
            return Err(Refused(
                "Çalışma kitabının yapısı korumalı. LibreOffice'te korumayı kaldırıp tekrar dene.",
            ));
        }
        Ok(())
    }

    fn name_is_free(&self, name: &str, except: Option<&str>) -> Result<(), OdsError> {
        let wanted = name.to_lowercase();
        if self
            .sheet_names()
            .iter()
            .any(|s| Some(s.as_str()) != except && s.to_lowercase() == wanted)
        {
            return Err(Refused("O adda bir sayfa zaten var."));
        }
        Ok(())
    }

    fn add_sheet(&mut self, name: &str) -> Result<(), OdsError> {
        self.structure_is_open()?;
        check_name(name)?;
        self.name_is_free(name, None)?;
        if self.sheet_names().len() >= MAX_SHEETS {
            return Err(Refused("Daha fazla sayfa eklenemiyor."));
        }
        let mut table = Element::new(TABLE);
        table.set("table:name", name);
        table.push(Element::new("table:table-column"));
        let mut row = Element::new(ROW);
        row.push(Element::new(CELL));
        table.push(row);
        let sheets = spreadsheet_mut(&mut self.doc.root)?;
        let at = sheets
            .children
            .iter()
            .rposition(|n| matches!(n, Node::Element(e) if e.name == TABLE))
            .map_or(sheets.children.len(), |at| at + 1);
        sheets.children.insert(at, Node::Element(table));
        self.notes.push("Yeni sayfa eklendi.".to_owned());
        Ok(())
    }

    /// The XML parts of embedded objects such as charts.
    fn object_parts(&self) -> Vec<String> {
        self.package
            .names()
            .into_iter()
            .filter(|n| n.ends_with("/content.xml"))
            .collect()
    }

    fn rename_sheet(&mut self, sheet: &str, name: &str) -> Result<(), OdsError> {
        self.structure_is_open()?;
        self.sheet_index(sheet)?;
        check_name(name)?;
        self.name_is_free(name, Some(sheet))?;
        if sheet == name {
            return Ok(());
        }
        if builds_references(&self.doc.root) {
            return Err(Refused(
                "Dosyada INDIRECT ile metinden başvuru kuran formül var; sayfa adı değişince \
                 bozulabilir. Bu işlemi LibreOffice'te yap.",
            ));
        }
        let index = self.sheet_index(sheet)?;
        rename_references(&mut self.doc.root, sheet, name);
        self.pivots = pivot_targets(&self.doc.root);
        self.table_mut(index)?.set("table:name", name);
        for part in self.object_parts() {
            let mut doc = self.package.xml(&part)?;
            if rename_references(&mut doc.root, sheet, name) {
                self.package.replace(&part, &doc);
            }
        }
        self.recalculate = true;
        self.notes
            .push("Sayfa adı değişti; ona başvuran formüller güncellendi.".to_owned());
        Ok(())
    }

    fn delete_sheet(&mut self, sheet: &str) -> Result<(), OdsError> {
        self.structure_is_open()?;
        let index = self.sheet_index(sheet)?;
        if tables(&self.doc.root).count() < 2 {
            return Err(Refused("Son sayfa silinemez."));
        }
        if builds_references(&self.doc.root) {
            return Err(Refused(
                "Dosyada INDIRECT ile metinden başvuru kuran formül var; sayfa silinince \
                 bozulabilir. Bu işlemi LibreOffice'te yap.",
            ));
        }
        let Node::Element(removed) = spreadsheet_mut(&mut self.doc.root)?.children.remove(index)
        else {
            return Err(Corrupt);
        };
        // A filter range of the sheet goes away with it.
        if let Some(ranges) =
            spreadsheet_mut(&mut self.doc.root)?.child_mut("table:database-ranges")
        {
            ranges
                .children
                .retain(|n| !matches!(n, Node::Element(e) if refers_to(e, sheet)));
        }

        let hrefs = |element: &Element| {
            let mut out = BTreeSet::new();
            walk(element, &mut |e| {
                if let Some(href) = e.attr("xlink:href") {
                    let path = href.trim_start_matches("./").trim_end_matches('/');
                    if !path.is_empty() && !path.starts_with('#') {
                        out.insert(path.to_owned());
                    }
                }
            });
            out
        };
        let mut kept = hrefs(&self.doc.root);
        if self.package.names().iter().any(|n| n == "styles.xml") {
            kept.extend(hrefs(&self.package.xml("styles.xml")?.root));
        }
        let gone: Vec<String> = hrefs(&removed)
            .into_iter()
            .filter(|path| !kept.contains(path))
            .collect();
        let doomed = |name: &str| {
            gone.iter().any(|path| {
                let inside = |n: &str| {
                    n == path
                        || n.strip_prefix(path.as_str())
                            .is_some_and(|r| r.starts_with('/'))
                };
                inside(name) || name.strip_prefix("ObjectReplacements/").is_some_and(inside)
            })
        };

        let used = "Başka sayfalardaki formül, grafik veya adlar bu sayfayı kullanıyor. \
                    Önce onları kaldır.";
        if refers_to(&self.doc.root, sheet) {
            return Err(Refused(used));
        }
        for part in self.object_parts() {
            if !doomed(&part) && refers_to(&self.package.xml(&part)?.root, sheet) {
                return Err(Refused(used));
            }
        }

        let removed_parts: Vec<String> = self
            .package
            .names()
            .into_iter()
            .filter(|n| doomed(n))
            .collect();
        if !removed_parts.is_empty() {
            let manifest = "META-INF/manifest.xml";
            let mut doc = self.package.xml(manifest)?;
            doc.root.children.retain(|n| {
                !matches!(n, Node::Element(e)
                    if e.attr("manifest:full-path").is_some_and(|p| doomed(p.trim_end_matches('/'))))
            });
            self.package.replace(manifest, &doc);
            for name in &removed_parts {
                self.package.remove(name);
            }
        }
        self.recalculate = true;
        self.notes
            .push("Sayfa, üzerindeki grafik, resim ve açıklamalarla birlikte silindi.".to_owned());
        Ok(())
    }

    /// Drops every stored formula result, so that none is shown as current.
    /// LibreOffice calculates cells without one when it opens the file.
    fn forget_results(&mut self) -> Result<(), OdsError> {
        fn visit(element: &mut Element, count: &mut usize, external: &mut bool) {
            if let Some(formula) = element.attr("table:formula")
                && (element.name == CELL || element.name == COVERED)
            {
                *external |= formula.contains("'#");
                let stored = element.attr("office:value-type").is_some()
                    || element.child("text:p").is_some();
                if stored {
                    clear(element);
                    *count += 1;
                }
            }
            for child in element.elements_mut() {
                visit(child, count, external);
            }
        }
        let (mut count, mut external) = (0, false);
        visit(&mut self.doc.root, &mut count, &mut external);
        if external {
            return Err(Refused(
                "Dosyada başka bir dosyadan veri alan formüller var; değiştirirsem saklı \
                 sonuçları kaybolabilir. Bu dosyayı LibreOffice'te değiştir.",
            ));
        }
        if count > 0 {
            self.notes.push(
                "Formül sonuçları dosya LibreOffice'te açıldığında yeniden hesaplanacak."
                    .to_owned(),
            );
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Written, OdsError> {
        if self.recalculate {
            self.forget_results()?;
            if !self.pivots.is_empty() {
                self.notes
                    .push("Özet tabloları LibreOffice'te yenilemen gerekir.".to_owned());
            }
        }
        // LibreOffice reads `of:=` formulas only under this exact namespace.
        self.doc
            .root
            .set("xmlns:of", format!("{SPREADSHEET_NS}of:1.2"));
        self.package.replace_content(&self.doc);
        self.notes.dedup();
        if self.notes.is_empty() {
            self.notes.push("Değişiklikler yapıldı.".to_owned());
        }
        Ok(Written {
            bytes: self.package.save()?,
            summary: self.notes.join("\n"),
        })
    }
}
