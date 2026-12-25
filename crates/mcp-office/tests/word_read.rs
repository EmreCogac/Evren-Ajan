use std::io::{Cursor, Write};

use evren_mcp_office::{
    limits::RunError,
    word::{
        WordError,
        read::{Document, ReadOptions, read},
    },
};
use zip::{ZipWriter, write::SimpleFileOptions};

const FIXTURE: &[u8] = include_bytes!("fixtures/tutanak.docx");

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

fn docx(body: &str, extra: &[(&str, &str, String)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |name: &str, text: String| {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    };
    add(
        "[Content_Types].xml",
        r#"<Types><Override ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.into(),
    );
    add(
        "_rels/.rels",
        r#"<R><Relationship Type="x/officeDocument" Target="word/document.xml"/></R>"#.into(),
    );
    add(
        "word/document.xml",
        format!("<w:document {NS}><w:body>{body}</w:body></w:document>"),
    );
    let rels: String = extra
        .iter()
        .map(|(kind, name, _)| format!(r#"<Relationship Type="x/{kind}" Target="{name}"/>"#))
        .collect();
    add("word/_rels/document.xml.rels", format!("<R>{rels}</R>"));
    for (_, name, inner) in extra {
        add(
            &format!("word/{name}"),
            format!("<w:root {NS}>{inner}</w:root>"),
        );
    }
    zip.finish().unwrap().into_inner()
}

/// The tests share the process-wide parser slots, so wait for a free one.
fn open(bytes: &[u8], options: ReadOptions) -> Result<Document, WordError> {
    loop {
        match read(bytes, options) {
            Err(WordError::Run(RunError::Busy)) => std::thread::yield_now(),
            result => return result,
        }
    }
}

fn whole(bytes: &[u8]) -> Document {
    open(bytes, ReadOptions::default()).unwrap()
}

#[test]
fn reads_the_fixture_faithfully() {
    let document = whole(FIXTURE);
    let text = &document.text;
    for expected in [
        "[üstbilgi] Sentetik Örnek Belge\n",
        "[1] # Öğretmenler Kurulu Toplantı Tutanağı\n",
        "[2] Toplantı 15.09.2026 tarihinde Örnek Anadolu Lisesi (Sentetik)",
        "] ## Gündem Maddeleri\n",
        "] - Gezi & etkinlik planı <taslak>\n",
        "] tablo\n  1) Ad Soyad | Görev | İmza Durumu\n",
        "  4) Örnek Işık | Öğretmen | \n",
        "] ## Kararlar\n",
        "] 1. Birinci sınav kasım ayında yapılacaktır.\n",
        "] 2. Gezi için veli izni alınacaktır.\n",
        "Türkçe harf denemesi: ğüşıöçİ ĞÜŞÖÇI",
        "Yazman:\tNumune İnci\n    Ek: yoktur.",
        "[altbilgi] Örnek Anadolu Lisesi (Sentetik) - Sayfa 1\n",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in {text}");
    }
    assert!(!document.has_tracked_changes && document.next_start.is_none());
}

#[test]
fn marks_tracked_changes_and_comments() {
    let body = r#"<w:p><w:r><w:t xml:space="preserve">Ücret </w:t></w:r>
<w:del><w:r><w:delText>100</w:delText></w:r></w:del><w:ins><w:r><w:t>200</w:t></w:r></w:ins>
<w:r><w:commentReference w:id="7"/></w:r><w:r><w:instrText>SECRET</w:instrText></w:r></w:p>
<w:tbl><w:tr><w:trPr><w:del/></w:trPr><w:tc><w:p><w:del><w:r><w:delText>eski</w:delText></w:r></w:del></w:p></w:tc></w:tr></w:tbl>"#;
    let comments = r#"<w:comment w:id="7"><w:p><w:r><w:t>Kontrol et</w:t></w:r></w:p></w:comment>"#;
    let document = whole(&docx(
        body,
        &[("comments", "comments.xml", comments.into())],
    ));
    assert!(document.has_tracked_changes);
    assert!(document.text.starts_with("[Belgede izlenen değişiklik var"));
    assert!(
        document
            .text
            .contains("[1] Ücret {-100-}{+200+}[yorum 1]\n")
    );
    assert!(document.text.contains("  1) [silinmiş] {-eski-}"));
    assert!(document.text.contains("[yorum 1] Kontrol et"));
    assert!(!document.text.contains("SECRET"));
}

#[test]
fn text_boxes_appear_once_and_nesting_is_shown() {
    let boxed = "<w:txbxContent><w:p><w:r><w:t>levha</w:t></w:r></w:p></w:txbxContent>";
    let body = format!(
        r#"<w:p><w:r><mc:AlternateContent><mc:Choice><w:drawing>{boxed}</w:drawing></mc:Choice>
<mc:Fallback><w:pict>{boxed}</w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>
<w:sdt><w:sdtContent><w:p><w:r><w:t>&#x41;&amp;B</w:t><w:br w:type="page"/></w:r></w:p></w:sdtContent></w:sdt>
<w:tbl><w:tr><w:tc><w:tbl><w:tr><w:tc><w:p><w:r><w:t>iç</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:tc></w:tr></w:tbl>"#
    );
    let text = whole(&docx(&body, &[])).text;
    assert_eq!(text.matches("levha").count(), 1, "{text}");
    assert!(text.contains("[2] A&B[sayfa sonu]\n"), "{text}");
    assert!(text.contains("  1) [iç tablo: iç]"), "{text}");
}

#[test]
fn long_documents_are_read_in_pieces() {
    let body: String = (0..300)
        .map(|i| format!("<w:p><w:r><w:t>satır {i} ğüş</w:t></w:r></w:p>"))
        .collect();
    let bytes = docx(&body, &[]);
    let all = whole(&bytes).text;
    let mut joined = String::new();
    let mut start = 0;
    loop {
        let piece = open(
            &bytes,
            ReadOptions {
                start,
                max_chars: 500,
            },
        )
        .unwrap();
        match piece.next_start {
            Some(next) => {
                let (body, note) = piece.text.rsplit_once('\n').unwrap();
                assert!(note.contains(&format!("start={next}")));
                assert!(body.chars().count() <= 500);
                joined.push_str(body);
                start = next;
            }
            None => {
                joined.push_str(&piece.text);
                break;
            }
        }
    }
    assert_eq!(joined, all);
    let past = open(
        &bytes,
        ReadOptions {
            start: 10_000_000,
            max_chars: 0,
        },
    )
    .unwrap();
    assert!(past.text.is_empty());
}

#[test]
fn refuses_other_and_broken_input() {
    let options = ReadOptions::default();
    let sheet = include_bytes!("fixtures/sinif-listesi.xlsx");
    assert_eq!(open(sheet, options), Err(WordError::NotWord));
    assert!(matches!(open(b"nope", options), Err(WordError::Limit(_))));
    let broken = docx("<w:p><w:r></w:p></w:r>", &[]);
    assert_eq!(open(&broken, options), Err(WordError::Unreadable));
    let unknown = docx("<w:p><w:r><w:t>&nbsp;</w:t></w:r></w:p>", &[]);
    assert_eq!(open(&unknown, options), Err(WordError::Unreadable));
    for at in (0..FIXTURE.len()).step_by(17) {
        let mut damaged = FIXTURE.to_vec();
        damaged[at] ^= 0x55;
        let _ = open(&damaged, options);
    }
}

#[test]
fn numbered_lists_count_empty_items_and_attribute_floods_are_refused() {
    let item = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;
    let body = item("bir") + &item("") + &item("üç");
    let text = whole(&docx(
        &body,
        &[("numbering", "numbering.xml", numbering.into())],
    ))
    .text;
    assert_eq!(text, "[1] 1. bir\n[3] 3. üç\n");

    let many: String = (0..2000).map(|i| format!(" a{i}=\"\"")).collect();
    let flood = docx(&format!("<w:p{many}/>"), &[]);
    assert_eq!(
        open(&flood, ReadOptions::default()),
        Err(WordError::TooComplex)
    );
}
