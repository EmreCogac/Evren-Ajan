//! Excel reading and writing on real workbook bytes.

use std::io::{Cursor, Write};

use evren_mcp_office::{
    excel::{
        ExcelError,
        read::{ReadRequest, list_sheets, read_range},
    },
    limits::RunError,
};
use zip::{ZipWriter, write::SimpleFileOptions};

fn fixture() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/sinif-listesi.xlsx"
    ))
    .unwrap()
}

/// Only a few parsers may run at once, and tests run in parallel.
fn retry<T>(mut call: impl FnMut() -> Result<T, ExcelError>) -> Result<T, ExcelError> {
    loop {
        match call() {
            Err(ExcelError::Run(RunError::Busy)) => std::thread::yield_now(),
            other => return other,
        }
    }
}

fn read(bytes: &[u8], sheet: &str, range: Option<&str>, formulas: bool) -> String {
    let request = ReadRequest {
        sheet: Some(sheet.to_owned()),
        range: range.map(str::to_owned),
        formulas,
    };
    retry(|| read_range(bytes, &request)).unwrap()
}

fn list(bytes: &[u8]) -> String {
    retry(|| list_sheets(bytes)).unwrap()
}

/// The line of a row in the tab separated output, split into its cells.
fn row(text: &str, number: u32) -> Vec<String> {
    let prefix = format!("{number}\t");
    let line = text
        .lines()
        .find(|line| line.starts_with(&prefix))
        .unwrap_or_else(|| panic!("row {number} missing in:\n{text}"));
    line.split('\t').skip(1).map(str::to_owned).collect()
}

fn package(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A one sheet workbook around the given `sheetData`.
fn workbook_with(sheet_data: &str) -> Vec<u8> {
    let types = "<Types><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/></Types>";
    let root = format!(
        "<Relationships><Relationship Id=\"rId1\" Type=\"{RELS}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
    );
    let book = format!(
        "<workbook xmlns=\"{MAIN}\" xmlns:r=\"{RELS}\"><sheets><sheet name=\"S\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>"
    );
    let rels = format!(
        "<Relationships><Relationship Id=\"rId1\" Type=\"{RELS}/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>"
    );
    let sheet =
        format!("<worksheet xmlns=\"{MAIN}\"><sheetData>{sheet_data}</sheetData></worksheet>");
    package(&[
        ("[Content_Types].xml", types),
        ("_rels/.rels", &root),
        ("xl/workbook.xml", &book),
        ("xl/_rels/workbook.xml.rels", &rels),
        ("xl/worksheets/sheet1.xml", &sheet),
    ])
}

#[test]
fn lists_sheets_with_their_used_range() {
    let text = list(&fixture());
    assert_eq!(
        text,
        "Sayfa sayısı: 3\n1. 9-A Notları: A1:H8\n2. Devamsızlık: A1:C5\n3. Yoklama: A1:D4\n"
    );
}

#[test]
fn reads_values_as_a_person_sees_them() {
    let text = read(&fixture(), "9-A Notları", None, false);
    assert!(
        row(&text, 1)[0].starts_with("Örnek Anadolu Lisesi"),
        "{text}"
    );
    assert_eq!(
        row(&text, 3),
        [
            "1",
            "Deneme Çağlar",
            "80",
            "90",
            "85,00",
            "14.09.2026",
            "%95",
            "Geçti"
        ]
    );
    assert_eq!(row(&text, 5)[3], "");
    assert_eq!(row(&text, 8)[4], "69,50");
    let absences = read(&fixture(), "devamsızlık", Some("A2:C5"), false);
    assert_eq!(row(&absences, 2), ["Deneme Çağlar", "2", "DOĞRU"]);
    assert_eq!(row(&absences, 5), ["Toplam", "11", ""]);
}

#[test]
fn shows_formulas_on_request() {
    let text = read(&fixture(), "9-A Notları", Some("E3:H4"), true);
    assert_eq!(row(&text, 4)[0], "67,50 {=AVERAGE(C4:D4)}");
    assert_eq!(row(&text, 4)[3], "Geçti {=IF(E4>=50,\"Geçti\",\"Kaldı\")}");
}

#[test]
fn reports_bad_requests_without_repeating_them() {
    let ask = |sheet: &str, range: Option<&str>| {
        let request = ReadRequest {
            sheet: Some(sheet.to_owned()),
            range: range.map(str::to_owned),
            formulas: false,
        };
        retry(|| read_range(&fixture(), &request)).unwrap_err()
    };
    assert_eq!(ask("Gizli Bilgi", None), ExcelError::NoSheet);
    assert_eq!(ask("Yoklama", Some("A0:B2")), ExcelError::BadRange);
    assert_eq!(ask("Yoklama", Some("XFE1")), ExcelError::BadRange);
    assert!(!ask("Gizli Bilgi", None).to_string().contains("Gizli"));
    assert!(matches!(
        read_range(b"not a file", &ReadRequest::default()),
        Err(ExcelError::Limit(_))
    ));
}

#[test]
fn expands_shared_formulas() {
    let bytes = workbook_with(
        "<row r=\"1\"><c r=\"A1\"><v>1</v></c><c r=\"B1\"><f t=\"shared\" ref=\"B1:B2\" si=\"0\">A1*2</f><v>2</v></c></row>\
         <row r=\"2\"><c r=\"A2\"><v>3</v></c><c r=\"B2\"><f t=\"shared\" si=\"0\"/><v>6</v></c></row>",
    );
    assert_eq!(row(&read(&bytes, "S", None, true), 2)[1], "6 {=A2*2}");
}

#[test]
fn a_far_away_cell_does_not_cost_a_grid() {
    let bytes = workbook_with(
        "<row r=\"1\"><c r=\"A1\"><v>1</v></c></row>\
         <row r=\"1048576\"><c r=\"XFD1048576\"><v>2</v></c></row>",
    );
    let text = read(&bytes, "S", Some("A1:XFD1048576"), false);
    assert!(text.len() < 500, "{text}");
    assert_eq!(row(&text, 1048576), ["", "2"]);
    assert!(list(&bytes).contains("A1:XFD1048576"));
}

#[test]
fn large_sheets_are_cut_with_a_way_to_continue() {
    let rows: String = (1..=3000)
        .map(|r| format!("<row r=\"{r}\"><c r=\"A{r}\"><v>{r}</v></c></row>"))
        .collect();
    let bytes = workbook_with(&rows);
    let text = read(&bytes, "S", None, false);
    assert!(text.len() < 45_000);
    assert!(text.contains("aralık olarak A2001:A3000 iste"), "{text}");
    let rest = read(&bytes, "S", Some("A2001:A3000"), false);
    assert_eq!(row(&rest, 3000), ["3000"]);
    assert!(!rest.contains("kısaltıldı"));

    let wide: String = (1..=100)
        .map(|c| format!("<c><v>{c}</v></c>"))
        .collect::<String>();
    let text = read(
        &workbook_with(&format!("<row>{wide}</row>")),
        "S",
        None,
        false,
    );
    assert!(text.contains("60 sütun daha var"), "{text}");
}
