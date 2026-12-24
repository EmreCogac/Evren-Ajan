//! The package: its parts, the sheet list and the shared strings.

use std::{
    collections::{BTreeMap, HashMap},
    io::{Cursor, Read, Write},
};

use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use super::{
    CellRef, ExcelError,
    ExcelError::{Corrupt, NoSheet, NotWorksheet},
    MAX_COL, MAX_ROW,
    xml::{Document, Element},
};

pub(super) struct Package {
    archive: ZipArchive<Cursor<Vec<u8>>>,
    /// Lower-cased part name to the name in the archive.
    names: HashMap<String, String>,
    /// New content, or `None` for a removed part.
    changed: BTreeMap<String, Option<Vec<u8>>>,
}

fn corrupt<E>(_: E) -> ExcelError {
    Corrupt
}

impl Package {
    pub fn open(bytes: Vec<u8>) -> Result<Self, ExcelError> {
        let archive = ZipArchive::new(Cursor::new(bytes)).map_err(corrupt)?;
        let names = archive
            .file_names()
            .map(|name| {
                let name = name.map_err(corrupt)?.into_owned();
                Ok((name.to_lowercase(), name))
            })
            .collect::<Result<_, ExcelError>>()?;
        Ok(Self {
            archive,
            names,
            changed: BTreeMap::new(),
        })
    }

    fn actual(&self, name: &str) -> String {
        let found = self.names.get(&name.to_lowercase());
        found.map_or_else(|| name.to_owned(), Clone::clone)
    }

    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.names.values().cloned().collect();
        names.sort();
        names
    }

    pub fn has(&self, name: &str) -> bool {
        self.names.contains_key(&name.to_lowercase())
    }

    pub fn read(&mut self, name: &str) -> Result<Vec<u8>, ExcelError> {
        let name = self.actual(name);
        if let Some(changed) = self.changed.get(&name) {
            return changed.clone().ok_or(Corrupt);
        }
        let mut entry = self.archive.by_name(&name).map_err(corrupt)?;
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(corrupt)?;
        Ok(data)
    }

    pub fn xml(&mut self, name: &str) -> Result<Document, ExcelError> {
        Document::parse(&self.read(name)?)
    }

    pub fn write(&mut self, name: &str, data: Vec<u8>) {
        let name = self.actual(name);
        self.names.insert(name.to_lowercase(), name.clone());
        self.changed.insert(name, Some(data));
    }

    pub fn remove(&mut self, name: &str) {
        if let Some(name) = self.names.remove(&name.to_lowercase()) {
            self.changed.insert(name, None);
        }
    }

    /// Rebuilds the archive. Untouched entries keep their compressed bytes.
    pub fn finish(mut self) -> Result<Vec<u8>, ExcelError> {
        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default();
        for index in 0..self.archive.len() {
            let entry = self.archive.by_index_raw(index).map_err(corrupt)?;
            let name = entry.name().map_err(corrupt)?.into_owned();
            match self.changed.remove(&name) {
                None => out.raw_copy_file(entry).map_err(corrupt)?,
                Some(Some(data)) => {
                    out.start_file(name, options).map_err(corrupt)?;
                    out.write_all(&data).map_err(corrupt)?;
                }
                Some(None) => {}
            }
        }
        for (name, data) in self.changed {
            if let Some(data) = data {
                out.start_file(name, options).map_err(corrupt)?;
                out.write_all(&data).map_err(corrupt)?;
            }
        }
        Ok(out.finish().map_err(corrupt)?.into_inner())
    }
}

#[derive(Debug, Clone)]
pub(super) struct Relationship {
    pub id: String,
    /// The last segment of the type URL, such as `worksheet` or `table`.
    pub kind: String,
    /// The part name, or the raw target of an external one.
    pub target: String,
    pub external: bool,
}

pub(super) fn rels_name(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

fn resolve(source: &str, target: &str) -> String {
    let mut parts: Vec<&str> = match source.rsplit_once('/') {
        Some((dir, _)) if !target.starts_with('/') => dir.split('/').collect(),
        _ => Vec::new(),
    };
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// The relationships of `source`; the package itself is the empty name.
pub(super) fn relationships(
    package: &mut Package,
    source: &str,
) -> Result<Vec<Relationship>, ExcelError> {
    let name = rels_name(source);
    if !package.has(&name) {
        return Ok(Vec::new());
    }
    let doc = package.xml(&name)?;
    Ok(doc
        .root
        .elements()
        .filter_map(|e| {
            let external = e.attr("TargetMode").as_deref() == Some("External");
            let target = e.attr("Target")?;
            let kind = e.attr("Type")?;
            Some(Relationship {
                id: e.attr("Id")?,
                kind: kind.rsplit('/').next().unwrap_or_default().to_owned(),
                target: if external {
                    target
                } else {
                    resolve(source, &target)
                },
                external,
            })
        })
        .collect())
}

#[derive(Debug, Clone)]
pub(super) struct Sheet {
    pub name: String,
    pub rel_id: String,
    pub part: String,
    pub is_worksheet: bool,
    pub hidden: bool,
}

pub(super) struct Book {
    pub package: Package,
    /// The workbook part, usually `xl/workbook.xml`.
    pub part: String,
    pub doc: Document,
    pub rels: Vec<Relationship>,
    pub sheets: Vec<Sheet>,
    pub date_1904: bool,
}

/// The attribute holding a sheet's relationship id, whatever its prefix.
fn relationship_id(sheet: &Element) -> Option<String> {
    let key = sheet
        .attrs
        .iter()
        .map(|(key, _)| key.as_str())
        .find(|key| key.ends_with(":id"))?;
    sheet.attr(key)
}

impl Book {
    pub fn open(bytes: Vec<u8>) -> Result<Self, ExcelError> {
        let mut package = Package::open(bytes)?;
        let part = relationships(&mut package, "")?
            .into_iter()
            .find(|r| r.kind == "officeDocument")
            .ok_or(Corrupt)?
            .target;
        let doc = package.xml(&part)?;
        let rels = relationships(&mut package, &part)?;
        let sheets = doc
            .root
            .child("sheets")
            .ok_or(Corrupt)?
            .elements()
            .map(|e| {
                let rel_id = relationship_id(e).ok_or(Corrupt)?;
                let rel = rels.iter().find(|r| r.id == rel_id).ok_or(Corrupt)?;
                Ok(Sheet {
                    name: e.attr("name").ok_or(Corrupt)?,
                    part: rel.target.clone(),
                    is_worksheet: rel.kind == "worksheet" && !rel.external,
                    hidden: e.attr("state").is_some_and(|s| s != "visible"),
                    rel_id,
                })
            })
            .collect::<Result<Vec<_>, ExcelError>>()?;
        let date_1904 = doc
            .root
            .child("workbookPr")
            .is_some_and(|e| e.flag("date1904"));
        Ok(Self {
            package,
            part,
            doc,
            rels,
            sheets,
            date_1904,
        })
    }

    /// The sheet called `name`, ignoring case as Excel does.
    pub fn sheet_index(&self, name: &str) -> Result<usize, ExcelError> {
        let wanted = name.to_lowercase();
        self.sheets
            .iter()
            .position(|s| s.name == name)
            .or_else(|| {
                self.sheets
                    .iter()
                    .position(|s| s.name.to_lowercase() == wanted)
            })
            .ok_or(NoSheet)
    }

    pub fn worksheet(&self, index: usize) -> Result<&Sheet, ExcelError> {
        let sheet = &self.sheets[index];
        sheet.is_worksheet.then_some(sheet).ok_or(NotWorksheet)
    }

    pub fn related_part(&self, kind: &str) -> Option<String> {
        self.rels
            .iter()
            .find(|r| r.kind == kind && !r.external)
            .map(|r| r.target.clone())
    }

    pub fn shared_strings(&mut self) -> Result<Vec<String>, ExcelError> {
        match self.related_part("sharedStrings") {
            Some(part) => {
                let doc = self.package.xml(&part)?;
                Ok(doc.root.elements().map(rich_text).collect())
            }
            None => Ok(Vec::new()),
        }
    }
}

/// The text of a shared or inline string, without phonetic hints.
pub(super) fn rich_text(item: &Element) -> String {
    let mut text = String::new();
    for child in item.elements() {
        if child.is("t") {
            text.push_str(&child.text());
        } else if child.is("r") {
            child
                .elements()
                .filter(|e| e.is("t"))
                .for_each(|t| text.push_str(&t.text()));
        }
    }
    decode_escapes(&text)
}

/// The character named by a `_xHHHH_` escape at the start of `text`.
pub(super) fn leading_escape(text: &str) -> Option<char> {
    let hex = text.strip_prefix("_x")?.get(..4)?;
    if text.as_bytes().get(6) != Some(&b'_') || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    char::from_u32(u32::from_str_radix(hex, 16).ok()?)
}

fn decode_escapes(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match leading_escape(rest) {
            Some(c) => {
                out.push(c);
                rest = &rest[7..];
            }
            None => {
                out.push('_');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Every cell of a worksheet with its position, which may be implicit.
pub(super) fn cells(sheet: &Element) -> impl Iterator<Item = (CellRef, &Element)> {
    let mut row = 0;
    sheet
        .child("sheetData")
        .into_iter()
        .flat_map(Element::elements)
        .flat_map(move |r| {
            row = r.number("r").unwrap_or(row + 1).min(MAX_ROW);
            let row = row;
            let mut col = 0;
            r.elements().filter(|c| c.is("c")).map(move |c| {
                col = c
                    .attr("r")
                    .and_then(|name| CellRef::parse(&name))
                    .map_or(col + 1, |cell| cell.col)
                    .min(MAX_COL);
                (CellRef { row, col }, c)
            })
        })
}
