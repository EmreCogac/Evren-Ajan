use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
};

use evren_mcp_office::{
    limits::{Kind, RunError, inspect},
    word::{
        WordError,
        read::{ReadOptions, read},
        write::{
            Align, Block, Edit, LOOKS_LOST, NewDocument, Run, Table, Text, create, edit,
            edit_described, loses_looks,
        },
    },
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const FIXTURE: &[u8] = include_bytes!("fixtures/tutanak.docx");

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

/// A package with parts a writer could easily lose.
fn rich(body: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let document = format!("<w:document {NS}><w:body>{body}<w:sectPr/></w:body></w:document>");
    let header = format!("<w:hdr {NS}><w:p><w:r><w:t>Başlık Kurumu</w:t></w:r></w:p></w:hdr>");
    let mut parts = vec![
        (
            "[Content_Types].xml",
            r#"<Types><Override ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<R><Relationship Type="x/officeDocument" Target="word/document.xml"/></R>"#,
        ),
        ("word/document.xml", document.as_str()),
        (
            "word/_rels/document.xml.rels",
            r#"<R><Relationship Type="x/header" Target="header1.xml"/><Relationship Type="x/settings" Target="settings.xml"/></R>"#,
        ),
        ("word/header1.xml", header.as_str()),
        ("word/media/image1.png", "not really a png"),
        ("word/charts/chart1.xml", "<c:chart/>"),
        ("word/comments.xml", "<comments/>"),
        ("customXml/item1.xml", "<item/>"),
    ];
    if !extra.iter().any(|(name, _)| *name == "word/settings.xml") {
        parts.push(("word/settings.xml", "<settings/>"));
    }
    parts.extend_from_slice(extra);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in parts {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn parts(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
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

/// The tests share the process-wide parser slots, so wait for a free one.
fn retry<T>(mut work: impl FnMut() -> Result<T, WordError>) -> Result<T, WordError> {
    loop {
        match work() {
            Err(WordError::Run(RunError::Busy)) => std::thread::yield_now(),
            result => return result,
        }
    }
}

fn text_of(bytes: &[u8]) -> String {
    retry(|| read(bytes, ReadOptions::default())).unwrap().text
}

fn change(bytes: &[u8], change: &Edit) -> Result<Vec<u8>, WordError> {
    retry(|| edit(bytes, change))
}

/// Applies the change and checks that only `part` differs.
fn changed_only(bytes: &[u8], part: &str, what: &Edit) -> (Vec<u8>, String) {
    let out = change(bytes, what).unwrap();
    let (before, after) = (parts(bytes), parts(&out));
    assert!(before.keys().eq(after.keys()));
    for (name, data) in &before {
        assert_eq!(data != &after[name], name == part, "{name}");
    }
    let xml = String::from_utf8(after[part].clone()).unwrap();
    (out, xml)
}

fn replace(find: &str, with: &str) -> Edit {
    Edit::ReplaceText {
        find: find.into(),
        replace: with.into(),
    }
}

const SPLIT: &str = r#"<w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t xml:space="preserve">Sayın Vel</w:t></w:r><w:proofErr w:type="spellStart"/><w:r><w:rPr><w:b/></w:rPr><w:t>i</w:t></w:r><w:bookmarkStart w:id="1" w:name="yer"/><w:r><w:t xml:space="preserve">miz, hoş geldiniz</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#;

#[test]
fn creates_an_official_document() {
    let document: NewDocument = NewDocument {
        blocks: vec![
            Block::Heading {
                level: 1,
                text: "TOPLANTI TUTANAĞI".into(),
                align: Align::Center,
            },
            Block::Paragraph {
                text: Text::Runs(vec![
                    Run {
                        text: "Konu: ".into(),
                        bold: true,
                        italic: false,
                    },
                    Run {
                        text: "Şube <öğretmenler> & veliler\tİÇ\nğüşıöç".into(),
                        bold: false,
                        italic: true,
                    },
                ]),
                align: Align::Justify,
                first_line_indent_cm: None,
            },
            Block::List {
                numbered: false,
                items: vec!["madde".into()],
            },
            Block::List {
                numbered: true,
                items: vec!["bir".into(), "iki".into()],
            },
            Block::List {
                numbered: true,
                items: vec!["yeniden bir".into()],
            },
            Block::Table(Table {
                rows: vec![vec!["Ad".into(), "İmza".into()], vec!["Işık".into()]],
                header: true,
                ..Table::default()
            }),
            Block::PageBreak,
            Block::Paragraph {
                text: "Ek".into(),
                align: Align::Right,
                first_line_indent_cm: None,
            },
        ],
        ..NewDocument::default()
    };
    let bytes = create(&document).unwrap();
    assert_eq!(inspect(&bytes).unwrap().kind, Kind::Docx);
    let text = text_of(&bytes);
    for expected in [
        "[1] # TOPLANTI TUTANAĞI\n",
        "[2] Konu: Şube <öğretmenler> & veliler\tİÇ\n    ğüşıöç\n",
        "[3] - madde\n",
        "[4] 1. bir\n[5] 2. iki\n[6] 1. yeniden bir\n",
        "[7] tablo\n  1) Ad | İmza\n  2) Işık | \n",
        "[sayfa sonu]",
        "Ek\n",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in {text}");
    }
    let parts = parts(&bytes);
    let part = |name: &str| String::from_utf8(parts[name].clone()).unwrap();
    let styles = part("word/styles.xml");
    for expected in ["Times New Roman", r#"<w:sz w:val="24"/>"#, "tr-TR"] {
        assert!(styles.contains(expected));
    }
    assert!(part("word/document.xml").contains(r#"<w:pgSz w:w="11906" w:h="16838"/>"#));
    // A new document can be edited again.
    let again = change(&bytes, &replace("yeniden bir", "son")).unwrap();
    assert!(text_of(&again).contains("1. son"));
}

#[test]
fn rejects_bad_input_for_new_and_edited_documents() {
    let one = |block| {
        create(&NewDocument {
            blocks: vec![block],
            ..NewDocument::default()
        })
    };
    for block in [
        Block::Heading {
            level: 0,
            text: "a".into(),
            align: Align::Left,
        },
        Block::Paragraph {
            text: "a\u{0}".into(),
            align: Align::Left,
            first_line_indent_cm: None,
        },
        Block::Paragraph {
            text: "a".repeat(600_000).as_str().into(),
            align: Align::Left,
            first_line_indent_cm: None,
        },
        Block::Table(Table::default()),
        Block::Table(Table {
            rows: vec![vec!["a".into(); 64]],
            ..Table::default()
        }),
    ] {
        assert_eq!(one(block), Err(WordError::BadInput));
    }
    for bad in [replace("", "a"), replace("a", "\u{fffc}")] {
        assert_eq!(edit(FIXTURE, &bad), Err(WordError::BadInput));
    }
}

#[test]
fn replaces_text_split_across_runs_and_keeps_the_rest() {
    let bytes = rich(SPLIT, &[]);
    let (out, xml) = changed_only(
        &bytes,
        "word/document.xml",
        &replace("Velimiz, hoş", "Öğrencimiz,\t<yine> & hoş"),
    );
    assert!(text_of(&out).contains("Sayın Öğrencimiz,\t<yine> & hoş geldiniz"));
    for kept in [
        r#"<w:jc w:val="both"/>"#,
        r#"<w:proofErr w:type="spellStart"/>"#,
        r#"<w:bookmarkStart w:id="1" w:name="yer"/>"#,
        "<w:rPr><w:b/></w:rPr>",
        "<w:sectPr/>",
    ] {
        assert!(xml.contains(kept), "lost {kept} in {xml}");
    }
    // Headers are searched too, and only that part changes.
    let (out, _) = changed_only(&bytes, "word/header1.xml", &replace("Kurumu", "Okulu"));
    assert!(text_of(&out).contains("[üstbilgi] Başlık Okulu"));
}

#[test]
fn edits_the_fixture() {
    let (out, _) = changed_only(
        FIXTURE,
        "word/document.xml",
        &replace("Kararlar", "Alınan Kararlar"),
    );
    assert!(text_of(&out).contains("## Alınan Kararlar\n"));
    assert_eq!(
        change(FIXTURE, &replace("Öğretmen", "x")),
        Err(WordError::Ambiguous)
    );
    assert_eq!(
        change(FIXTURE, &replace("yok böyle", "x")),
        Err(WordError::NotFound)
    );
    // Overlapping matches count.
    let twice = rich("<w:p><w:r><w:t>aaa</w:t></w:r></w:p>", &[]);
    assert_eq!(
        change(&twice, &replace("aa", "b")),
        Err(WordError::Ambiguous)
    );
}

#[test]
fn refuses_to_replace_across_content_it_would_disturb() {
    let run = |t: &str| format!("<w:r><w:t>{t}</w:t></w:r>");
    let (a, b) = (run("ab"), run("cd"));
    let inside = |middle: &str| format!("<w:p>{a}{middle}{b}</w:p>");
    let cases = [
        inside(r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#),
        inside("<w:r><w:drawing/></w:r>"),
        inside("<w:del><w:r><w:delText>z</w:delText></w:r></w:del>"),
        inside(r#"<w:r><w:br w:type="page"/></w:r>"#),
    ];
    for body in cases {
        let bytes = rich(&body, &[]);
        assert_eq!(
            change(&bytes, &replace("abcd", "x")),
            Err(WordError::NotFound),
            "{body}"
        );
    }
    for marker in [
        r#"<w:commentRangeStart w:id="1"/>"#,
        r#"<w:commentRangeEnd w:id="1"/>"#,
        r#"<w:r><w:commentReference w:id="1"/></w:r>"#,
    ] {
        let bytes = rich(&inside(marker), &[]);
        assert_eq!(
            change(&bytes, &replace("abcd", "x")),
            Err(WordError::AcrossComment),
            "{marker}"
        );
        // A match on one side of the edge is fine and keeps the marker.
        let (_, xml) = changed_only(&bytes, "word/document.xml", &replace("cd", "x"));
        assert!(xml.contains(marker), "{xml}");
    }
    let locked = [
        format!("<w:p>{a}<w:hyperlink>{b}</w:hyperlink></w:p>"),
        format!("<w:p><w:ins>{a}{b}</w:ins></w:p>"),
        format!(r#"<w:p><w:fldSimple w:instr="DATE">{a}{b}</w:fldSimple></w:p>"#),
        format!(
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:p><w:p>{a}{b}</w:p><w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
        ),
        format!(
            "<w:p><w:r><mc:AlternateContent><mc:Fallback><w:pict><w:txbxContent><w:p>{a}{b}</w:p></w:txbxContent></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>"
        ),
        format!(
            "<w:sdt><w:sdtPr><w:dataBinding/></w:sdtPr><w:sdtContent><w:p>{a}{b}</w:p></w:sdtContent></w:sdt>"
        ),
    ];
    for body in locked {
        let bytes = rich(&body, &[]);
        assert_eq!(
            change(&bytes, &replace("abcd", "x")),
            Err(WordError::Unpreservable),
            "{body}"
        );
    }
}

#[test]
fn refuses_protected_signed_and_macro_documents() {
    let body = "<w:p><w:r><w:t>metin</w:t></w:r></w:p>";
    let what = replace("metin", "x");
    let settings = format!(
        r#"<w:settings {NS}><w:documentProtection w:edit="readOnly" w:enforcement="1"/></w:settings>"#
    );
    let protected = rich(body, &[("word/settings.xml", &settings)]);
    assert_eq!(change(&protected, &what), Err(WordError::Protected));
    let signed = rich(body, &[("_xmlsignatures/sig1.xml", "<s/>")]);
    assert_eq!(change(&signed, &what), Err(WordError::Signed));
    let macros = rich(body, &[("word/vbaProject.bin", "x")]);
    assert_eq!(change(&macros, &what), Err(WordError::Macros));
}

#[test]
fn sets_and_inserts_paragraphs() {
    let text = Text::from("Yeni metin");
    let (out, xml) = changed_only(
        FIXTURE,
        "word/document.xml",
        &Edit::SetParagraph {
            block: 1,
            text: text.clone(),
        },
    );
    assert!(text_of(&out).contains("[1] # Yeni metin\n"), "{xml}");

    let bytes = rich(SPLIT, &[]);
    let (out, xml) = changed_only(
        &bytes,
        "word/document.xml",
        &Edit::SetParagraph {
            block: 1,
            text: text.clone(),
        },
    );
    assert!(text_of(&out).contains("[1] Yeni metin\n"));
    assert!(xml.contains(r#"w:name="yer""#) && xml.contains(r#"<w:jc w:val="both"/>"#));

    let insert = |after, like| Edit::InsertParagraph {
        after,
        text: "Eklenen".into(),
        like,
        align: Align::Center,
    };
    let original = text_of(FIXTURE);
    let list = original
        .lines()
        .find(|l| l.ends_with("] - Ders programının görüşülmesi"))
        .unwrap();
    let number: usize = list[1..list.find(']').unwrap()].parse().unwrap();
    let out = change(FIXTURE, &insert(number, Some(number))).unwrap();
    assert!(text_of(&out).contains(&format!("[{}] - Eklenen\n", number + 1)));
    let out = change(FIXTURE, &insert(0, None)).unwrap();
    assert!(text_of(&out).contains("[1] Eklenen\n[2] # "));
    assert_eq!(
        change(FIXTURE, &insert(999, None)),
        Err(WordError::NoSuchTarget)
    );

    let picture = rich("<w:p><w:r><w:drawing/><w:t>a</w:t></w:r></w:p>", &[]);
    let set = Edit::SetParagraph { block: 1, text };
    assert_eq!(change(&picture, &set), Err(WordError::Unpreservable));
}

#[test]
fn sets_table_cells() {
    let original = text_of(FIXTURE);
    let line = original.lines().find(|l| l.ends_with("] tablo")).unwrap();
    let block: usize = line[1..line.find(']').unwrap()].parse().unwrap();
    let cell = |row, column| Edit::SetCell {
        block,
        row,
        column,
        text: "İmzaladı".into(),
    };
    let (out, _) = changed_only(FIXTURE, "word/document.xml", &cell(4, 3));
    assert!(text_of(&out).contains("  4) Örnek Işık | Öğretmen | İmzaladı\n"));
    for (row, column) in [(0, 1), (9, 1), (1, 4)] {
        assert_eq!(
            change(FIXTURE, &cell(row, column)),
            Err(WordError::NoSuchTarget)
        );
    }
    let nested = rich(
        "<w:tbl><w:tr><w:tc><w:tbl/><w:p/></w:tc></w:tr></w:tbl>",
        &[],
    );
    let set = Edit::SetCell {
        block: 1,
        row: 1,
        column: 1,
        text: "x".into(),
    };
    assert_eq!(change(&nested, &set), Err(WordError::Unpreservable));
}

#[test]
fn damaged_input_never_panics() {
    let what = replace("Kararlar", "x");
    for at in (0..FIXTURE.len()).step_by(29) {
        let mut damaged = FIXTURE.to_vec();
        damaged[at] ^= 0x55;
        let _ = change(&damaged, &what);
    }
}

#[test]
fn large_empty_tables_can_still_be_created() {
    let document = NewDocument {
        blocks: vec![Block::Table(Table {
            rows: vec![vec!["".into(); 20]; 1000],
            ..Table::default()
        })],
        ..NewDocument::default()
    };
    assert_eq!(
        inspect(&create(&document).unwrap()).unwrap().kind,
        Kind::Docx
    );
}

#[test]
fn refuses_unfamiliar_markup_and_inserting_into_generated_content() {
    let body = "<w:p><w:r><w:t>metin</w:t></w:r></w:p>";
    let mut other = parts(&rich(body, &[]));
    let xml = String::from_utf8(other["word/document.xml"].clone()).unwrap();
    let renamed = xml.replace("w:", "x:").replace("xmlns:w=", "xmlns:x=");
    other.insert("word/document.xml".into(), renamed.into_bytes());
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in other {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    let renamed = zip.finish().unwrap().into_inner();
    assert!(text_of(&renamed).contains("metin"));
    assert_eq!(
        change(&renamed, &replace("metin", "x")),
        Err(WordError::Unpreservable)
    );

    let bound = rich(
        &format!(
            "<w:sdt><w:sdtPr><w:dataBinding/></w:sdtPr><w:sdtContent>{body}</w:sdtContent></w:sdt>"
        ),
        &[],
    );
    let insert = Edit::InsertParagraph {
        after: 1,
        text: "x".into(),
        like: None,
        align: Align::Left,
    };
    assert_eq!(change(&bound, &insert), Err(WordError::Unpreservable));
}

#[test]
fn edits_are_described_by_strict_json() {
    let parsed: Edit = serde_json::from_str(
        r#"{"action":"set_cell","block":2,"row":1,"column":1,"text":[{"text":"a","bold":true}]}"#,
    )
    .unwrap();
    assert!(matches!(parsed, Edit::SetCell { block: 2, .. }));
    let document: NewDocument = serde_json::from_str(
        r#"{"blocks":[{"type":"heading","level":1,"text":"a","align":"center"},{"type":"page_break"}]}"#,
    )
    .unwrap();
    assert_eq!(document.blocks.len(), 2);
    for bad in [
        r#"{"action":"replace_text","find":"a","replace":"b","path":"c"}"#,
        r#"{"action":"delete_all"}"#,
    ] {
        assert!(serde_json::from_str::<Edit>(bad).is_err(), "{bad}");
    }
}

#[test]
fn copied_formatting_stays_in_schema_order_and_bookmarks_survive() {
    let body = r#"<w:p><w:pPr><w:keepNext/><w:jc w:val="both"/><w:outlineLvl w:val="2"/></w:pPr><w:r><w:t>model</w:t></w:r></w:p>"#;
    let (_, xml) = changed_only(
        &rich(body, &[]),
        "word/document.xml",
        &Edit::InsertParagraph {
            after: 1,
            text: "yeni".into(),
            like: Some(1),
            align: Align::Center,
        },
    );
    assert!(xml.contains(
        r#"<w:p><w:pPr><w:keepNext/><w:jc w:val="center"/><w:outlineLvl w:val="2"/></w:pPr>"#
    ));

    let cell = rich(
        r#"<w:tbl><w:tr><w:tc><w:p/><w:p><w:bookmarkStart w:id="1" w:name="a"/></w:p></w:tc></w:tr></w:tbl>"#,
        &[],
    );
    let set = Edit::SetCell {
        block: 1,
        row: 1,
        column: 1,
        text: "x".into(),
    };
    assert_eq!(change(&cell, &set), Err(WordError::Unpreservable));
}

#[test]
fn a_change_says_when_runs_with_other_looks_would_lose_them() {
    const MIXED: &str = r#"<w:p><w:r><w:t xml:space="preserve">Bu </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>kalın</w:t></w:r></w:p>"#;
    const SAME: &str = r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Bu </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>kalın</w:t></w:r></w:p>"#;
    const CELL: &str = r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t xml:space="preserve">Bu </w:t></w:r></w:p><w:p><w:r><w:rPr><w:i/></w:rPr><w:t>eğik</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let set = Edit::SetParagraph {
        block: 1,
        text: Text::from("Yeni"),
    };

    let mixed = rich(MIXED, &[]);
    assert_eq!(loses_looks(&mixed, &set), Ok(true));
    let edited = edit_described(&mixed, &set).unwrap();
    assert_eq!(edited.note.as_deref(), Some(LOOKS_LOST));
    assert!(text_of(&edited.bytes).contains("Yeni"));

    // The same look everywhere loses nothing, so nothing is said.
    let same = rich(SAME, &[]);
    assert_eq!(loses_looks(&same, &set), Ok(false));
    assert_eq!(edit_described(&same, &set).unwrap().note, None);

    // A cell loses the look of its second paragraph too, which goes away.
    let cell = Edit::SetCell {
        block: 1,
        row: 1,
        column: 1,
        text: "Yeni".into(),
    };
    assert_eq!(loses_looks(&rich(CELL, &[]), &cell), Ok(true));

    // An insert overwrites nothing.
    let insert = Edit::InsertParagraph {
        after: 1,
        text: Text::from("Ek"),
        like: None,
        align: Align::Left,
    };
    assert_eq!(loses_looks(&mixed, &insert), Ok(false));
    assert_eq!(edit_described(&mixed, &insert).unwrap().note, None);
}
