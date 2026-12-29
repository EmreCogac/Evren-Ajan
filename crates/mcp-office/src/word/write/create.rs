//! A new document for Turkish official letters and minutes: A4, 2.5 cm
//! margins unless chosen otherwise, Times New Roman 12 pt, Turkish language
//! tag.

use std::{
    fmt::Write as _,
    io::{Cursor, Write},
};

use serde::Deserialize;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{Cell, Cm, LineSpacing, Points, Text, WordError, check_input, runs};

const MAX_BLOCKS: usize = 5_000;
const MAX_ROWS: usize = 2_000;
/// The most columns Word accepts.
pub(super) const MAX_COLUMNS: usize = 63;
const PAGE_WIDTH: usize = 11906;
const PAGE_HEIGHT: usize = 16838;
const MARGIN: u32 = 1417;
/// Half a centimetre to five, as twips.
const MARGIN_RANGE: std::ops::RangeInclusive<u32> = 283..=2835;
const EDGE: u32 = 708;
/// Six points.
const SPACE_AFTER: u32 = 120;
/// Single spacing.
const LINE: u32 = 240;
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
        /// Indent of the first line; official letters use 1.25.
        #[serde(default)]
        first_line_indent_cm: Option<Cm>,
    },
    List {
        #[serde(default)]
        numbered: bool,
        items: Vec<Text>,
    },
    Table(Table),
    PageBreak,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub rows: Vec<Vec<Cell>>,
    /// Makes the first row bold and repeats it on each page.
    #[serde(default)]
    pub header: bool,
    /// Off for signature blocks.
    #[serde(default = "yes")]
    pub borders: bool,
    /// Relative widths, one per column; empty means equal columns.
    #[serde(default)]
    pub column_widths: Vec<u16>,
    /// Alignment per column; a cell's own alignment wins.
    #[serde(default)]
    pub column_align: Vec<Align>,
}

fn yes() -> bool {
    true
}

impl Default for Table {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            header: false,
            borders: true,
            column_widths: Vec::new(),
            column_align: Vec::new(),
        }
    }
}

impl Table {
    pub(super) fn columns(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// Checks the shape and returns the texts, which the caller must check.
    pub(super) fn pieces(&self) -> Result<Vec<&str>, WordError> {
        let columns = self.columns();
        let bad_widths = !self.column_widths.is_empty()
            && (self.column_widths.len() != columns
                || self.column_widths.iter().any(|w| !(1..=1000).contains(w)));
        if columns == 0
            || columns > MAX_COLUMNS
            || self.rows.len() > MAX_ROWS
            || self.column_align.len() > columns
            || bad_widths
        {
            return Err(WordError::BadInput);
        }
        Ok(self
            .rows
            .iter()
            .flatten()
            .flat_map(|cell| cell.text.pieces())
            .collect())
    }
}

/// Page number in the footer, filled in by the word processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PageNumbers {
    /// `1/3` when set, otherwise only `1`.
    pub total: bool,
    pub align: Align,
}

impl Default for PageNumbers {
    fn default() -> Self {
        Self {
            total: true,
            align: Align::Right,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewDocument {
    pub blocks: Vec<Block>,
    /// All four page margins; 2.5 when absent.
    #[serde(default)]
    pub margin_cm: Option<Cm>,
    /// Space after each paragraph; 6 when absent, 0 turns it off.
    #[serde(default)]
    pub paragraph_spacing_pt: Option<Points>,
    /// A multiple of single spacing.
    #[serde(default)]
    pub line_spacing: Option<LineSpacing>,
    #[serde(default)]
    pub page_numbers: Option<PageNumbers>,
}

impl NewDocument {
    fn margin(&self) -> u32 {
        self.margin_cm.map_or(MARGIN, Cm::twips)
    }
}

fn check(document: &NewDocument) -> Result<(), WordError> {
    if document.blocks.len() > MAX_BLOCKS || !MARGIN_RANGE.contains(&document.margin()) {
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
            Block::Table(table) => {
                pieces.extend(table.pieces()?);
                entries += table.rows.len() * table.columns();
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

/// Markup for a table that fills `width` twips.
pub(super) fn table(out: &mut String, table: &Table, width: usize) {
    let columns = table.columns().max(1);
    let weights: Vec<usize> = match table.column_widths.is_empty() {
        true => vec![1; columns],
        false => table.column_widths.iter().map(|&w| w.into()).collect(),
    };
    let sum: usize = weights.iter().sum();
    let widths: Vec<usize> = weights.iter().map(|w| width * w / sum).collect();
    out.push_str(r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblBorders>"#);
    let line = match table.borders {
        true => r#"w:val="single" w:sz="4" w:space="0" w:color="auto""#,
        false => r#"w:val="nil""#,
    };
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        let _ = write!(out, "<w:{side} {line}/>");
    }
    out.push_str("</w:tblBorders>");
    if !table.borders {
        // Without lines the text lines up with the paragraphs around it.
        out.push_str(
            r#"<w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar>"#,
        );
    }
    out.push_str("</w:tblPr><w:tblGrid>");
    for width in &widths {
        let _ = write!(out, r#"<w:gridCol w:w="{width}"/>"#);
    }
    out.push_str("</w:tblGrid>");
    let empty = Cell::default();
    for (index, row) in table.rows.iter().enumerate() {
        let heading = table.header && index == 0;
        out.push_str("<w:tr>");
        if heading {
            out.push_str("<w:trPr><w:tblHeader/></w:trPr>");
        }
        // Short rows are padded so that the grid stays rectangular.
        for (column, width) in widths.iter().enumerate() {
            let _ = write!(
                out,
                r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>"#
            );
            let cell = row.get(column).unwrap_or(&empty);
            let align = cell
                .align
                .or_else(|| table.column_align.get(column).copied())
                .unwrap_or_default();
            let properties = format!(r#"<w:spacing w:after="0"/>{}"#, align.property());
            paragraph(out, &properties, &cell.text, heading);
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
    let margin = document.margin();
    for block in &document.blocks {
        let is_table = matches!(block, Block::Table(_));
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
            Block::Paragraph {
                text,
                align,
                first_line_indent_cm,
            } => {
                let indent = first_line_indent_cm.map_or_else(String::new, |cm| {
                    format!(r#"<w:ind w:firstLine="{}"/>"#, cm.twips())
                });
                let properties = format!("{indent}{}", align.property());
                paragraph(&mut out, &properties, text, false);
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
            Block::Table(spec) => {
                table(&mut out, spec, PAGE_WIDTH - 2 * margin as usize);
            }
            Block::PageBreak => out.push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#),
        }
    }
    // A body may not end with a table.
    if after_table {
        out.push_str("<w:p/>");
    }
    let footer = match document.page_numbers {
        Some(_) => r#"<w:footerReference w:type="default" r:id="rId3"/>"#,
        None => "",
    };
    // The footer has to fit inside the bottom margin.
    let edge = EDGE.min(margin / 2);
    let _ = write!(
        out,
        r#"<w:sectPr>{footer}<w:pgSz w:w="{PAGE_WIDTH}" w:h="{PAGE_HEIGHT}"/><w:pgMar w:top="{margin}" w:right="{margin}" w:bottom="{margin}" w:left="{margin}" w:header="{edge}" w:footer="{edge}" w:gutter="0"/></w:sectPr>"#
    );
    (out, numbered_lists)
}

/// A field with a placeholder result that the word processor replaces.
fn field(out: &mut String, name: &str) {
    let _ = write!(
        out,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {name} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
    );
}

fn footer(numbers: PageNumbers) -> String {
    let mut out = format!(
        r#"{DECLARATION}<w:ftr {NS}><w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/>{}</w:pPr>"#,
        numbers.align.property()
    );
    field(&mut out, "PAGE");
    if numbers.total {
        out.push_str("<w:r><w:t>/</w:t></w:r>");
        field(&mut out, "NUMPAGES");
    }
    out.push_str("</w:p></w:ftr>");
    out
}

fn styles(document: &NewDocument) -> String {
    let after = document
        .paragraph_spacing_pt
        .map_or(SPACE_AFTER, Points::twips);
    let line = document.line_spacing.map_or(LINE, LineSpacing::units);
    // Headings keep twice the paragraph space above them.
    let before = after * 2;
    let font = "Times New Roman";
    let mut out = format!(
        r#"{DECLARATION}<w:styles {NS}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:eastAsia="{font}" w:cs="{font}"/><w:sz w:val="24"/><w:szCs w:val="24"/><w:lang w:val="tr-TR" w:eastAsia="tr-TR" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="{after}" w:line="{line}" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>"#
    );
    for level in 1..=HEADINGS {
        let size = if level == 1 { 28 } else { 24 };
        let outline = level - 1;
        let _ = write!(
            out,
            r#"<w:style w:type="paragraph" w:styleId="Heading{level}"><w:name w:val="heading {level}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="{before}"/><w:outlineLvl w:val="{outline}"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/></w:rPr></w:style>"#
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
    let footer_type = match document.page_numbers {
        Some(_) => {
            format!(r#"<Override PartName="/word/footer1.xml" ContentType="{PARTS}.footer+xml"/>"#)
        }
        None => String::new(),
    };
    let types = format!(
        r#"{DECLARATION}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{PARTS}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{PARTS}.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="{PARTS}.numbering+xml"/>{footer_type}</Types>"#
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
    let mut links = vec![("styles", "styles.xml"), ("numbering", "numbering.xml")];
    if document.page_numbers.is_some() {
        links.push(("footer", "footer1.xml"));
    }
    let mut parts = vec![
        ("[Content_Types].xml", types),
        (
            "_rels/.rels",
            relationships(&[("officeDocument", "word/document.xml")]),
        ),
        (
            "word/document.xml",
            format!(
                r#"{DECLARATION}<w:document {NS} xmlns:r="{RELATIONSHIPS}"><w:body>{body}</w:body></w:document>"#
            ),
        ),
        ("word/_rels/document.xml.rels", relationships(&links)),
        ("word/styles.xml", styles(document)),
        ("word/numbering.xml", numbering(numbered_lists)),
    ];
    if let Some(numbers) = document.page_numbers {
        parts.push(("word/footer1.xml", footer(numbers)));
    }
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
