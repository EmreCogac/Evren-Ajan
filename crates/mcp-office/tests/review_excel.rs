//! Regressions found by the independent review of the Excel code.

use std::io::{Cursor, Read, Write};

use evren_mcp_office::{
    excel::{
        ExcelError,
        read::{ReadRequest, read_range},
        write::{CellValue, Change, Written, apply},
    },
    limits::RunError,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn retry<T>(mut call: impl FnMut() -> Result<T, ExcelError>) -> Result<T, ExcelError> {
    loop {
        match call() {
            Err(ExcelError::Run(RunError::Busy)) => std::thread::yield_now(),
            other => return other,
        }
    }
}

/// Sheets are `(name, worksheet body)`. The relationship prefix is declared on
/// each `sheet` element, as openpyxl writes it, not on the root.
fn workbook(sheets: &[(&str, &str)], before: &str, styles: &str) -> Vec<u8> {
    let mut list = String::new();
    let mut rels =
        format!("<Relationship Id=\"rId99\" Type=\"{RELS}/styles\" Target=\"styles.xml\"/>");
    let mut parts = Vec::new();
    for (at, (name, body)) in sheets.iter().enumerate() {
        let n = at + 1;
        list.push_str(&format!(
            "<sheet xmlns:r=\"{RELS}\" name=\"{name}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>"
        ));
        rels.push_str(&format!(
            "<Relationship Id=\"rId{n}\" Type=\"{RELS}/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>"
        ));
        parts.push((
            format!("xl/worksheets/sheet{n}.xml"),
            format!("<worksheet xmlns=\"{MAIN}\">{body}</worksheet>"),
        ));
    }
    parts.push((
        "[Content_Types].xml".to_owned(),
        "<Types><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/></Types>".to_owned(),
    ));
    parts.push((
        "_rels/.rels".to_owned(),
        format!("<Relationships><Relationship Id=\"rId1\" Type=\"{RELS}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"),
    ));
    parts.push((
        "xl/workbook.xml".to_owned(),
        format!("<workbook xmlns=\"{MAIN}\">{before}<sheets>{list}</sheets></workbook>"),
    ));
    parts.push((
        "xl/_rels/workbook.xml.rels".to_owned(),
        format!("<Relationships>{rels}</Relationships>"),
    ));
    parts.push((
        "xl/styles.xml".to_owned(),
        format!("<styleSheet xmlns=\"{MAIN}\">{styles}<fonts><font/></fonts><cellXfs><xf numFmtId=\"0\"/><xf numFmtId=\"200\"/></cellXfs></styleSheet>"),
    ));
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    zip.by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

fn change(bytes: &[u8], change: Change) -> Result<Written, ExcelError> {
    retry(|| apply(bytes, std::slice::from_ref(&change)))
}

fn read(bytes: &[u8], formulas: bool) -> String {
    let request = ReadRequest {
        sheet: None,
        range: None,
        formulas,
    };
    retry(|| read_range(bytes, &request)).unwrap()
}

fn set(cell: &str, value: CellValue) -> Change {
    Change::SetCell {
        sheet: "S".to_owned(),
        cell: cell.to_owned(),
        value,
        number_format: None,
    }
}

const ONE: &str = "<sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c></row></sheetData>";

#[test]
fn an_added_sheet_declares_the_relationship_prefix_it_uses() {
    let bytes = workbook(&[("S", ONE)], "", "");
    let out = change(
        &bytes,
        Change::AddSheet {
            name: "Yeni".into(),
        },
    )
    .unwrap();
    let book = part(&out.bytes, "xl/workbook.xml");
    let added = book.split("<sheet ").find(|s| s.contains("Yeni")).unwrap();
    assert!(added.contains("xmlns:r="), "{book}");
}

#[test]
fn names_formats_and_formulas_cannot_smuggle_characters_xml_forbids() {
    let bytes = workbook(&[("S", ONE)], "", "");
    let changes = [
        Change::AddSheet {
            name: "a\u{FFFF}".into(),
        },
        set("B1", CellValue::Formula("\"\u{FFFE}\"".into())),
        Change::SetFormat {
            sheet: "S".into(),
            range: "A1".into(),
            bold: None,
            number_format: Some("0\"\u{FFFF}\"".into()),
        },
    ];
    for c in changes {
        assert!(change(&bytes, c.clone()).is_err(), "{c:?}");
    }
}

#[test]
fn unfinished_formulas_are_refused() {
    let bytes = workbook(&[("S", ONE)], "", "");
    for formula in ["A1+", "*A1", "SUM(A1)&", "A1,", "A1="] {
        let result = change(&bytes, set("B1", CellValue::Formula(formula.into())));
        assert!(result.is_err(), "{formula}");
    }
    for formula in ["-A1", "+A1", "A1%", "SUM(A1,)", "#REF!", "IF(A1,1,#DIV/0!)"] {
        change(&bytes, set("B1", CellValue::Formula(formula.into()))).unwrap();
    }
}

#[test]
fn elapsed_time_counts_past_a_day() {
    let body = "<sheetData><row r=\"1\"><c r=\"A1\" s=\"1\"><v>1.5</v></c></row></sheetData>";
    let styles = "<numFmts><numFmt numFmtId=\"200\" formatCode=\"[h]:mm\"/></numFmts>";
    let text = read(&workbook(&[("S", body)], "", styles), false);
    assert!(text.contains("1\t36:00"), "{text}");
}

#[test]
fn a_missing_stored_result_is_not_shown_as_an_empty_cell() {
    let body = "<sheetData><row r=\"1\"><c r=\"A1\"><f>1+1</f><v></v></c>\
                <c r=\"B1\" t=\"s\"><v>7</v></c></row></sheetData>";
    let text = read(&workbook(&[("S", body)], "", ""), false);
    assert!(text.contains("=1+1 (hesaplanmadı)"), "{text}");
    assert!(text.contains("(okunamadı)"), "{text}");
}

#[test]
fn two_cells_at_one_address_are_not_silently_merged() {
    let body = "<sheetData><row r=\"1\"><c r=\"A1\"><v>1</v></c><c r=\"A1\"><v>2</v></c>\
                </row></sheetData>";
    let bytes = workbook(&[("S", body)], "", "");
    assert_eq!(
        change(&bytes, set("B1", CellValue::Number(3.0))).unwrap_err(),
        ExcelError::Corrupt
    );
}

#[test]
fn deleting_a_sheet_keeps_the_same_sheet_active() {
    let views = "<bookViews><workbookView activeTab=\"2\"/></bookViews>";
    let selected = format!("<sheetViews><sheetView tabSelected=\"1\"/></sheetViews>{ONE}");
    let bytes = workbook(&[("A", ONE), ("B", ONE), ("C", &selected)], views, "");
    let out = change(&bytes, Change::DeleteSheet { sheet: "B".into() }).unwrap();
    let book = part(&out.bytes, "xl/workbook.xml");
    assert!(book.contains("activeTab=\"1\""), "{book}");
}

#[test]
fn a_new_column_is_never_hidden() {
    let body = format!("<cols><col min=\"2\" max=\"3\" width=\"9\" hidden=\"1\"/></cols>{ONE}");
    let bytes = workbook(&[("S", &body)], "", "");
    let column = Change::AddColumn {
        sheet: "S".into(),
        header_row: 1,
        header: "Yeni".into(),
        values: Vec::new(),
        number_format: None,
    };
    let sheet = part(
        &change(&bytes, column).unwrap().bytes,
        "xl/worksheets/sheet1.xml",
    );
    let new = sheet
        .split("<col ")
        .find(|c| c.contains("min=\"2\""))
        .unwrap();
    assert!(!new.contains("hidden"), "{sheet}");
    assert!(sheet.contains("min=\"3\""), "{sheet}");
}

/// The workbook again with one part replaced or added.
fn with_part(bytes: &[u8], name: &str, data: &str) -> Vec<u8> {
    let mut source = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let entry = source.by_index_raw(index).unwrap();
        if entry.name().unwrap() != name {
            zip.raw_copy_file(entry).unwrap();
        }
    }
    zip.start_file(name, SimpleFileOptions::default()).unwrap();
    zip.write_all(data.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_sheet_added_to_a_strict_workbook_is_strict_too() {
    let strict = "http://purl.oclc.org/ooxml/spreadsheetml/main";
    let bytes = workbook(&[("S", ONE)], "", "");
    let book = part(&bytes, "xl/workbook.xml").replace(MAIN, strict);
    let bytes = with_part(&bytes, "xl/workbook.xml", &book);
    let out = change(
        &bytes,
        Change::AddSheet {
            name: "Yeni".into(),
        },
    )
    .unwrap();
    assert!(part(&out.bytes, "xl/worksheets/sheet2.xml").contains(strict));
    assert!(part(&out.bytes, "xl/_rels/workbook.xml.rels").contains("purl.oclc.org"));
}

#[test]
fn stale_pivot_tables_are_reported() {
    let bytes = workbook(&[("S", ONE)], "", "");
    let bytes = with_part(&bytes, "xl/pivotCache/pivotCacheDefinition1.xml", "<p/>");
    let out = change(&bytes, set("B1", CellValue::Number(2.0))).unwrap();
    assert!(out.summary.contains("özet tablo"), "{}", out.summary);
}
