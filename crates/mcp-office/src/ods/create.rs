//! The `.ods` package of a new spreadsheet.

use std::fmt::Write as _;

use super::{formula, write::days_in};
use crate::create::{CreateError, NumberFormat, Sheet, Value, escaped, package};

const MIME: &str = "application/vnd.oasis.opendocument.spreadsheet";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
const NAMESPACES: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
    xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
    xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
    xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
    xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
    xmlns:number=\"urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0\" \
    xmlns:of=\"urn:oasis:names:tc:opendocument:xmlns:of:1.2\" office:version=\"1.3\"";
const BORDER: &str = "fo:border=\"0.75pt solid #000000\"";

fn data_style(name: &str, format: &NumberFormat) -> String {
    match format {
        NumberFormat::Date => format!(
            "<number:date-style style:name=\"{name}\"><number:day number:style=\"long\"/>\
             <number:text>.</number:text><number:month number:style=\"long\"/>\
             <number:text>.</number:text><number:year number:style=\"long\"/></number:date-style>"
        ),
        NumberFormat::Number {
            decimals,
            grouping,
            percent,
            suffix,
        } => {
            let element = if *percent {
                "number:percentage-style"
            } else {
                "number:number-style"
            };
            let grouping = if *grouping {
                " number:grouping=\"true\""
            } else {
                ""
            };
            let mut tail = String::new();
            if *percent {
                tail.push('%');
            }
            if let Some(suffix) = suffix {
                let _ = write!(tail, " {suffix}");
            }
            let tail = match tail.is_empty() {
                true => tail,
                false => format!("<number:text>{}</number:text>", escaped(&tail)),
            };
            format!(
                "<{element} style:name=\"{name}\"><number:number number:decimal-places=\"{decimals}\" \
                 number:min-decimal-places=\"{decimals}\" number:min-integer-digits=\"1\"{grouping}/>\
                 {tail}</{element}>"
            )
        }
    }
}

/// Automatic cell styles, named after their position.
#[derive(Default)]
struct Styles {
    data: Vec<NumberFormat>,
    cells: Vec<(bool, bool, Option<usize>)>,
}

impl Styles {
    fn name(&mut self, bold: bool, border: bool, format: Option<&NumberFormat>) -> String {
        let data = format.map(|format| {
            self.data
                .iter()
                .position(|d| d == format)
                .unwrap_or_else(|| {
                    self.data.push(format.clone());
                    self.data.len() - 1
                })
        });
        let wanted = (bold, border, data);
        let at = self
            .cells
            .iter()
            .position(|c| *c == wanted)
            .unwrap_or_else(|| {
                self.cells.push(wanted);
                self.cells.len() - 1
            });
        format!("ce{at}")
    }

    fn xml(&self) -> String {
        let mut out = String::new();
        for (at, format) in self.data.iter().enumerate() {
            out.push_str(&data_style(&format!("N{at}"), format));
        }
        for (at, &(bold, border, data)) in self.cells.iter().enumerate() {
            let data = data.map_or(String::new(), |d| {
                format!(" style:data-style-name=\"N{d}\"")
            });
            let _ = write!(
                out,
                "<style:style style:name=\"ce{at}\" style:family=\"table-cell\" \
                 style:parent-style-name=\"Default\"{data}>"
            );
            if border {
                let _ = write!(out, "<style:table-cell-properties {BORDER}/>");
            }
            if bold {
                out.push_str(
                    "<style:text-properties fo:font-weight=\"bold\" \
                     style:font-weight-asian=\"bold\" style:font-weight-complex=\"bold\"/>",
                );
            }
            out.push_str("</style:style>");
        }
        out
    }
}

/// Text as paragraphs, keeping runs of spaces and tabs.
fn paragraphs(text: &str) -> String {
    let mut out = String::new();
    for line in text.replace("\r\n", "\n").split('\n') {
        out.push_str("<text:p>");
        let mut chars = line.chars().peekable();
        // A space that starts a paragraph or follows another is dropped.
        let mut after_space = true;
        while let Some(c) = chars.next() {
            match c {
                ' ' => {
                    let mut count = 1;
                    while chars.next_if_eq(&' ').is_some() {
                        count += 1;
                    }
                    // Readers may drop a space at the end of a paragraph, too.
                    let ends = chars.peek().is_none_or(|&c| c == '\t');
                    let literal = usize::from(!after_space && !ends);
                    out.push_str(&" ".repeat(literal));
                    if count > literal {
                        let _ = write!(out, "<text:s text:c=\"{}\"/>", count - literal);
                    }
                    after_space = true;
                    continue;
                }
                '\t' => out.push_str("<text:tab/>"),
                c => out.push_str(&escaped(c.encode_utf8(&mut [0; 4]))),
            }
            after_space = false;
        }
        out.push_str("</text:p>");
    }
    out
}

fn table(
    index: usize,
    sheet: &Sheet,
    names: &[String],
    styles: &mut Styles,
    automatic: &mut String,
) -> Result<String, CreateError> {
    let columns = sheet.header.len();
    let formats: Vec<Option<NumberFormat>> = (0..columns)
        .map(|c| sheet.format(c))
        .collect::<Result<_, _>>()?;
    let master = if sheet.landscape { "Yatay" } else { "Default" };
    let _ = write!(
        automatic,
        "<style:style style:name=\"ta{index}\" style:family=\"table\" \
         style:master-page-name=\"{master}\"><style:table-properties table:display=\"true\"/>\
         </style:style>"
    );
    let mut out = format!(
        "<table:table table:name=\"{}\" table:style-name=\"ta{index}\">",
        escaped(&sheet.name)
    );
    for (col, format) in formats.iter().enumerate() {
        let name = format!("co{index}-{col}");
        // Roughly the width of one digit of the default font.
        let _ = write!(
            automatic,
            "<style:style style:name=\"{name}\" style:family=\"table-column\">\
             <style:table-column-properties style:column-width=\"{:.3}cm\"/></style:style>",
            sheet.width(col) * 0.2 + 0.15
        );
        let default = match format {
            Some(format) => styles.name(false, false, Some(format)),
            None => "Default".to_owned(),
        };
        let _ = write!(
            out,
            "<table:table-column table:style-name=\"{name}\" \
             table:default-cell-style-name=\"{default}\"/>"
        );
    }
    let rows = std::iter::once(&sheet.header).chain(&sheet.rows);
    for (row_index, row) in rows.enumerate() {
        out.push_str("<table:table-row>");
        let header = row_index == 0;
        for (col, column_format) in formats.iter().enumerate() {
            let value = row.get(col).unwrap_or(&Value::Empty);
            // A date is a date even in the header or in a number column.
            let format = match value {
                Value::Date(..) => Some(NumberFormat::Date),
                _ if header => None,
                _ => column_format.clone(),
            };
            let style = styles.name(header, true, format.as_ref());
            let _ = write!(out, "<table:table-cell table:style-name=\"{style}\"");
            match value {
                Value::Empty => out.push_str("/>"),
                Value::Number(n) => {
                    let kind = match format {
                        Some(NumberFormat::Number { percent: true, .. }) => "percentage",
                        _ => "float",
                    };
                    let _ = write!(
                        out,
                        " office:value-type=\"{kind}\" office:value=\"{n}\">{}</table:table-cell>",
                        paragraphs(&n.to_string().replace('.', ","))
                    );
                }
                Value::Bool(flag) => {
                    let _ = write!(
                        out,
                        " office:value-type=\"boolean\" office:boolean-value=\"{flag}\">{}</table:table-cell>",
                        paragraphs(if *flag { "DOĞRU" } else { "YANLIŞ" })
                    );
                }
                Value::Text(text) => {
                    let _ = write!(
                        out,
                        " office:value-type=\"string\">{}</table:table-cell>",
                        paragraphs(text)
                    );
                }
                &Value::Date(year, month, day) => {
                    if !(1900..=9999).contains(&year)
                        || !(1..=12).contains(&month)
                        || !(1..=days_in(year, month)).contains(&day)
                    {
                        return Err(CreateError::Refused(
                            "Tarih geçersiz. 1900'den sonraki gerçek bir gün yaz.",
                        ));
                    }
                    let _ = write!(
                        out,
                        " office:value-type=\"date\" office:date-value=\"{year:04}-{month:02}-{day:02}\">{}</table:table-cell>",
                        paragraphs(&format!("{day:02}.{month:02}.{year}"))
                    );
                }
                Value::Formula(text) => {
                    let formula = formula::to_open(text, names, &[])?;
                    let _ = write!(out, " table:formula=\"of:={}\"/>", escaped(&formula));
                }
            }
        }
        out.push_str("</table:table-row>");
    }
    out.push_str("</table:table>");
    Ok(out)
}

fn page_layout(name: &str, width: &str, height: &str, orientation: &str) -> String {
    format!(
        "<style:page-layout style:name=\"{name}\"><style:page-layout-properties \
         fo:page-width=\"{width}\" fo:page-height=\"{height}\" \
         style:print-orientation=\"{orientation}\" fo:margin=\"1.5cm\" \
         style:scale-to-X=\"1\" style:scale-to-Y=\"0\"/></style:page-layout>"
    )
}

/// The frozen header row of each sheet.
fn settings(sheets: &[Sheet]) -> String {
    let item = |name: &str, kind: &str, value: i32| {
        format!(
            "<config:config-item config:name=\"{name}\" config:type=\"{kind}\">{value}</config:config-item>"
        )
    };
    let tables: String = sheets
        .iter()
        .map(|sheet| {
            format!(
                "<config:config-item-map-entry config:name=\"{}\">{}{}{}{}{}{}{}{}</config:config-item-map-entry>",
                escaped(&sheet.name),
                item("HorizontalSplitMode", "short", 0),
                item("VerticalSplitMode", "short", 2),
                item("VerticalSplitPosition", "int", 1),
                item("ActiveSplitRange", "short", 2),
                item("PositionLeft", "int", 0),
                item("PositionRight", "int", 0),
                item("PositionTop", "int", 0),
                item("PositionBottom", "int", 1),
            )
        })
        .collect();
    format!(
        "{HEAD}<office:document-settings xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
         xmlns:config=\"urn:oasis:names:tc:opendocument:xmlns:config:1.0\" xmlns:ooo=\"http://openoffice.org/2004/office\" office:version=\"1.3\">\
         <office:settings><config:config-item-set config:name=\"ooo:view-settings\">\
         <config:config-item-map-indexed config:name=\"Views\"><config:config-item-map-entry>\
         <config:config-item config:name=\"ViewId\" config:type=\"string\">view1</config:config-item>\
         <config:config-item-map-named config:name=\"Tables\">{tables}</config:config-item-map-named>\
         </config:config-item-map-entry></config:config-item-map-indexed></config:config-item-set>\
         </office:settings></office:document-settings>"
    )
}

pub(crate) fn create(sheets: &[Sheet]) -> Result<Vec<u8>, CreateError> {
    let names: Vec<String> = sheets.iter().map(|s| s.name.clone()).collect();
    let mut styles = Styles::default();
    let mut automatic = String::new();
    let mut tables = String::new();
    for (index, sheet) in sheets.iter().enumerate() {
        tables.push_str(&table(index, sheet, &names, &mut styles, &mut automatic)?);
    }
    let content = format!(
        "{HEAD}<office:document-content {NAMESPACES}><office:automatic-styles>{automatic}{}\
         </office:automatic-styles><office:body><office:spreadsheet>{tables}\
         </office:spreadsheet></office:body></office:document-content>",
        styles.xml()
    );
    let styles_part = format!(
        "{HEAD}<office:document-styles {NAMESPACES}><office:styles>\
         <style:style style:name=\"Default\" style:family=\"table-cell\"/></office:styles>\
         <office:automatic-styles>{}{}</office:automatic-styles><office:master-styles>\
         <style:master-page style:name=\"Default\" style:page-layout-name=\"pm1\"/>\
         <style:master-page style:name=\"Yatay\" style:page-layout-name=\"pm2\"/>\
         </office:master-styles></office:document-styles>",
        page_layout("pm1", "21cm", "29.7cm", "portrait"),
        page_layout("pm2", "29.7cm", "21cm", "landscape"),
    );
    let entry = |path: &str, kind: &str| {
        format!(
            "<manifest:file-entry manifest:full-path=\"{path}\" manifest:media-type=\"{kind}\"/>"
        )
    };
    let manifest = format!(
        "{HEAD}<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" \
         manifest:version=\"1.3\">{}{}{}{}</manifest:manifest>",
        entry("/", MIME),
        entry("content.xml", "text/xml"),
        entry("styles.xml", "text/xml"),
        entry("settings.xml", "text/xml"),
    );
    package(
        &[("mimetype", MIME)],
        &[
            ("content.xml".to_owned(), content),
            ("styles.xml".to_owned(), styles_part),
            ("settings.xml".to_owned(), settings(sheets)),
            ("META-INF/manifest.xml".to_owned(), manifest),
        ],
    )
}
