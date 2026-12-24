//! Deriving new cell styles from existing ones, so that changing one property
//! keeps the others.

use super::{
    ExcelError,
    ExcelError::{Corrupt, TooBig},
    format::{BUILTIN, Shape, Shapes},
    xml::{Document, Element},
};

/// Excel's own ceiling on distinct cell formats.
const MAX_STYLES: usize = 64_000;
/// Ids from here on are free for custom number formats.
const FIRST_CUSTOM: u32 = 164;

pub(super) struct Styles {
    pub part: String,
    pub doc: Document,
    pub changed: bool,
}

fn set_count(list: &mut Element) -> Result<u32, ExcelError> {
    let count = list.elements().count();
    if count > MAX_STYLES {
        return Err(TooBig);
    }
    list.set("count", count.to_string());
    u32::try_from(count - 1).map_err(|_| Corrupt)
}

/// The index of `item` in `list`, appending it when no entry is the same.
fn intern(list: &mut Element, item: Element) -> Result<(u32, bool), ExcelError> {
    if let Some(at) = list.elements().position(|e| *e == item) {
        return Ok((u32::try_from(at).map_err(|_| Corrupt)?, false));
    }
    list.push(item);
    Ok((set_count(list)?, true))
}

impl Styles {
    pub fn shape(&self, style: u32) -> Shape {
        Shapes::new(&self.doc.root).get(style)
    }

    fn number_format(&mut self, code: &str) -> u32 {
        let builtin = BUILTIN
            .iter()
            .find(|(id, known)| *id != 14 && *known == code);
        if let Some((id, _)) = builtin {
            return *id;
        }
        let formats = self.doc.root.child_or_insert("numFmts", &[]);
        if let Some(found) = formats
            .elements()
            .find(|f| f.attr("formatCode").as_deref() == Some(code))
            .and_then(|f| f.number("numFmtId"))
        {
            return found;
        }
        let id = formats
            .elements()
            .filter_map(|f| f.number("numFmtId"))
            .fold(FIRST_CUSTOM - 1, u32::max)
            .saturating_add(1);
        let mut format = Element::new(formats.child_name("numFmt"));
        format.set("numFmtId", id.to_string());
        format.set("formatCode", code);
        formats.push(format);
        formats.set("count", formats.elements().count().to_string());
        self.changed = true;
        id
    }

    fn font(&mut self, font_id: u32, bold: bool) -> Result<u32, ExcelError> {
        let fonts = self.doc.root.child_mut("fonts").ok_or(Corrupt)?;
        let mut font = fonts
            .elements()
            .nth(font_id as usize)
            .ok_or(Corrupt)?
            .clone();
        let is_bold = font
            .child("b")
            .is_some_and(|b| !matches!(b.attr("val").as_deref(), Some("0" | "false")));
        if is_bold == bold {
            return Ok(font_id);
        }
        font.remove_children("b");
        if bold {
            let b = Element::new(font.child_name("b"));
            font.children.insert(0, super::xml::Node::Element(b));
        }
        let (id, added) = intern(fonts, font)?;
        self.changed |= added;
        Ok(id)
    }

    /// The style that is `base` with the given properties changed.
    pub fn derive(
        &mut self,
        base: u32,
        number_format: Option<&str>,
        bold: Option<bool>,
    ) -> Result<u32, ExcelError> {
        let mut xf = self
            .doc
            .root
            .child("cellXfs")
            .and_then(|list| list.elements().nth(base as usize))
            .ok_or(Corrupt)?
            .clone();
        if let Some(code) = number_format {
            let id = self.number_format(code);
            if xf.number("numFmtId").unwrap_or(0) != id {
                xf.set("numFmtId", id.to_string());
                xf.set("applyNumberFormat", "1");
            }
        }
        if let Some(bold) = bold {
            let current = xf.number("fontId").unwrap_or(0);
            let id = self.font(current, bold)?;
            if id != current {
                xf.set("fontId", id.to_string());
                xf.set("applyFont", "1");
            }
        }
        let list = self.doc.root.child_mut("cellXfs").ok_or(Corrupt)?;
        let (id, added) = intern(list, xf)?;
        self.changed |= added;
        Ok(id)
    }
}
