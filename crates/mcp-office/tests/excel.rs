//! Excel reading and writing on real workbook bytes.

use std::io::{Cursor, Read, Write};

use evren_mcp_office::{
    excel::{
        ExcelError,
        read::{ReadRequest, list_sheets, read_range},
        write::{CellValue, Change, Written, apply},
    },
    limits::RunError,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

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

fn write(bytes: &[u8], changes: &[Change]) -> Result<Written, ExcelError> {
    retry(|| apply(bytes, changes))
}

fn set(sheet: &str, cell: &str, value: CellValue) -> Change {
    Change::SetCell {
        sheet: sheet.to_owned(),
        cell: cell.to_owned(),
        value,
        number_format: None,
    }
}

fn text(value: &str) -> CellValue {
    CellValue::Text(value.to_owned())
}

/// Every part of a package by name.
fn parts(bytes: &[u8]) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut entry = zip.by_index(i).unwrap();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            (entry.name().unwrap().into_owned(), data)
        })
        .collect()
}

fn part(bytes: &[u8], name: &str) -> String {
    String::from_utf8(parts(bytes).remove(name).unwrap()).unwrap()
}

/// The fixture with some parts added or replaced.
fn fixture_with(changes: &[(&str, &str)]) -> Vec<u8> {
    let mut all = parts(&fixture());
    for (name, data) in changes {
        all.insert((*name).to_owned(), data.as_bytes().to_vec());
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in all {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn writes_each_student_average_to_a_new_column() {
    let original = fixture();
    let table = read(&original, "9-A Notları", Some("A3:D7"), false);
    let averages: Vec<CellValue> = (3..=7)
        .map(|r| {
            let exams: Vec<f64> = row(&table, r)[2..]
                .iter()
                .filter(|v| !v.is_empty())
                .map(|v| v.replace(',', ".").parse().unwrap())
                .collect();
            CellValue::Number(exams.iter().sum::<f64>() / exams.len() as f64)
        })
        .collect();
    let written = write(
        &original,
        &[Change::AddColumn {
            sheet: "9-A Notları".to_owned(),
            header_row: 2,
            header: "Yeni Ortalama".to_owned(),
            values: averages,
            number_format: Some("0.00".to_owned()),
        }],
    )
    .unwrap();

    assert!(
        written.summary.contains("Yeni sütun I"),
        "{}",
        written.summary
    );
    let after = read(&written.bytes, "9-A Notları", None, false);
    assert_eq!(row(&after, 2)[8], "Yeni Ortalama");
    let column: Vec<String> = (3..=7).map(|r| row(&after, r)[8].clone()).collect();
    assert_eq!(column, ["85,00", "67,50", "55,00", "42,50", "97,50"]);

    // Untouched parts are the same bytes, and merges and widths stay.
    let (before, after) = (parts(&original), parts(&written.bytes));
    for name in [
        "xl/worksheets/sheet3.xml",
        "xl/sharedStrings.xml",
        "docProps/core.xml",
    ] {
        assert_eq!(before[name], after[name], "{name}");
    }
    let sheet = part(&written.bytes, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<mergeCell ref=\"A1:H1\"/>"));
    assert!(sheet.contains("width=\"24\""));
    // The header is bold like its neighbour.
    let header = sheet.split("<c r=\"H2\" s=\"").nth(1).unwrap();
    let style = header.split('"').next().unwrap();
    assert!(
        sheet.contains(&format!("<c r=\"I2\" s=\"{style}\"")),
        "{sheet}"
    );
}

#[test]
fn keeps_types_and_turkish_text() {
    let written = write(
        &fixture(),
        &[
            set("Yoklama", "A6", text("00123")),
            set("Yoklama", "B6", text("  İığ & <ş> \"x\" _x0041_\nsatır ")),
            set("Yoklama", "C6", CellValue::Number(-12.5)),
            set("Yoklama", "D6", CellValue::Bool(true)),
            set(
                "Yoklama",
                "E6",
                CellValue::Date {
                    year: 2026,
                    month: 12,
                    day: 25,
                },
            ),
            set("Yoklama", "A7", text("=1+1")),
            set("Yoklama", "A2", CellValue::Empty),
        ],
    )
    .unwrap();
    let after = read(&written.bytes, "Yoklama", None, true);
    assert_eq!(
        row(&after, 6),
        [
            "00123",
            "  İığ & <ş> \"x\" _x0041_\\nsatır ",
            "-12,5",
            "DOĞRU",
            "25.12.2026"
        ]
    );
    assert_eq!(row(&after, 7)[0], "=1+1");
    assert_eq!(row(&after, 2)[0], "");
    assert!(!part(&written.bytes, "xl/worksheets/sheet3.xml").contains("<f>"));
}

#[test]
fn stale_formula_results_are_never_shown() {
    let written = write(
        &fixture(),
        &[set("9-A Notları", "C3", CellValue::Number(10.0))],
    )
    .unwrap();
    let after = read(&written.bytes, "9-A Notları", None, false);
    assert_eq!(row(&after, 3)[4], "=AVERAGE(C3:D3) (hesaplanmadı)");
    assert_eq!(row(&after, 8)[4], "=AVERAGE(E3:E7) (hesaplanmadı)");
    assert!(part(&written.bytes, "xl/workbook.xml").contains("fullCalcOnLoad=\"1\""));
    // Formulas on other sheets too.
    assert!(!part(&written.bytes, "xl/worksheets/sheet2.xml").contains("<v>11</v>"));
}

#[test]
fn overwriting_a_shared_formula_keeps_the_other_cells() {
    let bytes = workbook_with(
        "<row r=\"1\"><c r=\"A1\"><v>1</v></c><c r=\"B1\"><f t=\"shared\" ref=\"B1:B2\" si=\"0\">A1*2</f><v>2</v></c></row>\
         <row r=\"2\"><c r=\"A2\"><v>3</v></c><c r=\"B2\"><f t=\"shared\" si=\"0\"/><v>6</v></c></row>",
    );
    let written = write(&bytes, &[set("S", "B1", CellValue::Number(7.0))]).unwrap();
    let after = read(&written.bytes, "S", None, false);
    assert_eq!(row(&after, 1), ["1", "7"]);
    assert_eq!(row(&after, 2)[1], "=A2*2 (hesaplanmadı)");
}

#[test]
fn keeps_parts_it_does_not_understand() {
    let chart = "<c:chartSpace xmlns:c=\"urn:x\"><c:f>'9-A Notları'!$C$3:$C$7</c:f></c:chartSpace>";
    let extra = [
        ("xl/charts/chart1.xml", chart),
        ("xl/media/image1.png", "not really an image"),
        ("xl/comments1.xml", "<comments/>"),
        ("custom/unknown.bin", "keep me"),
    ];
    let original = fixture_with(&extra);
    let written = write(&original, &[set("Yoklama", "A9", text("x"))]).unwrap();
    let after = parts(&written.bytes);
    for (name, data) in extra {
        assert_eq!(after[name], data.as_bytes(), "{name}");
    }
    assert_eq!(after.len(), parts(&original).len());
}

#[test]
fn refuses_what_it_cannot_change_safely() {
    let refused = |bytes: &[u8], change: Change| {
        let error = write(bytes, &[change]).unwrap_err();
        assert!(matches!(error, ExcelError::Refused(_)), "{error:?}");
    };
    let one = |cell: &str| set("9-A Notları", cell, CellValue::Number(1.0));
    // Inside the merged title.
    refused(&fixture(), one("B1"));
    refused(
        &fixture(),
        set("Yoklama", "A1", CellValue::Number(f64::NAN)),
    );
    refused(&fixture(), set("Yoklama", "A1", text("\u{1}")));
    refused(
        &fixture(),
        set(
            "Yoklama",
            "A1",
            CellValue::Date {
                year: 2026,
                month: 2,
                day: 30,
            },
        ),
    );
    refused(&fixture_with(&[("xl/vbaProject.bin", "x")]), one("A3"));
    refused(
        &fixture_with(&[("_xmlsignatures/sig1.xml", "<s/>")]),
        one("A3"),
    );
    let locked = part(&fixture(), "xl/worksheets/sheet1.xml")
        .replace("</sheetData>", "</sheetData><sheetProtection sheet=\"1\"/>");
    refused(
        &fixture_with(&[("xl/worksheets/sheet1.xml", &locked)]),
        one("A3"),
    );
    // One bad change stops them all.
    assert!(write(&fixture(), &[one("A3"), one("B1")]).is_err());
}

#[test]
fn writing_to_a_far_cell_stays_small() {
    let written = write(&fixture(), &[set("Yoklama", "XFD1048576", text("son"))]).unwrap();
    assert!(written.bytes.len() < 20_000);
    let after = read(&written.bytes, "Yoklama", Some("XFD1048576"), false);
    assert_eq!(row(&after, 1_048_576), ["son"]);
}

const CHART: &str = "<c:chartSpace xmlns:c=\"urn:chart\"><c:f>'9-A Notları'!$C$3:$C$7</c:f><c:v>80</c:v></c:chartSpace>";
/// What follows the cells of the first sheet of the rich workbook.
const EXTRAS: &str = "<conditionalFormatting sqref=\"E3:E7\"><cfRule type=\"colorScale\" priority=\"1\"><colorScale><cfvo type=\"num\" val=\"Yoklama!$B$1\"/><cfvo type=\"max\"/></colorScale></cfRule></conditionalFormatting>\
<dataValidations count=\"1\"><dataValidation type=\"whole\" sqref=\"C3:D7\"><formula1>0</formula1><formula2>100</formula2></dataValidation></dataValidations>\
<drawing xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:id=\"rId1\"/>\
<legacyDrawing xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:id=\"rId3\"/>\
<extLst><ext uri=\"x\"><x14:sparklines xmlns:x14=\"urn:x14\" xmlns:xm=\"urn:xm\"><xm:f>'Yoklama'!A2:D2</xm:f></x14:sparklines></ext></extLst>";

fn rels(entries: &[(&str, &str, &str)]) -> String {
    let entries: String = entries
        .iter()
        .map(|(id, kind, target)| {
            format!("<Relationship Id=\"{id}\" Type=\"{RELS}/{kind}\" Target=\"{target}\"/>")
        })
        .collect();
    format!("<Relationships>{entries}</Relationships>")
}

/// The fixture with a chart, a picture, comments, validation, conditional
/// formats, names, a table, a pivot table and a part nobody knows.
fn rich() -> Vec<u8> {
    let base = |name: &str| part(&fixture(), name);
    let sheet1 =
        base("xl/worksheets/sheet1.xml").replace("</worksheet>", &format!("{EXTRAS}</worksheet>"));
    let sheet3 = base("xl/worksheets/sheet3.xml").replace(
        "</worksheet>",
        &format!("<tableParts xmlns:r=\"{RELS}\" count=\"1\"><tablePart r:id=\"rId1\"/></tableParts></worksheet>"),
    );
    let workbook = base("xl/workbook.xml").replace(
        "</sheets>",
        "</sheets><definedNames><definedName name=\"Puanlar\">'9-A Notları'!$C$3:$D$7</definedName>\
         <definedName name=\"_xlnm.Print_Area\" localSheetId=\"2\">Yoklama!$A$1:$D$4</definedName></definedNames>\
         <pivotCaches><pivotCache cacheId=\"1\" r:id=\"rId9\"/></pivotCaches>",
    );
    let book_rels = base("xl/_rels/workbook.xml.rels").replace(
        "</Relationships>",
        &format!("<Relationship Id=\"rId9\" Type=\"{RELS}/pivotCacheDefinition\" Target=\"pivotCache/pivotCacheDefinition1.xml\"/></Relationships>"),
    );
    let sheet1_rels = rels(&[
        ("rId1", "drawing", "../drawings/drawing1.xml"),
        ("rId2", "comments", "../comments1.xml"),
        ("rId3", "vmlDrawing", "../drawings/vmlDrawing1.vml"),
    ]);
    let sheet2_rels = rels(&[("rId1", "pivotTable", "../pivotTables/pivotTable1.xml")]);
    let sheet3_rels = rels(&[("rId1", "table", "../tables/table1.xml")]);
    let drawing_rels = rels(&[
        ("rId1", "chart", "../charts/chart1.xml"),
        ("rId2", "image", "../media/image1.png"),
    ]);
    fixture_with(&[
        ("xl/workbook.xml", &workbook),
        ("xl/_rels/workbook.xml.rels", &book_rels),
        ("xl/worksheets/sheet1.xml", &sheet1),
        ("xl/worksheets/sheet3.xml", &sheet3),
        ("xl/worksheets/_rels/sheet1.xml.rels", &sheet1_rels),
        ("xl/worksheets/_rels/sheet2.xml.rels", &sheet2_rels),
        ("xl/worksheets/_rels/sheet3.xml.rels", &sheet3_rels),
        (
            "xl/drawings/drawing1.xml",
            "<wsDr><sp textlink=\"'9-A Notları'!$B$8\"/></wsDr>",
        ),
        ("xl/drawings/_rels/drawing1.xml.rels", &drawing_rels),
        (
            "xl/drawings/vmlDrawing1.vml",
            "<xml><shape><FmlaLink>Yoklama!$A$2</FmlaLink></shape></xml>",
        ),
        ("xl/charts/chart1.xml", CHART),
        ("xl/media/image1.png", "not really an image"),
        (
            "xl/comments1.xml",
            "<comments><t>Yoklama!A1 notu</t></comments>",
        ),
        (
            "xl/tables/table1.xml",
            "<table id=\"1\" name=\"Nobet\" displayName=\"Nobet\" ref=\"A1:D4\"/>",
        ),
        (
            "xl/pivotTables/pivotTable1.xml",
            "<pivotTableDefinition><location ref=\"F1:G3\"/></pivotTableDefinition>",
        ),
        (
            "xl/pivotCache/pivotCacheDefinition1.xml",
            "<pivotCacheDefinition><cacheSource type=\"worksheet\"><worksheetSource ref=\"A1:D4\" sheet=\"Yoklama\"/></cacheSource></pivotCacheDefinition>",
        ),
        ("custom/unknown.bin", "keep me"),
    ])
}

/// The names of the parts that differ, including added and removed ones.
fn differing(before: &[u8], after: &[u8]) -> Vec<String> {
    let (before, after) = (parts(before), parts(after));
    let mut names: Vec<String> = before
        .keys()
        .chain(after.keys())
        .filter(|name| before.get(*name) != after.get(*name))
        .cloned()
        .collect();
    names.sort();
    names.dedup();
    names
}

fn rename(sheet: &str, name: &str) -> Change {
    Change::RenameSheet {
        sheet: sheet.to_owned(),
        name: name.to_owned(),
    }
}

fn delete(sheet: &str) -> Change {
    Change::DeleteSheet {
        sheet: sheet.to_owned(),
    }
}

#[test]
fn changing_cells_of_a_rich_workbook_keeps_everything_else() {
    let original = rich();
    let averages = (3..=7)
        .map(|r| CellValue::Formula(format!("=AVERAGE(C{r}:D{r})")))
        .collect();
    let written = write(
        &original,
        &[
            Change::AddColumn {
                sheet: "9-A Notları".to_owned(),
                header_row: 2,
                header: "Yeni Ortalama".to_owned(),
                values: averages,
                number_format: Some("0.00".to_owned()),
            },
            Change::SetFormat {
                sheet: "9-A Notları".to_owned(),
                range: "A3:A7".to_owned(),
                bold: Some(true),
                number_format: None,
            },
            Change::SetColumnWidth {
                sheet: "9-A Notları".to_owned(),
                column: "B".to_owned(),
                width: 30.0,
            },
        ],
    )
    .unwrap();
    // The second sheet loses its stored SUM result; nothing else is touched.
    assert_eq!(
        differing(&original, &written.bytes),
        [
            "xl/workbook.xml",
            "xl/worksheets/sheet1.xml",
            "xl/worksheets/sheet2.xml",
        ]
    );
    let sheet = part(&written.bytes, "xl/worksheets/sheet1.xml");
    let before = part(&original, "xl/worksheets/sheet1.xml");
    let tail = |xml: &str| xml.split_once("</sheetData>").unwrap().1.to_owned();
    assert_eq!(tail(&sheet), tail(&before));
    assert!(part(&written.bytes, "xl/workbook.xml").contains("Puanlar"));
    let after = read(&written.bytes, "9-A Notları", Some("I3"), true);
    assert_eq!(row(&after, 3), ["=AVERAGE(C3:D3) (hesaplanmadı)"]);
}

#[test]
fn adding_a_sheet_keeps_stored_results() {
    let original = rich();
    let add = Change::AddSheet {
        name: "Özet".to_owned(),
    };
    let written = write(&original, &[add]).unwrap();
    assert_eq!(
        differing(&original, &written.bytes),
        [
            "[Content_Types].xml",
            "xl/_rels/workbook.xml.rels",
            "xl/workbook.xml",
            "xl/worksheets/sheet4.xml",
        ]
    );
    assert!(list(&written.bytes).contains("4. Özet: boş"));
    let after = read(&written.bytes, "9-A Notları", None, false);
    assert_eq!(row(&after, 8)[4], "69,50");
}

#[test]
fn renaming_a_sheet_updates_every_reference() {
    let original = rich();
    let written = write(&original, &[rename("9-A Notları", "Not Çizelgesi")]).unwrap();
    assert_eq!(
        differing(&original, &written.bytes),
        [
            "xl/charts/chart1.xml",
            "xl/drawings/drawing1.xml",
            "xl/workbook.xml",
        ]
    );
    for name in [
        "xl/charts/chart1.xml",
        "xl/drawings/drawing1.xml",
        "xl/workbook.xml",
    ] {
        let xml = part(&written.bytes, name);
        assert!(!xml.contains("9-A Notları"), "{name}: {xml}");
        assert!(xml.contains("Not Çizelgesi"), "{name}: {xml}");
    }

    let written = write(&original, &[rename("Yoklama", "Nöbet")]).unwrap();
    assert_eq!(
        differing(&original, &written.bytes),
        [
            "xl/drawings/vmlDrawing1.vml",
            "xl/pivotCache/pivotCacheDefinition1.xml",
            "xl/workbook.xml",
            "xl/worksheets/sheet1.xml",
        ]
    );
    for name in differing(&original, &written.bytes) {
        let xml = part(&written.bytes, &name);
        assert!(!xml.contains("Yoklama"), "{name}: {xml}");
    }
    // Text that only looks like a reference stays.
    assert!(part(&written.bytes, "xl/comments1.xml").contains("Yoklama!A1 notu"));
}

#[test]
fn deleting_a_sheet_removes_only_what_belongs_to_it() {
    let original = rich();
    let written = write(&original, &[delete("Devamsızlık")]).unwrap();
    assert_eq!(
        differing(&original, &written.bytes),
        [
            "[Content_Types].xml",
            "xl/_rels/workbook.xml.rels",
            "xl/pivotTables/pivotTable1.xml",
            "xl/workbook.xml",
            "xl/worksheets/_rels/sheet2.xml.rels",
            "xl/worksheets/sheet2.xml",
        ]
    );
    let after = read(&written.bytes, "9-A Notları", None, false);
    assert_eq!(row(&after, 8)[4], "69,50");
    // The print area of the third sheet now counts from its new position.
    assert!(part(&written.bytes, "xl/workbook.xml").contains("localSheetId=\"1\""));
}

#[test]
fn refuses_to_delete_a_sheet_others_depend_on() {
    let refused = |bytes: &[u8], sheet: &str| {
        let error = write(bytes, &[delete(sheet)]).unwrap_err();
        assert!(matches!(error, ExcelError::Refused(_)), "{error:?}");
    };
    // A defined name points at it; a pivot table reads from it.
    refused(&rich(), "9-A Notları");
    refused(&rich(), "Yoklama");
    // Another sheet uses its table by name.
    let sum =
        |formula: &str| part(&fixture(), "xl/worksheets/sheet2.xml").replace("SUM(B2:B4)", formula);
    let table = [
        (
            "xl/worksheets/_rels/sheet3.xml.rels",
            rels(&[("rId1", "table", "../tables/table1.xml")]),
        ),
        (
            "xl/tables/table1.xml",
            "<table name=\"Nobet\" displayName=\"Nobet\" ref=\"A1:D4\"/>".to_owned(),
        ),
        ("xl/worksheets/sheet2.xml", sum("SUM(nobet[Pazartesi])")),
    ];
    let table: Vec<(&str, &str)> = table.iter().map(|(n, d)| (*n, d.as_str())).collect();
    refused(&fixture_with(&table), "Yoklama");
    // The deleted sheet is an end, or lies between the ends, of a 3-D reference.
    let ends = sum("SUM(Devamsızlık:Yoklama!Z1)");
    refused(
        &fixture_with(&[("xl/worksheets/sheet2.xml", &ends)]),
        "Yoklama",
    );
    let sheet = part(&fixture(), "xl/worksheets/sheet3.xml").replace(
        "</row></sheetData>",
        "<c r=\"E4\"><f>SUM('9-A Notları:Yoklama'!Z1)</f></c></row></sheetData>",
    );
    refused(
        &fixture_with(&[("xl/worksheets/sheet3.xml", &sheet)]),
        "Devamsızlık",
    );
}

#[test]
fn a_new_cell_takes_the_format_of_its_column() {
    let sheet = part(&fixture(), "xl/worksheets/sheet3.xml").replace(
        "<col min=\"2\" max=\"2\"",
        "<col style=\"4\" min=\"2\" max=\"2\"",
    );
    let bytes = fixture_with(&[("xl/worksheets/sheet3.xml", &sheet)]);
    let written = write(&bytes, &[set("Yoklama", "B9", CellValue::Number(0.5))]).unwrap();
    let after = read(&written.bytes, "Yoklama", Some("B9"), false);
    assert_eq!(row(&after, 9), ["%50"]);
}
