use std::{
    io::Write,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use evren_mcp_office::{
    limits::LimitError,
    pdf::{self, Document, PageImage, PageKind, PdfError, Request},
};
use flate2::{Compression, write::ZlibEncoder};

const TEXT_FIXTURE: &[u8] = include_bytes!("fixtures/duyuru.pdf");
const SCAN_FIXTURE: &[u8] = include_bytes!("fixtures/tarama.pdf");

// ---- a minimal PDF writer ----

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

/// Objects are numbered from 1 and object 1 is the catalog.
fn file(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    let size = objects.len() + 1;
    out.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes(),
    );
    out
}

struct Page {
    resources: String,
    content: Vec<u8>,
    content_dict: &'static str,
}

fn page(resources: &str, content: impl Into<Vec<u8>>) -> Page {
    Page {
        resources: resources.into(),
        content: content.into(),
        content_dict: "",
    }
}

/// Pages first, then `extra`, whose first object number is `3 + 2 * pages`.
fn document(pages: &[Page], extra: &[Vec<u8>]) -> Vec<u8> {
    let kids: String = (0..pages.len())
        .map(|i| format!("{} 0 R ", 3 + 2 * i))
        .collect();
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len()).into_bytes(),
    ];
    for (i, p) in pages.iter().enumerate() {
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Resources << {} >> \
                 /Contents {} 0 R >>",
                p.resources,
                4 + 2 * i
            )
            .into_bytes(),
        );
        objects.push(stream(p.content_dict, &p.content));
    }
    objects.extend_from_slice(extra);
    file(&objects)
}

const HELVETICA: &str = "/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica \
                         /Encoding /WinAnsiEncoding >> >>";

fn lines(lines: &[(u32, u32, &str)]) -> String {
    lines
        .iter()
        .map(|(x, y, text)| format!("BT /F1 12 Tf 1 0 0 1 {x} {y} Tm ({text}) Tj ET\n"))
        .collect()
}

fn text_page(text: &str) -> Page {
    page(HELVETICA, lines(&[(50, 700, text)]))
}

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn image(dict: &str, data: &[u8]) -> Vec<u8> {
    stream(&format!("/Type /XObject /Subtype /Image {dict}"), data)
}

/// One page covered by the image, which is object 5.
fn scan(image: Vec<u8>) -> Vec<u8> {
    let p = page("/XObject << /Im 5 0 R >>", "q 600 0 0 800 0 0 cm /Im Do Q");
    document(&[p], &[image])
}

/// The library runs four parsers at most, fewer than the test threads.
static PARSER: Mutex<()> = Mutex::new(());

fn read_with(bytes: &[u8], request: Request) -> Result<Document, PdfError> {
    let _one = PARSER.lock().unwrap_or_else(PoisonError::into_inner);
    pdf::read(bytes, request)
}

fn page_image(bytes: &[u8], number: usize) -> Result<PageImage, PdfError> {
    let _one = PARSER.lock().unwrap_or_else(PoisonError::into_inner);
    pdf::page_image(bytes, number)
}

fn read(bytes: &[u8]) -> Result<Document, PdfError> {
    read_with(bytes, Request::default())
}

fn first_text(bytes: &[u8]) -> String {
    read(bytes).unwrap().pages.remove(0).text
}

// ---- ordinary files ----

#[test]
fn reads_the_text_fixture_with_turkish_letters_and_line_breaks() {
    let document = read(TEXT_FIXTURE).unwrap();
    assert_eq!(document.page_count, 2);
    assert_eq!(document.next_page, None);
    assert!(document.pages.iter().all(|p| p.kind == PageKind::Text));
    let lines: Vec<&str> = document.pages[0]
        .text
        .lines()
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(
        lines,
        [
            "Sentetik Örnek Belge",
            "Örnek Anadolu Lisesi (Sentetik) Duyurusu",
            "Türkçe harf denemesi: ğüşıöçİ ĞÜŞÖÇI",
            "Veli toplantısı 18.09.2026 günü saat 14.00'te yapılacaktır.",
            "Toplantı yeri: çok amaçlı salon.",
        ]
    );
    assert!(
        document.pages[1]
            .text
            .contains("Deneme Çağlar, Test Şahin, Örnek Işık.")
    );
}

#[test]
fn tells_a_scan_apart_and_returns_its_picture() {
    let document = read(SCAN_FIXTURE).unwrap();
    assert_eq!(document.pages[0].kind, PageKind::Scanned);
    assert_eq!(document.pages[0].text, "");
    assert!(document.to_text().contains("OCR"));

    let picture = page_image(SCAN_FIXTURE, 1).unwrap();
    assert_eq!(picture.media_type, "image/png");
    let reader = png::Decoder::new(std::io::Cursor::new(picture.bytes));
    let info = reader.read_info().unwrap();
    assert_eq!(info.info().size(), (1240, 1754));
}

#[test]
fn a_jpeg_scan_is_returned_byte_for_byte() {
    // Only the container is checked, the bytes are never decoded here.
    let jpeg = b"\xFF\xD8 synthetic \xFF\xD9";
    let bytes = scan(image(
        "/Width 100 /Height 100 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /DCTDecode",
        jpeg,
    ));
    assert_eq!(read(&bytes).unwrap().pages[0].kind, PageKind::Scanned);
    let picture = page_image(&bytes, 1).unwrap();
    assert_eq!(picture.media_type, "image/jpeg");
    assert_eq!(picture.bytes, jpeg);
}

#[test]
fn only_a_page_covering_image_counts_as_the_page_picture() {
    assert_eq!(page_image(TEXT_FIXTURE, 1), Err(PdfError::NoPageImage));
    assert_eq!(page_image(TEXT_FIXTURE, 0), Err(PdfError::NoSuchPage));
    assert_eq!(page_image(TEXT_FIXTURE, 3), Err(PdfError::NoSuchPage));
    let logo = page("/XObject << /Im 5 0 R >>", "q 60 0 0 60 20 700 cm /Im Do Q");
    let data = image(
        "/Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
        &[0; 4],
    );
    let bytes = document(&[logo], &[data]);
    assert_eq!(page_image(&bytes, 1), Err(PdfError::NoPageImage));
}

#[test]
fn turkish_letters_come_from_glyph_names_without_a_unicode_map() {
    let font = "/Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding \
                << /BaseEncoding /WinAnsiEncoding /Differences [1 /gbreve /scedilla /dotlessi \
                /Idotaccent /Gbreve /Scedilla] >> >> >>";
    let p = page(
        font,
        "BT /F1 12 Tf 50 700 Td <01020304050620D6DCC7F6FCE7> Tj ET",
    );
    assert_eq!(first_text(&document(&[p], &[])), "ğşıİĞŞ ÖÜÇöüç");
}

const COMPOSITE: &str = "/Font << /F1 << /Type /Font /Subtype /Type0 /BaseFont /Sentetik \
                         /Encoding /Identity-H /DescendantFonts [<< /Type /Font /Subtype \
                         /CIDFontType2 /BaseFont /Sentetik /CIDSystemInfo << /Registry (Adobe) \
                         /Ordering (Identity) /Supplement 0 >> /DW 500 >>]";

#[test]
fn a_composite_font_is_read_through_its_unicode_map() {
    let map = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap \
               1 begincodespacerange <0000> <FFFF> endcodespacerange \
               2 beginbfrange <0001> <0001> <011F> <0002> <0003> [<0130> <015F>] endbfrange \
               endcmap end end";
    let p = page(
        &format!("{COMPOSITE} /ToUnicode 5 0 R >> >>"),
        "BT /F1 12 Tf 50 700 Td <000100020003> Tj ET",
    );
    let bytes = document(&[p], &[stream("", map.as_bytes())]);
    assert_eq!(first_text(&bytes), "ğİş");
}

#[test]
fn a_glyph_cannot_stand_for_a_long_text() {
    let map = format!(
        "1 begincodespacerange <0000> <FFFF> endcodespacerange \
         1 beginbfchar <0001> <{}> endbfchar",
        "0041".repeat(100_000)
    );
    let p = page(
        &format!("{COMPOSITE} /ToUnicode 5 0 R >> >>"),
        format!("BT /F1 12 Tf 50 700 Td <{}> Tj ET", "0001".repeat(1000)),
    );
    let bytes = document(&[p], &[stream("", map.as_bytes())]);
    let page = assert_quick(&bytes).unwrap().pages.remove(0);
    assert_eq!((page.kind, page.text.len()), (PageKind::Undecodable, 0));
}

#[test]
fn every_page_gets_its_own_kind() {
    let undecodable = page(
        &format!("{COMPOSITE} >> >>"),
        "BT /F1 12 Tf 50 700 Td <000100020003> Tj ET",
    );
    let scanned = page("/XObject << /Im 11 0 R >>", "q 600 0 0 800 0 0 cm /Im Do Q");
    let empty = page("", "0 0 m 10 10 l S");
    let data = image(
        "/Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
        &[0; 4],
    );
    let bytes = document(&[text_page("Metin"), scanned, undecodable, empty], &[data]);
    let kinds: Vec<_> = read(&bytes).unwrap().pages.iter().map(|p| p.kind).collect();
    assert_eq!(
        kinds,
        [
            PageKind::Text,
            PageKind::Scanned,
            PageKind::Undecodable,
            PageKind::Empty
        ]
    );
}

#[test]
fn a_stamp_does_not_turn_a_scan_into_a_text_page() {
    let resources = format!("{HELVETICA} /XObject << /Im 5 0 R >>");
    let content = format!(
        "q 600 0 0 800 0 0 cm /Im Do Q {}",
        lines(&[(500, 20, "1/3")])
    );
    let data = image(
        "/Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
        &[0; 4],
    );
    let bytes = document(&[page(&resources, content)], &[data]);
    let page = read(&bytes).unwrap().pages.remove(0);
    assert_eq!((page.kind, page.text.as_str()), (PageKind::Scanned, "1/3"));
}

#[test]
fn text_is_ordered_by_position_not_by_drawing_order() {
    let content = lines(&[
        (50, 600, "Yeni paragraf"),
        (300, 700, "sag"),
        (50, 686, "alt satir"),
        (50, 700, "sol"),
    ]);
    let bytes = document(&[page(HELVETICA, content)], &[]);
    assert_eq!(first_text(&bytes), "sol\tsag\nalt satir\n\nYeni paragraf");
}

#[test]
fn page_ranges_and_limits_say_where_to_continue() {
    let pages: Vec<Page> = (1..=60).map(|i| text_page(&format!("Sayfa {i}"))).collect();
    let bytes = document(&pages, &[]);

    let all = read(&bytes).unwrap();
    assert_eq!((all.page_count, all.pages.len()), (60, 50));
    assert_eq!(all.next_page, Some(51));
    assert!(all.to_text().contains("51. sayfadan"));

    let request = |first_page, last_page, max_chars| {
        read_with(
            &bytes,
            Request {
                first_page,
                last_page,
                max_chars,
            },
        )
    };
    let range = request(10, Some(11), 30_000).unwrap();
    let numbers: Vec<_> = range.pages.iter().map(|p| p.number).collect();
    assert_eq!((numbers, range.next_page), (vec![10, 11], None));
    assert_eq!(range.pages[1].text, "Sayfa 11");

    let small = request(1, None, 15).unwrap();
    assert_eq!((small.pages.len(), small.next_page), (2, Some(3)));

    let cut = request(1, None, 6).unwrap();
    assert_eq!(cut.pages[0].text, "Sayfa ");
    assert!(cut.pages[0].truncated);
    assert_eq!(cut.next_page, Some(2));
    assert!(cut.to_text().contains("tam değil"));

    for (first, last) in [(0, None), (61, None), (5, Some(4))] {
        assert_eq!(request(first, last, 100), Err(PdfError::NoSuchPage));
    }
}

#[test]
fn a_turned_page_reads_in_its_shown_direction() {
    let bytes = document(&[text_page("Yan sayfa")], &[]);
    let turned = String::from_utf8(bytes).unwrap().replace(
        "/MediaBox [0 0 600 800]",
        "/Rotate 90 /MediaBox [0 0 600 800]",
    );
    // The inserted text moves the offsets, so the parser rebuilds the table.
    assert_eq!(first_text(turned.as_bytes()), "Yan sayfa");

    let bytes = scan(image(
        "/Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 8",
        &[0; 4],
    ));
    let turned = String::from_utf8(bytes)
        .unwrap()
        .replace("/MediaBox", "/Rotate 270 /MediaBox");
    assert_eq!(page_image(turned.as_bytes(), 1).unwrap().rotation, 270);
}

// ---- refused and damaged files ----

#[test]
fn refuses_what_is_not_a_readable_pdf() {
    assert_eq!(
        read(b"merhaba"),
        Err(PdfError::Limit(LimitError::Unsupported))
    );
    assert_eq!(
        read(b"%PDF-1.7\n<< /Encrypt 1 0 R >>\n%%EOF"),
        Err(PdfError::Limit(LimitError::Encrypted))
    );
    assert_eq!(
        read(&TEXT_FIXTURE[..TEXT_FIXTURE.len() / 2]),
        Err(PdfError::Limit(LimitError::Corrupt))
    );
    assert!(read(b"%PDF-1.7\nhurda\n%%EOF").is_err());
}

#[test]
fn damaged_bytes_never_panic_the_caller() {
    let step = (TEXT_FIXTURE.len() / 150).max(1);
    for at in (8..TEXT_FIXTURE.len() - 8).step_by(step) {
        for byte in [b'(', b'<', b'9', 0] {
            let mut bytes = TEXT_FIXTURE.to_vec();
            bytes[at] = byte;
            let _ = read(&bytes);
        }
        let mut cut = TEXT_FIXTURE[..at].to_vec();
        cut.extend_from_slice(b"\n%%EOF");
        let _ = read(&cut);
    }
}

fn assert_refused(bytes: &[u8]) {
    let result = read(bytes);
    assert!(
        matches!(
            result,
            Err(PdfError::Unsafe | PdfError::Limit(LimitError::Expansion))
        ),
        "{result:?}"
    );
}

fn with_content(content_dict: &'static str, content: Vec<u8>) -> Vec<u8> {
    let mut p = page("", content);
    p.content_dict = content_dict;
    document(&[p], &[])
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut out: String = data.iter().map(|b| format!("{b:02x}")).collect();
    out.push('>');
    out.into_bytes()
}

/// One letter, then ever longer copies of it, then the longest one repeated.
fn lzw_bomb() -> Vec<u8> {
    let (mut out, mut bits, mut count) = (Vec::new(), 0u32, 0);
    let (mut width, mut table) = (9, 258);
    let codes = [256, 65]
        .into_iter()
        .chain(258..4096)
        .chain(std::iter::repeat_n(4095, 20_000));
    for (i, code) in codes.enumerate() {
        bits = bits << width | code;
        count += width;
        while count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
        // The first code after a clear adds no entry.
        if i > 1 && table < 4096 {
            table += 1;
        }
        if i > 0 && width < 12 && table + 1 >= 1 << width {
            width += 1;
        }
    }
    out.push((bits << (8 - count)) as u8);
    out
}

#[test]
fn refuses_streams_that_unpack_too_far() {
    let bomb = zlib(&vec![b' '; 70 << 20]);
    assert_refused(&with_content("/Filter /FlateDecode", bomb.clone()));
    assert_refused(&with_content("/Filter /Fl#61teDecode", bomb.clone()));
    assert_refused(&with_content(
        "/Filter [/ASCIIHexDecode /FlateDecode]",
        ascii_hex(&bomb),
    ));
    assert_refused(&with_content(
        "/Filter [/FlateDecode /FlateDecode]",
        zlib(&zlib(b"q Q")),
    ));
    assert_refused(&with_content(
        "/Filter /RunLengthDecode",
        [129, b' '].repeat(600_000),
    ));
    assert_refused(&with_content("/Filter /LZWDecode", lzw_bomb()));
    // A filter named elsewhere cannot be measured.
    assert_refused(&with_content("/Filter 9 0 R", bomb));
}

fn font_with(first_char: &str, extra: &[Vec<u8>]) -> Vec<u8> {
    let font = format!(
        "/Font << /F1 << /Type /Font /Subtype /TrueType /BaseFont /Sentetik {first_char} \
         /LastChar 4000000001 /Widths [500 500] /FontDescriptor << /Type /FontDescriptor \
         /Flags 32 >> >> >>"
    );
    document(&[page(&font, "BT /F1 12 Tf 50 700 Td (ab) Tj ET")], extra)
}

#[test]
fn refuses_a_font_that_would_reserve_gigabytes() {
    assert_refused(&font_with("/FirstChar 4000000000", &[]));
    assert_refused(&font_with("/FirstChar 5 0 R", &[b"4000000000".to_vec()]));
}

#[test]
fn refuses_such_a_font_hidden_in_an_object_stream() {
    assert_eq!(first_text(&font_in_object_stream(97)), "ab");
    assert_refused(&font_in_object_stream(4_000_000_000));
}

fn font_in_object_stream(first_char: u32) -> Vec<u8> {
    let body = format!(
        "<< /Type /Font /Subtype /TrueType /BaseFont /S /Encoding /WinAnsiEncoding \
         /FirstChar {first_char} /LastChar {} /Widths [500 500] >>",
        first_char + 1
    );
    let index = "6 0 ";
    let packed = zlib(format!("{index}{body}").as_bytes());
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 4 0 R /Resources << /Font \
          << /F1 6 0 R >> >> >>"
            .to_vec(),
        stream("", b"BT /F1 12 Tf (ab) Tj ET"),
        stream(
            &format!(
                "/Type /ObjStm /N 1 /First {} /Filter /FlateDecode",
                index.len()
            ),
            &packed,
        ),
    ];
    // Cross-reference stream: it is the only way to point into object 5.
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut table = vec![0, 0, 0, 0, 0, 0];
    for (i, object) in objects.iter().enumerate() {
        table.push(1);
        table.extend((out.len() as u32).to_be_bytes());
        table.push(0);
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    table.extend([2, 0, 0, 0, 5, 0]);
    let xref = out.len();
    table.push(1);
    table.extend((xref as u32).to_be_bytes());
    table.push(0);
    out.extend(b"7 0 obj\n");
    out.extend(stream("/Type /XRef /Size 8 /Root 1 0 R /W [1 4 1]", &table));
    out.extend(format!("\nendobj\nstartxref\n{xref}\n%%EOF\n").bytes());
    out
}

/// Returns well inside the timeout, so the parser stopped by itself.
fn assert_quick(bytes: &[u8]) -> Result<Document, PdfError> {
    let started = Instant::now();
    let result = read(bytes);
    assert!(started.elapsed() < Duration::from_secs(29), "{result:?}");
    result
}

#[test]
fn survives_very_deep_nesting() {
    let deep = 200_000;
    let arrays = format!(
        "BT /F1 12 Tf {}{} TJ ET",
        "[".repeat(deep),
        "]".repeat(deep)
    );
    let _ = assert_quick(&document(&[page(HELVETICA, arrays)], &[]));
    let dicts = format!("/A {}{} BDC EMC", "<< /B ".repeat(deep), ">>".repeat(deep));
    let _ = assert_quick(&document(&[page("", dicts)], &[]));
    let states = "q ".repeat(deep);
    let _ = assert_quick(&document(&[page("", states)], &[]));
    let object = format!("{}{}", "[".repeat(deep), "]".repeat(deep));
    let _ = assert_quick(&document(&[text_page("a")], &[object.into_bytes()]));
}

#[test]
fn survives_reference_loops() {
    // A page tree that contains itself, next to a real page.
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 2 /Parent 2 0 R /Kids [2 0 R 3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 3 0 R /MediaBox 4 0 R /Contents 5 0 R /Resources 3 0 R >>"
            .to_vec(),
        b"4 0 R".to_vec(),
        b"<< /Length 5 0 R >>\nstream\nq Q\nendstream".to_vec(),
    ];
    let _ = assert_quick(&file(&objects));

    let form = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 9 9] /Resources << /XObject << /X 5 0 R >> >>",
        b"/X Do",
    );
    let p = page("/XObject << /X 5 0 R >>", "/X Do");
    let _ = assert_quick(&document(&[p], &[form]));
}

#[test]
fn stops_forms_that_repeat_exponentially() {
    // Each of 40 forms draws the next one twice.
    let forms: Vec<Vec<u8>> = (0..40)
        .map(|i| {
            let resources = format!("/Resources << /XObject << /X {} 0 R >> >>", 6 + i);
            stream(
                &format!("/Type /XObject /Subtype /Form /BBox [0 0 9 9] {resources}"),
                b"/X Do /X Do",
            )
        })
        .collect();
    let p = page("/XObject << /X 5 0 R >>", "/X Do");
    let result = assert_quick(&document(&[p], &forms)).unwrap();
    assert_eq!(result.pages[0].kind, PageKind::Undecodable);
}

#[test]
fn picture_extraction_is_bounded() {
    let gray = "/ColorSpace /DeviceGray /BitsPerComponent 8";
    let refused = |bytes: &[u8]| {
        assert_eq!(page_image(bytes, 1), Err(PdfError::UnsupportedImage));
    };
    refused(&scan(image(
        &format!("/Width 30000 /Height 30000 {gray}"),
        &[0],
    )));
    refused(&scan(image(
        &format!("/Width 2 /Height 2 {gray} /Filter /JPXDecode"),
        b"x",
    )));
    refused(&scan(image(
        &format!("/Width 2 /Height 2 {gray} /SMask 5 0 R"),
        &[0; 4],
    )));
    // The parser prefers DP, so a harmless DecodeParms must not hide it.
    refused(&scan(image(
        "/Width 2 /Height 20000 /ImageMask true /Filter /CCITTFaxDecode \
         /DP << /Columns 20000 >> /DecodeParms << /Columns 8 >>",
        &[0; 4],
    )));
}

#[test]
fn an_inline_image_bomb_is_not_unpacked() {
    // Hidden from the file level check by the content stream around it.
    let mut content = b"q 600 0 0 800 0 0 cm BI /W 100 /H 100 /CS /G /BPC 8 /F /Fl ID ".to_vec();
    content.extend(zlib(&vec![0; 70 << 20]));
    content.extend_from_slice(b"\nEI Q");
    let bytes = with_content("/Filter /FlateDecode", zlib(&content));
    assert_eq!(page_image(&bytes, 1), Err(PdfError::UnsupportedImage));
}

#[test]
fn a_page_longer_than_the_room_is_not_cut_inside_a_value() {
    // Made up, with a correct checksum.
    let bytes = document(&[text_page("Kimlik No: 10000000146 kayitli")], &[]);
    for max_chars in 1..40 {
        let cut = pdf::read(
            &bytes,
            Request {
                max_chars,
                ..Request::default()
            },
        )
        .unwrap();
        let text = &cut.pages[0].text;
        assert!(
            !text.contains("1000") || text.contains("10000000146"),
            "{max_chars}: {text}"
        );
        assert!(!text.ends_with("Kimli"), "{max_chars}: {text}");
    }
}
