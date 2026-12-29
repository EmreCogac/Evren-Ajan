//! `.ods` reading and writing, checked on the fixture and on files built here.

use std::{
    io::{Cursor, Read, Write},
    sync::Mutex,
};

use evren_mcp_office::ods::{self, CellValue, Change, OdsError, ReadRequest, Written};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const FIXTURE: &[u8] = include_bytes!("fixtures/sinif-listesi.ods");
const MIME: &str = "application/vnd.oasis.opendocument.spreadsheet";

/// Only a few parsers may run at once, fewer than the tests that run at once.
static PARSER: Mutex<()> = Mutex::new(());

fn apply(bytes: &[u8], changes: &[Change]) -> Result<Written, OdsError> {
    let _turn = PARSER.lock().unwrap_or_else(|e| e.into_inner());
    ods::apply(bytes, changes)
}

fn list_sheets(bytes: &[u8]) -> Result<String, OdsError> {
    let _turn = PARSER.lock().unwrap_or_else(|e| e.into_inner());
    ods::list_sheets(bytes)
}

fn read_range(bytes: &[u8], request: &ReadRequest) -> Result<String, OdsError> {
    let _turn = PARSER.lock().unwrap_or_else(|e| e.into_inner());
    ods::read_range(bytes, request)
}

fn package(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(MIME.as_bytes()).unwrap();
    for (name, data) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn content(sheets: &str) -> String {
    let ns: String = ["office", "table", "text", "style", "drawing"]
        .iter()
        .map(|p| format!(" xmlns:{p}=\"urn:oasis:names:tc:opendocument:xmlns:{p}:1.0\""))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><office:document-content{ns} \
         xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" \
         xmlns:chart=\"urn:oasis:names:tc:opendocument:xmlns:chart:1.0\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\"><office:body><office:spreadsheet>\
         {sheets}</office:spreadsheet></office:body></office:document-content>"
    )
}

fn ods(sheets: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let content = content(sheets);
    let mut manifest = "<manifest:manifest xmlns:manifest=\
        \"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\">\
        <manifest:file-entry manifest:full-path=\"content.xml\"/>"
        .to_owned();
    for (name, _) in extra {
        manifest.push_str(&format!(
            "<manifest:file-entry manifest:full-path=\"{name}\"/>"
        ));
    }
    manifest.push_str("</manifest:manifest>");
    let mut parts = vec![
        ("content.xml", content.as_str()),
        ("META-INF/manifest.xml", manifest.as_str()),
    ];
    parts.extend_from_slice(extra);
    package(&parts)
}

fn sheet(name: &str, rows: &str) -> String {
    format!("<table:table table:name=\"{name}\"><table:table-column/>{rows}</table:table>")
}

fn row(cells: &str) -> String {
    format!("<table:table-row>{cells}</table:table-row>")
}

fn text(value: &str) -> String {
    format!(
        "<table:table-cell office:value-type=\"string\"><text:p>{value}</text:p></table:table-cell>"
    )
}

fn number(value: u32) -> String {
    format!(
        "<table:table-cell office:value-type=\"float\" office:value=\"{value}\">\
         <text:p>{value}</text:p></table:table-cell>"
    )
}

fn parts(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut file = zip.by_index(i).unwrap();
            let mut data = Vec::new();
            file.read_to_end(&mut data).unwrap();
            (file.name().unwrap().into_owned(), data)
        })
        .collect()
}

fn part(bytes: &[u8], name: &str) -> String {
    let data = parts(bytes).into_iter().find(|(n, _)| n == name).unwrap().1;
    String::from_utf8(data).unwrap().replace("&apos;", "'")
}

fn read(bytes: &[u8], sheet: &str, range: Option<&str>, formulas: bool) -> String {
    read_range(
        bytes,
        &ReadRequest {
            sheet: Some(sheet.to_owned()),
            range: range.map(str::to_owned),
            formulas,
        },
    )
    .unwrap()
}

fn set(sheet: &str, cell: &str, value: CellValue) -> Change {
    Change::SetCell {
        sheet: sheet.to_owned(),
        cell: cell.to_owned(),
        value,
    }
}

fn txt(value: &str) -> CellValue {
    CellValue::Text(value.to_owned())
}

fn change(bytes: &[u8], changes: &[Change]) -> Written {
    apply(bytes, changes).unwrap()
}

fn refused(bytes: &[u8], change: Change) -> String {
    apply(bytes, &[change]).unwrap_err().to_string()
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
fn lists_sheets_with_the_used_area() {
    let out = list_sheets(FIXTURE).unwrap();
    assert!(out.contains("Sayfa sayısı: 3"), "{out}");
    assert!(out.contains("1. 9-A Notları: A1:H8"), "{out}");
    assert!(out.contains("2. Devamsızlık: A1:C5"), "{out}");
    assert!(out.contains("3. Yoklama: A1:D4"), "{out}");
}

#[test]
fn reads_values_as_shown_and_formulas_on_request() {
    let plain = read(FIXTURE, "9-A Notları", Some("A3:H3"), false);
    assert!(
        plain.contains("3\t1\tDeneme Çağlar\t80\t90\t85,00\t14.09.2026\t%95\tGeçti"),
        "{plain}"
    );
    let with = read(FIXTURE, "9-A Notları", Some("E3"), true);
    assert!(with.contains("85,00 {=AVERAGE(C3:D3)}"), "{with}");
    let repeated = read(FIXTURE, "Yoklama", None, false);
    assert!(repeated.contains("2\tDeneme Çağlar\tVar\tVar\tVar\n"));
    assert!(repeated.contains("3\tTatil\tTatil\tTatil\tTatil\n4\tTatil"));
    assert!(!repeated.contains("\n5"));
}

#[test]
fn huge_repeats_give_bounded_output() {
    let file = ods(
        &sheet(
            "S",
            "<table:table-row table:number-rows-repeated=\"1048576\">\
             <table:table-cell table:number-columns-repeated=\"16384\" \
             office:value-type=\"string\"><text:p>x</text:p></table:table-cell></table:table-row>",
        ),
        &[],
    );
    let out = read(&file, "S", None, false);
    assert!(out.len() < 50_000, "{}", out.len());
    assert!(out.contains("Çıktı kısaltıldı"), "{out}");
    assert!(out.contains("Gösterilmeyen sütunlar var"), "{out}");
    let written = change(&file, &[set("S", "B2", txt("y"))]);
    let out = read(&written.bytes, "S", Some("A1:C3"), false);
    assert!(
        out.contains("1\tx\tx\tx\n2\tx\ty\tx\n3\tx\tx\tx\n"),
        "{out}"
    );
}

#[test]
fn splits_repeated_cells_and_rows_exactly() {
    let written = change(
        FIXTURE,
        &[
            set("Yoklama", "C2", txt("Yok")),
            set("Yoklama", "B4", txt("Gezi")),
            set("Yoklama", "Z100000", CellValue::Number(5.0)),
        ],
    );
    let out = read(&written.bytes, "Yoklama", Some("A1:D4"), false);
    assert!(out.contains("2\tDeneme Çağlar\tVar\tYok\tVar\n"), "{out}");
    assert!(out.contains("3\tTatil\tTatil\tTatil\tTatil\n4\tTatil\tGezi\tTatil\tTatil\n"));
    let far = read(&written.bytes, "Yoklama", Some("Y99999:Z100001"), false);
    assert!(far.contains("\n100000\t5\n"), "{far}");
    assert!(list_sheets(&written.bytes).unwrap().contains("A1:Z100000"));
}

#[test]
fn keeps_every_other_part_and_the_mimetype_first() {
    let written = change(FIXTURE, &[set("Yoklama", "A5", txt("x"))]);
    let before = parts(FIXTURE);
    let after = parts(&written.bytes);
    assert_eq!(after[0].0, "mimetype");
    let mut zip = ZipArchive::new(Cursor::new(&written.bytes)).unwrap();
    assert_eq!(
        zip.by_index(0).unwrap().compression(),
        CompressionMethod::Stored
    );
    assert_eq!(before.len(), after.len());
    for (name, data) in &before {
        if name != "content.xml" {
            assert!(after.contains(&(name.clone(), data.clone())), "{name}");
        }
    }
}

#[test]
fn keeps_the_type_of_each_value() {
    let written = change(
        FIXTURE,
        &[
            set("Yoklama", "A6", txt("00123")),
            set("Yoklama", "B6", CellValue::Number(2.5)),
            set("Yoklama", "C6", CellValue::Bool(true)),
            set(
                "Yoklama",
                "D6",
                CellValue::Date {
                    year: 2026,
                    month: 2,
                    day: 3,
                },
            ),
            set("Yoklama", "A7", txt(" iki  boşluk \n<ikinci> & satır\t.")),
        ],
    );
    let xml = part(&written.bytes, "content.xml");
    assert!(xml.contains("office:value-type=\"string\"><text:p>00123</text:p>"));
    assert!(xml.contains("office:value=\"2.5\""));
    assert!(xml.contains("office:boolean-value=\"true\""));
    assert!(xml.contains("office:date-value=\"2026-02-03\""));
    assert!(xml.contains("style:data-style-name=\"evren-date-format\""));
    let out = read(&written.bytes, "Yoklama", Some("A6:D7"), false);
    assert!(out.contains("6\t00123\t2,5\tDOĞRU\t03.02.2026\n"), "{out}");
    assert!(
        out.contains(" iki  boşluk \\n<ikinci> & satır\\t."),
        "{out}"
    );

    let cleared = change(&written.bytes, &[set("Yoklama", "A6", CellValue::Empty)]);
    assert!(!read(&cleared.bytes, "Yoklama", None, false).contains("00123"));
}

#[test]
fn never_shows_an_old_formula_result() {
    let written = change(
        FIXTURE,
        &[
            set("9-A Notları", "C3", CellValue::Number(10.0)),
            set(
                "9-A Notları",
                "B9",
                CellValue::Formula("=COUNTIF(H3:H7,\"Geçti\")".into()),
            ),
        ],
    );
    let out = read(&written.bytes, "9-A Notları", Some("A3:H9"), false);
    assert!(out.contains("=AVERAGE(C3:D3) (hesaplanmadı)"), "{out}");
    assert!(
        out.contains("=COUNTIF(H3:H7,\"Geçti\") (hesaplanmadı)"),
        "{out}"
    );
    assert!(!out.contains("85,00"), "{out}");
    assert!(written.summary.contains("yeniden hesaplanacak"));
    assert!(part(&written.bytes, "content.xml").contains("opendocument:xmlns:of:1.2\""));
    assert!(
        part(&written.bytes, "content.xml")
            .contains("table:formula=\"of:=COUNTIF([.H3:.H7];&quot;Geçti&quot;)\"")
    );
}

#[test]
fn adds_a_column_after_the_last_used_one() {
    let written = change(
        FIXTURE,
        &[Change::AddColumn {
            sheet: "9-A Notları".into(),
            header_row: 2,
            header: "Not".into(),
            values: vec![CellValue::Number(1.0), CellValue::Formula("E4*2".into())],
        }],
    );
    let out = read(&written.bytes, "9-A Notları", Some("I1:I5"), true);
    assert!(
        out.contains("2\tNot\n3\t1\n4\t=E4*2 (hesaplanmadı)\n"),
        "{out}"
    );
    assert!(written.summary.contains("Yeni sütun I"));
    let empty_header = apply(
        FIXTURE,
        &[Change::AddColumn {
            sheet: "9-A Notları".into(),
            header_row: 20,
            header: "Not".into(),
            values: Vec::new(),
        }],
    );
    assert!(matches!(empty_header, Err(OdsError::Refused(_))));
}

#[test]
fn keeps_comments_drawings_and_unknown_parts() {
    let cell = "<table:table-cell table:style-name=\"ce1\" table:content-validation-name=\"v\" \
        office:value-type=\"string\"><office:annotation><text:p>yorum</text:p></office:annotation>\
        <text:p>eski</text:p><draw:frame><draw:object xlink:href=\"./Object 1\"/></draw:frame>\
        </table:table-cell>";
    let file = ods(
        &sheet("S", &row(cell)),
        &[
            ("Object 1/content.xml", &content("")),
            ("Pictures/a.png", "png"),
            ("custom/unknown.bin", "keep"),
        ],
    );
    let written = change(&file, &[set("S", "A1", txt("yeni"))]);
    let xml = part(&written.bytes, "content.xml");
    assert!(xml.contains(
        "<office:annotation><text:p>yorum</text:p></office:annotation><text:p>yeni</text:p>\
         <draw:frame>"
    ));
    assert!(xml.contains("table:content-validation-name=\"v\""));
    assert!(xml.contains("table:style-name=\"ce1\""));
    assert!(!xml.contains("eski"));
    for name in [
        "Object 1/content.xml",
        "Pictures/a.png",
        "custom/unknown.bin",
    ] {
        assert_eq!(part(&written.bytes, name), part(&file, name), "{name}");
    }
}

fn linked() -> Vec<u8> {
    let formula = "<table:table-cell table:formula=\"of:=SUM([$'Veri'.A1:.A2])\" \
        office:value-type=\"float\" office:value=\"3\"><text:p>3</text:p></table:table-cell>";
    let chart = content("<chart:series chart:values-cell-range-address=\"Veri.$A$1:.$A$2\"/>");
    ods(
        &format!(
            "{}{}",
            sheet(
                "Özet",
                &row(&format!(
                    "{formula}<table:table-cell><draw:frame>\
                     <draw:object xlink:href=\"./Object 1\"/></draw:frame></table:table-cell>"
                ))
            ),
            sheet("Veri", &(row(&number(1)) + &row(&number(2))))
        ),
        &[("Object 1/content.xml", &chart)],
    )
}

#[test]
fn renaming_a_sheet_updates_formulas_and_charts() {
    let written = change(&linked(), &[rename("Veri", "Yeni Veri")]);
    let out = read(&written.bytes, "Özet", None, true);
    assert!(out.contains("SUM('Yeni Veri'!A1:A2)"), "{out}");
    assert!(part(&written.bytes, "Object 1/content.xml").contains("'Yeni Veri'.$A$1:.$A$2"));
    assert!(refused(&linked(), rename("Veri", "özet")).contains("zaten var"));
    assert!(refused(&linked(), rename("Veri", "a/b")).contains("Sayfa adı"));
    // Excel reserves "History", in any letter case.
    assert!(refused(&linked(), rename("Veri", "History")).contains("Sayfa adı"));
    let add = Change::AddSheet {
        name: "history".to_owned(),
    };
    assert!(refused(&linked(), add).contains("Sayfa adı"));
}

#[test]
fn deleting_a_sheet_checks_references_and_removes_its_objects() {
    assert!(refused(&linked(), delete("Veri")).contains("kullanıyor"));
    // The chart goes with its sheet, so its cached copy of the data does too.
    let written = change(&linked(), &[delete("Özet")]);
    let names: Vec<_> = parts(&written.bytes).into_iter().map(|p| p.0).collect();
    assert!(
        !names.iter().any(|n| n.starts_with("Object 1")),
        "{names:?}"
    );
    assert!(!part(&written.bytes, "META-INF/manifest.xml").contains("Object 1"));
    assert!(
        list_sheets(&written.bytes)
            .unwrap()
            .contains("Sayfa sayısı: 1")
    );
    assert!(refused(&written.bytes, delete("Veri")).contains("Son sayfa"));
}

#[test]
fn adds_sheets() {
    let written = change(
        FIXTURE,
        &[
            Change::AddSheet {
                name: "Yeni".into(),
            },
            set("Yeni", "B2", CellValue::Formula("Yoklama!A2".into())),
        ],
    );
    let out = read(&written.bytes, "Yeni", None, false);
    assert!(out.contains("=Yoklama!A2 (hesaplanmadı)"), "{out}");
}

#[test]
fn refuses_what_it_could_damage() {
    let one = row(&text("a"));
    let plain = sheet("S", &one);
    let edit = || set("S", "A1", txt("b"));
    let signed = ods(&plain, &[("META-INF/documentsignatures.xml", "<a/>")]);
    assert!(refused(&signed, edit()).contains("imzalı"));
    let macros = ods(&plain, &[("Basic/Standard/a.xml", "<a/>")]);
    assert!(refused(&macros, edit()).contains("makro"));
    let protected = ods(
        &plain.replace(
            "table:name=\"S\"",
            "table:name=\"S\" table:protected=\"true\"",
        ),
        &[],
    );
    assert!(refused(&protected, edit()).contains("korumalı"));
    let tracked = ods(&format!("<table:tracked-changes/>{plain}"), &[]);
    assert!(refused(&tracked, edit()).contains("değişiklik izleme"));
    let array = ods(
        &sheet(
            "S",
            &row(
                "<table:table-cell table:number-matrix-columns-spanned=\"2\" \
                  table:formula=\"of:=[.A2:.B2]\"/>",
            ),
        ),
        &[],
    );
    assert!(refused(&array, edit()).contains("dizi"));
    let external = ods(
        &sheet(
            "S",
            &row(
                "<table:table-cell table:formula=\"of:=['file:///x.ods'#$A.A1]\" \
                  office:value-type=\"float\" office:value=\"1\"/>",
            ),
        ),
        &[],
    );
    assert!(refused(&external, set("S", "B1", txt("b"))).contains("başka bir dosyadan"));
    let merged = change(FIXTURE, &[set("9-A Notları", "A1", txt("Başlık"))]);
    assert!(refused(&merged.bytes, set("9-A Notları", "B1", txt("b"))).contains("birleştirilmiş"));
    let indirect = ods(
        &(sheet(
            "S",
            &row("<table:table-cell table:formula=\"of:=INDIRECT(&quot;T.A1&quot;)\"/>"),
        ) + &sheet("T", &one)),
        &[],
    );
    assert!(refused(&indirect, rename("T", "U")).contains("INDIRECT"));

    assert_eq!(
        apply(FIXTURE, &[set("Yok", "A1", txt("b"))]),
        Err(OdsError::NoSheet)
    );
    assert_eq!(
        apply(FIXTURE, &[set("Yoklama", "1A", txt("b"))]),
        Err(OdsError::BadRange)
    );
    for value in [
        CellValue::Number(f64::NAN),
        txt("a\u{1}"),
        CellValue::Date {
            year: 2026,
            month: 2,
            day: 29,
        },
        CellValue::Formula("WEBSERVICE(A1)".into()),
    ] {
        assert!(apply(FIXTURE, &[set("Yoklama", "A9", value)]).is_err());
    }
    assert!(apply(FIXTURE, &[]).is_err());
}

#[test]
fn refuses_files_that_are_not_ods() {
    let xlsx = include_bytes!("fixtures/sinif-listesi.xlsx");
    assert_eq!(list_sheets(xlsx), Err(OdsError::NotOds));
    assert!(list_sheets(b"not a zip").is_err());
    assert!(list_sheets(&package(&[("content.xml", "<a/>")])).is_err());
}

#[test]
fn large_numbers_and_long_cells_reach_the_masking_layer_whole() {
    // Made up: an identity number and a mobile number.
    let percent = "<table:table-cell office:value-type=\"percentage\" \
                   office:value=\"10000000146\"><text:p>1000000014600%</text:p></table:table-cell>";
    let grouped = "<table:table-cell office:value-type=\"float\" office:value=\"5321234567\">\
                   <text:p>5.321.234.567,00</text:p></table:table-cell>";
    // The limit of one cell falls inside the number.
    let long = text(&format!("{} 10000000146 son", "a ".repeat(147)));
    let bytes = ods(&sheet("S", &row(&format!("{percent}{grouped}{long}"))), &[]);
    let shown = read(&bytes, "S", None, false);
    assert!(shown.contains("\t10000000146\t5321234567\t"), "{shown}");
    assert!(!shown.contains("100000…") && shown.contains('…'), "{shown}");
}
