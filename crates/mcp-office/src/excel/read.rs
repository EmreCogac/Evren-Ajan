//! Reading sheets and cell ranges.
//!
//! Only cells that exist in the file are visited, so a range or a stray cell
//! far away costs nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{
    CellRef, ExcelError, Range,
    book::{Book, cells, rich_text},
    bounded, column_name,
    format::{Shape, Shapes, display},
    formula,
    xml::Element,
};

const MAX_CELLS: usize = 2000;
const MAX_COLUMNS: usize = 40;
const MAX_CHARS: usize = 40_000;
const MAX_CELL_CHARS: usize = 300;
const MAX_LISTED: usize = 200;

/// What to read. Without a sheet the first one is read; without a range, all
/// of it up to the output limit.
#[derive(Debug, Clone, Default)]
pub struct ReadRequest {
    pub sheet: Option<String>,
    pub range: Option<String>,
    /// Also show the formula behind each calculated cell.
    pub formulas: bool,
}

/// The sheets of a workbook with the area each one uses.
pub fn list_sheets(bytes: &[u8]) -> Result<String, ExcelError> {
    bounded(bytes, |bytes, info| {
        let mut book = Book::open(bytes)?;
        let mut out = format!("Sayfa sayısı: {}\n", book.sheets.len());
        for index in 0..book.sheets.len().min(MAX_LISTED) {
            let sheet = book.sheets[index].clone();
            let hidden = if sheet.hidden { " (gizli)" } else { "" };
            let area = if sheet.is_worksheet {
                let doc = book.package.xml(&sheet.part)?;
                used_range(&doc.root).map_or_else(|| "boş".to_owned(), Range::name)
            } else {
                "grafik sayfası".to_owned()
            };
            out.push_str(&format!(
                "{}. {}{hidden}: {area}\n",
                index + 1,
                clean(&sheet.name)
            ));
        }
        if book.sheets.len() > MAX_LISTED {
            out.push_str("Kalan sayfalar gösterilmedi.\n");
        }
        if info.has_macros {
            out.push_str("Uyarı: dosyada makro var. Okunabilir ama değiştirilemez.\n");
        }
        if info.has_external_links {
            out.push_str("Uyarı: dosya başka dosyalara bağlantı içeriyor; bağlantılar açılmadı.\n");
        }
        Ok(out)
    })
}

/// A cell range as tab separated text, one line per row that has content.
pub fn read_range(bytes: &[u8], request: &ReadRequest) -> Result<String, ExcelError> {
    let range = match &request.range {
        Some(text) => Some(Range::parse(text).ok_or(ExcelError::BadRange)?),
        None => None,
    };
    let request = request.clone();
    bounded(bytes, move |bytes, _| {
        let mut book = Book::open(bytes)?;
        let index = match &request.sheet {
            Some(name) => book.sheet_index(name)?,
            None => 0,
        };
        if book.sheets.is_empty() {
            return Err(ExcelError::Corrupt);
        }
        let part = book.worksheet(index)?.part.clone();
        let name = book.sheets[index].name.clone();
        let shared = book.shared_strings()?;
        let shapes = match book.related_part("styles") {
            Some(part) => Shapes::new(&book.package.xml(&part)?.root),
            None => Shapes::default(),
        };
        let doc = book.package.xml(&part)?;
        let reader = Reader {
            shared,
            shapes,
            date_1904: book.date_1904,
            formulas: request.formulas,
            masters: masters(&doc.root),
        };
        Ok(reader.render(&name, &doc.root, range))
    })
}

fn has_content(cell: &Element) -> bool {
    cell.child("v").is_some() || cell.child("f").is_some() || cell.child("is").is_some()
}

/// The rectangle holding every cell with a value or formula.
pub(super) fn used_range(sheet: &Element) -> Option<Range> {
    cells(sheet)
        .filter(|(_, c)| has_content(c))
        .fold(None, |range: Option<Range>, (at, _)| {
            Some(match range {
                Some(range) => range.include(at),
                None => Range { start: at, end: at },
            })
        })
}

/// Shared formulas by index, with the cell that holds the text.
pub(super) fn masters(sheet: &Element) -> HashMap<u32, (CellRef, String)> {
    cells(sheet)
        .filter_map(|(at, c)| {
            let f = c.child("f")?;
            let text = f.text();
            if f.attr("t").as_deref() != Some("shared") || text.is_empty() {
                return None;
            }
            Some((f.number("si")?, (at, text)))
        })
        .collect()
}

/// The formula of a cell, expanding one that is shared with another cell.
pub(super) fn formula_of(
    at: CellRef,
    cell: &Element,
    masters: &HashMap<u32, (CellRef, String)>,
) -> Option<String> {
    let f = cell.child("f")?;
    let text = f.text();
    if !text.is_empty() || f.attr("t").as_deref() != Some("shared") {
        return (!text.is_empty()).then_some(text);
    }
    let (origin, text) = masters.get(&f.number("si")?)?;
    formula::shift(
        text,
        i64::from(at.row) - i64::from(origin.row),
        i64::from(at.col) - i64::from(origin.col),
    )
}

/// One line of text: no separators, and not too long.
fn clean(text: &str) -> String {
    let mut out = String::new();
    let shown = evren_masking::cut::head_chars(text, MAX_CELL_CHARS);
    for c in shown.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    if shown.len() < text.len() {
        out.push('…');
    }
    out
}

struct Reader {
    shared: Vec<String>,
    shapes: Shapes,
    date_1904: bool,
    formulas: bool,
    masters: HashMap<u32, (CellRef, String)>,
}

impl Reader {
    fn value(&self, cell: &Element) -> Option<String> {
        let kind = cell.attr("t");
        if kind.as_deref() == Some("inlineStr") {
            return cell.child("is").map(rich_text);
        }
        let raw = cell.child("v")?.text();
        // Some writers leave an empty `v` behind a formula they did not run.
        if raw.is_empty() && kind.as_deref() != Some("str") {
            return None;
        }
        Some(match kind.as_deref() {
            Some("s") => raw
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|i| self.shared.get(i).cloned())
                .unwrap_or_else(|| "(okunamadı)".to_owned()),
            Some("b") => if raw.trim() == "1" {
                "DOĞRU"
            } else {
                "YANLIŞ"
            }
            .to_owned(),
            Some("str" | "e" | "d") => raw,
            _ => match raw.trim().parse::<f64>() {
                Ok(number) => {
                    let shape: Shape = self.shapes.get(cell.number("s").unwrap_or(0));
                    display(number, shape, self.date_1904)
                }
                Err(_) => raw,
            },
        })
    }

    /// The text to show, or `None` for a cell that only carries a style.
    fn show(&self, at: CellRef, cell: &Element) -> Option<String> {
        let value = self.value(cell);
        let formula = formula_of(at, cell, &self.masters).map(|f| f.replace("_xlfn.", ""));
        match (value, formula) {
            (Some(value), Some(formula)) if self.formulas => {
                Some(format!("{} {{={}}}", clean(&value), clean(&formula)))
            }
            (Some(value), _) => Some(clean(&value)),
            (None, Some(formula)) => Some(format!("={} (hesaplanmadı)", clean(&formula))),
            (None, None) => cell.child("f").map(|_| "(hesaplanmadı)".to_owned()),
        }
    }

    fn render(&self, name: &str, sheet: &Element, range: Option<Range>) -> String {
        let mut rows: BTreeMap<u32, BTreeMap<u32, &Element>> = BTreeMap::new();
        for (at, cell) in cells(sheet) {
            if has_content(cell) && range.is_none_or(|r| r.contains(at)) {
                rows.entry(at.row).or_default().insert(at.col, cell);
            }
        }
        let used = used_range(sheet).map_or_else(|| "boş".to_owned(), Range::name);
        let mut out = format!("Sayfa: {}\nKullanılan alan: {used}\n", clean(name));
        if let Some(range) = range {
            out.push_str(&format!("İstenen aralık: {}\n", range.name()));
        }
        if rows.is_empty() {
            out.push_str("Bu alanda dolu hücre yok.\n");
            return out;
        }

        let columns: BTreeSet<u32> = rows.values().flat_map(|r| r.keys().copied()).collect();
        let columns: Vec<u32> = columns.into_iter().collect();
        let (shown_columns, more_columns) = columns.split_at(columns.len().min(MAX_COLUMNS));
        out.push_str("Sayılarda ondalık ayırıcı virgüldür. Formüller İngilizce adlarla yazılır.\n");
        out.push_str("Satır");
        for &col in shown_columns {
            out.push('\t');
            out.push_str(&column_name(col));
        }
        out.push('\n');

        let mut cells_shown = 0;
        let mut stopped_at = None;
        for (&row, content) in &rows {
            let mut line = row.to_string();
            let mut filled = 0;
            for &col in shown_columns {
                line.push('\t');
                let at = CellRef { row, col };
                if let Some(text) = content.get(&col).and_then(|c| self.show(at, c)) {
                    line.push_str(&text);
                    filled += 1;
                }
            }
            if cells_shown + filled > MAX_CELLS || out.len() + line.len() > MAX_CHARS {
                stopped_at = Some(row);
                break;
            }
            cells_shown += filled;
            if filled > 0 {
                out.push_str(&line);
                out.push('\n');
            }
        }

        let first = columns[0];
        let last = columns[columns.len() - 1];
        let last_row = rows.keys().next_back().copied().unwrap_or(1);
        if let Some(row) = stopped_at {
            let rest = Range {
                start: CellRef { row, col: first },
                end: CellRef {
                    row: last_row,
                    col: last,
                },
            };
            out.push_str(&format!(
                "Çıktı kısaltıldı. Devamı için aralık olarak {} iste.\n",
                rest.name()
            ));
        }
        if let Some(&col) = more_columns.first() {
            let rest = Range {
                start: CellRef {
                    row: rows.keys().next().copied().unwrap_or(1),
                    col,
                },
                end: CellRef {
                    row: last_row,
                    col: last,
                },
            };
            out.push_str(&format!(
                "{} sütun daha var. Görmek için aralık olarak {} iste.\n",
                more_columns.len(),
                rest.name()
            ));
        }
        out
    }
}
