//! `table_create` through the server, and the other table tools on its output.

use std::collections::HashMap;

use evren_mcp_office::{
    create::{self, Format, Sheet, Value as Cell},
    excel, ods,
    server::{Failure, OfficeFiles, Server},
};
use serde_json::{Value, json};

#[derive(Default)]
struct Files(HashMap<String, Vec<u8>>);

impl OfficeFiles for Files {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, Failure> {
        self.0.get(path).cloned().ok_or_else(|| "yok".into())
    }

    fn write(&mut self, path: &str, content: &[u8]) -> Result<(), Failure> {
        self.0.insert(path.to_owned(), content.to_vec());
        Ok(())
    }
}

/// The text and whether it is a failure.
fn ask(
    files: &mut Files,
    method: &str,
    name: &str,
    arguments: Value,
    exists: bool,
) -> (String, bool) {
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": method,
        "params": { "name": name, "arguments": arguments, "exists": exists } });
    // The tests run side by side and share the few parser slots.
    loop {
        let reply = Server::builtin()
            .handle(request.to_string().as_bytes(), files)
            .unwrap();
        let reply: Value = serde_json::from_slice(&reply).unwrap();
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        if !text.contains("hâlâ işleniyor") {
            return (
                text.to_owned(),
                reply["result"]["isError"].as_bool().unwrap(),
            );
        }
        std::thread::yield_now();
    }
}

fn grades(path: &str) -> Value {
    json!({ "path": path, "sheets": [{
        "name": "9-A & Notlar",
        "header": ["Okul No", "Ad Soyad", "1. Sınav", "2. Sınav", "Ortalama", "Tarih", "TC", "Telefon"],
        "rows": [
            ["001", "Deneme Çağlar <1>", 80, 90, "=AVERAGE(C2:D2)", "14.09.2026", "10000000146", "05550000000"],
            ["002", "'=Örnek  Işık", 55.5, null, "=IF(COUNT(C3:D3)<2,\"Eksik\",AVERAGE(C3:D3))", "2026-09-15", "00000000000", true],
        ],
        "formats": [null, null, "0.00", "0.00", "#,##0.00", null],
        "widths": [null, 30],
        "landscape": true,
    }, { "name": "Özet", "header": ["Ortalama", "Ücret"],
         "rows": [["=AVERAGE('9-A & Notlar'!E2:E3)", 1250]], "formats": [null, "#,##0.00 \"TL\""] }] })
}

#[test]
fn both_formats_are_created_read_and_edited() {
    for path in ["liste.xlsx", "liste.ods"] {
        let mut files = Files::default();
        let (summary, failed) = ask(
            &mut files,
            "evren/summary",
            "table_create",
            grades(path),
            false,
        );
        assert!(!failed, "{summary}");
        for expected in [
            "Yeni tablo dosyası oluşturulacak",
            "yatay",
            "2. satır: \"001\" | \"Deneme Çağlar <1>\" | 80 | 90 | =AVERAGE(C2:D2) (formül)",
            "3. satır: \"002\" | \"=Örnek  Işık\" | 55.5 | (boş)",
            "14.09.2026 (tarih)",
            "3. sütunun sayı biçimi: 0.00",
            "2. sütunun genişliği: 30",
        ] {
            assert!(summary.contains(expected), "{expected}\n{summary}");
        }
        assert!(files.0.is_empty(), "a summary writes nothing");

        let (done, failed) = ask(
            &mut files,
            "tools/call",
            "table_create",
            grades(path),
            false,
        );
        assert!(!failed, "{done}");
        let (read, failed) = ask(
            &mut files,
            "tools/call",
            "table_read",
            json!({ "path": path }),
            true,
        );
        assert!(!failed, "{read}");
        for expected in ["001", "05550000000", "10000000146", "Özet", "14.09.2026"] {
            assert!(read.contains(expected), "{expected}\n{read}");
        }
        let (read, _) = ask(
            &mut files,
            "tools/call",
            "table_read",
            json!({ "path": path, "sheet": "9-A & Notlar", "formulas": true }),
            true,
        );
        assert!(
            read.contains("AVERAGE(C2:D2)") && read.contains("=Örnek  Işık"),
            "{read}"
        );

        for (tool, mut arguments) in [
            (
                "table_write_cells",
                json!({ "sheet": "9-A & Notlar", "cells": [
                { "cell": "D3", "value": 70 }, { "cell": "B4", "value": "Yeni" } ] }),
            ),
            (
                "table_add_column",
                json!({ "sheet": "9-A & Notlar", "header_row": 1,
                "header": "Not", "values": ["=E2", "=E3"] }),
            ),
            ("table_add_sheet", json!({ "name": "Ek" })),
            (
                "table_rename_sheet",
                json!({ "sheet": "9-A & Notlar", "name": "Sınıf" }),
            ),
            ("table_delete_sheet", json!({ "sheet": "Ek" })),
        ] {
            arguments["path"] = json!(path);
            let (text, failed) = ask(&mut files, "tools/call", tool, arguments, true);
            assert!(!failed, "{path} {tool}: {text}");
        }
        let (read, _) = ask(
            &mut files,
            "tools/call",
            "table_read",
            json!({ "path": path, "sheet": "Özet", "formulas": true }),
            true,
        );
        assert!(
            read.contains("Sınıf"),
            "the reference follows the new name: {read}"
        );
        // Excel reserves "History", in any letter case, for adding and renaming too.
        for (tool, arguments) in [
            (
                "table_add_sheet",
                json!({ "path": path, "name": "History" }),
            ),
            (
                "table_rename_sheet",
                json!({ "path": path, "sheet": "Özet", "name": "history" }),
            ),
        ] {
            let (text, failed) = ask(&mut files, "tools/call", tool, arguments, true);
            assert!(failed, "{path} {tool} must refuse History: {text}");
        }
    }
}

#[test]
fn an_existing_file_is_replaced_only_when_asked() {
    let mut files = Files::default();
    files.0.insert("a.xlsx".to_owned(), b"old".to_vec());
    let mut arguments = json!({ "path": "a.xlsx", "sheets": [{ "name": "S", "header": ["A"] }] });
    for method in ["evren/summary", "tools/call"] {
        let (text, failed) = ask(&mut files, method, "table_create", arguments.clone(), true);
        assert!(failed && text.contains("replace: true"), "{text}");
    }
    assert_eq!(files.0["a.xlsx"], b"old");
    arguments["replace"] = json!(true);
    let (text, _) = ask(
        &mut files,
        "evren/summary",
        "table_create",
        arguments.clone(),
        true,
    );
    assert!(text.starts_with("DİKKAT:"), "{text}");
    let (text, failed) = ask(&mut files, "tools/call", "table_create", arguments, true);
    assert!(!failed && text.contains("/geri"), "{text}");
}

#[test]
fn wrong_descriptions_are_refused_before_anything_is_written() {
    let sheet = |extra: Value| {
        let mut base = json!({ "name": "S", "header": ["A", "B"] });
        for (key, value) in extra.as_object().unwrap() {
            base[key] = value.clone();
        }
        json!({ "path": "a.xlsx", "sheets": [base] })
    };
    let cases = [
        json!({ "path": "a.csv", "sheets": [] }),
        json!({ "path": "a.xlsx", "sheets": [] }),
        json!({ "path": "a.xlsx", "sheets": [{ "name": "S" }] }),
        json!({ "path": "a.xlsx", "sheets": [{ "name": "S", "header": [] }] }),
        json!({ "path": "a.xlsx", "sheets": [{ "name": "a/b", "header": ["A"] }] }),
        json!({ "path": "a.xlsx", "sheets": [{ "name": "History", "header": ["A"] }] }),
        json!({ "path": "a.xlsx", "sheets": [{ "name": "  ", "header": ["A"] }] }),
        sheet(json!({ "rows": [["a\rb"]] })),
        sheet(json!({ "rows": [[1234567890123456_u64]] })),
        json!({ "path": "a.xlsx", "sheets": [{ "name": "S", "header": ["A"] }, { "name": "s", "header": ["A"] }] }),
        sheet(json!({ "rows": [[1, 2, 3]] })),
        sheet(json!({ "rows": [["=WEBSERVICE(\"http://x.invalid\")"]] })),
        sheet(json!({ "rows": [["=[1]S!A1"]] })),
        sheet(json!({ "rows": [["=Baska!A1"]] })),
        sheet(json!({ "rows": [["31.02.2026"]] })),
        sheet(json!({ "rows": [["a\u{1}b"]] })),
        sheet(json!({ "formats": ["0;[Red]0"] })),
        sheet(json!({ "widths": [-1] })),
        sheet(json!({ "extra": 1 })),
        sheet(json!({ "rows": vec![json!([1, 2]); 5001] })),
    ];
    for path in ["a.xlsx", "a.ods"] {
        for case in &cases {
            let mut case = case.clone();
            if case["path"] == "a.xlsx" {
                case["path"] = json!(path);
            }
            let mut files = Files::default();
            for method in ["evren/summary", "tools/call"] {
                let (text, failed) = ask(&mut files, method, "table_create", case.clone(), false);
                assert!(failed, "{case} accepted: {text}");
                assert!(!text.contains("x.invalid"), "no content in errors: {text}");
            }
            assert!(files.0.is_empty());
        }
    }
}

#[test]
fn size_limits_count_cells_and_characters() {
    let sheet = |columns: usize, rows: usize, text: &str| Sheet {
        name: "S".to_owned(),
        header: vec![Cell::Text("A".to_owned()); columns],
        rows: vec![vec![Cell::Text(text.to_owned()); columns]; rows],
        ..Sheet::default()
    };
    for format in [Format::Xlsx, Format::Ods] {
        assert!(create::create(format, &[sheet(100, 199, "")]).is_ok());
        assert!(create::create(format, &[sheet(100, 200, "")]).is_err());
        assert!(create::create(format, &[sheet(101, 0, "")]).is_err());
        assert!(create::create(format, &[sheet(1, 100, &"a".repeat(800))]).is_err());
        let many = vec![sheet(1, 0, ""); 21];
        assert!(create::create(format, &many).is_err());
    }
}

#[test]
fn the_packages_are_the_same_every_time_and_open_with_the_readers() {
    let sheets = [Sheet {
        name: "S".to_owned(),
        header: vec![Cell::Text("A".to_owned())],
        rows: vec![vec![Cell::Text("  iki  boşluk\tve\nsatır ".to_owned())]],
        ..Sheet::default()
    }];
    let xlsx = create::create(Format::Xlsx, &sheets).unwrap();
    let ods = create::create(Format::Ods, &sheets).unwrap();
    assert_eq!(xlsx, create::create(Format::Xlsx, &sheets).unwrap());
    assert_eq!(ods, create::create(Format::Ods, &sheets).unwrap());
    assert!(excel::read::list_sheets(&xlsx).unwrap().contains('S'));
    assert!(ods::list_sheets(&ods).unwrap().contains('S'));
    assert_eq!(&ods[30..38], b"mimetype");
}

#[test]
fn a_date_is_shown_as_a_date_in_the_header_and_in_a_number_column() {
    let sheets = [Sheet {
        name: "S".to_owned(),
        header: vec![Cell::Date(2026, 9, 14)],
        rows: vec![vec![Cell::Date(2026, 9, 15)]],
        formats: vec![Some("0.00".to_owned())],
        ..Sheet::default()
    }];
    for format in [Format::Xlsx, Format::Ods] {
        let bytes = create::create(format, &sheets).unwrap();
        let request = |formulas| excel::read::ReadRequest {
            sheet: Some("S".to_owned()),
            range: None,
            formulas,
        };
        let read = match format {
            Format::Xlsx => excel::read::read_range(&bytes, &request(false)).unwrap(),
            Format::Ods => ods::read_range(
                &bytes,
                &ods::ReadRequest {
                    sheet: Some("S".to_owned()),
                    range: None,
                    formulas: false,
                },
            )
            .unwrap(),
        };
        assert!(
            read.contains("14.09.2026") || read.contains("2026-09-14"),
            "{read}"
        );
        assert!(
            read.contains("15.09.2026") || read.contains("2026-09-15"),
            "{read}"
        );
    }
}
