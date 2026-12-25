//! Word documents (.docx).
//!
//! [`read::read`] turns a document into compact text with numbered blocks and
//! [`write::edit`] takes those numbers. Both see the body through the same
//! walk ([`blocks`], [`rows`], [`cells`]), so the numbers always agree.
//!
//! The XML is held as a small tree that remembers where every element sits in
//! the source, so an edit replaces only the bytes it changes.

pub mod read;
pub mod write;

use std::{
    io::{Cursor, Read},
    ops::Range,
    time::Duration,
};

use quick_xml::{Reader, escape, events::BytesStart, events::Event};
use thiserror::Error;
use zip::ZipArchive;

use crate::limits::{self, FileInfo, Kind, LimitError, RunError};

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ELEMENTS: usize = 1_000_000;
/// Duplicate detection is quadratic, so one tag may not carry unlimited ones.
const MAX_ATTRIBUTES: usize = 1_000;
const MAIN_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const STRICT_NS: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum WordError {
    #[error(transparent)]
    Limit(#[from] LimitError),
    #[error(transparent)]
    Run(#[from] RunError),
    #[error("Bu bir Word (.docx) belgesi değil.")]
    NotWord,
    #[error("Belgenin iç yapısı okunamadı. Dosya bozuk olabilir.")]
    Unreadable,
    #[error("Belge çok büyük veya karmaşık olduğu için işlenmedi.")]
    TooComplex,
    #[error("Bu belge makro içeriyor. Makrolu belgeleri değiştirmiyorum.")]
    Macros,
    #[error("Bu belge dijital imzalı. Değiştirirsem imza geçersiz olur, o yüzden dokunmadım.")]
    Signed,
    #[error("Bu belge düzenlemeye karşı korumalı, o yüzden değiştirmedim.")]
    Protected,
    #[error(
        "Burayı içeriği kaybetmeden değiştiremiyorum (bağlantı, görsel, alan, dipnot, yorum \
         veya izlenen değişiklik olabilir). Belgeye dokunmadım."
    )]
    Unpreservable,
    #[error("Aradığın metin belgede bulunamadı.")]
    NotFound,
    #[error("Aradığın metin birden fazla yerde geçiyor. Daha uzun, tek olan bir parça ver.")]
    Ambiguous,
    #[error("Bu numarada bir paragraf, tablo veya hücre yok. Belgeyi yeniden oku.")]
    NoSuchTarget,
    #[error(
        "Aradığın metin bir yorumun başladığı veya bittiği yerden geçiyor; yorumun yeri \
         bozulmasın diye değiştirmedim. Yorumun bir tarafında kalan daha kısa bir parça ver."
    )]
    AcrossComment,
    #[error(
        "Bu metin üst veya alt bilginin birbirinden farklı kopyalarında geçiyor; hangisini \
         istediğini bilemediğim için dokunmadım. Word'de elle değiştirebilirsin."
    )]
    DifferingCopies,
    #[error(
        "Bu tablonun bu yerinde dikey birleştirilmiş hücreler var; satır eklersem birleştirme \
         bozulur. Başka bir yere ekle veya başka bir satırı örnek göster."
    )]
    MergedCells,
    #[error(
        "Örnek satırda iç tablo, içerik denetimi veya eski tür birleştirme var; güvenle \
         kopyalayamıyorum. Belgeye dokunmadım."
    )]
    ComplexRow,
    #[error("Bu satırda {0} hücre var; her satır için en fazla o kadar değer ver.")]
    TooManyCells(usize),
    #[error("Yazılmak istenen içerik geçersiz veya çok büyük.")]
    BadInput,
}

/// Runs `work` behind the gate and on a bounded parser thread.
fn guarded<T: Send + 'static>(
    bytes: &[u8],
    work: impl FnOnce(Vec<u8>, FileInfo) -> Result<T, WordError> + Send + 'static,
) -> Result<T, WordError> {
    let info = limits::inspect(bytes)?;
    if info.kind != Kind::Docx {
        return Err(WordError::NotWord);
    }
    let bytes = bytes.to_vec();
    limits::run_bounded(TIMEOUT, move || work(bytes, info))?
}

// ---- Package ----

struct Package {
    zip: ZipArchive<Cursor<Vec<u8>>>,
    main: String,
}

struct Relationship {
    kind: String,
    part: String,
}

impl Package {
    fn open(bytes: Vec<u8>) -> Result<Self, WordError> {
        let zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| WordError::Unreadable)?;
        let mut package = Self {
            zip,
            main: String::new(),
        };
        package.main = package
            .relationships("")?
            .into_iter()
            .find(|r| r.kind == "officeDocument")
            .ok_or(WordError::Unreadable)?
            .part;
        Ok(package)
    }

    fn text(&mut self, name: &str) -> Result<Option<String>, WordError> {
        let Some(index) = self.zip.index_for_name(name) else {
            return Ok(None);
        };
        let mut data = Vec::new();
        self.zip
            .by_index(index)
            .map_err(|_| WordError::Unreadable)?
            .read_to_end(&mut data)
            .map_err(|_| WordError::Unreadable)?;
        String::from_utf8(data)
            .map(Some)
            .map_err(|_| WordError::Unreadable)
    }

    fn xml(&mut self, name: &str) -> Result<Option<Element>, WordError> {
        self.text(name)?.map(|text| parse(&text)).transpose()
    }

    /// Internal relationships of `source`; the empty name is the package.
    fn relationships(&mut self, source: &str) -> Result<Vec<Relationship>, WordError> {
        let (dir, file) = source.rsplit_once('/').unwrap_or(("", source));
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let Some(root) = self.xml(&format!("{prefix}_rels/{file}.rels"))? else {
            return Ok(Vec::new());
        };
        Ok(root
            .elements()
            .filter(|r| r.attr("TargetMode") != Some("External"))
            .filter_map(|r| {
                let kind = r.attr("Type")?.rsplit('/').next()?.to_owned();
                let target = r.attr("Target")?;
                let full = match target.strip_prefix('/') {
                    Some(absolute) => absolute.to_owned(),
                    None => format!("{prefix}{target}"),
                };
                let mut path = Vec::new();
                for step in full.split('/') {
                    match step {
                        "" | "." => {}
                        ".." => {
                            path.pop();
                        }
                        step => path.push(step),
                    }
                }
                Some(Relationship {
                    kind,
                    part: path.join("/"),
                })
            })
            .collect())
    }
}

// ---- XML tree ----

#[derive(Debug, Default)]
struct Element {
    /// WordprocessingML names always carry the `w:` prefix here.
    name: String,
    attributes: Vec<(String, String)>,
    /// The whole element in the source.
    span: Range<usize>,
    /// Between the start and end tags; empty for `<a/>`.
    inner: Range<usize>,
    children: Vec<Node>,
}

#[derive(Debug)]
enum Node {
    Element(Element),
    Text(String),
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    fn val(&self) -> Option<&str> {
        self.attr("w:val")
    }

    fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|node| match node {
                Node::Text(t) => Some(t.as_str()),
                Node::Element(_) => None,
            })
            .collect()
    }
}

struct Names {
    prefix: Option<String>,
}

impl Names {
    fn normalize(&self, raw: &str) -> String {
        let (prefix, local) = raw.split_once(':').unwrap_or(("", raw));
        match &self.prefix {
            Some(main) if main == prefix => format!("w:{local}"),
            _ => raw.to_owned(),
        }
    }
}

fn parse(source: &str) -> Result<Element, WordError> {
    const BOM: char = '\u{feff}';
    let skipped = if source.starts_with(BOM) {
        BOM.len_utf8()
    } else {
        0
    };
    let mut reader = Reader::from_str(&source[skipped..]);
    let mut names = Names { prefix: None };
    let mut stack = vec![Element::default()];
    let mut count = 0;
    loop {
        let before = skipped + reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|_| WordError::Unreadable)?;
        let after = skipped + reader.buffer_position() as usize;
        match event {
            Event::Start(tag) => {
                count += 1;
                if stack.len() > 200 || count > MAX_ELEMENTS {
                    return Err(WordError::TooComplex);
                }
                let element = element(&tag, &mut names, stack.len() == 1, before..after)?;
                stack.push(element);
            }
            Event::Empty(tag) => {
                count += 1;
                if count > MAX_ELEMENTS {
                    return Err(WordError::TooComplex);
                }
                let element = element(&tag, &mut names, stack.len() == 1, before..after)?;
                push(&mut stack, Node::Element(element))?;
            }
            Event::End(_) => {
                let mut done = stack.pop().ok_or(WordError::Unreadable)?;
                done.span.end = after;
                done.inner.end = before;
                push(&mut stack, Node::Element(done))?;
            }
            Event::Text(text) => {
                let text: &str = &text;
                push_text(&mut stack, text)?;
            }
            Event::CData(text) => {
                let text: &str = &text;
                push_text(&mut stack, text)?;
            }
            Event::GeneralRef(reference) => {
                let name: &str = &reference;
                let mut buffer = [0; 4];
                let text: &str = match reference
                    .resolve_char_ref()
                    .map_err(|_| WordError::Unreadable)?
                {
                    Some(c) => c.encode_utf8(&mut buffer),
                    None => escape::resolve_predefined_entity(name).ok_or(WordError::Unreadable)?,
                };
                push_text(&mut stack, text)?;
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let document = stack.pop().ok_or(WordError::Unreadable)?;
    if !stack.is_empty() {
        return Err(WordError::Unreadable);
    }
    document
        .children
        .into_iter()
        .find_map(|node| match node {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
        .ok_or(WordError::Unreadable)
}

fn element(
    tag: &BytesStart,
    names: &mut Names,
    is_root: bool,
    span: Range<usize>,
) -> Result<Element, WordError> {
    let mut attributes = Vec::new();
    for attribute in tag.attributes() {
        if attributes.len() == MAX_ATTRIBUTES {
            return Err(WordError::TooComplex);
        }
        let attribute = attribute.map_err(|_| WordError::Unreadable)?;
        let value = escape::unescape(&attribute.value).map_err(|_| WordError::Unreadable)?;
        attributes.push((attribute.key.as_ref().to_owned(), value.into_owned()));
    }
    if is_root {
        names.prefix = attributes
            .iter()
            .find(|(_, v)| v == MAIN_NS || v == STRICT_NS)
            .and_then(|(name, _)| match name.as_str() {
                "xmlns" => Some(String::new()),
                name => name.strip_prefix("xmlns:").map(str::to_owned),
            });
    }
    Ok(Element {
        name: names.normalize(tag.name().as_ref()),
        attributes: attributes
            .into_iter()
            .map(|(name, value)| match name.contains(':') {
                true => (names.normalize(&name), value),
                false => (name, value),
            })
            .collect(),
        inner: span.end..span.end,
        span,
        children: Vec::new(),
    })
}

fn push(stack: &mut [Element], node: Node) -> Result<(), WordError> {
    stack
        .last_mut()
        .ok_or(WordError::Unreadable)?
        .children
        .push(node);
    Ok(())
}

fn push_text(stack: &mut [Element], text: &str) -> Result<(), WordError> {
    let parent = stack.last_mut().ok_or(WordError::Unreadable)?;
    match parent.children.last_mut() {
        Some(Node::Text(previous)) => previous.push_str(text),
        _ => parent.children.push(Node::Text(text.to_owned())),
    }
    Ok(())
}

// ---- Body structure ----

/// A block, row or cell, and whether a tracked change removed or added it.
struct Item<'a> {
    element: &'a Element,
    removed: bool,
    added: bool,
}

/// The `wanted` children of `parent`, looking through the wrappers Word puts
/// around them.
fn items<'a>(parent: &'a Element, wanted: &[&str]) -> Vec<Item<'a>> {
    fn walk<'a>(
        parent: &'a Element,
        wanted: &[&str],
        removed: bool,
        added: bool,
        out: &mut Vec<Item<'a>>,
    ) {
        for e in parent.elements() {
            let name = e.name.as_str();
            if wanted.contains(&name) {
                out.push(Item {
                    element: e,
                    removed,
                    added,
                });
                continue;
            }
            match name {
                "w:sdt" | "w:sdtContent" | "w:customXml" => {
                    walk(e, wanted, removed, added, out);
                }
                "w:ins" | "w:moveTo" => walk(e, wanted, removed, true, out),
                "w:del" | "w:moveFrom" => walk(e, wanted, true, added, out),
                "mc:AlternateContent" => {
                    if let Some(branch) = branch(e) {
                        walk(branch, wanted, removed, added, out);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(parent, wanted, false, false, &mut out);
    out
}

/// One rendering of alternate content, so that its text is not seen twice.
fn branch(alternate: &Element) -> Option<&Element> {
    alternate
        .child("mc:Fallback")
        .or_else(|| alternate.child("mc:Choice"))
}

fn blocks(body: &Element) -> Vec<Item<'_>> {
    items(body, &["w:p", "w:tbl"])
}

fn rows(table: &Element) -> Vec<Item<'_>> {
    items(table, &["w:tr"])
}

fn cells(row: &Element) -> Vec<Item<'_>> {
    items(row, &["w:tc"])
}
