//! A new document for Turkish official letters and minutes: A4, 2.5 cm
//! margins, Times New Roman 12 pt, Turkish language tag.

use std::{
    fmt::Write as _,
    io::{Cursor, Write},
};

use serde::Deserialize;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{Text, WordError, check_input, runs};

const MAX_BLOCKS: usize = 5_000;
const MAX_ROWS: usize = 2_000;
/// The most columns Word accepts.
const MAX_COLUMNS: usize = 63;
const PAGE_WIDTH: usize = 11906;
const PAGE_HEIGHT: usize = 16838;
const MARGIN: usize = 1417;
const HEADINGS: u8 = 6;

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const DECLARATION: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PARTS: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    pub(super) fn property(self) -> &'static str {
        match self {
            Self::Left => "",
            Self::Center => r#"<w:jc w:val="center"/>"#,
            Self::Right => r#"<w:jc w:val="right"/>"#,
            Self::Justify => r#"<w:jc w:val="both"/>"#,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Block {
    Heading {
        level: u8,
        text: Text,
        #[serde(default)]
        align: Align,
    },
    Paragraph {
        text: Text,
        #[serde(default)]
        align: Align,
    },
    List {
        #[serde(default)]
        numbered: bool,
        items: Vec<Text>,
    },
    Table {
        rows: Vec<Vec<Text>>,
        /// Makes the first row bold and repeats it on each page.
        #[serde(default)]
        header: bool,
    },
    PageBreak,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewDocument {
    pub blocks: Vec<Block>,
}

fn check(document: &NewDocument) -> Result<(), WordError> {
    if document.blocks.len() > MAX_BLOCKS {
        return Err(WordError::BadInput);
    }
    let mut pieces = Vec::new();
    let mut entries = 0;
    for block in &document.blocks {
        match block {
            Block::Heading { level, text, .. } => {
                if !(1..=HEADINGS).contains(level) {
                    return Err(WordError::BadInput);
                }
                pieces.extend(text.pieces());
            }
            Block::Paragraph { text, .. } => pieces.extend(text.pieces()),
            Block::List { items, .. } => {
                entries += items.len();
                items.iter().for_each(|item| pieces.extend(item.pieces()));
            }
            Block::Table { rows, .. } => {
                let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
                if columns == 0 || columns > MAX_COLUMNS || rows.len() > MAX_ROWS {
                    return Err(WordError::BadInput);
                }
                entries += rows.len() * columns;
                rows.iter()
                    .flatten()
                    .for_each(|cell| pieces.extend(cell.pieces()));
            }
            Block::PageBreak => {}
        }
    }
    if entries > 50_000 || pieces.len() > 50_000 {
        return Err(WordError::BadInput);
    }
    check_input(pieces)
}

fn paragraph(out: &mut String, properties: &str, text: &Text, bold: bool) {
    let emphasis = if bold { "<w:b/><w:bCs/>" } else { "" };
    let _ = write!(out, "<w:p>");
    if !properties.is_empty() {
        let _ = write!(out, "<w:pPr>{properties}</w:pPr>");
    }
    out.push_str(&runs(text, ("", emphasis, "")));
    out.push_str("</w:p>");
}

fn table(out: &mut String, rows: &[Vec<Text>], header: bool) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1);
    let width = (PAGE_WIDTH - 2 * MARGIN) / columns;
    out.push_str(r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblBorders>"#);
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        let _ = write!(
            out,
            r#"<w:{side} w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#
        );
    }
    out.push_str("</w:tblBorders></w:tblPr><w:tblGrid>");
    for _ in 0..columns {
        let _ = write!(out, r#"<w:gridCol w:w="{width}"/>"#);
    }
    out.push_str("</w:tblGrid>");
    let empty = Text::Plain(String::new());
    for (index, row) in rows.iter().enumerate() {
        let heading = header && index == 0;
        out.push_str("<w:tr>");
        if heading {
            out.push_str("<w:trPr><w:tblHeader/></w:trPr>");
        }
        // Short rows are padded so that the grid stays rectangular.
        for column in 0..columns {
            let _ = write!(
                out,
                r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>"#
            );
            let cell = row.get(column).unwrap_or(&empty);
            paragraph(out, r#"<w:spacing w:after="0"/>"#, cell, heading);
            out.push_str("</w:tc>");
        }
        out.push_str("</w:tr>");
    }
    out.push_str("</w:tbl>");
}

/// The body and the numbering instances: every numbered list starts at one.
fn body(document: &NewDocument) -> (String, usize) {
    let mut out = String::new();
    let mut numbered_lists = 0;
    let mut after_table = false;
    for block in &document.blocks {
        let is_table = matches!(block, Block::Table { .. });
        // Word merges tables that touch.
        if is_table && after_table {
            out.push_str("<w:p/>");
        }
        after_table = is_table;
        match block {
            Block::Heading { level, text, align } => {
                let properties =
                    format!(r#"<w:pStyle w:val="Heading{level}"/>{}"#, align.property());
                paragraph(&mut out, &properties, text, false);
            }
            Block::Paragraph { text, align } => {
                paragraph(&mut out, align.property(), text, false);
            }
            Block::List { numbered, items } => {
                let id = if *numbered {
                    numbered_lists += 1;
                    numbered_lists + 1
                } else {
                    1
                };
                let properties =
                    format!(r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{id}"/></w:numPr>"#);
                for item in items {
                    paragraph(&mut out, &properties, item, false);
                }
            }
            Block::Table { rows, header } => table(&mut out, rows, *header),
            Block::PageBreak => out.push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#),
        }
    }
    // A body may not end with a table.
    if after_table {
        out.push_str("<w:p/>");
    }
    let _ = write!(
        out,
        r#"<w:sectPr><w:pgSz w:w="{PAGE_WIDTH}" w:h="{PAGE_HEIGHT}"/><w:pgMar w:top="{MARGIN}" w:right="{MARGIN}" w:bottom="{MARGIN}" w:left="{MARGIN}" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>"#
    );
    (out, numbered_lists)
}

fn styles() -> String {
    let font = "Times New Roman";
    let mut out = format!(
        r#"{DECLARATION}<w:styles {NS}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:eastAsia="{font}" w:cs="{font}"/><w:sz w:val="24"/><w:szCs w:val="24"/><w:lang w:val="tr-TR" w:eastAsia="tr-TR" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="240" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>"#
    );
    for level in 1..=HEADINGS {
        let size = if level == 1 { 28 } else { 24 };
        let outline = level - 1;
        let _ = write!(
            out,
            r#"<w:style w:type="paragraph" w:styleId="Heading{level}"><w:name w:val="heading {level}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240"/><w:outlineLvl w:val="{outline}"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/></w:rPr></w:style>"#
        );
    }
    out.push_str("</w:styles>");
    out
}

fn numbering(numbered_lists: usize) -> String {
    let mut out = format!("{DECLARATION}<w:numbering {NS}>");
    for (id, format, text) in [(0, "bullet", "•"), (1, "decimal", "%1.")] {
        let _ = write!(
            out,
            r#"<w:abstractNum w:abstractNumId="{id}"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>"#
        );
    }
    out.push_str(r#"<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#);
    for id in 2..numbered_lists + 2 {
        let _ = write!(
            out,
            r#"<w:num w:numId="{id}"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride></w:num>"#
        );
    }
    out.push_str("</w:numbering>");
    out
}

/// Builds a new `.docx`. It carries no author, date or other metadata.
pub fn create(document: &NewDocument) -> Result<Vec<u8>, WordError> {
    check(document)?;
    let (body, numbered_lists) = body(document);
    let types = format!(
        r#"{DECLARATION}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{PARTS}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{PARTS}.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="{PARTS}.numbering+xml"/></Types>"#
    );
    let relationships = |list: &[(&str, &str)]| {
        let mut out = format!(
            r#"{DECLARATION}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#
        );
        for (index, (kind, target)) in list.iter().enumerate() {
            let _ = write!(
                out,
                r#"<Relationship Id="rId{}" Type="{RELATIONSHIPS}/{kind}" Target="{target}"/>"#,
                index + 1
            );
        }
        out.push_str("</Relationships>");
        out
    };
    let parts = [
        ("[Content_Types].xml", types),
        (
            "_rels/.rels",
            relationships(&[("officeDocument", "word/document.xml")]),
        ),
        (
            "word/document.xml",
            format!("{DECLARATION}<w:document {NS}><w:body>{body}</w:body></w:document>"),
        ),
        (
            "word/_rels/document.xml.rels",
            relationships(&[("styles", "styles.xml"), ("numbering", "numbering.xml")]),
        ),
        ("word/styles.xml", styles()),
        ("word/numbering.xml", numbering(numbered_lists)),
    ];
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in parts {
        // A big table of empty cells deflates so well that the gate would take
        // our own file for a bomb.
        let method = match content.len() < 1 << 20 {
            true => CompressionMethod::Deflated,
            false => CompressionMethod::Stored,
        };
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(method),
        )
        .map_err(|_| WordError::Unreadable)?;
        zip.write_all(content.as_bytes())
            .map_err(|_| WordError::Unreadable)?;
    }
    let bytes = zip
        .finish()
        .map_err(|_| WordError::Unreadable)?
        .into_inner();
    // What we hand out must pass the same gate as any other file.
    crate::limits::inspect(&bytes)?;
    Ok(bytes)
}
