//! Rows and cells are stored run-length encoded: one element may stand for
//! many. Runs are walked without expanding them, and split exactly when a
//! single position has to change.

use super::{
    MAX_COL, MAX_ROW,
    OdsError::{self, Corrupt},
    xml::{Element, Node},
};

pub(super) const ROW: &str = "table:table-row";
pub(super) const CELL: &str = "table:table-cell";
pub(super) const COVERED: &str = "table:covered-table-cell";
const COLUMN: &str = "table:table-column";
const ROW_REPEAT: &str = "table:number-rows-repeated";
const COL_REPEAT: &str = "table:number-columns-repeated";
const ROW_GROUPS: [&str; 3] = [
    "table:table-header-rows",
    "table:table-rows",
    "table:table-row-group",
];
pub(super) const COLUMN_GROUPS: [&str; 3] = [
    "table:table-header-columns",
    "table:table-columns",
    "table:table-column-group",
];

/// Consecutive positions, counted from 1, that hold the same element.
pub(super) struct Run<'a> {
    pub start: u32,
    pub len: u32,
    pub element: &'a Element,
}

impl Run<'_> {
    pub fn end(&self) -> u32 {
        self.start + (self.len - 1)
    }
}

fn repeat(element: &Element, attr: &str) -> u32 {
    // Read without unescaping: a sheet is walked once per written cell.
    element
        .attrs
        .iter()
        .find(|(key, _)| key == attr)
        .and_then(|(_, n)| n.parse::<u64>().ok())
        .map_or(1, |n| n.clamp(1, u64::from(MAX_ROW)) as u32)
}

fn push_run<'a>(runs: &mut Vec<Run<'a>>, next: &mut u32, element: &'a Element, len: u32, max: u32) {
    if *next > max {
        return;
    }
    let len = len.min(max - *next + 1);
    runs.push(Run {
        start: *next,
        len,
        element,
    });
    *next += len;
}

/// The rows of a sheet, groups included. Positions past the sheet's size are
/// dropped.
pub(super) fn rows(table: &Element) -> Vec<Run<'_>> {
    fn walk<'a>(parent: &'a Element, next: &mut u32, runs: &mut Vec<Run<'a>>) {
        for child in parent.elements() {
            if child.name == ROW {
                push_run(runs, next, child, repeat(child, ROW_REPEAT), MAX_ROW);
            } else if ROW_GROUPS.contains(&child.name.as_str()) {
                walk(child, next, runs);
            }
        }
    }
    let mut runs = Vec::new();
    walk(table, &mut 1, &mut runs);
    runs
}

pub(super) fn is_cell(element: &Element) -> bool {
    element.name == CELL || element.name == COVERED
}

pub(super) fn cells(row: &Element) -> Vec<Run<'_>> {
    let mut runs = Vec::new();
    let mut next = 1;
    for child in row.elements().filter(|e| is_cell(e)) {
        push_run(
            &mut runs,
            &mut next,
            child,
            repeat(child, COL_REPEAT),
            MAX_COL,
        );
    }
    runs
}

fn set_repeat(element: &mut Element, attr: &str, len: u32) {
    if len > 1 {
        element.set(attr, len.to_string());
    } else {
        element.unset(attr);
    }
}

/// Turns the run at `children[at]` into up to three, so that the position
/// `offset` within it has an element of its own. Returns that element's index.
fn split(parent: &mut Element, at: usize, attr: &str, offset: u32, len: u32) -> usize {
    let Node::Element(original) = &parent.children[at] else {
        return at;
    };
    let original = original.clone();
    let piece = |len| {
        let mut element = original.clone();
        set_repeat(&mut element, attr, len);
        Node::Element(element)
    };
    let mut pieces = Vec::new();
    if offset > 0 {
        pieces.push(piece(offset));
    }
    let target = at + pieces.len();
    pieces.push(piece(1));
    if offset + 1 < len {
        pieces.push(piece(len - offset - 1));
    }
    parent.children.splice(at..=at, pieces);
    target
}

enum Found {
    /// Child indexes from the table down to the row, and the place in its run.
    At(Vec<usize>, u32, u32),
    Missing,
}

fn find_row(parent: &Element, row: u32, next: &mut u32) -> Found {
    for (index, node) in parent.children.iter().enumerate() {
        let Node::Element(child) = node else { continue };
        if child.name == ROW {
            let len = repeat(child, ROW_REPEAT).min(MAX_ROW);
            if row - *next < len {
                return Found::At(vec![index], row - *next, len);
            }
            *next += len;
        } else if ROW_GROUPS.contains(&child.name.as_str())
            && let Found::At(mut path, offset, len) = find_row(child, row, next)
        {
            path.insert(0, index);
            return Found::At(path, offset, len);
        }
    }
    Found::Missing
}

fn nth_element(parent: &mut Element, index: usize) -> Result<&mut Element, OdsError> {
    match parent.children.get_mut(index) {
        Some(Node::Element(e)) => Ok(e),
        _ => Err(Corrupt),
    }
}

fn repeated(name: &str, attr: &str, len: u32) -> Element {
    let mut element = Element::new(name);
    set_repeat(&mut element, attr, len);
    element
}

/// The row at `row`, made distinct from its neighbours and created if the sheet
/// ends before it.
fn row_mut(table: &mut Element, row: u32) -> Result<&mut Element, OdsError> {
    let mut next = 1;
    match find_row(table, row, &mut next) {
        Found::At(mut path, offset, len) => {
            let last = path.pop().ok_or(Corrupt)?;
            let mut parent = table;
            for index in path {
                parent = nth_element(parent, index)?;
            }
            let at = split(parent, last, ROW_REPEAT, offset, len);
            nth_element(parent, at)
        }
        Found::Missing => {
            let mut added = Vec::new();
            if row > next {
                let mut gap = repeated(ROW, ROW_REPEAT, row - next);
                gap.push(Element::new(CELL));
                added.push(Node::Element(gap));
            }
            added.push(Node::Element(Element::new(ROW)));
            let at = after_last(table, |name| {
                name == ROW || ROW_GROUPS.contains(&name) || is_column_part(name)
            });
            let target = at + added.len() - 1;
            table.children.splice(at..at, added);
            nth_element(table, target)
        }
    }
}

fn is_column_part(name: &str) -> bool {
    name == COLUMN || COLUMN_GROUPS.contains(&name)
}

/// Where new content goes: after the last child matching `is`, else before the
/// elements the schema puts at the end of a sheet.
fn after_last(table: &Element, is: impl Fn(&str) -> bool) -> usize {
    let found = table
        .children
        .iter()
        .rposition(|node| matches!(node, Node::Element(e) if is(&e.name)));
    match found {
        Some(at) => at + 1,
        None => table
            .children
            .iter()
            .position(
                |node| matches!(node, Node::Element(e) if e.name == "table:named-expressions"),
            )
            .unwrap_or(table.children.len()),
    }
}

/// Declares enough columns for `col` to exist.
fn declare_columns(table: &mut Element, col: u32) {
    fn count(parent: &Element) -> u64 {
        parent
            .elements()
            .map(|child| match child.name.as_str() {
                COLUMN => u64::from(repeat(child, COL_REPEAT)),
                name if COLUMN_GROUPS.contains(&name) => count(child),
                _ => 0,
            })
            .sum()
    }
    let declared = count(table).min(u64::from(MAX_COL)) as u32;
    if declared >= col {
        return;
    }
    let column = Node::Element(repeated(COLUMN, COL_REPEAT, col - declared));
    let before_rows = table
        .children
        .iter()
        .position(|node| {
            matches!(node, Node::Element(e)
                if e.name == ROW || ROW_GROUPS.contains(&e.name.as_str()))
        })
        .unwrap_or_else(|| after_last(table, is_column_part));
    table.children.insert(before_rows, column);
}

/// The one element standing for exactly this cell.
pub(super) fn cell_mut(table: &mut Element, row: u32, col: u32) -> Result<&mut Element, OdsError> {
    declare_columns(table, col);
    let row = row_mut(table, row)?;
    let mut next = 1;
    let mut found = None;
    for (index, node) in row.children.iter().enumerate() {
        let Node::Element(cell) = node else { continue };
        if !is_cell(cell) {
            continue;
        }
        let len = repeat(cell, COL_REPEAT).min(MAX_COL);
        if col - next < len {
            found = Some((index, col - next, len));
            break;
        }
        next += len;
    }
    let at = match found {
        Some((index, offset, len)) => split(row, index, COL_REPEAT, offset, len),
        None => {
            if col > next {
                row.push(repeated(CELL, COL_REPEAT, col - next));
            }
            row.push(Element::new(CELL));
            row.children.len() - 1
        }
    };
    nth_element(row, at)
}

/// The element at a position, without changing anything.
pub(super) fn cell<'a>(rows: &[Run<'a>], row: u32, col: u32) -> Option<&'a Element> {
    let row = rows.iter().find(|r| (r.start..=r.end()).contains(&row))?;
    cells(row.element)
        .into_iter()
        .find(|c| (c.start..=c.end()).contains(&col))
        .map(|c| c.element)
}
