//! The committed office fixtures are sane containers and carry no personal data.

use std::fs::{self, File};
use std::io::Read;
use std::path::PathBuf;

use zip::{CompressionMethod, ZipArchive};

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn open_zip(name: &str, required: &[&str]) -> ZipArchive<File> {
    let zip = ZipArchive::new(File::open(path(name)).expect(name)).expect(name);
    for part in required {
        assert!(zip.index_for_name(part).is_some(), "{name} lacks {part}");
    }
    zip
}

fn parts(zip: &mut ZipArchive<File>) -> Vec<(String, String)> {
    (0..zip.len())
        .map(|i| {
            let mut entry = zip.by_index(i).unwrap();
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            (entry.name().unwrap().into_owned(), text)
        })
        .collect()
}

/// TC kimlik checksum over an 11 digit string.
fn is_tc_number(digits: &[u32]) -> bool {
    if digits.len() != 11 || digits[0] == 0 {
        return false;
    }
    let odd: u32 = digits[..9].iter().step_by(2).sum();
    let even: u32 = digits[1..8].iter().step_by(2).sum();
    (odd * 7 + 100 - even) % 10 == digits[9] && digits[..10].iter().sum::<u32>() % 10 == digits[10]
}

fn assert_no_personal_data(label: &str, text: &str) {
    for marker in [
        "creator>",
        "lastModifiedBy",
        "initial-creator",
        "/Author",
        "<Company>",
        "<Manager>",
        ":\\",
        "/Users/",
        "/home/",
        "file://",
        "mailto:",
    ] {
        assert!(!text.contains(marker), "{label} contains {marker}");
    }
    for run in text.split(|c: char| !c.is_ascii_digit()) {
        let digits: Vec<u32> = run.chars().filter_map(|c| c.to_digit(10)).collect();
        assert!(!is_tc_number(&digits), "{label} holds a TC kimlik number");
    }
    let compact: String = text.chars().filter(|c| *c != ' ').collect();
    for (at, _) in compact.match_indices("TR") {
        let digits = compact[at + 2..].bytes().take_while(u8::is_ascii_digit);
        assert!(digits.count() < 24, "{label} holds an IBAN-like value");
    }
}

#[test]
fn zip_fixtures_have_their_required_parts_and_no_personal_data() {
    let fixtures: [(&str, &[&str]); 3] = [
        (
            "sinif-listesi.xlsx",
            &[
                "[Content_Types].xml",
                "_rels/.rels",
                "xl/workbook.xml",
                "xl/_rels/workbook.xml.rels",
                "xl/styles.xml",
                "xl/sharedStrings.xml",
                "xl/worksheets/sheet1.xml",
                "xl/worksheets/sheet2.xml",
                "xl/worksheets/sheet3.xml",
            ],
        ),
        (
            "sinif-listesi.ods",
            &[
                "mimetype",
                "content.xml",
                "styles.xml",
                "meta.xml",
                "META-INF/manifest.xml",
            ],
        ),
        (
            "tutanak.docx",
            &[
                "[Content_Types].xml",
                "_rels/.rels",
                "word/document.xml",
                "word/_rels/document.xml.rels",
                "word/styles.xml",
                "word/numbering.xml",
                "word/header1.xml",
                "word/footer1.xml",
            ],
        ),
    ];
    for (name, required) in fixtures {
        let bytes = fs::read(path(name)).expect(name);
        assert!(bytes.starts_with(b"PK\x03\x04"), "{name} is not a zip");
        for (part, text) in parts(&mut open_zip(name, required)) {
            assert_no_personal_data(&format!("{name}:{part}"), &text);
        }
    }
}

#[test]
fn ods_starts_with_an_uncompressed_mimetype() {
    let mut zip = open_zip("sinif-listesi.ods", &["mimetype"]);
    let mut first = zip.by_index(0).unwrap();
    assert_eq!(first.name().unwrap(), "mimetype");
    assert_eq!(first.compression(), CompressionMethod::Stored);
    let mut mime = String::new();
    first.read_to_string(&mut mime).unwrap();
    assert_eq!(mime, "application/vnd.oasis.opendocument.spreadsheet");
}

/// Reads a PDF as Latin-1 so that byte offsets equal char offsets.
fn read_pdf(name: &str) -> (Vec<u8>, String) {
    let bytes = fs::read(path(name)).expect(name);
    assert!(bytes.starts_with(b"%PDF-"), "{name} is not a PDF");
    assert!(bytes.ends_with(b"%%EOF\n"), "{name} is truncated");
    let text = bytes.iter().map(|&b| b as char).collect();
    (bytes, text)
}

fn assert_xref_is_valid(name: &str, bytes: &[u8], text: &str) {
    let (_, tail) = text.rsplit_once("startxref\n").expect(name);
    let xref: usize = tail.lines().next().unwrap().parse().unwrap();
    assert!(
        bytes[xref..].starts_with(b"xref\n"),
        "{name}: bad startxref"
    );
    let table: String = bytes[xref..].iter().map(|&b| b as char).collect();
    let entries = table.lines().skip(3).take_while(|l| l.ends_with("n "));
    let mut count = 0;
    for (number, entry) in entries.enumerate() {
        let offset: usize = entry[..10].parse().unwrap();
        let header = format!("{} 0 obj\n", number + 1);
        assert!(
            bytes[offset..].starts_with(header.as_bytes()),
            "{name}: bad offset"
        );
        count += 1;
    }
    assert!(count > 0, "{name}: empty xref");
}

#[test]
fn text_pdf_has_two_pages_and_a_unicode_map() {
    let (bytes, text) = read_pdf("duyuru.pdf");
    assert_xref_is_valid("duyuru.pdf", &bytes, &text);
    assert_eq!(text.matches("/Type /Page ").count(), 2);
    assert!(text.contains("/ToUnicode"));
    for letter in "ğüşıöçİĞÜŞÖÇ".chars() {
        assert!(text.contains(&format!("<{:04X}>", letter as u32)));
    }
    assert_no_personal_data("duyuru.pdf", &text);
}

#[test]
fn scanned_pdf_holds_an_image_and_no_text() {
    let (bytes, text) = read_pdf("tarama.pdf");
    assert_xref_is_valid("tarama.pdf", &bytes, &text);
    assert_eq!(text.matches("/Type /Page ").count(), 1);
    assert!(text.contains("/Subtype /Image"));
    assert!(!text.contains("/Font"));
    // The compressed pixels are noise to a text search; check everything around them.
    let (before, rest) = text.split_once("/FlateDecode >>\nstream\n").unwrap();
    let (_, after) = rest.split_once("\nendstream").unwrap();
    assert_no_personal_data("tarama.pdf", &format!("{before}{after}"));
}

#[test]
fn the_tc_number_check_recognises_a_valid_checksum() {
    // Generated for this test from the public checksum rule; not anyone's number.
    assert!(is_tc_number(&[1, 0, 0, 0, 0, 0, 0, 0, 1, 4, 6]));
    assert!(!is_tc_number(&[1, 0, 0, 0, 0, 0, 0, 0, 1, 4, 7]));
}

#[test]
fn the_fixtures_pass_the_gate_for_untrusted_files() {
    use evren_mcp_office::limits::{Kind, inspect};

    for (name, kind) in [
        ("sinif-listesi.xlsx", Kind::Xlsx),
        ("sinif-listesi.ods", Kind::Ods),
        ("tutanak.docx", Kind::Docx),
        ("duyuru.pdf", Kind::Pdf),
        ("tarama.pdf", Kind::Pdf),
    ] {
        let info = inspect(&fs::read(path(name)).unwrap()).expect(name);
        assert_eq!(info.kind, kind, "{name}");
        assert!(!info.has_macros && !info.has_external_links, "{name}");
    }
}
