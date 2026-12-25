//! One worksheet opened for changes, with its cells addressable by position.

use std::collections::BTreeMap;

use super::{
    CellRef, ExcelError, MAX_COL, MAX_ROW, Range,
    book::{Package, relationships},
    formula,
    xml::{Document, Element, Node},
};

/// Worksheet children that may come before `cols`.
const BEFORE_COLS: &[&str] = &["sheetPr", "dimension", "sheetViews", "sheetFormatPr"];

pub(super) struct Row {
    /// The `row` element without its cells.
    element: Element,
    pub cells: BTreeMap<u32, Element>,
}

pub(super) struct Table {
    pub range: Range,
    pub header_rows: u32,
}

pub(super) struct SheetDoc {
    pub part: String,
    pub doc: Document,
    pub rows: BTreeMap<u32, Row>,
    pub changed: bool,
    pub merges: Vec<Range>,
    pub tables: Vec<Table>,
    /// Areas filled by a pivot table, which Excel rebuilds itself.
    pub pivots: Vec<Range>,
    /// Areas computed as one array or data table.
    pub arrays: Vec<Range>,
}

fn range_of(element: &Element) -> Option<Range> {
    Range::parse(&element.attr("ref")?)
}

impl SheetDoc {
    pub fn open(package: &mut Package, part: &str) -> Result<Self, ExcelError> {
        let mut doc = package.xml(part)?;
        let mut rows: BTreeMap<u32, Row> = BTreeMap::new();
        let mut arrays = Vec::new();
        if let Some(data) = doc.root.child_mut("sheetData") {
            let mut row_number = 0;
            for node in std::mem::take(&mut data.children) {
                let Node::Element(mut element) = node else {
                    continue;
                };
                if !element.is("row") {
                    return Err(ExcelError::Corrupt);
                }
                row_number = element.number("r").unwrap_or(row_number + 1).min(MAX_ROW);
                element.set("r", row_number.to_string());
                let children = std::mem::take(&mut element.children);
                let row = rows.entry(row_number).or_insert_with(|| Row {
                    element: element.clone(),
                    cells: BTreeMap::new(),
                });
                let mut col = 0;
                for child in children {
                    match child {
                        Node::Element(mut cell) if cell.is("c") => {
                            col = cell
                                .attr("r")
                                .and_then(|name| CellRef::parse(&name))
                                .map_or(col + 1, |at| at.col)
                                .min(MAX_COL);
                            let at = CellRef {
                                row: row_number,
                                col,
                            };
                            cell.set("r", at.name());
                            if let Some(f) = cell.child("f")
                                && matches!(f.attr("t").as_deref(), Some("array" | "dataTable"))
                            {
                                arrays.extend(range_of(f));
                            }
                            if row.cells.insert(col, cell).is_some() {
                                return Err(ExcelError::Corrupt);
                            }
                        }
                        other => row.element.children.push(other),
                    }
                }
            }
        }
        let merges = doc
            .root
            .child("mergeCells")
            .into_iter()
            .flat_map(Element::elements)
            .filter_map(range_of)
            .collect();
        let mut tables = Vec::new();
        let mut pivots = Vec::new();
        for rel in relationships(package, part)? {
            if rel.external {
                continue;
            }
            match rel.kind.as_str() {
                "table" => {
                    let table = package.xml(&rel.target)?.root;
                    tables.extend(range_of(&table).map(|range| Table {
                        range,
                        header_rows: table.number("headerRowCount").unwrap_or(1),
                    }));
                }
                "pivotTable" => {
                    let pivot = package.xml(&rel.target)?.root;
                    pivots.extend(pivot.child("location").and_then(range_of));
                }
                _ => {}
            }
        }
        Ok(Self {
            part: part.to_owned(),
            doc,
            rows,
            changed: false,
            merges,
            tables,
            pivots,
            arrays,
        })
    }

    pub fn protected(&self) -> bool {
        self.doc
            .root
            .child("sheetProtection")
            .is_some_and(|p| p.flag("sheet"))
    }

    pub fn cell(&self, at: CellRef) -> Option<&Element> {
        self.rows.get(&at.row)?.cells.get(&at.col)
    }

    /// The style of a cell; one that does not exist yet takes the default of
    /// its row or column, as in Excel.
    pub fn style(&self, at: CellRef) -> u32 {
        if let Some(cell) = self.cell(at) {
            return cell.number("s").unwrap_or(0);
        }
        let row = self.rows.get(&at.row).map(|r| &r.element);
        if let Some(row) = row.filter(|r| r.flag("customFormat")) {
            return row.number("s").unwrap_or(0);
        }
        self.doc
            .root
            .child("cols")
            .into_iter()
            .flat_map(Element::elements)
            .find(|e| {
                (e.number("min").unwrap_or(0)..=e.number("max").unwrap_or(0)).contains(&at.col)
            })
            .and_then(|e| e.number("style"))
            .unwrap_or(0)
    }

    /// The cell at `at`, created when missing.
    pub fn cell_mut(&mut self, at: CellRef) -> &mut Element {
        self.changed = true;
        let name = self.doc.root.child_name("c");
        let row_name = self.doc.root.child_name("row");
        let row = self.rows.entry(at.row).or_insert_with(|| {
            let mut element = Element::new(row_name);
            element.set("r", at.row.to_string());
            Row {
                element,
                cells: BTreeMap::new(),
            }
        });
        row.cells.entry(at.col).or_insert_with(|| {
            // Only a hint, and wrong once a cell is added.
            row.element.unset("spans");
            let mut cell = Element::new(name);
            cell.set("r", at.name());
            cell
        })
    }

    /// Writes the text of every formula that borrows it from `origin`, before
    /// `origin` is overwritten.
    pub fn unshare(&mut self, origin: CellRef) {
        let Some((si, text)) = self.cell(origin).and_then(|c| {
            let f = c.child("f")?;
            (f.attr("t").as_deref() == Some("shared") && !f.text().is_empty())
                .then(|| (f.number("si"), f.text()))
        }) else {
            return;
        };
        for (&row_number, row) in &mut self.rows {
            for (&col, cell) in &mut row.cells {
                let at = CellRef {
                    row: row_number,
                    col,
                };
                let Some(f) = cell.child_mut("f") else {
                    continue;
                };
                if at == origin || f.number("si") != si || !f.text().is_empty() {
                    continue;
                }
                let moved = formula::shift(
                    &text,
                    i64::from(row_number) - i64::from(origin.row),
                    i64::from(col) - i64::from(origin.col),
                );
                f.unset("t");
                f.unset("si");
                f.set_text(&moved.unwrap_or_else(|| "#REF!".to_owned()));
            }
        }
    }

    /// Removes the stored result of every formula, so that nothing can show a
    /// value that no longer follows from the cells. Returns whether any was.
    pub fn forget_results(&mut self) -> bool {
        let arrays = std::mem::take(&mut self.arrays);
        let mut forgotten = false;
        for (&row_number, row) in &mut self.rows {
            for (&col, cell) in &mut row.cells {
                let at = CellRef {
                    row: row_number,
                    col,
                };
                let calculated =
                    cell.child("f").is_some() || arrays.iter().any(|range| range.contains(at));
                if calculated && cell.child("v").is_some() {
                    cell.remove_children("v");
                    cell.unset("t");
                    forgotten = true;
                }
            }
        }
        self.arrays = arrays;
        self.changed |= forgotten;
        forgotten
    }

    /// Sets the width of one column, splitting a range that covers it.
    pub fn set_width(&mut self, col: u32, width: f64) {
        self.changed = true;
        let cols = self.doc.root.child_or_insert("cols", BEFORE_COLS);
        let name = cols.child_name("col");
        let mut entries: Vec<Element> = cols.elements().cloned().collect();
        let bounds = |e: &Element| (e.number("min").unwrap_or(0), e.number("max").unwrap_or(0));
        let found = entries
            .iter()
            .position(|e| (bounds(e).0..=bounds(e).1).contains(&col));
        let mut own = found.map_or_else(|| Element::new(name), |at| entries[at].clone());
        own.set("min", col.to_string());
        own.set("max", col.to_string());
        own.set("width", width.to_string());
        own.set("customWidth", "1");
        own.unset("hidden");
        match found {
            Some(at) => {
                let (min, max) = bounds(&entries[at]);
                let mut pieces = Vec::new();
                if min < col {
                    let mut before = entries[at].clone();
                    before.set("max", (col - 1).to_string());
                    pieces.push(before);
                }
                pieces.push(own);
                if max > col {
                    let mut after = entries[at].clone();
                    after.set("min", (col + 1).to_string());
                    pieces.push(after);
                }
                entries.splice(at..=at, pieces);
            }
            None => {
                let at = entries
                    .iter()
                    .position(|e| bounds(e).0 > col)
                    .unwrap_or(entries.len());
                entries.insert(at, own);
            }
        }
        cols.children = entries.into_iter().map(Node::Element).collect();
    }

    /// Whether the column has a width of its own and can be seen.
    pub fn has_width(&self, col: u32) -> bool {
        self.doc.root.child("cols").is_some_and(|cols| {
            cols.elements().any(|e| {
                (e.number("min").unwrap_or(0)..=e.number("max").unwrap_or(0)).contains(&col)
                    && !e.flag("hidden")
            })
        })
    }

    pub fn into_bytes(mut self) -> Vec<u8> {
        let used = self
            .rows
            .iter()
            .flat_map(|(&row, r)| r.cells.keys().map(move |&col| CellRef { row, col }))
            .fold(None, |range: Option<Range>, at| {
                Some(match range {
                    Some(range) => range.include(at),
                    None => Range { start: at, end: at },
                })
            });
        if let Some(dimension) = self.doc.root.child_mut("dimension")
            && let Some(used) = used
        {
            dimension.set("ref", used.name());
        }
        let data = self.doc.root.child_or_insert(
            "sheetData",
            &[
                "sheetPr",
                "dimension",
                "sheetViews",
                "sheetFormatPr",
                "cols",
            ],
        );
        data.children = self
            .rows
            .into_values()
            .map(|row| {
                let mut element = row.element;
                let rest = std::mem::take(&mut element.children);
                element.children = row.cells.into_values().map(Node::Element).collect();
                element.children.extend(rest);
                Node::Element(element)
            })
            .collect();
        self.doc.bytes()
    }
}
