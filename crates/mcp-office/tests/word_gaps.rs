//! What official letters and minutes need: page layout, page numbers,
//! signature blocks, growing tables and repeated headers.

use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
};

use evren_mcp_office::{
    limits::RunError,
    word::{
        WordError,
        read::{ReadOptions, read},
        write::{Edit, NewDocument, Table, create, edit, edit_described},
    },
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml""#;

fn retry<T>(mut work: impl FnMut() -> Result<T, WordError>) -> Result<T, WordError> {
    loop {
        match work() {
            Err(WordError::Run(RunError::Busy)) => std::thread::yield_now(),
            result => return result,
        }
    }
}

fn package(body: &str, extra: &[(&str, &str, String)]) -> Vec<u8> {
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
            format!(
                r#"<w:document {NS}><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:left="850" w:right="850"/></w:sectPr></w:body></w:document>"#
            ),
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

fn parts(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut entry = zip.by_index(i).unwrap();
            let mut data = String::new();
            entry.read_to_string(&mut data).unwrap();
            (entry.name().unwrap().into_owned(), data)
        })
        .collect()
}

fn text_of(bytes: &[u8]) -> String {
    retry(|| read(bytes, ReadOptions::default())).unwrap().text
}

fn change(bytes: &[u8], what: &Edit) -> Result<Vec<u8>, WordError> {
    retry(|| edit(bytes, what))
}

fn json(value: &str) -> Edit {
    serde_json::from_str(value).unwrap()
}

/// Changes the document and checks that only the main part differs, and only
/// by one inserted piece, which is returned.
fn inserted(bytes: &[u8], what: &Edit) -> (Vec<u8>, String) {
    let out = change(bytes, what).unwrap();
    let (before, after) = (parts(bytes), parts(&out));
    assert!(before.keys().eq(after.keys()));
    for (name, data) in &before {
        assert_eq!(data != &after[name], name == "word/document.xml", "{name}");
    }
    let (old, new) = (&before["word/document.xml"], &after["word/document.xml"]);
    let head = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let added = new.len() - old.len();
    // Markup repeats, so the first difference may lie inside what was added.
    let at = (0..=head)
        .rev()
        .filter(|&at| new.is_char_boundary(at) && new.is_char_boundary(at + added))
        .find(|&at| old.as_bytes()[at..] == new.as_bytes()[at + added..])
        .expect("only an insertion");
    // Prefer a cut at the start of an element.
    let at = (0..=at)
        .rev()
        .filter(|&i| new.as_bytes()[i] == b'<')
        .find(|&i| {
            new.is_char_boundary(i + added)
                && old.as_bytes()[..i] == new.as_bytes()[..i]
                && old.as_bytes()[i..] == new.as_bytes()[i + added..]
        })
        .unwrap_or(at);
    (out, new[at..at + added].to_owned())
}

#[test]
fn an_official_letter_has_the_chosen_layout() {
    let document: NewDocument = serde_json::from_str(
        r#"{
            "margin_cm": 1.5,
            "paragraph_spacing_pt": 0,
            "line_spacing": 1.15,
            "page_numbers": {},
            "blocks": [
                {"type": "paragraph", "text": "Metin.", "align": "justify", "first_line_indent_cm": 1.25},
                {"type": "table", "borders": false, "column_widths": [3, 1],
                 "column_align": ["left", "center"],
                 "rows": [["", "Ali ÖRNEK\nOkul Müdürü"], [{"text": "x", "align": "right"}]]}
            ]
        }"#,
    )
    .unwrap();
    let out = create(&document).unwrap();
    let all = parts(&out);
    let body = &all["word/document.xml"];
    for wanted in [
        r#"<w:pgMar w:top="850" w:right="850" w:bottom="850" w:left="850" w:header="425" w:footer="425""#,
        r#"<w:footerReference w:type="default" r:id="rId3"/>"#,
        r#"<w:pgSz w:w="11906" w:h="16838"/>"#,
        r#"<w:pPr><w:ind w:firstLine="708"/><w:jc w:val="both"/></w:pPr>"#,
        r#"<w:top w:val="nil"/>"#,
        r#"<w:insideV w:val="nil"/>"#,
        r#"<w:tblCellMar><w:left w:w="0" w:type="dxa"/>"#,
        // 10206 twips of text width, split three to one.
        r#"<w:gridCol w:w="7654"/><w:gridCol w:w="2551"/>"#,
        r#"<w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">Ali ÖRNEK</w:t><w:br/>"#,
        r#"<w:jc w:val="right"/></w:pPr><w:r><w:t xml:space="preserve">x</w:t>"#,
    ] {
        assert!(body.contains(wanted), "{wanted} missing in {body}");
    }
    assert!(all["word/styles.xml"].contains(r#"<w:spacing w:after="0" w:line="276""#));
    let footer = &all["word/footer1.xml"];
    for wanted in [
        r#"<w:jc w:val="right"/>"#,
        "> PAGE </w:instrText>",
        "> NUMPAGES </w:instrText>",
        "<w:t>/</w:t>",
    ] {
        assert!(footer.contains(wanted), "{footer}");
    }
    assert!(all["word/_rels/document.xml.rels"].contains(r#"Target="footer1.xml""#));
    assert!(all["[Content_Types].xml"].contains("/word/footer1.xml"));
    assert!(text_of(&out).contains("[altbilgi] 1/1"));
    // The footer's fields cannot be overwritten by a text replacement.
    let over = json(r#"{"action":"replace_text","find":"1/1","replace":"9"}"#);
    assert_eq!(change(&out, &over), Err(WordError::NotFound));
}

#[test]
fn layout_defaults_stay_and_page_numbers_can_be_plain() {
    let plain: NewDocument =
        serde_json::from_str(r#"{"blocks":[{"type":"paragraph","text":"a"}]}"#).unwrap();
    let all = parts(&create(&plain).unwrap());
    assert!(all["word/document.xml"].contains(r#"w:left="1417" w:header="708""#));
    assert!(all["word/styles.xml"].contains(r#"<w:spacing w:after="120" w:line="240""#));
    assert!(all["word/styles.xml"].contains(r#"<w:spacing w:before="240"/>"#));
    assert!(!all.contains_key("word/footer1.xml"));

    let numbered: NewDocument =
        serde_json::from_str(r#"{"page_numbers":{"total":false,"align":"center"},"blocks":[]}"#)
            .unwrap();
    let all = parts(&create(&numbered).unwrap());
    assert!(
        all["word/footer1.xml"].contains("PAGE") && !all["word/footer1.xml"].contains("NUMPAGES")
    );
}

#[test]
fn absurd_layout_is_refused() {
    for bad in [
        r#"{"blocks":[],"margin_cm":-1}"#,
        r#"{"blocks":[],"margin_cm":50}"#,
        r#"{"blocks":[],"paragraph_spacing_pt":1000}"#,
        r#"{"blocks":[],"line_spacing":0}"#,
        r#"{"blocks":[],"margin":1}"#,
        r#"{"blocks":[{"type":"table","rows":[["a"]],"colour":1}]}"#,
        r#"{"blocks":[{"type":"table","rows":[[{"text":"a","bold":true}]]}]}"#,
    ] {
        assert!(serde_json::from_str::<NewDocument>(bad).is_err(), "{bad}");
    }
    for bad in [
        r#"{"blocks":[],"margin_cm":0.1}"#,
        r#"{"blocks":[],"margin_cm":6}"#,
        r#"{"blocks":[{"type":"table","rows":[["a","b"]],"column_widths":[1]}]}"#,
        r#"{"blocks":[{"type":"table","rows":[["a"]],"column_widths":[0]}]}"#,
        r#"{"blocks":[{"type":"table","rows":[["a"]],"column_align":["left","left"]}]}"#,
        r#"{"blocks":[{"type":"table","rows":[[]]}]}"#,
    ] {
        let document: NewDocument = serde_json::from_str(bad).unwrap();
        assert_eq!(create(&document), Err(WordError::BadInput), "{bad}");
    }
}

#[test]
fn a_long_table_repeats_its_header_row() {
    let document = NewDocument {
        blocks: vec![evren_mcp_office::word::write::Block::Table(Table {
            rows: (0..100).map(|i| vec![i.to_string().into()]).collect(),
            header: true,
            ..Table::default()
        })],
        ..NewDocument::default()
    };
    let body = parts(&create(&document).unwrap())
        .remove("word/document.xml")
        .unwrap();
    assert_eq!(body.matches("<w:tblHeader/>").count(), 1);
}

const HEADER_ROW: &str = r#"<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>Ad</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Görev</w:t></w:r></w:p></w:tc></w:tr>"#;
const DATA_ROW: &str = r#"<w:tr w14:paraId="0A1B2C3D" w:rsidR="00AA"><w:trPr><w:cantSplit/><w:trPrChange w:id="9" w:author="a"><w:trPr/></w:trPrChange></w:trPr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/><w:shd w:fill="EEEEEE"/></w:tcPr><w:p w14:paraId="11111111"><w:pPr><w:jc w:val="center"/><w:rPr><w:sz w:val="20"/></w:rPr></w:pPr><w:bookmarkStart w:id="4" w:name="kisi"/><w:ins w:id="5" w:author="a"><w:r><w:rPr><w:b/><w:sz w:val="20"/></w:rPr><w:t>Ayşe</w:t></w:r></w:ins><w:bookmarkEnd w:id="4"/></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>Öğretmen</w:t></w:r></w:p></w:tc></w:tr>"#;

fn table_document(rows: &str) -> Vec<u8> {
    package(
        &format!("<w:tbl><w:tblPr/><w:tblGrid/>{rows}</w:tbl><w:p/>"),
        &[],
    )
}

#[test]
fn rows_are_added_with_the_look_of_a_neighbour() {
    let bytes = table_document(&format!("{HEADER_ROW}{DATA_ROW}"));
    let add =
        json(r#"{"action":"insert_rows","block":1,"after":2,"rows":[["Ali","Müdür"],["Işık"]]}"#);
    let (out, xml) = inserted(&bytes, &add);
    assert!(text_of(&out).contains("  3) Ali | Müdür\n  4) Işık | \n"));
    for wanted in [
        "<w:trPr><w:cantSplit/></w:trPr>",
        r#"<w:shd w:fill="EEEEEE"/>"#,
        r#"<w:pPr><w:jc w:val="center"/></w:pPr>"#,
        r#"<w:rPr><w:b/><w:sz w:val="20"/></w:rPr>"#,
    ] {
        assert!(xml.contains(wanted), "{wanted} missing in {xml}");
    }
    for unwanted in [
        "Ayşe",
        "bookmark",
        "w14:",
        "rsid",
        "w:ins",
        "trPrChange",
        "tblHeader",
        "w:id=",
    ] {
        assert!(!xml.contains(unwanted), "{unwanted} copied: {xml}");
    }
    // Right after the header row, the data row below is the model.
    let first = json(r#"{"action":"insert_rows","block":1,"after":1,"rows":[["Ali"]]}"#);
    let (out, xml) = inserted(&bytes, &first);
    assert!(xml.contains("cantSplit") && !xml.contains("tblHeader"));
    assert!(text_of(&out).contains("  2) Ali | \n"));
    // Before everything, using an explicit model.
    let top = json(r#"{"action":"insert_rows","block":1,"after":0,"like":2,"rows":[["Ali"]]}"#);
    assert!(text_of(&change(&bytes, &top).unwrap()).contains("  1) Ali | \n  2) Ad | Görev\n"));
}

fn add_row(rows: &str, after: usize) -> Result<Vec<u8>, WordError> {
    let what = json(&format!(
        r#"{{"action":"insert_rows","block":1,"after":{after},"rows":[["x"]]}}"#
    ));
    change(&table_document(rows), &what)
}

#[test]
fn rows_that_would_need_guessing_are_refused() {
    let cell = |properties: &str, content: &str| {
        format!("<w:tc><w:tcPr>{properties}</w:tcPr>{content}</w:tc>")
    };
    let row = |cells: &str| format!("<w:tr>{cells}</w:tr>");
    let plain = cell("", "<w:p/>");
    let start = row(&cell(r#"<w:vMerge w:val="restart"/>"#, "<w:p/>"));
    let rest = row(&cell("<w:vMerge/>", "<w:p/>"));
    let merged = format!("{start}{rest}");
    // Inside a merge, or from a merged row.
    assert_eq!(add_row(&merged, 1), Err(WordError::MergedCells));
    assert_eq!(add_row(&merged, 2), Err(WordError::MergedCells));
    // Below a finished merge a plain row can still be the model.
    let below = format!("{merged}{}", row(&plain));
    let what = json(r#"{"action":"insert_rows","block":1,"after":2,"like":3,"rows":[["x"]]}"#);
    assert!(change(&table_document(&below), &what).is_ok());

    for complex in [
        row(&cell("", "<w:tbl/><w:p/>")),
        row(&cell(
            "",
            "<w:sdt><w:sdtContent><w:p/></w:sdtContent></w:sdt>",
        )),
        row(&cell(r#"<w:hMerge w:val="restart"/>"#, "<w:p/>")),
        format!(
            "<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>",
            row(&plain)
        ),
        format!("<w:tr><w:sdt><w:sdtContent>{plain}</w:sdtContent></w:sdt></w:tr>"),
    ] {
        assert_eq!(
            add_row(&complex, 1),
            Err(WordError::ComplexRow),
            "{complex}"
        );
    }
    for tracked in [
        format!(r#"<w:ins w:id="1" w:author="a">{}</w:ins>"#, row(&plain)),
        row(&cell(r#"<w:cellIns w:id="1" w:author="a"/>"#, "<w:p/>")),
        row(&cell(
            "",
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:p>"#,
        )),
    ] {
        assert_eq!(
            add_row(&tracked, 1),
            Err(WordError::Unpreservable),
            "{tracked}"
        );
    }
    assert_eq!(add_row(&row(&plain), 5), Err(WordError::NoSuchTarget));
    let two = json(r#"{"action":"insert_rows","block":1,"after":1,"rows":[["a","b"]]}"#);
    assert_eq!(
        change(&table_document(&row(&plain)), &two),
        Err(WordError::TooManyCells(1))
    );
    let none = json(r#"{"action":"insert_rows","block":1,"after":1,"rows":[]}"#);
    assert_eq!(
        change(&table_document(&row(&plain)), &none),
        Err(WordError::BadInput)
    );
    // Horizontal merges are copied as they are.
    let wide = row(&cell(r#"<w:gridSpan w:val="2"/>"#, "<w:p/>"));
    let out = add_row(&wide, 1).unwrap();
    assert_eq!(
        parts(&out)["word/document.xml"].matches("gridSpan").count(),
        2
    );
}

#[test]
fn a_table_is_added_at_the_chosen_place() {
    let paragraph = "<w:p><w:r><w:t>önce</w:t></w:r></w:p>";
    let existing = "<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>";
    let bytes = package(&format!("{paragraph}{existing}{paragraph}"), &[]);
    let add = |after| {
        json(&format!(
            r#"{{"action":"insert_table","after":{after},"table":{{"rows":[["a","b"]],"header":true}}}}"#
        ))
    };
    let body_after = |after| {
        let out = change(&bytes, &add(after)).unwrap();
        let mut all = parts(&out);
        let xml = all.remove("word/document.xml").unwrap();
        (out, xml)
    };
    // Tables never touch each other.
    let (_, xml) = body_after(1);
    assert!(
        xml.contains("önce</w:t></w:r></w:p><w:tbl><w:tblPr>"),
        "{xml}"
    );
    assert!(xml.contains("</w:tbl><w:p/><w:tbl><w:tr>"), "{xml}");
    // The width follows the section's 1.5 cm margins: 10206 twips in two.
    assert!(xml.contains(r#"<w:gridCol w:w="5103"/>"#), "{xml}");
    let (_, xml) = body_after(2);
    assert!(xml.contains("</w:tbl><w:p/><w:tbl><w:tblPr>"), "{xml}");
    assert!(xml.contains("</w:tbl><w:p><w:r>"), "{xml}");
    let (out, xml) = body_after(3);
    assert!(xml.contains("</w:tbl><w:p/><w:sectPr>"), "{xml}");
    assert!(text_of(&out).contains("[4] tablo\n  1) a | b\n"));
    let (out, _) = body_after(0);
    assert!(text_of(&out).starts_with("[1] tablo\n  1) a | b\n"));
    assert_eq!(change(&bytes, &add(9)), Err(WordError::NoSuchTarget));
    let field = package(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:p>"#,
        &[],
    );
    assert_eq!(change(&field, &add(1)), Err(WordError::Unpreservable));
}

fn header(kind: &str, paragraphs: &str) -> String {
    format!("<w:{kind} {NS}>{paragraphs}</w:{kind}>")
}

fn paragraph(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn replace(find: &str) -> Edit {
    Edit::ReplaceText {
        find: find.into(),
        replace: "YENİ".into(),
    }
}

#[test]
fn identical_copies_of_a_header_change_together() {
    let same = paragraph("Örnek Okulu");
    let extra = |second: String| {
        [
            ("header", "header1.xml", header("hdr", &same)),
            // Other paragraphs may differ between the copies.
            (
                "header",
                "header2.xml",
                header("hdr", &format!("{second}{}", paragraph("son"))),
            ),
        ]
    };
    let bytes = package("<w:p/>", &extra(same.clone()));
    let done = retry(|| edit_described(&bytes, &replace("Okulu"))).unwrap();
    assert!(
        done.note.as_deref().is_some_and(|n| n.contains("2 kopya")),
        "{done:?}"
    );
    let (before, after) = (parts(&bytes), parts(&done.bytes));
    for (name, data) in &before {
        assert_eq!(
            data != &after[name],
            name.starts_with("word/header"),
            "{name}"
        );
    }
    assert!(
        after["word/header1.xml"].contains("YENİ") && after["word/header2.xml"].contains("YENİ")
    );

    let single = retry(|| edit_described(&bytes, &replace("son"))).unwrap();
    assert_eq!(single.note, None);

    for differing in [
        "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Örnek Okulu</w:t></w:r></w:p>".to_owned(),
        paragraph("Başka Okulu"),
    ] {
        let bytes = package("<w:p/>", &extra(differing));
        assert_eq!(
            change(&bytes, &replace("Okulu")),
            Err(WordError::DifferingCopies)
        );
    }
    // A header and the body, a header and a footer, or twice in one part.
    let in_body = package(&same, &extra(same.clone()));
    assert_eq!(
        change(&in_body, &replace("Okulu")),
        Err(WordError::Ambiguous)
    );
    let mixed = package(
        "<w:p/>",
        &[
            ("header", "header1.xml", header("hdr", &same)),
            ("footer", "footer1.xml", header("ftr", &same)),
        ],
    );
    assert_eq!(change(&mixed, &replace("Okulu")), Err(WordError::Ambiguous));
    let twice = package("<w:p/>", &extra(format!("{same}{same}")));
    assert_eq!(change(&twice, &replace("Okulu")), Err(WordError::Ambiguous));
}

#[test]
fn a_match_hidden_by_a_comment_still_counts() {
    let body = format!(
        r#"<w:p><w:r><w:t>Ok</w:t></w:r><w:commentRangeStart w:id="1"/><w:r><w:t>ul</w:t></w:r></w:p>{}"#,
        paragraph("Okul")
    );
    assert_eq!(
        change(&package(&body, &[]), &replace("Okul")),
        Err(WordError::Ambiguous)
    );
}
