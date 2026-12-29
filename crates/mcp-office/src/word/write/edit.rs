//! Changing an existing document.

use std::{
    io::{Cursor, Write},
    ops::Range,
};

use serde::Deserialize;
use zip::{ZipWriter, write::SimpleFileOptions};

use super::{
    super::{Element, Item, MAIN_NS, Package, blocks, branch, cells, guarded, parse, rows},
    Align, Table, Text, WordError, check_input,
    create::{MAX_COLUMNS, table as table_markup},
    run_content, runs,
};

const MAX_FIND_CHARS: usize = 2_000;
const MAX_NEW_ROWS: usize = 500;
/// Text width of an A4 page with 2.5 cm margins, for sections that do not say.
const DEFAULT_TEXT_WIDTH: usize = 9072;
/// Stands for anything that is not text. Input may not contain it.
const BARRIER: char = '\u{fffc}';

/// One change. Block, row and column numbers are those shown by reading.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    /// `find` must occur exactly once in the body, headers and footers.
    ReplaceText {
        find: String,
        replace: String,
    },
    SetParagraph {
        block: usize,
        text: Text,
    },
    InsertParagraph {
        /// Zero inserts before the first block.
        after: usize,
        text: Text,
        /// A paragraph whose style, list and font to copy.
        #[serde(default)]
        like: Option<usize>,
        #[serde(default)]
        align: Align,
    },
    SetCell {
        block: usize,
        row: usize,
        column: usize,
        text: Text,
    },
    /// Adds rows to a table, formatted like a neighbouring row.
    InsertRows {
        block: usize,
        /// Zero inserts before the first row.
        after: usize,
        /// One value per cell of the model row; missing ones stay empty.
        rows: Vec<Vec<Text>>,
        /// The row whose formatting to copy; by default the one before the
        /// new rows, or the next one when that is a header row.
        #[serde(default)]
        like: Option<usize>,
    },
    InsertTable {
        /// The block the table follows; zero inserts at the start.
        after: usize,
        table: Table,
    },
}

impl Edit {
    /// What can be refused without the document.
    pub(crate) fn check(&self) -> Result<(), WordError> {
        match self {
            Self::ReplaceText { find, replace } => {
                if find.is_empty() || find.chars().count() > MAX_FIND_CHARS {
                    return Err(WordError::BadInput);
                }
                check_input([find.as_str(), replace])
            }
            Self::SetParagraph { text, .. }
            | Self::InsertParagraph { text, .. }
            | Self::SetCell { text, .. } => check_input(text.pieces()),
            Self::InsertRows { rows, .. } => {
                let cells: usize = rows.iter().map(Vec::len).sum();
                if rows.is_empty()
                    || rows.len() > MAX_NEW_ROWS
                    || cells > MAX_NEW_ROWS * MAX_COLUMNS
                {
                    return Err(WordError::BadInput);
                }
                check_input(rows.iter().flatten().flat_map(Text::pieces))
            }
            Self::InsertTable { table, .. } => check_input(table.pieces()?),
        }
    }
}

type Splice = (Range<usize>, String);

/// A changed document and, when there is something to tell the user, what
/// happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edited {
    pub bytes: Vec<u8>,
    /// Turkish, for the summary shown to the user.
    pub note: Option<String>,
}

/// The markup of the paragraph or cell a change would overwrite, `None` for a
/// change that overwrites neither. Two documents with equal answers hold the
/// same thing there.
pub fn target_source(bytes: &[u8], change: &Edit) -> Result<Option<String>, WordError> {
    let (block, cell) = match *change {
        Edit::SetParagraph { block, .. } => (block, None),
        Edit::SetCell {
            block, row, column, ..
        } => (block, Some((row, column))),
        _ => return Ok(None),
    };
    guarded(bytes, move |bytes, _| {
        let mut package = Package::open(bytes)?;
        let part = package.main.clone();
        let source = package.text(&part)?.ok_or(WordError::Unreadable)?;
        let root = parse(&source)?;
        let body = root.child("w:body").ok_or(WordError::Unreadable)?;
        let blocks = blocks(body);
        let mut element = block_at(&blocks, block)?.element;
        if let Some((row, column)) = cell {
            let rows = rows(element);
            let cells = cells(block_at(&rows, row)?.element);
            element = block_at(&cells, column)?.element;
        }
        Ok(Some(slice(&source, element).to_owned()))
    })
}

/// Said before a change that would turn runs with different looks into one.
pub const LOOKS_LOST: &str = "Bu metindeki kalın ya da eğik sözcükler düz yazıya dönebilir.";

/// True when `change` would replace paragraphs or cells whose runs do not all
/// look like the first run, the only look the new text gets.
pub fn loses_looks(bytes: &[u8], change: &Edit) -> Result<bool, WordError> {
    if !matches!(change, Edit::SetParagraph { .. } | Edit::SetCell { .. }) {
        return Ok(false);
    }
    let change = change.clone();
    guarded(bytes, move |bytes, _| {
        let mut package = Package::open(bytes)?;
        let part = package.main.clone();
        let source = package.text(&part)?.ok_or(WordError::Unreadable)?;
        loses_looks_in(&source, &change)
    })
}

fn loses_looks_in(source: &str, change: &Edit) -> Result<bool, WordError> {
    let root = parse(source)?;
    let body = root.child("w:body").ok_or(WordError::Unreadable)?;
    let Some(target) = overwritten(body, change)? else {
        return Ok(false);
    };
    let paragraphs: Vec<&Element> = if target.name == "w:p" {
        vec![target]
    } else {
        target.elements().filter(|e| e.name == "w:p").collect()
    };
    let Some(first) = paragraphs.first() else {
        return Ok(false);
    };
    // The rewrite keeps the look of the first run and nothing else.
    let kept = look(first_run_properties(first));
    Ok(paragraphs
        .iter()
        .flat_map(|p| runs_of(p))
        .any(|run| look(run.child("w:rPr")) != kept))
}

/// The element a paragraph or cell change overwrites, `None` for any other change.
fn overwritten<'a>(body: &'a Element, change: &Edit) -> Result<Option<&'a Element>, WordError> {
    let (block, cell) = match *change {
        Edit::SetParagraph { block, .. } => (block, None),
        Edit::SetCell {
            block, row, column, ..
        } => (block, Some((row, column))),
        _ => return Ok(None),
    };
    let blocks = blocks(body);
    let mut element = block_at(&blocks, block)?.element;
    if let Some((row, column)) = cell {
        let rows = rows(element);
        let cells = cells(block_at(&rows, row)?.element);
        element = block_at(&cells, column)?.element;
    }
    Ok(Some(element))
}

/// The runs of a paragraph or cell that are shown, in order.
fn runs_of(element: &Element) -> Vec<&Element> {
    let mut runs = Vec::new();
    for e in element.elements() {
        match e.name.as_str() {
            "w:r" => runs.push(e),
            "w:del" | "w:moveFrom" | "w:pPr" => {}
            _ => runs.extend(runs_of(e)),
        }
    }
    runs
}

/// Formatting as text: equal text means equal looks.
fn look(properties: Option<&Element>) -> String {
    fn write_element(e: &Element, out: &mut String) {
        out.push_str(&format!("({}", e.name));
        for (name, value) in &e.attributes {
            out.push_str(&format!(" {name}={value:?}"));
        }
        for child in e.elements() {
            write_element(child, out);
        }
        out.push(')');
    }
    let mut out = String::new();
    if let Some(properties) = properties {
        write_element(properties, &mut out);
    }
    out
}

/// Returns the changed document, or an error and no document at all.
pub fn edit(bytes: &[u8], change: &Edit) -> Result<Vec<u8>, WordError> {
    edit_described(bytes, change).map(|edited| edited.bytes)
}

/// Like [`edit`], and says when more than the one asked place was changed.
pub fn edit_described(bytes: &[u8], change: &Edit) -> Result<Edited, WordError> {
    change.check()?;
    let change = change.clone();
    let edited = guarded(bytes, move |bytes, info| {
        if info.has_macros {
            return Err(WordError::Macros);
        }
        let mut package = Package::open(bytes)?;
        refuse_locked_files(&mut package)?;
        let mut looks_lost = false;
        let changes = match &change {
            Edit::ReplaceText { find, replace } => replace_text(&mut package, find, replace)?,
            change => {
                let part = package.main.clone();
                let source = package.text(&part)?.ok_or(WordError::Unreadable)?;
                looks_lost = loses_looks_in(&source, change)?;
                let splices = change_body(&source, change)?;
                vec![(part, source, splices)]
            }
        };
        let mut notes = Vec::new();
        if changes.len() > 1 {
            notes.push(format!(
                "Aynı üst veya alt bilgi belgede {} kopya olarak duruyor; hepsini birlikte \
                 değiştirdim.",
                changes.len()
            ));
        }
        if looks_lost {
            notes.push(LOOKS_LOST.to_owned());
        }
        let note = (!notes.is_empty()).then(|| notes.join("\n"));
        let mut parts = Vec::new();
        for (part, source, splices) in changes {
            let changed = apply(source, splices);
            parse(&changed)?;
            parts.push((part, changed));
        }
        Ok(Edited {
            bytes: rebuild(&mut package, &parts)?,
            note,
        })
    })?;
    // What we hand out must pass the same gate as any other file.
    crate::limits::inspect(&edited.bytes)?;
    Ok(edited)
}

fn refuse_locked_files(package: &mut Package) -> Result<(), WordError> {
    if package
        .zip
        .file_names()
        // An unreadable name is treated as a reason to stop, too.
        .any(|name| {
            name.map_or(true, |n| {
                n.to_ascii_lowercase().starts_with("_xmlsignatures/")
            })
        })
    {
        return Err(WordError::Signed);
    }
    let main = package.main.clone();
    for relation in package.relationships(&main)? {
        if relation.kind != "settings" {
            continue;
        }
        let Some(settings) = package.xml(&relation.part)? else {
            continue;
        };
        let enforced = settings
            .child("w:documentProtection")
            .and_then(|p| p.attr("w:enforcement"))
            .is_some_and(|v| matches!(v, "1" | "true" | "on"));
        if enforced {
            return Err(WordError::Protected);
        }
    }
    Ok(())
}

/// The parsed part, if it is written the way inserted markup will be.
fn editable(source: &str) -> Result<Element, WordError> {
    let root = parse(source)?;
    let declared = root
        .attributes
        .iter()
        .any(|(name, value)| name == "xmlns:w" && value == MAIN_NS);
    match declared {
        true => Ok(root),
        false => Err(WordError::Unpreservable),
    }
}

fn apply(mut source: String, mut splices: Vec<Splice>) -> String {
    splices.sort_by_key(|(range, _)| std::cmp::Reverse((range.start, range.end)));
    for (range, text) in splices {
        source.replace_range(range, &text);
    }
    source
}

fn rebuild(package: &mut Package, parts: &[(String, String)]) -> Result<Vec<u8>, WordError> {
    let failed = |_| WordError::Unreadable;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..package.zip.len() {
        let entry = package.zip.by_index_raw(index).map_err(failed)?;
        let name = entry.name().map_err(failed)?;
        if let Some((part, content)) = parts.iter().find(|(part, _)| *part == name) {
            out.start_file(part, SimpleFileOptions::default())
                .map_err(failed)?;
            out.write_all(content.as_bytes())
                .map_err(|_| WordError::Unreadable)?;
        } else {
            out.raw_copy_file(entry).map_err(failed)?;
        }
    }
    Ok(out.finish().map_err(failed)?.into_inner())
}

// ---- What each paragraph holds ----

struct Atom<'a> {
    c: char,
    /// The element that produced the character.
    source: Option<&'a Element>,
    /// Text may only be replaced within one container.
    container: usize,
    locked: bool,
    /// The edge of a commented range, which text must not be moved across.
    comment: bool,
}

struct Paragraph<'a> {
    element: &'a Element,
    atoms: Vec<Atom<'a>>,
    /// Inside a field, a tracked change or other content we must not rewrite.
    locked: bool,
    /// A field that started here or earlier continues after this paragraph.
    field_open_after: bool,
}

#[derive(Default)]
struct Walker<'a> {
    paragraphs: Vec<Paragraph<'a>>,
    current: Option<usize>,
    fields: usize,
    containers: usize,
}

#[derive(Clone, Copy)]
struct Scope {
    container: usize,
    locked: bool,
}

impl<'a> Walker<'a> {
    fn push(&mut self, c: char, source: Option<&'a Element>, scope: Scope) {
        if let Some(current) = self.current {
            let locked = scope.locked || self.fields > 0;
            self.paragraphs[current].atoms.push(Atom {
                c,
                source,
                container: scope.container,
                locked,
                comment: false,
            });
        }
    }

    fn inner(&mut self, scope: Scope, locked: bool) -> Scope {
        self.containers += 1;
        Scope {
            container: self.containers,
            locked: scope.locked || locked,
        }
    }

    fn walk(&mut self, parent: &'a Element, scope: Scope) {
        for e in parent.elements() {
            self.element(e, scope);
        }
    }

    fn element(&mut self, e: &'a Element, scope: Scope) {
        match e.name.as_str() {
            "w:p" => {
                let outer = self.current;
                let index = self.paragraphs.len();
                self.paragraphs.push(Paragraph {
                    element: e,
                    atoms: Vec::new(),
                    locked: scope.locked || self.fields > 0,
                    field_open_after: false,
                });
                self.current = Some(index);
                self.walk(e, scope);
                self.paragraphs[index].field_open_after = self.fields > 0;
                self.current = outer;
            }
            "w:t" => {
                for c in e.text().chars() {
                    self.push(c, Some(e), scope);
                }
            }
            "w:tab" | "w:ptab" => self.push('\t', Some(e), scope),
            "w:cr" => self.push('\n', Some(e), scope),
            "w:br" => match e.attr("w:type") {
                Some("page" | "column") => self.push(BARRIER, None, scope),
                _ => self.push('\n', Some(e), scope),
            },
            "w:noBreakHyphen" => self.push('-', Some(e), scope),
            "w:fldChar" => {
                self.push(BARRIER, None, scope);
                match e.attr("w:fldCharType") {
                    Some("begin") => self.fields += 1,
                    Some("end") => self.fields = self.fields.saturating_sub(1),
                    _ => {}
                }
            }
            "w:pPr" | "w:rPr" | "w:sectPr" | "w:tblPr" | "w:tblGrid" | "w:trPr" | "w:tcPr"
            | "w:sdtPr" | "w:sdtEndPr" | "w:instrText" => {}
            "w:proofErr" | "w:bookmarkStart" | "w:bookmarkEnd" | "w:lastRenderedPageBreak" => {}
            "w:r" | "w:body" | "w:tbl" | "w:tr" | "w:tc" | "w:sdtContent" => self.walk(e, scope),
            "w:hyperlink" | "w:smartTag" | "w:customXml" => {
                let inner = self.inner(scope, false);
                self.walk(e, inner);
            }
            "w:sdt" => {
                // Bound controls are refilled from their data on opening.
                let bound = e
                    .child("w:sdtPr")
                    .is_some_and(|p| p.child("w:dataBinding").is_some());
                let inner = self.inner(scope, bound);
                self.walk(e, inner);
            }
            "w:ins" | "w:moveTo" | "w:fldSimple" => {
                let inner = self.inner(scope, true);
                self.walk(e, inner);
            }
            "w:del" | "w:moveFrom" => self.push(BARRIER, None, scope),
            "w:commentRangeStart" | "w:commentRangeEnd" | "w:commentReference" => {
                self.push(BARRIER, None, scope);
                if let Some(current) = self.current
                    && let Some(atom) = self.paragraphs[current].atoms.last_mut()
                {
                    atom.comment = true;
                }
            }
            "mc:AlternateContent" => {
                // Both renderings would have to change together.
                if let Some(branch) = branch(e) {
                    let inner = self.inner(scope, true);
                    self.walk(branch, inner);
                }
            }
            _ => {
                self.push(BARRIER, None, scope);
                self.walk(e, scope);
            }
        }
    }
}

fn paragraphs(root: &Element) -> Vec<Paragraph<'_>> {
    let mut walker = Walker::default();
    let scope = Scope {
        container: 0,
        locked: false,
    };
    walker.walk(root, scope);
    walker.paragraphs
}

// ---- Replacing text ----

/// The part, its source and what to change in it.
type Change = (String, String, Vec<Splice>);

struct Found {
    change: Change,
    /// Header or footer, to tell apart copies of the same one.
    kind: Option<String>,
    paragraph: String,
}

fn replace_text(
    package: &mut Package,
    find: &str,
    replace: &str,
) -> Result<Vec<Change>, WordError> {
    let main = package.main.clone();
    let mut parts = vec![(main.clone(), None)];
    for relation in package.relationships(&main)? {
        if matches!(relation.kind.as_str(), "header" | "footer")
            && !parts.iter().any(|(part, _)| *part == relation.part)
        {
            parts.push((relation.part, Some(relation.kind)));
        }
    }
    let needle: Vec<char> = find.chars().collect();
    let mut found: Vec<Found> = Vec::new();
    let mut across_comment = 0;
    for (part, kind) in parts {
        let Some(source) = package.text(&part)? else {
            continue;
        };
        let root = parse(&source)?;
        let mut here = Vec::new();
        for paragraph in paragraphs(&root) {
            // Comment edges are invisible to the user, so look past them.
            let shown: Vec<usize> = (0..paragraph.atoms.len())
                .filter(|&i| !paragraph.atoms[i].comment)
                .collect();
            let chars: Vec<char> = shown.iter().map(|&i| paragraph.atoms[i].c).collect();
            for (at, window) in chars.windows(needle.len()).enumerate() {
                if window != needle {
                    continue;
                }
                let start = shown[at];
                if shown[at + needle.len() - 1] - start + 1 != needle.len() {
                    across_comment += 1;
                } else {
                    let splices = replacement(&paragraph.atoms, start, needle.len(), replace);
                    here.push((splices, slice(&source, paragraph.element).to_owned()));
                }
                // Enough to know it is ambiguous; also bounds the work.
                if here.len() > 1 || across_comment > 1 {
                    return Err(WordError::Ambiguous);
                }
            }
        }
        if let Some((splices, paragraph)) = here.pop() {
            editable(&source)?;
            found.push(Found {
                change: (part, source, splices?),
                kind,
                paragraph,
            });
        }
    }
    match (found.as_slice(), across_comment) {
        ([], 0) => return Err(WordError::NotFound),
        ([], _) => return Err(WordError::AcrossComment),
        ([_], 0) => {}
        (_, 0) => {
            let first = &found[0];
            // The body has no kind, so a match there never counts as a copy.
            if first.kind.is_none() || found.iter().any(|f| f.kind != first.kind) {
                return Err(WordError::Ambiguous);
            }
            if found.iter().any(|f| f.paragraph != first.paragraph) {
                return Err(WordError::DifferingCopies);
            }
        }
        _ => return Err(WordError::Ambiguous),
    }
    Ok(found.into_iter().map(|f| f.change).collect())
}

/// The new text takes the formatting of the first matched character. Matched
/// text elsewhere is removed; everything that is not text stays.
fn replacement(
    atoms: &[Atom],
    start: usize,
    len: usize,
    replace: &str,
) -> Result<Vec<Splice>, WordError> {
    let matched = &atoms[start..start + len];
    let container = matched[0].container;
    if matched.iter().any(|a| a.locked || a.container != container) {
        return Err(WordError::Unpreservable);
    }
    let same = |a: &Atom, b: &Element| a.source.is_some_and(|s| s.span == b.span);
    let mut splices: Vec<Splice> = Vec::new();
    let mut done: Option<&Element> = None;
    for atom in matched {
        let element = atom.source.ok_or(WordError::Unpreservable)?;
        if done.is_some_and(|d| d.span == element.span) {
            continue;
        }
        done = Some(element);
        let keep = |range: &[Atom]| -> String {
            range
                .iter()
                .filter(|a| same(a, element))
                .map(|a| a.c)
                .collect()
        };
        let before = keep(&atoms[..start]);
        let after = keep(&atoms[start + len..]);
        let new = if splices.is_empty() { replace } else { "" };
        splices.push((element.span.clone(), run_content(&before, new, &after)));
    }
    Ok(splices)
}

// ---- Paragraphs and cells ----

fn slice<'a>(source: &'a str, element: &Element) -> &'a str {
    &source[element.span.clone()]
}

/// Run properties split around the place where bold and italic belong.
fn run_properties(source: &str, properties: Option<&Element>) -> (String, String, String) {
    let mut parts = (String::new(), String::new(), String::new());
    for e in properties.into_iter().flat_map(Element::elements) {
        match e.name.as_str() {
            "w:rStyle" | "w:rFonts" => parts.0.push_str(slice(source, e)),
            "w:b" | "w:bCs" | "w:i" | "w:iCs" => parts.1.push_str(slice(source, e)),
            "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo" | "w:rPrChange" => {}
            _ => parts.2.push_str(slice(source, e)),
        }
    }
    parts
}

/// The formatting of the first run, or else of the paragraph mark.
fn first_run_properties(paragraph: &Element) -> Option<&Element> {
    fn first_run(element: &Element) -> Option<&Element> {
        element.elements().find_map(|e| match e.name.as_str() {
            "w:r" => Some(e),
            "w:pPr" => None,
            _ => first_run(e),
        })
    }
    match first_run(paragraph) {
        Some(run) => run.child("w:rPr"),
        None => paragraph.child("w:pPr").and_then(|p| p.child("w:rPr")),
    }
}

/// True when rewriting the runs loses nothing but their formatting.
fn only_text(paragraph: &Element) -> bool {
    paragraph.elements().all(|e| match e.name.as_str() {
        "w:pPr" | "w:proofErr" | "w:bookmarkStart" | "w:bookmarkEnd" => true,
        "w:r" => e.elements().all(|c| match c.name.as_str() {
            "w:t" | "w:tab" | "w:cr" | "w:noBreakHyphen" | "w:lastRenderedPageBreak" => true,
            "w:br" => !matches!(c.attr("w:type"), Some("page" | "column")),
            "w:rPr" => c.child("w:rPrChange").is_none(),
            _ => false,
        }),
        _ => false,
    })
}

/// `paragraph` with its runs replaced by `text`.
fn rewritten(source: &str, paragraph: &Element, text: &Text) -> String {
    let (head, emphasis, tail) = run_properties(source, first_run_properties(paragraph));
    let named = |name: &str| -> String {
        paragraph
            .elements()
            .filter(|e| e.name == name)
            .map(|e| slice(source, e))
            .collect()
    };
    format!(
        "<w:p>{}{}{}{}</w:p>",
        named("w:pPr"),
        named("w:bookmarkStart"),
        runs(text, (&head, &emphasis, &tail)),
        named("w:bookmarkEnd"),
    )
}

/// The model's paragraph properties with the wanted alignment, in the order
/// the schema requires.
fn paragraph_properties(source: &str, model: Option<&Element>, align: Align) -> String {
    let mut before = String::new();
    let mut after = String::new();
    for e in model.into_iter().flat_map(Element::elements) {
        match e.name.as_str() {
            "w:sectPr" | "w:pPrChange" | "w:rPr" => {}
            "w:jc" if align != Align::Left => {}
            "w:textDirection" | "w:textAlignment" | "w:textboxTightWrap" | "w:outlineLvl"
            | "w:divId" | "w:cnfStyle" => after.push_str(slice(source, e)),
            _ => before.push_str(slice(source, e)),
        }
    }
    format!("{before}{}{after}", align.property())
}

fn block_at<'a, 'b>(blocks: &'b [Item<'a>], number: usize) -> Result<&'b Item<'a>, WordError> {
    number
        .checked_sub(1)
        .and_then(|i| blocks.get(i))
        .ok_or(WordError::NoSuchTarget)
}

/// The block if it is a paragraph or table that no tracked change touches.
fn settled<'a>(item: &Item<'a>, name: &str) -> Result<&'a Element, WordError> {
    if item.element.name != name {
        return Err(WordError::NoSuchTarget);
    }
    match item.removed || item.added {
        true => Err(WordError::Unpreservable),
        false => Ok(item.element),
    }
}

fn state<'a, 'b>(
    paragraphs: &'b [Paragraph<'a>],
    element: &Element,
) -> Result<&'b Paragraph<'a>, WordError> {
    paragraphs
        .iter()
        .find(|p| p.element.span == element.span)
        .ok_or(WordError::Unpreservable)
}

fn replaceable(paragraphs: &[Paragraph], element: &Element) -> Result<(), WordError> {
    let paragraph = state(paragraphs, element)?;
    let locked = paragraph.locked || paragraph.field_open_after;
    match !locked && only_text(element) && !paragraph.atoms.iter().any(|a| a.locked) {
        true => Ok(()),
        false => Err(WordError::Unpreservable),
    }
}

/// Where new blocks go to follow block `after`.
fn insertion_point(
    body: &Element,
    blocks: &[Item],
    paragraphs: &[Paragraph],
    after: usize,
) -> Result<usize, WordError> {
    match after {
        // The very start of the body, outside any wrapper around the first
        // block.
        0 if !body.inner.is_empty() => Ok(body.inner.start),
        0 => Err(WordError::Unpreservable),
        after => {
            let item = block_at(blocks, after)?;
            if item.removed || item.added {
                return Err(WordError::Unpreservable);
            }
            let element = item.element;
            // Fields and bound controls are regenerated by Word.
            match regenerated(paragraphs, element) {
                true => Err(WordError::Unpreservable),
                false => Ok(element.span.end),
            }
        }
    }
}

fn regenerated(paragraphs: &[Paragraph], element: &Element) -> bool {
    paragraphs
        .iter()
        .filter(|p| {
            element.span.start <= p.element.span.start && p.element.span.end <= element.span.end
        })
        .any(|p| p.locked || p.field_open_after)
}

/// The width between the margins of the section that holds position `at`.
fn text_width(body: &Element, at: usize) -> usize {
    let section = body
        .elements()
        .filter(|e| e.span.start >= at)
        .find_map(|e| match e.name.as_str() {
            "w:sectPr" => Some(e),
            "w:p" => e.child("w:pPr").and_then(|p| p.child("w:sectPr")),
            _ => None,
        });
    let number = |child: &str, attribute: &str| -> Option<usize> {
        section?.child(child)?.attr(attribute)?.parse().ok()
    };
    let width = || {
        let page = number("w:pgSz", "w:w")?;
        let left = number("w:pgMar", "w:left")?;
        let right = number("w:pgMar", "w:right")?;
        // Word allows pages up to 22 inches.
        page.checked_sub(left.checked_add(right)?)
            .filter(|w| (1..=31_680).contains(w))
    };
    width().unwrap_or(DEFAULT_TEXT_WIDTH)
}

fn has_descendant(element: &Element, names: &[&str]) -> bool {
    element
        .elements()
        .any(|e| names.contains(&e.name.as_str()) || has_descendant(e, names))
}

fn vertical_merge(cell: &Element) -> Option<&Element> {
    cell.child("w:tcPr").and_then(|p| p.child("w:vMerge"))
}

/// The properties element `name` of `parent` without what must not be copied.
fn copied_properties(source: &str, parent: &Element, name: &str, skip: &[&str]) -> String {
    let inner: String = parent
        .child(name)
        .into_iter()
        .flat_map(Element::elements)
        .filter(|e| !skip.contains(&e.name.as_str()))
        .map(|e| slice(source, e))
        .collect();
    match inner.is_empty() {
        true => String::new(),
        false => format!("<{name}>{inner}</{name}>"),
    }
}

/// A new row with the formatting of `model` and none of its content.
fn row_like(source: &str, model: &Element, values: &[Text]) -> Result<String, WordError> {
    // Content controls and nested tables cannot be copied without guessing.
    if has_descendant(model, &["w:sdt", "w:tbl", "w:customXml", "w:hMerge"]) {
        return Err(WordError::ComplexRow);
    }
    let cells = cells(model);
    if cells.iter().any(|c| vertical_merge(c.element).is_some()) {
        return Err(WordError::MergedCells);
    }
    if values.len() > cells.len() {
        return Err(WordError::TooManyCells(cells.len()));
    }
    let tracked = |element: &Element, properties: &str, names: &[&str]| {
        element
            .child(properties)
            .is_some_and(|p| names.iter().any(|n| p.child(n).is_some()))
    };
    if tracked(model, "w:trPr", &["w:del", "w:ins"])
        || cells.iter().any(|c| {
            c.removed
                || c.added
                || tracked(
                    c.element,
                    "w:tcPr",
                    &["w:cellDel", "w:cellIns", "w:cellMerge"],
                )
        })
    {
        return Err(WordError::Unpreservable);
    }
    let mut out = String::from("<w:tr>");
    out.push_str(&copied_properties(
        source,
        model,
        "w:tblPrEx",
        &["w:tblPrExChange"],
    ));
    out.push_str(&copied_properties(
        source,
        model,
        "w:trPr",
        &["w:trPrChange", "w:tblHeader"],
    ));
    let empty = Text::default();
    for (index, cell) in cells.iter().enumerate() {
        let paragraph = cell.element.child("w:p");
        let properties = paragraph_properties(
            source,
            paragraph.and_then(|p| p.child("w:pPr")),
            Align::Left,
        );
        let (head, emphasis, tail) =
            run_properties(source, paragraph.and_then(first_run_properties));
        let text = values.get(index).unwrap_or(&empty);
        out.push_str("<w:tc>");
        out.push_str(&copied_properties(
            source,
            cell.element,
            "w:tcPr",
            &["w:tcPrChange"],
        ));
        out.push_str("<w:p>");
        if !properties.is_empty() {
            out.push_str(&format!("<w:pPr>{properties}</w:pPr>"));
        }
        out.push_str(&runs(text, (&head, &emphasis, &tail)));
        out.push_str("</w:p></w:tc>");
    }
    out.push_str("</w:tr>");
    Ok(out)
}

fn insert_rows(
    source: &str,
    paragraphs: &[Paragraph],
    table: &Element,
    after: usize,
    values: &[Vec<Text>],
    like: Option<usize>,
) -> Result<Splice, WordError> {
    let rows = rows(table);
    let previous = match after {
        0 => None,
        n => Some(block_at(&rows, n)?),
    };
    let next = rows.get(after);
    let header = |row: &Item| {
        row.element
            .child("w:trPr")
            .is_some_and(|p| p.child("w:tblHeader").is_some())
    };
    let model = match (like, previous) {
        (Some(n), _) => block_at(&rows, n)?,
        (None, Some(previous)) => next.filter(|_| header(previous)).unwrap_or(previous),
        (None, None) => next.ok_or(WordError::NoSuchTarget)?,
    };
    if model.removed || model.added || previous.is_some_and(|p| p.removed || p.added) {
        return Err(WordError::Unpreservable);
    }
    // A row inside a wrapper belongs to a control that Word may regenerate.
    for row in previous.into_iter().chain(next).chain([model]) {
        if !table.elements().any(|e| e.span == row.element.span) {
            return Err(WordError::ComplexRow);
        }
    }
    if previous
        .into_iter()
        .chain(next)
        .any(|r| regenerated(paragraphs, r.element))
    {
        return Err(WordError::Unpreservable);
    }
    let merge_continues = next.is_some_and(|row| {
        cells(row.element)
            .iter()
            .any(|c| vertical_merge(c.element).is_some_and(|m| m.val() != Some("restart")))
    });
    if merge_continues {
        return Err(WordError::MergedCells);
    }
    let markup = values
        .iter()
        .map(|values| row_like(source, model.element, values))
        .collect::<Result<String, _>>()?;
    let at = match (previous, next) {
        (Some(previous), _) => previous.element.span.end,
        (None, Some(next)) => next.element.span.start,
        (None, None) => return Err(WordError::NoSuchTarget),
    };
    Ok((at..at, markup))
}

fn change_body(source: &str, change: &Edit) -> Result<Vec<Splice>, WordError> {
    let root = editable(source)?;
    let body = root.child("w:body").ok_or(WordError::Unreadable)?;
    let paragraphs = paragraphs(&root);
    let blocks = blocks(body);
    match change {
        Edit::ReplaceText { .. } => Err(WordError::BadInput),
        Edit::InsertRows {
            block,
            after,
            rows,
            like,
        } => {
            let table = settled(block_at(&blocks, *block)?, "w:tbl")?;
            let splice = insert_rows(source, &paragraphs, table, *after, rows, *like)?;
            Ok(vec![splice])
        }
        Edit::InsertTable { after, table } => {
            let at = insertion_point(body, &blocks, &paragraphs, *after)?;
            // Word merges tables that touch, and a cell or body may not end
            // with one.
            let is_table = |i: usize| blocks.get(i).is_some_and(|b| b.element.name == "w:tbl");
            let mut markup = String::new();
            if after.checked_sub(1).is_some_and(is_table) {
                markup.push_str("<w:p/>");
            }
            table_markup(&mut markup, table, text_width(body, at));
            if *after >= blocks.len() || is_table(*after) {
                markup.push_str("<w:p/>");
            }
            Ok(vec![(at..at, markup)])
        }
        Edit::SetParagraph { block, text } => {
            let target = settled(block_at(&blocks, *block)?, "w:p")?;
            replaceable(&paragraphs, target)?;
            Ok(vec![(target.span.clone(), rewritten(source, target, text))])
        }
        Edit::InsertParagraph {
            after,
            text,
            like,
            align,
        } => {
            let at = insertion_point(body, &blocks, &paragraphs, *after)?;
            let model = like
                .map(|n| settled(block_at(&blocks, n)?, "w:p"))
                .transpose()?;
            let properties =
                paragraph_properties(source, model.and_then(|p| p.child("w:pPr")), *align);
            let (head, emphasis, tail) =
                run_properties(source, model.and_then(first_run_properties));
            let paragraph = format!(
                "<w:p><w:pPr>{properties}</w:pPr>{}</w:p>",
                runs(text, (&head, &emphasis, &tail))
            );
            Ok(vec![(at..at, paragraph)])
        }
        Edit::SetCell {
            block,
            row,
            column,
            text,
        } => {
            let table = settled(block_at(&blocks, *block)?, "w:tbl")?;
            let rows = rows(table);
            let row = block_at(&rows, *row)?;
            let cells = cells(row.element);
            let cell = block_at(&cells, *column)?;
            let changed = |element: &Element, properties: &str, names: &[&str]| {
                element
                    .child(properties)
                    .is_some_and(|p| names.iter().any(|n| p.child(n).is_some()))
            };
            // A continued vertical merge shows the text of the cell above.
            let merged_away = cell
                .element
                .child("w:tcPr")
                .and_then(|p| p.child("w:vMerge"))
                .is_some_and(|m| m.val() != Some("restart"));
            if row.removed
                || row.added
                || cell.removed
                || cell.added
                || merged_away
                || changed(row.element, "w:trPr", &["w:del", "w:ins"])
                || changed(cell.element, "w:tcPr", &["w:cellDel", "w:cellIns"])
            {
                return Err(WordError::Unpreservable);
            }
            let mut content = Vec::new();
            for e in cell.element.elements() {
                match e.name.as_str() {
                    "w:tcPr" => {}
                    "w:p" => {
                        replaceable(&paragraphs, e)?;
                        content.push(e);
                    }
                    _ => return Err(WordError::Unpreservable),
                }
            }
            let (first, rest) = content.split_first().ok_or(WordError::Unpreservable)?;
            // The other paragraphs go away, and bookmarks in them would too.
            if rest
                .iter()
                .any(|p| p.child("w:bookmarkStart").is_some() || p.child("w:bookmarkEnd").is_some())
            {
                return Err(WordError::Unpreservable);
            }
            let mut splices = vec![(first.span.clone(), rewritten(source, first, text))];
            splices.extend(rest.iter().map(|p| (p.span.clone(), String::new())));
            Ok(splices)
        }
    }
}
