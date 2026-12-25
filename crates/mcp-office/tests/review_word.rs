//! Regressions found by the independent review of the Word code.

use std::io::{Cursor, Read, Write};

use evren_mcp_office::{
    limits::RunError,
    word::{
        WordError,
        read::{ReadOptions, read},
        write::{Align, Edit, edit},
    },
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

fn retry<T>(mut work: impl FnMut() -> Result<T, WordError>) -> Result<T, WordError> {
    loop {
        match work() {
            Err(WordError::Run(RunError::Busy)) => std::thread::yield_now(),
            result => return result,
        }
    }
}

fn document(body: &str, extra: &[(&str, &str, String)]) -> Vec<u8> {
    let mut rels = String::from("<R>");
    let mut parts = vec![
        (
            "[Content_Types].xml".to_owned(),
            r#"<Types><Override ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_owned(),
        ),
        (
            "_rels/.rels".to_owned(),
            r#"<R><Relationship Type="x/officeDocument" Target="word/document.xml"/></R>"#.to_owned(),
        ),
        (
            "word/document.xml".to_owned(),
            format!("<w:document {NS}><w:body>{body}<w:sectPr/></w:body></w:document>"),
        ),
    ];
    for (kind, name, content) in extra {
        rels.push_str(&format!(
            "<Relationship Type=\"x/{kind}\" Target=\"{name}\"/>"
        ));
        parts.push((format!("word/{name}"), content.clone()));
    }
    rels.push_str("</R>");
    parts.push(("word/_rels/document.xml.rels".to_owned(), rels));
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in parts {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn text_of(bytes: &[u8]) -> String {
    retry(|| read(bytes, ReadOptions::default())).unwrap().text
}

fn body_of(bytes: &[u8]) -> String {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

fn item(num: u32, level: u32, text: &str) -> String {
    format!(
        "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{num}\"/></w:numPr></w:pPr>\
         <w:r><w:t>{text}</w:t></w:r></w:p>"
    )
}

fn numbering() -> (&'static str, &'static str, String) {
    let level = |ilvl: u32, format: &str, text: &str| {
        format!(
            "<w:lvl w:ilvl=\"{ilvl}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{format}\"/>\
             <w:lvlText w:val=\"{text}\"/></w:lvl>"
        )
    };
    let xml = format!(
        "<w:numbering {NS}><w:abstractNum w:abstractNumId=\"0\">{}{}{}</w:abstractNum>\
         <w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\
         <w:num w:numId=\"2\"><w:abstractNumId w:val=\"0\"/></w:num>\
         <w:num w:numId=\"3\"><w:abstractNumId w:val=\"0\"/><w:lvlOverride w:ilvl=\"0\">\
         <w:startOverride w:val=\"1\"/></w:lvlOverride></w:num></w:numbering>",
        level(0, "decimal", "%1."),
        level(1, "lowerLetter", "%2)"),
        level(2, "upperRoman", "%1.%3"),
    );
    ("numbering", "numbering.xml", xml)
}

#[test]
fn list_numbers_are_the_ones_word_shows() {
    let table = format!(
        "<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>",
        item(1, 0, "tablo")
    );
    let body = [
        item(1, 0, "bir"),
        item(1, 1, "alt"),
        item(1, 1, "alt iki"),
        item(1, 2, "roma"),
        table,
        item(2, 0, "devam"),
        item(3, 0, "yeniden"),
        item(3, 0, "sonraki"),
    ]
    .concat();
    let text = text_of(&document(&body, &[numbering()]));
    for wanted in [
        "1. bir",
        "a) alt\n",
        "b) alt iki",
        "1.I roma",
        "2. tablo",
        "3. devam",
        "1. yeniden",
        "2. sonraki",
    ] {
        assert!(text.contains(wanted), "{wanted} missing in:\n{text}");
    }
}

#[test]
fn an_absurd_list_pattern_is_cut() {
    let pattern = "x".repeat(100_000);
    let xml = format!(
        "<w:numbering {NS}><w:abstractNum w:abstractNumId=\"0\"><w:lvl w:ilvl=\"0\">\
         <w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"{pattern}\"/></w:lvl></w:abstractNum>\
         <w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num></w:numbering>"
    );
    let bytes = document(&item(1, 0, "bir"), &[("numbering", "numbering.xml", xml)]);
    assert!(text_of(&bytes).chars().count() < 200);
}

#[test]
fn footnotes_marked_as_normal_are_read() {
    let notes = format!(
        "<w:footnotes {NS}><w:footnote w:type=\"separator\" w:id=\"0\"><w:p/></w:footnote>\
         <w:footnote w:type=\"normal\" w:id=\"1\"><w:p><w:r><w:t>kaynak notu</w:t></w:r></w:p>\
         </w:footnote></w:footnotes>"
    );
    let bytes = document("<w:p/>", &[("footnotes", "footnotes.xml", notes)]);
    let text = text_of(&bytes);
    assert!(text.contains("[dipnot 1] kaynak notu"), "{text}");
}

#[test]
fn a_bar_in_a_cell_does_not_look_like_a_column_break() {
    let cell = |t: &str| format!("<w:tc><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:tc>");
    let body = format!("<w:tbl><w:tr>{}{}</w:tr></w:tbl>", cell("a|b"), cell("c"));
    let text = text_of(&document(&body, &[]));
    assert!(text.contains("a\\|b | c"), "{text}");
}

fn insert(after: usize) -> Edit {
    Edit::InsertParagraph {
        after,
        text: "YENİ".into(),
        like: None,
        align: Align::Left,
    }
}

const PLAIN: &str = "<w:p><w:r><w:t>eski</w:t></w:r></w:p>";

#[test]
fn inserting_first_stays_outside_wrappers_around_the_first_block() {
    for (open, close) in [
        (
            "<w:sdt><w:sdtPr><w:dataBinding w:xpath=\"/a\"/></w:sdtPr><w:sdtContent>",
            "</w:sdtContent></w:sdt>",
        ),
        ("<w:ins w:id=\"1\" w:author=\"a\">", "</w:ins>"),
    ] {
        let bytes = document(&format!("{open}{PLAIN}{close}"), &[]);
        let out = retry(|| edit(&bytes, &insert(0))).unwrap();
        let body = body_of(&out);
        assert!(
            body.find("YENİ").unwrap() < body.find(open).unwrap(),
            "{body}"
        );
    }
}

#[test]
fn nothing_is_inserted_inside_a_table_wrapper_word_regenerates() {
    let body = format!(
        "<w:sdt><w:sdtPr><w:dataBinding w:xpath=\"/a\"/></w:sdtPr><w:sdtContent>\
         <w:tbl><w:tr><w:tc>{PLAIN}</w:tc></w:tr></w:tbl></w:sdtContent></w:sdt>"
    );
    let bytes = document(&body, &[]);
    assert_eq!(
        retry(|| edit(&bytes, &insert(1))).unwrap_err(),
        WordError::Unpreservable
    );
}
