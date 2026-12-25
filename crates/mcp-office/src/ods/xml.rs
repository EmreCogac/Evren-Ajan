//! A small XML tree that writes back what it does not understand unchanged.

use quick_xml::{Reader, escape, events::BytesStart, events::Event};

use super::OdsError::{self, Corrupt, TooBig};

/// Bounds the memory a single part can take once parsed.
const MAX_NODES: usize = 4_000_000;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Node {
    Element(Element),
    /// Text and references, still escaped.
    Text(String),
    /// CDATA content.
    Data(String),
    /// Declarations, comments and processing instructions, verbatim.
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Element {
    /// As written, with its namespace prefix.
    pub name: String,
    /// Values are still escaped.
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone)]
pub(super) struct Document {
    prolog: Vec<Node>,
    pub root: Element,
}

pub(super) fn unescaped(raw: &str) -> String {
    escape::unescape(raw).map_or_else(|_| raw.to_owned(), |text| text.into_owned())
}

impl Element {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    pub fn attr(&self, name: &str) -> Option<String> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| unescaped(value))
    }

    pub fn set(&mut self, name: &str, value: impl AsRef<str>) {
        let value = escape::escape(value.as_ref()).into_owned();
        match self.attrs.iter_mut().find(|(key, _)| key == name) {
            Some(attr) => attr.1 = value,
            None => self.attrs.push((name.to_owned(), value)),
        }
    }

    pub fn unset(&mut self, name: &str) {
        self.attrs.retain(|(key, _)| key != name);
    }

    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    pub fn elements_mut(&mut self) -> impl Iterator<Item = &mut Element> {
        self.children.iter_mut().filter_map(|node| match node {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    pub fn child_mut(&mut self, name: &str) -> Option<&mut Element> {
        self.elements_mut().find(|e| e.name == name)
    }

    pub fn push(&mut self, child: Element) {
        self.children.push(Node::Element(child));
    }

    /// Appends literal text, escaping it.
    pub fn push_text(&mut self, text: &str) {
        self.children
            .push(Node::Text(escape::partial_escape(text).into_owned()));
    }

    fn write(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.name);
        for (key, value) in &self.attrs {
            out.push(' ');
            out.push_str(key);
            out.push_str("=\"");
            // A value read from single quotes may hold a double quote.
            out.push_str(&value.replace('"', "&quot;"));
            out.push('"');
        }
        if self.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for node in &self.children {
            write_node(node, out);
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }
}

fn write_node(node: &Node, out: &mut String) {
    match node {
        Node::Element(e) => e.write(out),
        Node::Text(raw) | Node::Other(raw) => out.push_str(raw),
        Node::Data(data) => {
            out.push_str("<![CDATA[");
            out.push_str(data);
            out.push_str("]]>");
        }
    }
}

fn element(start: &BytesStart) -> Result<Element, OdsError> {
    let mut e = Element::new(start.name().0);
    for attr in start.attributes() {
        let attr = attr.map_err(|_| Corrupt)?;
        e.attrs
            .push((attr.key.0.to_owned(), attr.value.into_owned()));
    }
    Ok(e)
}

impl Document {
    pub fn parse(bytes: &[u8]) -> Result<Self, OdsError> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let text = std::str::from_utf8(bytes).map_err(|_| Corrupt)?;
        let mut reader = Reader::from_str(text);
        let mut prolog = Vec::new();
        let mut open: Vec<Element> = Vec::new();
        let mut root = None;
        let mut count = 0;
        loop {
            let node = match reader.read_event().map_err(|_| Corrupt)? {
                Event::Start(start) => {
                    count += 1;
                    open.push(element(&start)?);
                    continue;
                }
                Event::Empty(start) => Node::Element(element(&start)?),
                Event::End(_) => Node::Element(open.pop().ok_or(Corrupt)?),
                Event::Text(t) => Node::Text(t.to_string()),
                Event::GeneralRef(r) => Node::Text(format!("&{};", &*r)),
                Event::CData(c) => Node::Data(c.to_string()),
                Event::Comment(c) => Node::Other(format!("<!--{}-->", &*c)),
                Event::Decl(d) => Node::Other(format!("<?{}?>", &*d)),
                Event::PI(p) => Node::Other(format!("<?{}?>", &*p)),
                Event::DocType(_) => return Err(Corrupt),
                Event::Eof => break,
            };
            count += 1;
            if count > MAX_NODES {
                return Err(TooBig);
            }
            match (open.last_mut(), node) {
                (Some(parent), node) => parent.children.push(node),
                (None, Node::Element(e)) if root.is_none() => root = Some(e),
                (None, Node::Element(_)) => return Err(Corrupt),
                (None, node) if root.is_none() => prolog.push(node),
                (None, _) => {}
            }
        }
        match (root, open.is_empty()) {
            (Some(root), true) => Ok(Self { prolog, root }),
            _ => Err(Corrupt),
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut out = String::new();
        for node in &self.prolog {
            write_node(node, &mut out);
        }
        self.root.write(&mut out);
        out.into_bytes()
    }
}
