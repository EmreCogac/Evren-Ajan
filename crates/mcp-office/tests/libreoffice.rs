//! Files written by the office writers, opened by a real LibreOffice.
//!
//! Needs `soffice`, so the tests are ignored by default:
//! `EVREN_LIBREOFFICE_TEST=1 cargo test -p evren-mcp-office --test libreoffice -- --ignored`
//!
//! What this cannot see: LibreOffice is more forgiving than Microsoft Office,
//! so a file that passes here may still be refused or repaired by Excel or Word.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use evren_mcp_office::{
    create::{self, Format, Sheet, Value},
    excel::{self, ExcelError},
    limits::RunError,
    ods::{self, OdsError},
    word::{
        WordError,
        write::{self, Align, Block, Edit, NewDocument, PageNumbers, Run, Table, Text},
    },
};
use quick_xml::{
    Reader,
    escape::unescape,
    events::{BytesStart, Event},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const TIME_LIMIT: Duration = Duration::from_secs(180);
const TURKISH: &str = "ığüşöçİ IĞÜŞÖÇ";

// ---------------------------------------------------------------- LibreOffice

/// One private LibreOffice profile and working folder.
struct Office {
    program: String,
    dir: PathBuf,
    runs: AtomicUsize,
}

#[derive(Clone, Copy)]
enum Input {
    Xlsx,
    Ods,
    Docx,
}

impl Input {
    fn extension(self) -> &'static str {
        match self {
            Self::Xlsx => "xlsx",
            Self::Ods => "ods",
            Self::Docx => "docx",
        }
    }

    /// Named, so that a broken package is not opened as plain text instead.
    fn filter(self) -> &'static str {
        match self {
            Self::Xlsx => "Calc MS Excel 2007 XML",
            Self::Ods => "calc8",
            Self::Docx => "MS Word 2007 XML",
        }
    }
}

/// Separator `,`, quote `"`, UTF-8, English (US), cells as shown, every sheet.
const CSV: &str =
    "csv:Text - txt - csv (StarCalc):44,34,76,1,,1033,false,false,true,false,false,-1";
const TXT: &str = "txt:Text (encoded):UTF8";

impl Office {
    fn new(name: &str) -> Self {
        assert_eq!(
            std::env::var("EVREN_LIBREOFFICE_TEST").as_deref(),
            Ok("1"),
            "set EVREN_LIBREOFFICE_TEST=1 to run the LibreOffice tests"
        );
        let program = std::env::var("SOFFICE").unwrap_or_else(|_| "soffice".to_owned());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("libreoffice-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // A missing program must not look like a refused file.
        let version = Command::new(&program)
            .arg("--version")
            .output()
            .unwrap_or_else(|e| panic!("cannot run {program}: {e}"));
        assert!(version.status.success(), "{program} --version failed");
        Self {
            program,
            dir,
            runs: AtomicUsize::new(0),
        }
    }

    /// Converts the bytes and returns the folder with the output, or what
    /// LibreOffice said when it produced nothing.
    fn convert(&self, bytes: &[u8], input: Input, to: &str) -> Result<PathBuf, String> {
        let run = self.runs.fetch_add(1, Ordering::Relaxed);
        let work = self.dir.join(format!("run{run}"));
        let out = work.join("out");
        fs::create_dir_all(&out).unwrap();
        let file = work.join(format!("file.{}", input.extension()));
        fs::write(&file, bytes).unwrap();
        let log = work.join("log.txt");
        let log_file = File::create(&log).unwrap();

        let mut command = Command::new(&self.program);
        command
            .arg(format!(
                "-env:UserInstallation=file://{}",
                self.dir.join("profile").display()
            ))
            .args(["--headless", "--norestore", "--nolockcheck"])
            .arg(format!("--infilter={}", input.filter()))
            .args(["--convert-to", to, "--outdir"])
            .arg(&out)
            .arg(&file)
            .env("LANG", "C.UTF-8")
            .env("LC_ALL", "C.UTF-8")
            .stdin(Stdio::null())
            .stdout(log_file.try_clone().unwrap())
            .stderr(log_file);
        // Its own group, so that the time limit also ends what it starts.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command.spawn().expect("soffice starts");
        let started = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if started.elapsed() > TIME_LIMIT {
                #[cfg(unix)]
                let _ = Command::new("kill")
                    .args(["-KILL", "--", &format!("-{}", child.id())])
                    .status();
                let _ = child.kill();
                let _ = child.wait();
                panic!("soffice did not finish within {TIME_LIMIT:?}");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if fs::read_dir(&out).unwrap().next().is_none() {
            return Err(fs::read_to_string(&log).unwrap_or_default());
        }
        Ok(out)
    }

    fn single(&self, bytes: &[u8], input: Input, to: &str) -> Result<String, String> {
        let out = self.convert(bytes, input, to)?;
        let extension = to.split(':').next().unwrap();
        let text = fs::read_to_string(out.join(format!("file.{extension}")))
            .map_err(|e| format!("no {extension} output: {e}"))?;
        Ok(text.trim_start_matches('\u{feff}').to_owned())
    }

    /// Every sheet as LibreOffice shows it, by sheet name.
    fn sheets(&self, bytes: &[u8], input: Input) -> Result<Sheets, String> {
        let out = self.convert(bytes, input, CSV)?;
        let mut sheets = BTreeMap::new();
        for entry in fs::read_dir(out).unwrap() {
            let path = entry.unwrap().path();
            let stem = path.file_stem().unwrap().to_str().unwrap();
            let name = stem.strip_prefix("file-").unwrap_or(stem).to_owned();
            sheets.insert(name, parse_csv(&fs::read_to_string(&path).unwrap()));
        }
        Ok(Sheets(sheets))
    }

    fn xml(&self, bytes: &[u8], input: Input, to: &str) -> Element {
        parse_xml(&self.single(bytes, input, to).unwrap())
    }
}

// ----------------------------------------------------------------------- CSV

struct Sheets(BTreeMap<String, Vec<Vec<String>>>);

fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.next_if_eq(&'"').is_some() => cell.push('"'),
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

impl Sheets {
    fn names(&self) -> BTreeSet<&str> {
        self.0.keys().map(String::as_str).collect()
    }

    /// The shown text of a cell such as `B3`; empty when there is none.
    fn get(&self, sheet: &str, cell: &str) -> &str {
        let column = usize::from(cell.as_bytes()[0] - b'A');
        let row: usize = cell[1..].parse().unwrap();
        self.0
            .get(sheet)
            .and_then(|rows| rows.get(row - 1))
            .and_then(|cells| cells.get(column))
            .map_or("", String::as_str)
    }

    fn differences(&self, sheet: &str, expected: &[(&str, &str)]) -> Vec<String> {
        expected
            .iter()
            .filter(|(cell, wanted)| self.get(sheet, cell) != *wanted)
            .map(|(cell, wanted)| {
                format!(
                    "{sheet}!{cell}: expected {wanted:?}, LibreOffice shows {:?}",
                    self.get(sheet, cell)
                )
            })
            .collect()
    }

    #[track_caller]
    fn expect(&self, sheet: &str, expected: &[(&str, &str)]) {
        assert!(
            self.0.contains_key(sheet),
            "no sheet {sheet:?} in {:?}",
            self.names()
        );
        let differences = self.differences(sheet, expected);
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }
}

// ----------------------------------------------------------------------- XML

#[derive(Default)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Child>,
}

enum Child {
    Element(Element),
    Text(String),
}

fn element(start: &BytesStart) -> Element {
    Element {
        name: start.name().0.to_owned(),
        attributes: start
            .attributes()
            .map(|a| {
                let a = a.unwrap();
                (a.key.0.to_owned(), unescape(&a.value).unwrap().into_owned())
            })
            .collect(),
        children: Vec::new(),
    }
}

fn parse_xml(text: &str) -> Element {
    let mut reader = Reader::from_str(text);
    let mut open = vec![Element::default()];
    loop {
        let child = match reader.read_event().expect("LibreOffice writes valid XML") {
            Event::Start(start) => {
                open.push(element(&start));
                continue;
            }
            Event::Empty(start) => Child::Element(element(&start)),
            Event::End(_) => Child::Element(open.pop().unwrap()),
            Event::Text(t) => Child::Text(t.to_string()),
            Event::GeneralRef(r) => {
                Child::Text(unescape(&format!("&{};", &*r)).unwrap().into_owned())
            }
            Event::Eof => break,
            _ => continue,
        };
        open.last_mut().unwrap().children.push(child);
    }
    open.pop().unwrap()
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|c| match c {
            Child::Element(e) => Some(e),
            Child::Text(_) => None,
        })
    }

    /// Every descendant with the name, in document order.
    fn all<'a>(&'a self, name: &str) -> Vec<&'a Element> {
        let mut found = Vec::new();
        for child in self.elements() {
            if child.name == name {
                found.push(child);
            }
            found.extend(child.all(name));
        }
        found
    }

    fn text(&self) -> String {
        let mut out = String::new();
        for child in &self.children {
            match child {
                Child::Text(t) => out.push_str(t),
                Child::Element(e) => match e.name.as_str() {
                    "text:s" => {
                        let count = e.attr("text:c").and_then(|c| c.parse().ok()).unwrap_or(1);
                        out.push_str(&" ".repeat(count));
                    }
                    "text:tab" => out.push('\t'),
                    "text:line-break" => out.push('\n'),
                    _ => out.push_str(&e.text()),
                },
            }
        }
        out
    }

    fn named<'a>(&'a self, element: &str, attribute: &str, value: &str) -> Option<&'a Element> {
        self.all(element)
            .into_iter()
            .find(|e| e.attr(attribute) == Some(value))
    }

    /// Whether the style, or one it builds on, is bold.
    fn bold_style(&self, name: &str) -> bool {
        let Some(style) = self.named("style:style", "style:name", name) else {
            return false;
        };
        let weight = style
            .all("style:text-properties")
            .first()
            .and_then(|p| p.attr("fo:font-weight"));
        match weight {
            Some(weight) => weight == "bold",
            None => style
                .attr("style:parent-style-name")
                .is_some_and(|parent| self.bold_style(parent)),
        }
    }
}

/// The element at a position among rows or cells that may be stored repeated.
fn repeated<'a>(
    elements: impl IntoIterator<Item = &'a Element>,
    attribute: &str,
    at: usize,
) -> &'a Element {
    let mut next = 0;
    for element in elements {
        next += element
            .attr(attribute)
            .and_then(|n| n.parse().ok())
            .unwrap_or(1usize);
        if at < next {
            return element;
        }
    }
    panic!("nothing at position {at}");
}

fn table<'a>(document: &'a Element, sheet: &str) -> &'a Element {
    document
        .named("table:table", "table:name", sheet)
        .unwrap_or_else(|| panic!("no sheet {sheet}"))
}

fn cell_is_bold(document: &Element, sheet: &str, row: usize, column: usize) -> bool {
    let table = table(document, sheet);
    let cells = repeated(
        table.all("table:table-row"),
        "table:number-rows-repeated",
        row,
    );
    let cell = repeated(cells.elements(), "table:number-columns-repeated", column);
    let style = cell.attr("table:style-name").or_else(|| {
        repeated(
            table.all("table:table-column"),
            "table:number-columns-repeated",
            column,
        )
        .attr("table:default-cell-style-name")
    });
    style.is_some_and(|s| document.bold_style(s))
}

/// The column width in centimetres.
fn column_width(document: &Element, sheet: &str, column: usize) -> f64 {
    let element = repeated(
        table(document, sheet).all("table:table-column"),
        "table:number-columns-repeated",
        column,
    );
    let style = element.attr("table:style-name").expect("column style");
    let width = document
        .named("style:style", "style:name", style)
        .expect("column style exists")
        .all("style:table-column-properties")[0]
        .attr("style:column-width")
        .expect("column width");
    let (number, unit) = width.split_at(width.len() - 2);
    let number: f64 = number.parse().unwrap();
    match unit {
        "cm" => number,
        "mm" => number / 10.0,
        "in" => number * 2.54,
        other => panic!("unknown unit {other}"),
    }
}

fn orientation<'a>(document: &'a Element, sheet: &str) -> &'a str {
    let style = table(document, sheet)
        .attr("table:style-name")
        .expect("table style");
    let master = document
        .named("style:style", "style:name", style)
        .and_then(|s| s.attr("style:master-page-name"))
        .expect("master page name");
    let layout = document
        .named("style:master-page", "style:name", master)
        .and_then(|m| m.attr("style:page-layout-name"))
        .expect("page layout name");
    document
        .named("style:page-layout", "style:name", layout)
        .expect("page layout")
        .all("style:page-layout-properties")[0]
        .attr("style:print-orientation")
        .unwrap_or("portrait")
}

/// The number of frozen rows of a sheet, from the view settings.
fn frozen_rows(document: &Element, sheet: &str) -> Option<String> {
    let entry = document
        .named("config:config-item-map-named", "config:name", "Tables")?
        .named("config:config-item-map-entry", "config:name", sheet)?;
    let item = |name| {
        entry
            .named("config:config-item", "config:name", name)
            .map(Element::text)
    };
    // Mode 2 is frozen; 1 would be a split that scrolls.
    (item("VerticalSplitMode")? == "2").then(|| item("VerticalSplitPosition"))?
}

// ------------------------------------------------------------------- Writers

/// Only a few parsers may run at once, and tests run in parallel.
fn retry<T, E>(busy: fn(&E) -> bool, mut call: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    loop {
        match call() {
            Err(e) if busy(&e) => std::thread::yield_now(),
            other => return other,
        }
    }
}

fn xlsx_apply(bytes: &[u8], changes: &[excel::write::Change]) -> Vec<u8> {
    let busy = |e: &ExcelError| matches!(e, ExcelError::Run(RunError::Busy));
    retry(busy, || excel::write::apply(bytes, changes))
        .unwrap()
        .bytes
}

fn ods_apply(bytes: &[u8], changes: &[ods::Change]) -> Vec<u8> {
    let busy = |e: &OdsError| matches!(e, OdsError::Run(RunError::Busy));
    retry(busy, || ods::apply(bytes, changes)).unwrap().bytes
}

fn docx_edit(bytes: &[u8], change: &Edit) -> Vec<u8> {
    let busy = |e: &WordError| matches!(e, WordError::Run(RunError::Busy));
    retry(busy, || write::edit(bytes, change)).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    fs::read(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// The package with one part replaced by what `damage` makes of it.
fn damaged(bytes: &[u8], part: &str, damage: impl Fn(String) -> String) -> Vec<u8> {
    let mut source = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    let mut found = false;
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == part {
            found = true;
            let before = String::from_utf8(data).unwrap();
            let after = damage(before.clone());
            assert_ne!(before, after, "the damage changed nothing");
            data = after.into_bytes();
        }
        out.start_file(name, SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    assert!(found, "no part {part}");
    out.finish().unwrap().into_inner()
}

fn half(text: String) -> String {
    let mut at = text.len() / 2;
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    text[..at].to_owned()
}

// ------------------------------------------------- Existing spreadsheets

const GRADES: &str = "9-A Notları";
const RENAMED: &str = "Şube İçi Notlar";
const SUMMARY: &str = "Özet ığ";

/// The PLAN phase 2 example: each student's average in a new column.
fn averages() -> Vec<String> {
    (3..=7).map(|n| format!("=AVERAGE(C{n}:D{n})")).collect()
}

/// What both formats must show in the grade sheet after the changes.
const GRADE_CELLS: &[(&str, &str)] = &[
    ("B2", "Öğrenci Adı"),
    ("I2", "Dönem Ortalaması"),
    ("B3", "Deneme Çağlar"),
    ("E3", "85.00"),
    ("F3", "14.09.2026"),
    ("H3", "Geçti"),
    // C4 and C6 changed, so these results must be new ones.
    ("C4", "95"),
    ("E4", "82.50"),
    ("B5", "Örnek Işık"),
    ("D5", ""),
    ("E5", "55.00"),
    ("E6", "67.50"),
    ("H6", "Geçti"),
    ("B7", "Kurgu Öztürk"),
    ("E7", "97.50"),
    ("B8", "Sınıf Ortalaması"),
    ("E8", "77.50"),
];

#[test]
#[ignore = "needs LibreOffice"]
fn a_changed_xlsx_shows_what_was_meant() {
    use excel::write::{CellValue, Change};
    let office = Office::new("xlsx-changed");
    let set = |sheet: &str, cell: &str, value| Change::SetCell {
        sheet: sheet.to_owned(),
        cell: cell.to_owned(),
        value,
        number_format: None,
    };
    let formula = |f: &str| CellValue::Formula(f.to_owned());
    let text = |t: &str| CellValue::Text(t.to_owned());
    let written = xlsx_apply(
        &fixture("sinif-listesi.xlsx"),
        &[
            set(GRADES, "C4", CellValue::Number(95.0)),
            set(GRADES, "C6", CellValue::Number(90.0)),
            Change::AddColumn {
                sheet: GRADES.to_owned(),
                header_row: 2,
                header: "Dönem Ortalaması".to_owned(),
                values: averages().iter().map(|f| formula(f)).collect(),
                number_format: Some("0.00".to_owned()),
            },
            Change::SetCell {
                sheet: GRADES.to_owned(),
                cell: "I8".to_owned(),
                value: formula("=AVERAGE(I3:I7)"),
                number_format: Some("0.00".to_owned()),
            },
            Change::SetFormat {
                sheet: GRADES.to_owned(),
                range: "A3:A7".to_owned(),
                bold: Some(true),
                number_format: Some("000".to_owned()),
            },
            Change::SetColumnWidth {
                sheet: GRADES.to_owned(),
                column: "B".to_owned(),
                width: 40.0,
            },
            set("Devamsızlık", "B2", CellValue::Number(5.0)),
            Change::AddSheet {
                name: SUMMARY.to_owned(),
            },
            set(SUMMARY, "A1", text(TURKISH)),
            set(SUMMARY, "A2", formula("='9-A Notları'!E8")),
            set(SUMMARY, "A3", text("00123")),
            set(SUMMARY, "A4", CellValue::Bool(true)),
            set(
                SUMMARY,
                "A5",
                CellValue::Date {
                    year: 2026,
                    month: 12,
                    day: 31,
                },
            ),
            set(SUMMARY, "A6", text("=1+1; \"tırnak\" & <etiket> _x0041_")),
            Change::SetCell {
                sheet: SUMMARY.to_owned(),
                cell: "A7".to_owned(),
                value: CellValue::Number(1234.5),
                number_format: Some("#,##0.00".to_owned()),
            },
            set(SUMMARY, "A8", formula("=IF(A7>1000,\"büyük\",\"küçük\")")),
            Change::RenameSheet {
                sheet: GRADES.to_owned(),
                name: RENAMED.to_owned(),
            },
            Change::DeleteSheet {
                sheet: "Yoklama".to_owned(),
            },
        ],
    );

    let sheets = office.sheets(&written, Input::Xlsx).unwrap();
    assert_eq!(
        sheets.names(),
        BTreeSet::from([RENAMED, "Devamsızlık", SUMMARY])
    );
    sheets.expect(RENAMED, GRADE_CELLS);
    sheets.expect(
        RENAMED,
        &[
            ("G3", "95%"),
            ("A3", "001"),
            ("A7", "005"),
            ("I3", "85.00"),
            ("I4", "82.50"),
            ("I5", "55.00"),
            ("I6", "67.50"),
            ("I7", "97.50"),
            ("I8", "77.50"),
        ],
    );
    sheets.expect(
        "Devamsızlık",
        &[("B2", "5"), ("B5", "14"), ("C2", "TRUE"), ("C3", "FALSE")],
    );
    sheets.expect(
        SUMMARY,
        &[
            ("A1", TURKISH),
            ("A2", "77.50"),
            ("A3", "00123"),
            ("A4", "TRUE"),
            ("A5", "31.12.2026"),
            ("A6", "=1+1; \"tırnak\" & <etiket> _x0041_"),
            ("A7", "1,234.50"),
            ("A8", "büyük"),
        ],
    );

    let document = office.xml(&written, Input::Xlsx, "fods");
    for row in 2..7 {
        assert!(cell_is_bold(&document, RENAMED, row, 0), "A{}", row + 1);
    }
    assert!(!cell_is_bold(&document, RENAMED, 2, 1), "B3 is not bold");
    let (names, marks) = (
        column_width(&document, RENAMED, 1),
        column_width(&document, RENAMED, 2),
    );
    assert!(names > 2.5 * marks, "B is {names} cm, C is {marks} cm");
}

#[test]
#[ignore = "needs LibreOffice"]
fn a_changed_ods_shows_what_was_meant() {
    use ods::{CellValue, Change};
    let office = Office::new("ods-changed");
    let set = |sheet: &str, cell: &str, value| Change::SetCell {
        sheet: sheet.to_owned(),
        cell: cell.to_owned(),
        value,
    };
    let formula = |f: &str| CellValue::Formula(f.to_owned());
    let text = |t: &str| CellValue::Text(t.to_owned());
    let written = ods_apply(
        &fixture("sinif-listesi.ods"),
        &[
            set(GRADES, "C4", CellValue::Number(95.0)),
            set(GRADES, "C6", CellValue::Number(90.0)),
            Change::AddColumn {
                sheet: GRADES.to_owned(),
                header_row: 2,
                header: "Dönem Ortalaması".to_owned(),
                values: averages().iter().map(|f| formula(f)).collect(),
            },
            set(GRADES, "I8", formula("=AVERAGE(I3:I7)")),
            set("Devamsızlık", "B2", CellValue::Number(5.0)),
            Change::AddSheet {
                name: SUMMARY.to_owned(),
            },
            set(SUMMARY, "A1", text(TURKISH)),
            set(SUMMARY, "A2", formula("='9-A Notları'!E8")),
            set(SUMMARY, "A3", text("00123")),
            set(SUMMARY, "A4", CellValue::Bool(true)),
            set(
                SUMMARY,
                "A5",
                CellValue::Date {
                    year: 2026,
                    month: 12,
                    day: 31,
                },
            ),
            set(SUMMARY, "A6", text("=1+1; \"tırnak\" & <etiket>")),
            set(SUMMARY, "A7", text("iki  boşluk\tsekme\nsatır")),
            set(SUMMARY, "A8", formula("=IF(A2>50,\"büyük\",\"küçük\")")),
            Change::RenameSheet {
                sheet: GRADES.to_owned(),
                name: RENAMED.to_owned(),
            },
            Change::DeleteSheet {
                sheet: "Yoklama".to_owned(),
            },
        ],
    );

    let sheets = office.sheets(&written, Input::Ods).unwrap();
    assert_eq!(
        sheets.names(),
        BTreeSet::from([RENAMED, "Devamsızlık", SUMMARY])
    );
    sheets.expect(RENAMED, GRADE_CELLS);
    sheets.expect(
        RENAMED,
        &[
            // The fixture puts the sign first, as Turkish does.
            ("G3", "%95"),
            ("I3", "85"),
            ("I4", "82.5"),
            ("I5", "55"),
            ("I6", "67.5"),
            ("I7", "97.5"),
            ("I8", "77.5"),
        ],
    );
    sheets.expect(
        "Devamsızlık",
        &[("B2", "5"), ("B5", "14"), ("C2", "TRUE"), ("C3", "FALSE")],
    );
    sheets.expect(
        SUMMARY,
        &[
            ("A1", TURKISH),
            ("A2", "77.50"),
            ("A3", "00123"),
            ("A4", "TRUE"),
            ("A5", "31.12.2026"),
            ("A6", "=1+1; \"tırnak\" & <etiket>"),
            ("A7", "iki  boşluk\tsekme\nsatır"),
            ("A8", "büyük"),
        ],
    );
}

// ------------------------------------------------------ New spreadsheets

#[test]
#[ignore = "needs LibreOffice"]
fn a_new_workbook_shows_what_was_meant() {
    const MAIN: &str = "Notlar 9-A";
    const OTHER: &str = "Ali'nin Özeti <&>";
    let office = Office::new("new-workbook");
    let text = |t: &str| Value::Text(t.to_owned());
    let formula = |f: &str| Value::Formula(f.to_owned());
    let student = |row: u32, name: &str, first: f64, second: f64, rest: [Value; 3]| {
        let [rate, fee, code] = rest;
        vec![
            text(name),
            Value::Number(first),
            Value::Number(second),
            formula(&format!("=AVERAGE(B{row}:C{row})")),
            formula(&format!("=IF(D{row}>=50,\"Geçti\",\"Kaldı\")")),
            Value::Date(2026, 9, 14),
            rate,
            fee,
            code,
        ]
    };
    let header = [
        "Ad",
        "1. Sınav",
        "2. Sınav",
        "Ortalama",
        "Durum",
        "Tarih",
        "Oran",
        "Ücret",
        "Kod",
    ];
    let sheets = [
        Sheet {
            name: MAIN.to_owned(),
            header: header.iter().map(|h| text(h)).collect(),
            rows: vec![
                student(
                    2,
                    "Ayşe Örnek",
                    80.0,
                    90.0,
                    [Value::Number(0.95), Value::Number(1234.5), text("00123")],
                ),
                student(
                    3,
                    TURKISH,
                    30.0,
                    40.0,
                    [Value::Number(0.5), Value::Number(2.0), text("=1+1")],
                ),
                vec![
                    text("Sınıf Ortalaması"),
                    formula("='Ali''nin Özeti <&>'!A1"),
                    Value::Bool(false),
                    formula("=AVERAGE(D2:D3)"),
                ],
                vec![text("  iki\nsatır \"tırnak\", virgül")],
            ],
            formats: vec![
                None,
                None,
                None,
                Some("0.00".to_owned()),
                None,
                None,
                Some("0%".to_owned()),
                Some("#,##0.00 \"TL\"".to_owned()),
            ],
            ..Sheet::default()
        },
        Sheet {
            name: OTHER.to_owned(),
            header: vec![text("Başlık İğ")],
            rows: vec![vec![formula("='Notlar 9-A'!D4")]],
            widths: vec![Some(40.0)],
            landscape: true,
            ..Sheet::default()
        },
    ];

    for (format, input) in [(Format::Xlsx, Input::Xlsx), (Format::Ods, Input::Ods)] {
        let bytes = create::create(format, &sheets).unwrap();
        let shown = office.sheets(&bytes, input).unwrap();
        assert_eq!(shown.names(), BTreeSet::from([MAIN, OTHER]));
        let cells: Vec<(String, &str)> = header
            .iter()
            .zip('A'..)
            .map(|(title, column)| (format!("{column}1"), *title))
            .collect();
        let cells: Vec<(&str, &str)> = cells.iter().map(|(c, t)| (c.as_str(), *t)).collect();
        shown.expect(MAIN, &cells);
        shown.expect(
            MAIN,
            &[
                ("A2", "Ayşe Örnek"),
                ("D2", "85.00"),
                ("E2", "Geçti"),
                ("F2", "14.09.2026"),
                ("G2", "95%"),
                ("H2", "1,234.50 TL"),
                ("I2", "00123"),
                ("A3", TURKISH),
                ("D3", "35.00"),
                ("E3", "Kaldı"),
                ("G3", "50%"),
                ("H3", "2.00 TL"),
                ("I3", "=1+1"),
                ("B4", "Başlık İğ"),
                ("C4", "FALSE"),
                ("D4", "60.00"),
                ("A5", "  iki\nsatır \"tırnak\", virgül"),
            ],
        );
        // A reference takes over the number format of the cell it points at.
        shown.expect(OTHER, &[("A1", "Başlık İğ"), ("A2", "60.00")]);

        let document = office.xml(&bytes, input, "fods");
        assert!(cell_is_bold(&document, MAIN, 0, 0), "header of {MAIN}");
        assert!(!cell_is_bold(&document, MAIN, 1, 0), "first row of {MAIN}");
        let view: Vec<String> = document
            .all("config:config-item")
            .into_iter()
            .chain(document.all("config:config-item-map-entry"))
            .filter_map(|e| {
                let name = e.attr("config:name")?;
                (name.contains("Split") || name == MAIN).then(|| format!("{name}={}", e.text()))
            })
            .collect();
        assert_eq!(
            frozen_rows(&document, MAIN).as_deref(),
            Some("1"),
            "{}: {view:?}",
            input.extension()
        );
        assert_eq!(orientation(&document, MAIN), "portrait");
        assert_eq!(orientation(&document, OTHER), "landscape");
        let (wide, narrow) = (
            column_width(&document, OTHER, 0),
            column_width(&document, MAIN, 1),
        );
        assert!(wide > 2.5 * narrow, "{wide} cm and {narrow} cm");
    }
}

// --------------------------------------------------------------- Documents

/// The paragraphs of a text export, without the indentation of lists.
fn lines(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).collect()
}

#[track_caller]
fn has_line(text: &str, label: &str, wanted: &str) {
    assert!(
        lines(text)
            .iter()
            .any(|line| line.starts_with(label) && line.ends_with(wanted)),
        "no line {label:?} ... {wanted:?} in:\n{text}"
    );
}

fn headings(document: &Element) -> Vec<(String, String)> {
    document
        .all("text:h")
        .into_iter()
        .map(|h| {
            (
                h.attr("text:outline-level").unwrap_or_default().to_owned(),
                h.text(),
            )
        })
        .collect()
}

/// The paragraphs only: the file is indented between elements.
fn cell_text(cell: &Element) -> String {
    let paragraphs: Vec<String> = cell.all("text:p").into_iter().map(Element::text).collect();
    paragraphs.join("\n")
}

fn tables(document: &Element) -> Vec<Vec<Vec<String>>> {
    document
        .all("table:table")
        .into_iter()
        .map(|table| {
            table
                .all("table:table-row")
                .into_iter()
                .map(|row| {
                    row.all("table:table-cell")
                        .into_iter()
                        .map(cell_text)
                        .collect()
                })
                .collect()
        })
        .collect()
}

/// The texts shown in bold, by paragraph or by run.
fn bold_texts(document: &Element) -> Vec<String> {
    ["text:p", "text:span"]
        .iter()
        .flat_map(|name| document.all(name))
        .filter(|e| {
            e.attr("text:style-name")
                .is_some_and(|s| document.bold_style(s))
        })
        .map(Element::text)
        .collect()
}

#[test]
#[ignore = "needs LibreOffice"]
fn a_new_document_shows_what_was_meant() {
    let office = Office::new("new-document");
    let numbered = |items: &[&str]| Block::List {
        numbered: true,
        items: items.iter().map(|&i| i.into()).collect(),
    };
    let row = |cells: &[&str]| cells.iter().map(|&c| c.into()).collect();
    let bytes = write::create(&NewDocument {
        blocks: vec![
            Block::Heading {
                level: 1,
                text: "Zümre Toplantısı İğ".into(),
                align: Align::Center,
            },
            Block::Paragraph {
                text: Text::Runs(vec![
                    Run {
                        text: "Harfler: ".to_owned(),
                        ..Run::default()
                    },
                    Run {
                        text: TURKISH.to_owned(),
                        bold: true,
                        italic: false,
                    },
                    Run {
                        text: " & <son>".to_owned(),
                        ..Run::default()
                    },
                ]),
                align: Align::Justify,
                first_line_indent_cm: None,
            },
            Block::Heading {
                level: 2,
                text: "Gündem".into(),
                align: Align::Left,
            },
            Block::List {
                numbered: false,
                items: vec!["Ders programı".into(), "Sınav takvimi".into()],
            },
            numbered(&["Birinci karar", "İkinci karar"]),
            Block::Paragraph {
                text: "Ara paragraf".into(),
                align: Align::Left,
                first_line_indent_cm: None,
            },
            numbered(&["Yeniden birden başlar"]),
            Block::Table(Table {
                rows: vec![
                    row(&["Ad Soyad", "Görev"]),
                    row(&["Ayşe Örnek", "Öğretmen"]),
                    row(&["Çağrı İnci", ""]),
                ],
                header: true,
                ..Table::default()
            }),
            Block::PageBreak,
            Block::Paragraph {
                text: "İkinci sayfa:\tsekme".into(),
                align: Align::Right,
                first_line_indent_cm: None,
            },
        ],
        page_numbers: Some(PageNumbers::default()),
        ..NewDocument::default()
    })
    .unwrap();

    let text = office.single(&bytes, Input::Docx, TXT).unwrap();
    has_line(&text, "", "Zümre Toplantısı İğ");
    has_line(&text, "", &format!("Harfler: {TURKISH} & <son>"));
    has_line(&text, "•", "Ders programı");
    has_line(&text, "•", "Sınav takvimi");
    has_line(&text, "1.", "Birinci karar");
    has_line(&text, "2.", "İkinci karar");
    has_line(&text, "1.", "Yeniden birden başlar");
    has_line(&text, "", "İkinci sayfa:\tsekme");

    let document = office.xml(&bytes, Input::Docx, "fodt");
    let found = headings(&document);
    for (level, title) in [("1", "Zümre Toplantısı İğ"), ("2", "Gündem")] {
        assert!(
            found.contains(&(level.to_owned(), title.to_owned())),
            "{found:?}"
        );
    }
    assert_eq!(
        tables(&document),
        [vec![
            vec!["Ad Soyad", "Görev"],
            vec!["Ayşe Örnek", "Öğretmen"],
            vec!["Çağrı İnci", ""],
        ]]
    );
    let bold = bold_texts(&document);
    assert!(bold.iter().any(|t| t == TURKISH), "{bold:?}");
    assert!(bold.iter().any(|t| t == "Ad Soyad"), "{bold:?}");
    assert!(!bold.iter().any(|t| t.contains("Ayşe")), "{bold:?}");
    let footers = document.all("style:footer");
    assert!(
        footers
            .iter()
            .any(|f| !f.all("text:page-number").is_empty() && !f.all("text:page-count").is_empty()),
        "no page number field in a footer"
    );
}

#[test]
#[ignore = "needs LibreOffice"]
fn an_edited_document_shows_what_was_meant() {
    let office = Office::new("edited-document");
    let changes = [
        Edit::ReplaceText {
            find: "Sentetik Örnek Belge".to_owned(),
            replace: "Güncellenen Üst Bilgi".to_owned(),
        },
        Edit::ReplaceText {
            find: "Sınav takviminin belirlenmesi".to_owned(),
            replace: "Sınav tarihlerinin onaylanması".to_owned(),
        },
        Edit::SetCell {
            block: 8,
            row: 4,
            column: 3,
            text: "İzinli".into(),
        },
        Edit::InsertRows {
            block: 8,
            after: 4,
            rows: vec![vec![
                "Çağrı Uydurma".into(),
                "Memur".into(),
                "İmzaladı".into(),
            ]],
            like: None,
        },
        Edit::SetParagraph {
            block: 12,
            text: TURKISH.into(),
        },
        Edit::InsertParagraph {
            after: 6,
            text: "Yeni madde: şüphesiz".into(),
            like: Some(6),
            align: Align::Left,
        },
        Edit::InsertTable {
            after: 14,
            table: Table {
                rows: vec![vec!["Müdür".into(), "İmza".into()]],
                ..Table::default()
            },
        },
    ];
    let bytes = changes
        .iter()
        .fold(fixture("tutanak.docx"), |bytes, change| {
            docx_edit(&bytes, change)
        });

    let text = office.single(&bytes, Input::Docx, TXT).unwrap();
    has_line(&text, "", "Öğretmenler Kurulu Toplantı Tutanağı");
    has_line(&text, "", "öğretmenler odasında yapılmıştır.");
    has_line(&text, "•", "Sınav tarihlerinin onaylanması");
    has_line(&text, "•", "Yeni madde: şüphesiz");
    has_line(&text, "1.", "Birinci sınav kasım ayında yapılacaktır.");
    has_line(&text, "", TURKISH);
    assert!(!text.contains("takviminin"), "{text}");
    assert!(!text.contains("Türkçe harf denemesi"), "{text}");

    let document = office.xml(&bytes, Input::Docx, "fodt");
    assert_eq!(
        tables(&document),
        [
            vec![
                vec!["Ad Soyad", "Görev", "İmza Durumu"],
                vec!["Deneme Çağlar", "Müdür Yardımcısı", "İmzaladı"],
                vec!["Test Şahin", "Öğretmen", "İmzaladı"],
                vec!["Örnek Işık", "Öğretmen", "İzinli"],
                vec!["Çağrı Uydurma", "Memur", "İmzaladı"],
            ],
            vec![vec!["Müdür", "İmza"]],
        ]
    );
    let headers: Vec<String> = document
        .all("style:header")
        .into_iter()
        .map(Element::text)
        .collect();
    assert!(
        headers.iter().any(|h| h.contains("Güncellenen Üst Bilgi")),
        "{headers:?}"
    );
    assert!(headings(&document).iter().any(|(_, t)| t == "Kararlar"));
}

// ------------------------------------------- The checks must be able to fail

/// What is wrong with the unchanged fixture as LibreOffice shows it.
fn fixture_problems(office: &Office, bytes: &[u8], input: Input) -> Vec<String> {
    match office.sheets(bytes, input) {
        Ok(sheets) => sheets.differences(
            GRADES,
            &[("B3", "Deneme Çağlar"), ("E3", "85.00"), ("E8", "69.50")],
        ),
        Err(log) => vec![log + " (nothing converted)"],
    }
}

#[test]
#[ignore = "needs LibreOffice"]
fn a_damaged_spreadsheet_is_noticed() {
    let office = Office::new("damaged-spreadsheet");
    for (name, input, part) in [
        (
            "sinif-listesi.xlsx",
            Input::Xlsx,
            "xl/worksheets/sheet1.xml",
        ),
        ("sinif-listesi.ods", Input::Ods, "content.xml"),
    ] {
        let good = fixture(name);
        assert_eq!(
            fixture_problems(&office, &good, input),
            Vec::<String>::new()
        );
        for (what, bad) in [
            ("truncated file", good[..good.len() / 2].to_vec()),
            ("truncated part", damaged(&good, part, half)),
        ] {
            assert_ne!(
                fixture_problems(&office, &bad, input),
                Vec::<String>::new(),
                "{name}: {what} was not noticed"
            );
        }
    }

    // A stale stored result is shown as it is, so a writer that kept one
    // would fail the value checks above.
    let stale = damaged(
        &fixture("sinif-listesi.xlsx"),
        "xl/worksheets/sheet1.xml",
        |xml| xml.replacen("<v>69.5</v>", "<v>11</v>", 1),
    );
    let sheets = office.sheets(&stale, Input::Xlsx).unwrap();
    assert_eq!(sheets.get(GRADES, "E8"), "11.00");
}

#[test]
#[ignore = "needs LibreOffice"]
fn a_damaged_document_is_noticed() {
    let office = Office::new("damaged-document");
    let good = fixture("tutanak.docx");
    let complete = |bytes: &[u8]| {
        office
            .single(bytes, Input::Docx, TXT)
            .is_ok_and(|text| text.contains("Ek: yoktur.") && text.contains("Kararlar"))
    };
    assert!(complete(&good));
    assert!(!complete(&good[..good.len() / 2]), "truncated file");
    assert!(
        !complete(&damaged(&good, "word/document.xml", half)),
        "truncated part"
    );
}
