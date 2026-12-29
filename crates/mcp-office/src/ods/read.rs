//! Reading sheets and cell ranges.
//!
//! Only stored runs are walked, so padding up to the full grid costs nothing,
//! and a repeated cell is expanded no further than the output limit.

use std::collections::BTreeSet;

use super::{
    CellRef, OdsError, Range, bounded, column_name, formula,
    grid::{self, Run},
    package::{Package, spreadsheet},
    xml::{Element, Node, unescaped},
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

pub(super) fn tables(root: &Element) -> impl Iterator<Item = &Element> {
    spreadsheet(root)
        .into_iter()
        .flat_map(Element::elements)
        .filter(|e| e.name == "table:table")
}

pub(super) fn sheet_name(table: &Element) -> String {
    table.attr("table:name").unwrap_or_default()
}

fn hidden(root: &Element, table: &Element) -> bool {
    let Some(style) = table.attr("table:style-name") else {
        return false;
    };
    root.child("office:automatic-styles")
        .into_iter()
        .flat_map(Element::elements)
        .filter(|s| s.attr("style:name").as_ref() == Some(&style))
        .filter_map(|s| s.child("style:table-properties"))
        .any(|p| p.attr("table:display").as_deref() == Some("false"))
}

/// The sheets of a workbook with the area each one uses.
pub fn list_sheets(bytes: &[u8]) -> Result<String, OdsError> {
    bounded(bytes, |bytes, info| {
        let doc = Package::open(bytes)?.content()?;
        let count = tables(&doc.root).count();
        let mut out = format!("Sayfa sayısı: {count}\n");
        for (index, table) in tables(&doc.root).take(MAX_LISTED).enumerate() {
            let hidden = if hidden(&doc.root, table) {
                " (gizli)"
            } else {
                ""
            };
            let area = used_range(table).map_or_else(|| "boş".to_owned(), Range::name);
            out.push_str(&format!(
                "{}. {}{hidden}: {area}\n",
                index + 1,
                clean(&sheet_name(table))
            ));
        }
        if count > MAX_LISTED {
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
pub fn read_range(bytes: &[u8], request: &ReadRequest) -> Result<String, OdsError> {
    let range = match &request.range {
        Some(text) => Some(Range::parse(text).ok_or(OdsError::BadRange)?),
        None => None,
    };
    let request = request.clone();
    bounded(bytes, move |bytes, _| {
        let doc = Package::open(bytes)?.content()?;
        let table = match &request.sheet {
            Some(name) => tables(&doc.root).find(|t| &sheet_name(t) == name),
            None => tables(&doc.root).next(),
        };
        let table = table.ok_or(OdsError::NoSheet)?;
        Ok(render(table, range, request.formulas))
    })
}

pub(super) fn has_content(cell: &Element) -> bool {
    cell.attr("office:value-type").is_some()
        || cell.attr("table:formula").is_some()
        || cell.child("text:p").is_some()
}

/// The rectangle holding every cell with a value or formula.
pub(super) fn used_range(table: &Element) -> Option<Range> {
    let mut used: Option<Range> = None;
    for row in grid::rows(table) {
        for cell in grid::cells(row.element) {
            if !has_content(cell.element) {
                continue;
            }
            let (start, end) = (
                CellRef {
                    row: row.start,
                    col: cell.start,
                },
                CellRef {
                    row: row.end(),
                    col: cell.end(),
                },
            );
            used = Some(used.map_or(Range { start, end }, |r| Range {
                start: CellRef {
                    row: r.start.row.min(start.row),
                    col: r.start.col.min(start.col),
                },
                end: CellRef {
                    row: r.end.row.max(end.row),
                    col: r.end.col.max(end.col),
                },
            }));
        }
    }
    used
}

/// The text the file shows for a cell, comments excluded.
fn shown_text(cell: &Element) -> Option<String> {
    fn walk(element: &Element, out: &mut String) {
        for node in &element.children {
            if out.len() > 4 * MAX_CELL_CHARS {
                return;
            }
            match node {
                Node::Text(raw) => out.push_str(&unescaped(raw)),
                Node::Data(data) => out.push_str(data),
                Node::Element(e) => match e.name.as_str() {
                    "text:s" => {
                        let count = e.attr("text:c").and_then(|c| c.parse().ok());
                        out.extend(std::iter::repeat_n(' ', count.unwrap_or(1).min(100)));
                    }
                    "text:tab" => out.push('\t'),
                    "text:line-break" => out.push('\n'),
                    "office:annotation" | "text:note" => {}
                    _ => walk(e, out),
                },
                Node::Other(_) => {}
            }
        }
    }
    let mut out = None::<String>;
    for paragraph in cell.elements().filter(|e| e.name == "text:p") {
        let out = match &mut out {
            Some(out) => {
                out.push('\n');
                out
            }
            None => out.insert(String::new()),
        };
        walk(paragraph, out);
    }
    out
}

/// A value without stored text, written the Turkish way.
fn plain_value(cell: &Element) -> Option<String> {
    let kind = cell.attr("office:value-type")?;
    match kind.as_str() {
        "string" => cell.attr("office:string-value"),
        "boolean" => cell
            .attr("office:boolean-value")
            .map(|v| if v == "true" { "DOĞRU" } else { "YANLIŞ" }.to_owned()),
        "date" => cell.attr("office:date-value"),
        "time" => cell.attr("office:time-value"),
        _ => cell.attr("office:value").map(|v| v.replace('.', ",")),
    }
}

/// A number so long that it may identify someone, when its formatted text no
/// longer holds it as written: grouped or turned into a percentage it would not
/// be recognised and hidden.
fn lost_number(cell: &Element, shown: &str) -> Option<String> {
    let number: f64 = cell.attr("office:value")?.trim().parse().ok()?;
    let plain = number.to_string().replace('.', ",");
    // Inside a longer run of digits it does not count.
    let whole = shown.match_indices(&plain).any(|(at, _)| {
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        !digit(shown[..at].chars().next_back()) && !digit(shown[at + plain.len()..].chars().next())
    });
    (number.abs() >= 1e9 && !whole).then_some(plain)
}

/// The text to show, or `None` for a cell that only carries a style.
fn show(cell: &Element, formulas: bool) -> Option<String> {
    let value = shown_text(cell)
        .map(|shown| lost_number(cell, &shown).unwrap_or(shown))
        .or_else(|| plain_value(cell));
    let formula = cell.attr("table:formula").map(|f| formula::to_english(&f));
    match (value, formula) {
        (Some(value), Some(formula)) if formulas => {
            Some(format!("{} {{={}}}", clean(&value), clean(&formula)))
        }
        (Some(value), _) => Some(clean(&value)),
        (None, Some(formula)) => Some(format!("={} (hesaplanmadı)", clean(&formula))),
        (None, None) => None,
    }
}

/// One line of text: no separators, and not too long.
pub(super) fn clean(text: &str) -> String {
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

fn render(table: &Element, range: Option<Range>, formulas: bool) -> String {
    let used = used_range(table);
    let mut out = format!(
        "Sayfa: {}\nKullanılan alan: {}\n",
        clean(&sheet_name(table)),
        used.map_or_else(|| "boş".to_owned(), Range::name)
    );
    if let Some(range) = range {
        out.push_str(&format!("İstenen aralık: {}\n", range.name()));
    }
    let window = range.or(used);
    let inside = |run: &Run, from: u32, to: u32| (run.start.max(from), run.end().min(to));

    // Row runs with their filled cell runs, clipped to the window.
    let mut rows = Vec::new();
    let mut columns = BTreeSet::new();
    let mut more_columns = BTreeSet::new();
    let (mut last_row, mut last_col) = (1, 1);
    if let Some(window) = window {
        for row in grid::rows(table) {
            let (top, bottom) = inside(&row, window.start.row, window.end.row);
            if top > bottom {
                continue;
            }
            let cells: Vec<_> = grid::cells(row.element)
                .into_iter()
                .filter(|c| has_content(c.element))
                .filter_map(|c| {
                    let (left, right) = inside(&c, window.start.col, window.end.col);
                    (left <= right).then_some((left, right, c.element))
                })
                .collect();
            if cells.is_empty() {
                continue;
            }
            last_row = bottom;
            for &(left, right, _) in &cells {
                last_col = last_col.max(right);
                // One past the limit is enough to know that there are more.
                columns.extend((left..=right).take(MAX_COLUMNS + 1));
                while columns.len() > MAX_COLUMNS {
                    columns.pop_last().inspect(|&c| {
                        more_columns.insert(c);
                    });
                }
                if right - left >= MAX_COLUMNS as u32 {
                    more_columns.insert(left + MAX_COLUMNS as u32);
                }
            }
            rows.push((top, bottom, cells));
        }
    }
    if rows.is_empty() {
        out.push_str("Bu alanda dolu hücre yok.\n");
        return out;
    }

    let columns: Vec<u32> = columns.into_iter().collect();
    out.push_str("Değerler dosyada göründüğü gibidir. Formüller İngilizce adlarla yazılır.\n");
    out.push_str("Satır");
    for &col in &columns {
        out.push('\t');
        out.push_str(&column_name(col));
    }
    out.push('\n');

    let mut cells_shown = 0;
    let mut stopped_at = None;
    'rows: for (top, bottom, cells) in &rows {
        let mut line = String::new();
        let mut filled = 0;
        for &col in &columns {
            line.push('\t');
            let cell = cells.iter().find(|(l, r, _)| (*l..=*r).contains(&col));
            if let Some(text) = cell.and_then(|(_, _, c)| show(c, formulas)) {
                line.push_str(&text);
                filled += 1;
            }
        }
        if filled == 0 {
            continue;
        }
        for row in *top..=*bottom {
            let number = row.to_string();
            if cells_shown + filled > MAX_CELLS || out.len() + number.len() + line.len() > MAX_CHARS
            {
                stopped_at = Some(row);
                break 'rows;
            }
            cells_shown += filled;
            out.push_str(&number);
            out.push_str(&line);
            out.push('\n');
        }
    }

    let first_col = columns[0];
    if let Some(row) = stopped_at {
        let rest = Range {
            start: CellRef {
                row,
                col: first_col,
            },
            end: CellRef {
                row: last_row,
                col: last_col,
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
                row: rows[0].0,
                col,
            },
            end: CellRef {
                row: last_row,
                col: last_col,
            },
        };
        out.push_str(&format!(
            "Gösterilmeyen sütunlar var. Görmek için aralık olarak {} iste.\n",
            rest.name()
        ));
    }
    out
}
