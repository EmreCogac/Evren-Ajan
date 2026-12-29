//! The `.xlsx` package of a new workbook.

use super::{CellRef, column_name, format::serial, formula, write::check_text};
use crate::create::{CreateError, NumberFormat, Sheet, Value, escaped, package};

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELATIONS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
const OFFICE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
/// Ids from here on are free for custom number formats.
const FIRST_CUSTOM: usize = 164;

/// The cell formats used, in the order of `cellXfs`: bold, bordered and the
/// number format code.
#[derive(Default)]
struct Styles {
    codes: Vec<String>,
    formats: Vec<(bool, bool, usize)>,
}

impl Styles {
    fn id(&mut self, bold: bool, border: bool, format: Option<&NumberFormat>) -> usize {
        if !bold && !border && format.is_none() {
            return 0;
        }
        let number = match format {
            None => 0,
            Some(format) => {
                let code = format.code();
                match code.as_str() {
                    "0" => 1,
                    "0.00" => 2,
                    "#,##0" => 3,
                    "#,##0.00" => 4,
                    "0%" => 9,
                    "0.00%" => 10,
                    _ => {
                        let at = self
                            .codes
                            .iter()
                            .position(|c| *c == code)
                            .unwrap_or_else(|| {
                                self.codes.push(code.clone());
                                self.codes.len() - 1
                            });
                        FIRST_CUSTOM + at
                    }
                }
            }
        };
        let wanted = (bold, border, number);
        let at = self
            .formats
            .iter()
            .position(|f| *f == wanted)
            .unwrap_or_else(|| {
                self.formats.push(wanted);
                self.formats.len() - 1
            });
        at + 1
    }

    fn xml(&self) -> String {
        let mut out = format!("{HEAD}<styleSheet xmlns=\"{MAIN}\">");
        if !self.codes.is_empty() {
            out.push_str(&format!("<numFmts count=\"{}\">", self.codes.len()));
            for (at, code) in self.codes.iter().enumerate() {
                out.push_str(&format!(
                    "<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>",
                    FIRST_CUSTOM + at,
                    escaped(code)
                ));
            }
            out.push_str("</numFmts>");
        }
        out.push_str(
            "<fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font>\
             <font><b/><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font></fonts>\
             <fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill>\
             <fill><patternFill patternType=\"gray125\"/></fill></fills>\
             <borders count=\"2\"><border><left/><right/><top/><bottom/><diagonal/></border>\
             <border><left style=\"thin\"/><right style=\"thin\"/><top style=\"thin\"/>\
             <bottom style=\"thin\"/><diagonal/></border></borders>\
             <cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>",
        );
        out.push_str(&format!(
            "<cellXfs count=\"{}\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>",
            self.formats.len() + 1
        ));
        for &(bold, border, number) in &self.formats {
            out.push_str(&format!(
                "<xf numFmtId=\"{number}\" fontId=\"{}\" fillId=\"0\" borderId=\"{}\" xfId=\"0\"{}{}{}/>",
                u8::from(bold),
                u8::from(border),
                if number > 0 { " applyNumberFormat=\"1\"" } else { "" },
                if bold { " applyFont=\"1\"" } else { "" },
                if border { " applyBorder=\"1\"" } else { "" },
            ));
        }
        out.push_str(
            "</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/>\
             </cellStyles></styleSheet>",
        );
        out
    }
}

fn worksheet(
    sheet: &Sheet,
    first: bool,
    names: &[String],
    styles: &mut Styles,
) -> Result<String, CreateError> {
    let columns = sheet.header.len();
    let formats: Vec<Option<NumberFormat>> = (0..columns)
        .map(|c| sheet.format(c))
        .collect::<Result<_, _>>()?;
    let last = CellRef {
        row: sheet.rows.len() as u32 + 1,
        col: columns as u32,
    };
    let mut out = format!(
        "{HEAD}<worksheet xmlns=\"{MAIN}\"><sheetPr><pageSetUpPr fitToPage=\"1\"/></sheetPr>\
         <dimension ref=\"A1:{}\"/><sheetViews><sheetView {}workbookViewId=\"0\">\
         <pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/>\
         <selection pane=\"bottomLeft\" activeCell=\"A2\" sqref=\"A2\"/></sheetView></sheetViews>\
         <sheetFormatPr defaultRowHeight=\"15\"/><cols>",
        last.name(),
        if first { "tabSelected=\"1\" " } else { "" },
    );
    for (at, format) in formats.iter().enumerate() {
        // Cells filled in later take the format of their column.
        let style = styles.id(false, false, format.as_ref());
        let style = match style {
            0 => String::new(),
            id => format!(" style=\"{id}\""),
        };
        out.push_str(&format!(
            "<col min=\"{0}\" max=\"{0}\" width=\"{1}\" customWidth=\"1\"{style}/>",
            at + 1,
            sheet.width(at),
        ));
    }
    out.push_str("</cols><sheetData>");
    let rows = std::iter::once(&sheet.header).chain(&sheet.rows);
    for (index, row) in (1u32..).zip(rows) {
        out.push_str(&format!("<row r=\"{index}\">"));
        for (col, column_format) in formats.iter().enumerate() {
            let value = row.get(col).unwrap_or(&Value::Empty);
            let header = index == 1;
            // A date is a date even in the header or in a number column.
            let format = match value {
                Value::Date(..) => Some(NumberFormat::Date),
                _ if header => None,
                _ => column_format.clone(),
            };
            let style = styles.id(header, true, format.as_ref());
            let name = format!("{}{index}", column_name(col as u32 + 1));
            let open = format!("<c r=\"{name}\" s=\"{style}\"");
            match value {
                Value::Empty => out.push_str(&format!("{open}/>")),
                Value::Number(n) => out.push_str(&format!("{open}><v>{n}</v></c>")),
                Value::Bool(flag) => {
                    out.push_str(&format!("{open} t=\"b\"><v>{}</v></c>", u8::from(*flag)));
                }
                Value::Text(text) => {
                    let text = check_text(text)?;
                    out.push_str(&format!(
                        "{open} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
                        escaped(&text)
                    ));
                }
                Value::Date(year, month, day) => {
                    let serial = serial(*year, *month, *day, false).ok_or(CreateError::Refused(
                        "Tarih geçersiz. 1900'den sonraki gerçek bir gün yaz.",
                    ))?;
                    out.push_str(&format!("{open}><v>{serial}</v></c>"));
                }
                Value::Formula(text) => {
                    let formula = formula::check(text, names).map_err(CreateError::Refused)?;
                    out.push_str(&format!("{open}><f>{}</f></c>", escaped(&formula)));
                }
            }
        }
        out.push_str("</row>");
    }
    out.push_str(&format!(
        "</sheetData><pageMargins left=\"0.5\" right=\"0.5\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>\
         <pageSetup paperSize=\"9\" orientation=\"{}\" fitToWidth=\"1\" fitToHeight=\"0\"/></worksheet>",
        if sheet.landscape { "landscape" } else { "portrait" }
    ));
    Ok(out)
}

pub(crate) fn create(sheets: &[Sheet]) -> Result<Vec<u8>, CreateError> {
    let names: Vec<String> = sheets.iter().map(|s| s.name.clone()).collect();
    let mut styles = Styles::default();
    let mut parts = Vec::new();
    let mut overrides = format!(
        "<Override PartName=\"/xl/workbook.xml\" ContentType=\"{OFFICE}.sheet.main+xml\"/>\
         <Override PartName=\"/xl/styles.xml\" ContentType=\"{OFFICE}.styles+xml\"/>"
    );
    let mut entries = String::new();
    let mut rels = String::new();
    for (at, sheet) in (1..).zip(sheets) {
        parts.push((
            format!("xl/worksheets/sheet{at}.xml"),
            worksheet(sheet, at == 1, &names, &mut styles)?,
        ));
        overrides.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{at}.xml\" ContentType=\"{OFFICE}.worksheet+xml\"/>"
        ));
        entries.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{at}\" r:id=\"rId{at}\"/>",
            escaped(&sheet.name)
        ));
        rels.push_str(&format!(
            "<Relationship Id=\"rId{at}\" Type=\"{RELATIONS}/worksheet\" Target=\"worksheets/sheet{at}.xml\"/>"
        ));
    }
    rels.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"{RELATIONS}/styles\" Target=\"styles.xml\"/>",
        sheets.len() + 1
    ));
    let relationships = |body: &str| {
        format!("{HEAD}<Relationships xmlns=\"{PACKAGE}/relationships\">{body}</Relationships>")
    };
    let content_types = format!(
        "{HEAD}<Types xmlns=\"{PACKAGE}/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>{overrides}</Types>"
    );
    // Formulas carry no stored results, so ask for them to be worked out.
    let workbook = format!(
        "{HEAD}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{RELATIONS}\"><bookViews><workbookView/></bookViews>\
         <sheets>{entries}</sheets><calcPr calcId=\"191029\" fullCalcOnLoad=\"1\"/></workbook>"
    );
    parts.splice(
        0..0,
        [
            ("[Content_Types].xml".to_owned(), content_types),
            (
                "_rels/.rels".to_owned(),
                relationships(&format!(
                    "<Relationship Id=\"rId1\" Type=\"{RELATIONS}/officeDocument\" Target=\"xl/workbook.xml\"/>"
                )),
            ),
            ("xl/workbook.xml".to_owned(), workbook),
            ("xl/_rels/workbook.xml.rels".to_owned(), relationships(&rels)),
            ("xl/styles.xml".to_owned(), styles.xml()),
        ],
    );
    package(&[], &parts)
}
