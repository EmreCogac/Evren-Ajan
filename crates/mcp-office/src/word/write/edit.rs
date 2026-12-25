//! Changing an existing document.

use std::{
    io::{Cursor, Write},
    ops::Range,
};

use serde::Deserialize;
use zip::{ZipWriter, write::SimpleFileOptions};

use super::{
    super::{Element, Item, MAIN_NS, Package, blocks, branch, cells, guarded, parse, rows},
    Align, Text, WordError, check_input, run_content, runs,
};

const MAX_FIND_CHARS: usize = 2_000;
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
}

impl Edit {
    fn check(&self) -> Result<(), WordError> {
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
        }
    }
}

type Splice = (Range<usize>, String);

/// Returns the changed document, or an error and no document at all.
pub fn edit(bytes: &[u8], change: &Edit) -> Result<Vec<u8>, WordError> {
    change.check()?;
    let change = change.clone();
    let output = guarded(bytes, move |bytes, info| {
        if info.has_macros {
            return Err(WordError::Macros);
        }
        let mut package = Package::open(bytes)?;
        refuse_locked_files(&mut package)?;
        let (part, source, splices) = match &change {
            Edit::ReplaceText { find, replace } => replace_text(&mut package, find, replace)?,
            change => {
                let part = package.main.clone();
                let source = package.text(&part)?.ok_or(WordError::Unreadable)?;
                let splices = change_body(&source, change)?;
                (part, source, splices)
            }
        };
        let changed = apply(source, splices);
        parse(&changed)?;
        rebuild(&mut package, &part, &changed)
    })?;
    // What we hand out must pass the same gate as any other file.
    crate::limits::inspect(&output)?;
    Ok(output)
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

fn rebuild(package: &mut Package, part: &str, content: &str) -> Result<Vec<u8>, WordError> {
    let failed = |_| WordError::Unreadable;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..package.zip.len() {
        let entry = package.zip.by_index_raw(index).map_err(failed)?;
        if entry.name().map_err(failed)? == part {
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

fn replace_text(
    package: &mut Package,
    find: &str,
    replace: &str,
) -> Result<(String, String, Vec<Splice>), WordError> {
    let main = package.main.clone();
    let mut parts = vec![main.clone()];
    for relation in package.relationships(&main)? {
        if matches!(relation.kind.as_str(), "header" | "footer") && !parts.contains(&relation.part)
        {
            parts.push(relation.part);
        }
    }
    let needle: Vec<char> = find.chars().collect();
    let mut matches = 0;
    let mut found = None;
    for part in parts {
        let Some(source) = package.text(&part)? else {
            continue;
        };
        let root = parse(&source)?;
        let mut splices = None;
        for paragraph in paragraphs(&root) {
            let chars: Vec<char> = paragraph.atoms.iter().map(|a| a.c).collect();
            for (start, window) in chars.windows(needle.len()).enumerate() {
                if window == needle {
                    matches += 1;
                    if matches > 1 {
                        return Err(WordError::Ambiguous);
                    }
                    splices = Some(replacement(&paragraph.atoms, start, needle.len(), replace));
                }
            }
        }
        if let Some(splices) = splices {
            editable(&source)?;
            found = Some((part, source, splices));
        }
    }
    let (part, source, splices) = found.ok_or(WordError::NotFound)?;
    Ok((part, source, splices?))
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

fn change_body(source: &str, change: &Edit) -> Result<Vec<Splice>, WordError> {
    let root = editable(source)?;
    let body = root.child("w:body").ok_or(WordError::Unreadable)?;
    let paragraphs = paragraphs(&root);
    let blocks = blocks(body);
    match change {
        Edit::ReplaceText { .. } => Err(WordError::BadInput),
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
            let at = match after {
                // The very start of the body, outside any wrapper around the
                // first block.
                0 if !body.inner.is_empty() => body.inner.start,
                0 => return Err(WordError::Unpreservable),
                after => {
                    let item = block_at(&blocks, *after)?;
                    if item.removed || item.added {
                        return Err(WordError::Unpreservable);
                    }
                    let element = item.element;
                    // Fields and bound controls are regenerated by Word.
                    let inside = |p: &&Paragraph| {
                        element.span.start <= p.element.span.start
                            && p.element.span.end <= element.span.end
                    };
                    if paragraphs
                        .iter()
                        .filter(inside)
                        .any(|p| p.locked || p.field_open_after)
                    {
                        return Err(WordError::Unpreservable);
                    }
                    element.span.end
                }
            };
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
