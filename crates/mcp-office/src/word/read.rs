//! Reading paragraphs, headings and tables as compact text.
//!
//! Each body block starts with its number in brackets. Headings are `#`, list
//! items `-` or `1.`, tables one line per row. Text added by a tracked change
//! is `{+like this+}` and text removed by one is `{-like this-}`.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
};

use evren_masking::cut;

use super::{Element, Item, Package, WordError, blocks, branch, cells, guarded, rows};

const DEFAULT_CHARS: usize = 20_000;
const MAX_CHARS: usize = 100_000;
/// Stops rendering long before memory could matter.
const MAX_RENDERED: usize = 4_000_000;

#[derive(Debug, Clone, Copy, Default)]
pub struct ReadOptions {
    /// Character offset to continue from, as given by [`Document::next_start`].
    /// Another one gives the whole page that holds it.
    pub start: usize,
    /// Zero means the default of 20 000.
    pub max_chars: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub text: String,
    /// Set when more text remains.
    pub next_start: Option<usize>,
    pub has_tracked_changes: bool,
    pub has_macros: bool,
}

pub fn read(bytes: &[u8], options: ReadOptions) -> Result<Document, WordError> {
    guarded(bytes, move |bytes, info| {
        let (text, has_tracked_changes) = render(bytes)?;
        let max = match options.max_chars {
            0 => DEFAULT_CHARS,
            n => n.min(MAX_CHARS),
        };
        let (text, next_start) = page(&text, options.start, max);
        Ok(Document {
            text,
            next_start,
            has_tracked_changes,
            has_macros: info.has_macros,
        })
    })
}

/// The page that holds `start`, never cut inside a word or a value the masking
/// layer hides, and how to get the rest.
fn page(text: &str, start: usize, max: usize) -> (String, Option<usize>) {
    let page = cut::page(text, start, max);
    let mut out = page.body.to_owned();
    if page.left_out > 0 {
        let _ = write!(
            out,
            "\n[Bölünemeyen {} karakterlik çok uzun bir parça gösterilemedi.]",
            page.left_out
        );
    }
    if let Some(next) = page.next {
        let _ = match page.left_out {
            0 => write!(
                out,
                "\n[Belge kesildi: {next}/{} karakter gösterildi. Devamı için start={next} ile oku.]",
                page.total
            ),
            _ => write!(out, " [Devamı için start={next} ile oku.]"),
        };
    }
    (out, page.next)
}

#[derive(Default)]
struct Style {
    heading: Option<u8>,
    numbering: Option<(String, usize)>,
    based_on: Option<String>,
}

#[derive(Clone)]
struct Level {
    format: String,
    /// The marker pattern, where `%1` stands for the first level's number.
    text: String,
    start: u32,
    /// The `w:num` restarts the count the first time it is used.
    restart: bool,
}

/// The levels of one `w:num`; numbers sharing a definition count together.
#[derive(Default)]
struct List {
    definition: String,
    levels: HashMap<usize, Level>,
}

#[derive(Default)]
struct Context {
    styles: HashMap<String, Style>,
    lists: HashMap<String, List>,
    /// Current number of each level, by list definition.
    counters: HashMap<String, Vec<Option<u32>>>,
    restarted: HashSet<(String, usize)>,
    /// Comment id to the number shown in the text.
    comments: HashMap<String, usize>,
    changed: bool,
}

fn render(bytes: Vec<u8>) -> Result<(String, bool), WordError> {
    let mut package = Package::open(bytes)?;
    let main = package.main.clone();
    let root = package.xml(&main)?.ok_or(WordError::Unreadable)?;
    let body = root.child("w:body").ok_or(WordError::Unreadable)?;

    let mut context = Context::default();
    let mut headers = Vec::new();
    let mut footers = Vec::new();
    let mut notes = Vec::new();
    let mut comments = None;
    for relation in package.relationships(&main)? {
        match relation.kind.as_str() {
            "styles" => {
                if let Some(styles) = package.xml(&relation.part)? {
                    context.styles = self::styles(&styles);
                }
            }
            "numbering" => {
                if let Some(numbering) = package.xml(&relation.part)? {
                    context.lists = lists(&numbering);
                }
            }
            "header" => headers.push(relation.part),
            "footer" => footers.push(relation.part),
            "footnotes" => notes.push(("dipnot", relation.part)),
            "endnotes" => notes.push(("son not", relation.part)),
            "comments" => comments = package.xml(&relation.part)?,
            _ => {}
        }
    }
    if let Some(comments) = &comments {
        for (index, comment) in comments.elements().enumerate() {
            if let Some(id) = comment.attr("w:id") {
                context.comments.insert(id.to_owned(), index + 1);
            }
        }
    }

    let mut out = String::new();
    margin(
        &mut package,
        &mut context,
        &mut headers,
        "üstbilgi",
        &mut out,
    )?;
    // Headers number on their own.
    context.counters.clear();
    context.restarted.clear();
    for (index, block) in blocks(body).into_iter().enumerate() {
        context.block(index + 1, &block, &mut out);
        if out.len() > MAX_RENDERED {
            return Err(WordError::TooComplex);
        }
    }
    margin(
        &mut package,
        &mut context,
        &mut footers,
        "altbilgi",
        &mut out,
    )?;
    for (label, part) in notes {
        let Some(root) = package.xml(&part)? else {
            continue;
        };
        for note in root.elements() {
            // Separator notes are layout; a real one has no type or `normal`.
            if note.attr("w:type").is_some_and(|t| t != "normal") {
                continue;
            }
            let text = context.joined(note);
            if !text.is_empty() {
                let id = note.attr("w:id").unwrap_or("?");
                let _ = writeln!(out, "[{label} {id}] {text}");
            }
        }
    }
    if let Some(comments) = &comments {
        for (index, comment) in comments.elements().enumerate() {
            let text = context.joined(comment);
            let _ = writeln!(out, "[yorum {}] {text}", index + 1);
        }
    }
    if context.changed {
        out.insert_str(
            0,
            "[Belgede izlenen değişiklik var: {-silinen-} metin güncel değildir, \
             {+eklenen+} metin henüz onaylanmamıştır.]\n",
        );
    }
    Ok((out, context.changed))
}

/// Headers or footers, each distinct text once.
fn margin(
    package: &mut Package,
    context: &mut Context,
    parts: &mut [String],
    label: &str,
    out: &mut String,
) -> Result<(), WordError> {
    parts.sort_unstable();
    let mut seen = Vec::new();
    for part in parts {
        let Some(root) = package.xml(part)? else {
            continue;
        };
        let text = context.joined(&root);
        if !text.is_empty() && !seen.contains(&text) {
            let _ = writeln!(out, "[{label}] {text}");
            seen.push(text);
        }
    }
    Ok(())
}

fn number(element: Option<&Element>) -> Option<usize> {
    element?.val()?.parse().ok()
}

fn numbering_of(properties: &Element) -> Option<(String, usize)> {
    let numbering = properties.child("w:numPr")?;
    let id = numbering.child("w:numId")?.val()?.to_owned();
    let level = number(numbering.child("w:ilvl")).unwrap_or(0).min(8);
    Some((id, level))
}

fn outline(properties: &Element) -> Option<u8> {
    let level = number(properties.child("w:outlineLvl"))?;
    // Level 9 means body text.
    (level < 9).then(|| level as u8 + 1)
}

fn styles(root: &Element) -> HashMap<String, Style> {
    root.elements()
        .filter(|e| e.name == "w:style")
        .filter_map(|e| {
            let id = e.attr("w:styleId")?.to_owned();
            let name = e.child("w:name").and_then(Element::val).unwrap_or("");
            let name = name.to_ascii_lowercase();
            let properties = e.child("w:pPr");
            let heading = match name.strip_prefix("heading ") {
                Some(level) => level.parse().ok().filter(|l| (1..=9).contains(l)),
                None if name == "title" => Some(1),
                None => properties.and_then(outline),
            };
            let style = Style {
                heading,
                numbering: properties.and_then(numbering_of),
                based_on: e
                    .child("w:basedOn")
                    .and_then(Element::val)
                    .map(str::to_owned),
            };
            Some((id, style))
        })
        .collect()
}

fn level(e: &Element) -> Option<(usize, Level)> {
    let index: usize = e.attr("w:ilvl")?.parse().ok()?;
    let value = |name| e.child(name).and_then(Element::val);
    let format = value("w:numFmt").unwrap_or("decimal").to_owned();
    // Real patterns are a few characters; a huge one would be repeated on
    // every item.
    let text = value("w:lvlText").map_or_else(
        || format!("%{}.", index + 1),
        |text| cut::head_chars(text, 64).to_owned(),
    );
    let start = number(e.child("w:start")).unwrap_or(1);
    let level = Level {
        format,
        text,
        start: u32::try_from(start).ok()?,
        restart: false,
    };
    (index < 9).then_some((index, level))
}

fn lists(root: &Element) -> HashMap<String, List> {
    let abstracts: HashMap<&str, &Element> = root
        .elements()
        .filter(|e| e.name == "w:abstractNum")
        .filter_map(|e| Some((e.attr("w:abstractNumId")?, e)))
        .collect();
    let mut out = HashMap::new();
    for num in root.elements().filter(|e| e.name == "w:num") {
        let Some(id) = num.attr("w:numId") else {
            continue;
        };
        let definition = num
            .child("w:abstractNumId")
            .and_then(Element::val)
            .unwrap_or("");
        let mut levels: HashMap<usize, Level> = abstracts
            .get(definition)
            .into_iter()
            .flat_map(|d| d.elements())
            .filter_map(level)
            .collect();
        for change in num.elements().filter(|e| e.name == "w:lvlOverride") {
            if let Some((index, replaced)) = change.child("w:lvl").and_then(level) {
                levels.insert(index, replaced);
            }
            let start = number(change.child("w:startOverride"));
            let index = change.attr("w:ilvl").and_then(|v| v.parse().ok());
            if let (Some(start), Some(index)) = (start, index)
                && let Some(level) = levels.get_mut(&index)
            {
                level.start = u32::try_from(start).unwrap_or(1);
                level.restart = true;
            }
        }
        let list = List {
            definition: definition.to_owned(),
            levels,
        };
        out.insert(id.to_owned(), list);
    }
    out
}

/// A number written the way a level formats it.
fn numeral(value: u32, format: &str) -> String {
    match format {
        "lowerLetter" | "upperLetter" if value > 0 => {
            // After z Word repeats the letter: aa, bb.
            let letter = char::from(b'a' + ((value - 1) % 26) as u8);
            let text = letter
                .to_string()
                .repeat((((value - 1) / 26) + 1).min(10) as usize);
            match format {
                "upperLetter" => text.to_ascii_uppercase(),
                _ => text,
            }
        }
        "lowerRoman" | "upperRoman" if (1..4000).contains(&value) => {
            const PARTS: [(u32, &str); 13] = [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ];
            let mut rest = value;
            let mut text = String::new();
            for (size, part) in PARTS {
                while rest >= size {
                    text.push_str(part);
                    rest -= size;
                }
            }
            match format {
                "upperRoman" => text.to_ascii_uppercase(),
                _ => text,
            }
        }
        "decimalZero" if value < 10 => format!("0{value}"),
        "none" => String::new(),
        _ => value.to_string(),
    }
}

impl Context {
    /// Looks a property up in the style and the styles it is based on.
    fn inherited<T>(&self, id: &str, get: impl Fn(&Style) -> Option<T>) -> Option<T> {
        let mut style = self.styles.get(id);
        for _ in 0..10 {
            let current = style?;
            if let Some(found) = get(current) {
                return Some(found);
            }
            style = self.styles.get(current.based_on.as_deref()?);
        }
        None
    }

    /// The marker and level of a list paragraph. Counts it, so call once.
    fn numbering(&mut self, paragraph: &Element) -> Option<(String, usize)> {
        let properties = paragraph.child("w:pPr");
        let style = properties
            .and_then(|p| p.child("w:pStyle"))
            .and_then(Element::val)
            .unwrap_or("");
        let (id, level) = properties
            .and_then(numbering_of)
            .or_else(|| self.inherited(style, |s| s.numbering.clone()))
            .filter(|(id, _)| id != "0")?;
        Some((self.marker(&id, level), level))
    }

    fn block(&mut self, index: usize, block: &Item, out: &mut String) {
        let mark = change_mark(block);
        self.changed |= !mark.is_empty();
        if block.element.name == "w:tbl" {
            let _ = writeln!(out, "[{index}] {mark}tablo");
            for (row_index, row) in rows(block.element).into_iter().enumerate() {
                let row_mark = self.row_mark(&row, "w:trPr", &["w:del", "w:ins"]);
                let cells: Vec<String> = cells(row.element)
                    .into_iter()
                    .map(|cell| {
                        let mark = self.row_mark(&cell, "w:tcPr", &["w:cellDel", "w:cellIns"]);
                        format!("{mark}{}", self.joined(cell.element).replace('|', "\\|"))
                    })
                    .collect();
                let _ = writeln!(out, "  {}) {row_mark}{}", row_index + 1, cells.join(" | "));
                if out.len() > MAX_RENDERED {
                    return;
                }
            }
            return;
        }
        let properties = block.element.child("w:pPr");
        let style = properties
            .and_then(|p| p.child("w:pStyle"))
            .and_then(Element::val)
            .unwrap_or("");
        if properties
            .and_then(|p| p.child("w:pageBreakBefore"))
            .is_some_and(|e| !matches!(e.val(), Some("0" | "false" | "off")))
        {
            out.push_str("[sayfa sonu]\n");
        }
        let heading = properties
            .and_then(outline)
            .or_else(|| self.inherited(style, |s| s.heading));
        // Word numbers empty list items too, so count before skipping.
        let numbering = self.numbering(block.element);
        let text = self.paragraph(block.element);
        if text.trim().is_empty() {
            return;
        }
        let _ = write!(out, "[{index}] {mark}");
        if let Some(level) = heading {
            let _ = write!(out, "{} ", "#".repeat(level.min(6).into()));
        }
        if let Some((marker, level)) = numbering {
            if heading.is_none() {
                out.push_str(&"  ".repeat(level));
            }
            out.push_str(&marker);
        }
        let _ = writeln!(out, "{}", text.replace('\n', "\n    "));
    }

    fn marker(&mut self, id: &str, level: usize) -> String {
        let Some(list) = self.lists.get(id) else {
            return "- ".to_owned();
        };
        let Some(definition) = list.levels.get(&level) else {
            return "- ".to_owned();
        };
        let counters = self.counters.entry(list.definition.clone()).or_default();
        // A new item restarts every deeper level.
        counters.truncate(level + 1);
        counters.resize(level + 1, None);
        if definition.format == "bullet" {
            return "- ".to_owned();
        }
        let restart = definition.restart && self.restarted.insert((id.to_owned(), level));
        counters[level] = Some(match counters[level] {
            Some(previous) if !restart => previous.saturating_add(1),
            _ => definition.start,
        });
        let mut text = definition.text.clone();
        for (index, counter) in counters.iter().enumerate() {
            let Some(shown) = list.levels.get(&index) else {
                continue;
            };
            let value = counter.unwrap_or(shown.start);
            text = text.replace(&format!("%{}", index + 1), &numeral(value, &shown.format));
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text
    }

    fn row_mark(&mut self, item: &Item, properties: &str, names: &[&str; 2]) -> &'static str {
        let properties = item.element.child(properties);
        let has = |name| properties.is_some_and(|p| p.child(name).is_some());
        let mark = if item.removed || has(names[0]) {
            "[silinmiş] "
        } else if item.added || has(names[1]) {
            "[eklenmiş] "
        } else {
            ""
        };
        self.changed |= !mark.is_empty();
        mark
    }

    /// The paragraphs under `root` on one line.
    fn joined(&mut self, root: &Element) -> String {
        let mut parts = Vec::new();
        for block in blocks(root) {
            let text = if block.element.name == "w:tbl" {
                let inner: Vec<String> = rows(block.element)
                    .into_iter()
                    .flat_map(|row| cells(row.element))
                    .map(|cell| self.joined(cell.element))
                    .collect();
                format!("[iç tablo: {}]", inner.join("; "))
            } else {
                let marker = self.numbering(block.element).map(|(marker, _)| marker);
                let text = self.paragraph(block.element);
                match marker {
                    Some(marker) if !text.is_empty() => format!("{marker}{text}"),
                    _ => text,
                }
            };
            if !text.is_empty() {
                let mark = change_mark(&block);
                self.changed |= !mark.is_empty();
                parts.push(format!("{mark}{}", text.replace('\n', " / ")));
            }
        }
        parts.join(" / ")
    }

    fn paragraph(&mut self, paragraph: &Element) -> String {
        let mut out = String::new();
        self.inline(paragraph, false, &mut out);
        out
    }

    fn inline(&mut self, parent: &Element, deleted: bool, out: &mut String) {
        for e in parent.elements() {
            if out.len() > MAX_RENDERED {
                return;
            }
            match e.name.as_str() {
                "w:t" => out.push_str(&e.text()),
                "w:delText" if deleted => out.push_str(&e.text()),
                "w:tab" | "w:ptab" => out.push('\t'),
                "w:cr" => out.push('\n'),
                "w:br" => match e.attr("w:type") {
                    Some("page") => out.push_str("[sayfa sonu]"),
                    _ => out.push('\n'),
                },
                "w:noBreakHyphen" => out.push('-'),
                "w:sym" => out.push_str("[simge]"),
                "w:ins" | "w:moveTo" => self.tracked(e, deleted, "{+", "+}", out),
                "w:del" | "w:moveFrom" => self.tracked(e, true, "{-", "-}", out),
                "w:commentReference" => {
                    if let Some(n) = e.attr("w:id").and_then(|id| self.comments.get(id)) {
                        let _ = write!(out, "[yorum {n}]");
                    }
                }
                "w:footnoteReference" | "w:endnoteReference" => {
                    let label = if e.name == "w:footnoteReference" {
                        "dipnot"
                    } else {
                        "son not"
                    };
                    let _ = write!(out, "[{label} {}]", e.attr("w:id").unwrap_or("?"));
                }
                "w:drawing" | "w:pict" | "w:object" => {
                    let mut boxes = Vec::new();
                    textboxes(e, &mut boxes);
                    if boxes.is_empty() {
                        out.push_str("[görsel]");
                    }
                    for content in boxes {
                        // A text box is its own story and does not shift the body.
                        let counters = self.counters.clone();
                        let restarted = self.restarted.clone();
                        let text = self.joined(content);
                        self.counters = counters;
                        self.restarted = restarted;
                        let _ = write!(out, "[metin kutusu: {text}]");
                    }
                }
                "m:t" => out.push_str(&e.text()),
                "mc:AlternateContent" => {
                    if let Some(branch) = branch(e) {
                        self.inline(branch, deleted, out);
                    }
                }
                // Properties hold tab stops and the like, not text.
                "w:pPr" | "w:rPr" | "w:sdtPr" | "w:instrText" | "w:delInstrText" => {}
                _ => self.inline(e, deleted, out),
            }
        }
    }

    fn tracked(
        &mut self,
        change: &Element,
        deleted: bool,
        open: &str,
        close: &str,
        out: &mut String,
    ) {
        let mut inner = String::new();
        self.inline(change, deleted, &mut inner);
        if !inner.is_empty() {
            self.changed = true;
            let _ = write!(out, "{open}{inner}{close}");
        }
    }
}

fn change_mark(item: &Item) -> &'static str {
    if item.removed {
        "[silinmiş] "
    } else if item.added {
        "[eklenmiş] "
    } else {
        ""
    }
}

fn textboxes<'a>(element: &'a Element, out: &mut Vec<&'a Element>) {
    for e in element.elements() {
        match e.name.as_str() {
            "w:txbxContent" => out.push(e),
            "mc:AlternateContent" => {
                if let Some(branch) = branch(e) {
                    textboxes(branch, out);
                }
            }
            _ => textboxes(e, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use evren_masking::engine::Session;

    use super::page;

    // Made up, with correct checksums.
    const DOCUMENT: &str = "[1] Kimlik No: 10000000146\n\
        [2] Telefon 0532 123 45 67 ve (0 532) 765-43-21 numaralarıdır.\n\
        [3] IBAN TR33 0006 1005 1978 6457 8413 26\n\
        [4] Adres: ali.veli@example.com\n\
        [5] Bölünmüş numara 0533 987\n    65 43 ile TR33 0006 1005 1978\n    6457 8413 26 de vardır.\n\
        [6] uzun satır: başvuran 10000000146 numaralı kişi 0532 123 45 67 numarasından aradı ve \
        hesabı TR33 0006 1005 1978 6457 8413 26 olarak ali.veli@example.com adresine yazdı.\n";

    /// Pieces of the values that must never be readable after masking.
    const LEAKS: [&str; 10] = [
        "0000", "0146", "0532", "4567", "0006", "1005", "8413", "veli", "example", "987",
    ];

    fn body(out: &str, next: Option<usize>) -> &str {
        match next {
            Some(_) => out.rsplit_once('\n').unwrap().0,
            None => out,
        }
    }

    #[test]
    fn no_start_or_limit_cuts_a_value_before_masking() {
        let total = DOCUMENT.chars().count();
        for max in [30, 45, 90, 200] {
            for start in 0..total {
                let (out, next) = page(DOCUMENT, start, max);
                assert!(
                    next.is_none_or(|next| next > start),
                    "stuck at {start}/{max}"
                );
                let masked = Session::new().mask(body(&out, next));
                // A placeholder's random ending may spell anything.
                let compact: String = masked
                    .split("[[")
                    .map(|part| part.split_once("]]").map_or(part, |(_, after)| after))
                    .flat_map(str::chars)
                    .filter(|c| c.is_alphanumeric())
                    .collect();
                for leak in LEAKS {
                    assert!(!compact.contains(leak), "start {start} max {max}: {masked}");
                }
            }
        }
    }

    #[test]
    fn following_the_pages_shows_the_whole_text() {
        for max in [90, 200, 10_000] {
            let mut start = 0;
            let mut seen = String::new();
            loop {
                let (out, next) = page(DOCUMENT, start, max);
                seen.push_str(body(&out, next));
                match next {
                    Some(next) => start = next,
                    None => break,
                }
            }
            assert_eq!(seen, DOCUMENT, "max {max}");
        }
    }

    #[test]
    fn a_run_that_cannot_be_split_is_left_out_and_said_so() {
        let text = format!("başlangıç {} son", "1".repeat(300));
        let mut start = 0;
        let mut seen = String::new();
        let mut notes = String::new();
        while {
            let (out, next) = page(&text, start, 50);
            seen.push_str(body(&out, next));
            if next.is_some() {
                notes.push_str(out.rsplit_once('\n').unwrap().1);
            }
            next.inspect(|&n| start = n).is_some()
        } {}
        assert!(!seen.contains('1') && seen.contains("başlangıç") && seen.contains("son"));
        assert!(notes.contains("gösterilemedi"), "{notes}");
    }
}
