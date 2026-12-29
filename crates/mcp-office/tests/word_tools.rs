//! `word_create` and `word_edit` through the server, with every option.

use std::collections::HashMap;

use evren_mcp_office::server::{Failure, OfficeFiles, Server};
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
fn ask(files: &mut Files, method: &str, name: &str, mut arguments: Value) -> (String, bool) {
    arguments["path"] = json!("a.docx");
    let exists = files.0.contains_key("a.docx");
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

fn run(files: &mut Files, name: &str, arguments: Value) -> String {
    let (text, failed) = ask(files, "tools/call", name, arguments);
    assert!(!failed, "{text}");
    text
}

fn read(files: &mut Files) -> String {
    run(files, "word_read", json!({}))
}

fn letter() -> Value {
    json!({
        "blocks": [
            { "type": "paragraph", "text": "Bir", "first_line_indent_cm": 1.25 },
            { "type": "table", "header": true, "rows": [["Ad", "Not"], ["Deneme", "90"]],
              "column_widths": [1, 3], "column_align": ["left", "right"] },
            { "type": "paragraph", "text": "İki" },
            { "type": "table", "borders": false,
              "rows": [[{ "text": "İmza", "align": "center" }]] },
        ],
        "margin_cm": 2,
        "paragraph_spacing_pt": 0,
        "line_spacing": 1.5,
        "page_numbers": { "total": true, "align": "right" },
    })
}

#[test]
fn every_new_document_option_is_shown_and_written() {
    let mut files = Files::default();
    let (summary, failed) = ask(&mut files, "evren/summary", "word_create", letter());
    assert!(!failed, "{summary}");
    for expected in [
        "kenar boşluğu 2 cm",
        "paragraf aralığı 0 pt",
        "satır aralığı 1.5 kat",
        "sayfa numarası (1/3, sağa dayalı)",
        "ilk satır girintili",
        "ilk satır başlık",
        "sütun genişlik oranları 1:3",
        "sütun hizaları: sola dayalı, sağa dayalı",
        "kenarlıksız",
        "İmza (ortalı)",
    ] {
        assert!(summary.contains(expected), "{expected}\n{summary}");
    }
    run(&mut files, "word_create", letter());
    assert!(read(&mut files).contains("Deneme"));
}

#[test]
fn settings_outside_their_range_never_reach_the_user() {
    let mut files = Files::default();
    for (name, value) in [
        ("margin_cm", json!(0.2)),
        ("margin_cm", json!(6)),
        ("line_spacing", json!(9)),
        ("paragraph_spacing_pt", json!(-1)),
        ("page_numbers", json!({ "size": 1 })),
        (
            "blocks",
            json!([{ "type": "table", "rows": [["a"]], "column_widths": [0] }]),
        ),
    ] {
        let mut arguments = letter();
        arguments[name] = value;
        let (text, failed) = ask(&mut files, "evren/summary", "word_create", arguments);
        assert!(failed, "{name}: {text}");
    }
}

#[test]
fn rows_and_tables_are_added_to_an_existing_document() {
    let mut files = Files::default();
    run(&mut files, "word_create", letter());
    let rows = json!({ "action": "insert_rows", "block": 2, "after": 0, "rows": [["Yeni", "1"]] });
    let (summary, _) = ask(&mut files, "evren/summary", "word_edit", rows.clone());
    assert!(
        summary.contains("ilk satırdan önce") && summary.contains("Yeni | 1"),
        "{summary}"
    );
    run(&mut files, "word_edit", rows);
    let table = json!({ "action": "insert_table", "after": 1,
        "table": { "type": "table", "borders": false, "rows": [["Ek tablo"]] } });
    let (summary, _) = ask(&mut files, "evren/summary", "word_edit", table.clone());
    assert!(
        summary.contains("kenarlıksız") && summary.contains("Ek tablo"),
        "{summary}"
    );
    run(&mut files, "word_edit", table);
    let text = read(&mut files);
    assert!(text.contains("Yeni") && text.contains("Ek tablo"), "{text}");
}

#[test]
fn a_list_of_changes_uses_the_numbers_that_were_read_and_is_all_or_nothing() {
    let mut files = Files::default();
    let blocks: Vec<Value> = ["A", "B", "C"]
        .iter()
        .map(|text| json!({ "type": "paragraph", "text": text }))
        .collect();
    run(&mut files, "word_create", json!({ "blocks": blocks }));
    let changes = json!({ "changes": [
        { "action": "insert_paragraph", "after": 1, "text": "bir" },
        { "action": "insert_paragraph", "after": 2, "text": "iki" },
        { "action": "insert_paragraph", "after": 1, "text": "bir-iki" },
        { "action": "set_paragraph", "block": 3, "text": "C yeni" },
    ] });
    let (summary, failed) = ask(&mut files, "evren/summary", "word_edit", changes.clone());
    assert!(!failed, "{summary}");
    for expected in ["4 değişiklik", "bir-iki", "iki", "C yeni"] {
        assert!(summary.contains(expected), "{expected}\n{summary}");
    }
    run(&mut files, "word_edit", changes);
    let text = read(&mut files);
    let order: Vec<usize> = ["] A", "] bir\n", "] bir-iki", "] B", "] iki", "] C yeni"]
        .iter()
        .map(|part| text.find(part).unwrap_or_else(|| panic!("{part}: {text}")))
        .collect();
    assert!(order.is_sorted(), "{text}");

    let before = files.0["a.docx"].clone();
    let (text, failed) = ask(
        &mut files,
        "tools/call",
        "word_edit",
        json!({ "changes": [
            { "action": "set_paragraph", "block": 1, "text": "değişti" },
            { "action": "set_paragraph", "block": 99, "text": "yok" },
        ] }),
    );
    assert!(failed && text.starts_with("2. değişiklik"), "{text}");
    assert_eq!(files.0["a.docx"], before);
}

#[test]
fn unclear_change_lists_are_refused() {
    let mut files = Files::default();
    run(&mut files, "word_create", letter());
    let one = json!({ "action": "set_paragraph", "block": 1, "text": "x" });
    for arguments in [
        json!({ "changes": [] }),
        json!({ "changes": vec![one.clone(); 51] }),
        json!({ "changes": [one.clone()], "action": "set_paragraph" }),
        json!({ "changes": [one.clone(),
            { "action": "insert_paragraph", "after": 1, "text": "x", "like": 1 }] }),
        json!({}),
    ] {
        let (text, failed) = ask(&mut files, "evren/summary", "word_edit", arguments);
        assert!(failed, "{text}");
    }
}

#[test]
fn one_change_of_a_list_never_overwrites_another() {
    let mut files = Files::default();
    run(&mut files, "word_create", letter());
    let before = files.0["a.docx"].clone();
    let set = |text: &str| json!({ "action": "set_paragraph", "block": 1, "text": text });
    let cell = json!({ "action": "set_cell", "block": 2, "row": 2, "column": 1, "text": "x" });
    let replace = |find: &str| json!({ "action": "replace_text", "find": find, "replace": "y" });
    for changes in [
        vec![set("a"), set("b")],
        vec![cell.clone(), cell.clone()],
        vec![set("a"), replace("Bir")],
        vec![replace("Deneme"), cell.clone()],
    ] {
        let (text, failed) = ask(
            &mut files,
            "tools/call",
            "word_edit",
            json!({ "changes": changes }),
        );
        assert!(failed, "{text}");
        assert_eq!(files.0["a.docx"], before);
    }
    // The same table, but another cell, is fine.
    run(
        &mut files,
        "word_edit",
        json!({ "changes": [replace("90"), cell, set("Yeni")] }),
    );
    let text = read(&mut files);
    assert!(
        text.contains("Yeni") && text.contains('x') && text.contains('y'),
        "{text}"
    );
}

#[test]
fn a_change_naming_another_file_is_refused() {
    let mut files = Files::default();
    run(&mut files, "word_create", letter());
    let change = json!({ "action": "set_paragraph", "block": 1, "text": "x", "path": "b.docx" });
    let (text, failed) = ask(
        &mut files,
        "evren/summary",
        "word_edit",
        json!({ "changes": [change] }),
    );
    assert!(failed, "{text}");
}

#[test]
fn the_question_names_formatting_and_alignment() {
    let mut files = Files::default();
    run(&mut files, "word_create", letter());
    let insert = json!({ "action": "insert_paragraph", "after": 1, "like": 1, "align": "right",
        "text": [{ "text": "Not: ", "bold": true }, { "text": "ek", "italic": true }] });
    let (summary, failed) = ask(&mut files, "evren/summary", "word_edit", insert.clone());
    assert!(!failed, "{summary}");
    for expected in [
        "sağa dayalı",
        "biçim 1. bloktan",
        "[kalın: \"Not: \"]",
        "[italik: \"ek\"]",
    ] {
        assert!(summary.contains(expected), "{expected}\n{summary}");
    }
    run(&mut files, "word_edit", insert);
}

#[test]
fn the_question_and_the_result_say_when_bold_or_italic_words_would_turn_plain() {
    let mut files = Files::default();
    run(
        &mut files,
        "word_create",
        json!({ "blocks": [
            { "type": "paragraph", "text": [{ "text": "Bu " }, { "text": "kalın", "bold": true }] },
            { "type": "paragraph", "text": "Düz" },
        ] }),
    );
    let set = |block: u64| json!({ "action": "set_paragraph", "block": block, "text": "Yeni" });
    let sentence = "kalın ya da eğik sözcükler düz yazıya dönebilir";

    let (summary, failed) = ask(&mut files, "evren/summary", "word_edit", set(1));
    assert!(!failed, "{summary}");
    assert!(summary.contains(sentence), "{summary}");
    let (summary, failed) = ask(&mut files, "evren/summary", "word_edit", set(2));
    assert!(!failed, "{summary}");
    assert!(!summary.contains(sentence), "{summary}");

    let (result, failed) = ask(&mut files, "tools/call", "word_edit", set(1));
    assert!(!failed, "{result}");
    assert!(result.contains(sentence), "{result}");
}
