//! Adding, renaming and deleting sheets.

use std::collections::HashSet;

use super::{
    ExcelError,
    ExcelError::{Corrupt, Refused},
    book::{Package, Sheet, relationships, rels_name},
    formula::{self, Renamed},
    write::Editor,
    xml::{Document, Element, Node, local},
};

const WORKSHEET_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAX_SHEETS: usize = 200;
const CONTENT_TYPES: &str = "[Content_Types].xml";

/// Elements whose text is a formula or a reference.
const FORMULAS: [&str; 7] = [
    "f",
    "formula",
    "formula1",
    "formula2",
    "definedName",
    "calculatedColumnFormula",
    "totalsRowFormula",
];

const SPANNING: &str = "Birkaç sayfayı birden kapsayan bir formül bu sayfayı kullanıyor. \
                        Önce onu Excel'de düzelt.";
const INDIRECT: &str = "Dosyada INDIRECT ile metinden başvuru kuran formül var; sayfa adı \
                        değişince bozulabilir. Bu işlemi Excel'de yap.";

fn check_name(name: &str) -> Result<(), ExcelError> {
    let length = name.encode_utf16().count();
    let bad = |c: char| c.is_control() || "[]:*?/\\".contains(c);
    if name.trim().is_empty()
        || length > 31
        || name.contains(bad)
        || name.starts_with('\'')
        || name.ends_with('\'')
        || name.eq_ignore_ascii_case("history")
    {
        return Err(Refused(
            "Sayfa adı 1-31 karakter olmalı ve [ ] : * ? / \\ içermemeli.",
        ));
    }
    Ok(())
}

/// Applies `edit` to every formula and reference under `element`.
fn for_each_reference(
    element: &mut Element,
    edit: &mut impl FnMut(&str) -> Result<Option<String>, ExcelError>,
) -> Result<bool, ExcelError> {
    let mut changed = false;
    if FORMULAS.contains(&local(&element.name)) {
        let text = element.text();
        if !text.is_empty()
            && let Some(new) = edit(&text)?
        {
            element.set_text(&new);
            changed = true;
        }
    }
    if element.is("hyperlink")
        && let Some(location) = element.attr("location")
        && let Some(new) = edit(&location)?
    {
        element.set("location", new);
        changed = true;
    }
    for child in element.elements_mut() {
        changed |= for_each_reference(child, edit)?;
    }
    Ok(changed)
}

/// The sheet a pivot table reads from.
fn pivot_source(element: &mut Element) -> Option<&mut Element> {
    if element.is("worksheetSource") {
        return Some(element);
    }
    element.elements_mut().find_map(pivot_source)
}

/// Every part that can be reached through relationships, not going into
/// `skip`.
fn reachable(package: &mut Package, from: &str, skip: &str) -> Result<HashSet<String>, ExcelError> {
    let mut seen = HashSet::new();
    let mut waiting = vec![from.to_owned()];
    while let Some(source) = waiting.pop() {
        for rel in relationships(package, &source)? {
            let key = rel.target.to_lowercase();
            if !rel.external && key != skip.to_lowercase() && seen.insert(key) {
                waiting.push(rel.target);
            }
        }
    }
    Ok(seen)
}

fn edit_part(
    package: &mut Package,
    name: &str,
    edit: impl FnOnce(&mut Document),
) -> Result<(), ExcelError> {
    let mut doc = package.xml(name)?;
    edit(&mut doc);
    package.write(name, doc.bytes());
    Ok(())
}

impl Editor {
    fn structure_is_open(&self) -> Result<(), ExcelError> {
        let locked = self
            .book
            .doc
            .root
            .child("workbookProtection")
            .is_some_and(|p| p.flag("lockStructure"));
        if locked {
            return Err(Refused(
                "Çalışma kitabının yapısı korumalı. Excel'de korumayı kaldırıp tekrar dene.",
            ));
        }
        Ok(())
    }

    fn name_is_free(&self, name: &str, except: Option<usize>) -> Result<(), ExcelError> {
        let wanted = name.to_lowercase();
        let taken = self
            .book
            .sheets
            .iter()
            .enumerate()
            .any(|(at, s)| Some(at) != except && s.name.to_lowercase() == wanted);
        if taken {
            return Err(Refused("O adda bir sayfa zaten var."));
        }
        Ok(())
    }

    pub(super) fn add_sheet(&mut self, name: &str) -> Result<(), ExcelError> {
        self.structure_is_open()?;
        check_name(name)?;
        self.name_is_free(name, None)?;
        if self.book.sheets.len() >= MAX_SHEETS {
            return Err(Refused("Daha fazla sayfa eklenemiyor."));
        }
        let folder = match self.book.part.rsplit_once('/') {
            Some((folder, _)) => format!("{folder}/"),
            None => String::new(),
        };
        let number = (1..)
            .find(|n| {
                !self
                    .book
                    .package
                    .has(&format!("{folder}worksheets/sheet{n}.xml"))
            })
            .ok_or(Corrupt)?;
        let part = format!("{folder}worksheets/sheet{number}.xml");
        let rel_id = (1..)
            .map(|n| format!("rId{n}"))
            .find(|id| !self.book.rels.iter().any(|r| r.id == *id))
            .ok_or(Corrupt)?;

        let empty = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <worksheet xmlns=\"{MAIN}\"><sheetData/></worksheet>"
        );
        self.book.package.write(&part, empty.into_bytes());
        edit_part(&mut self.book.package, &rels_name(&self.book.part), |doc| {
            let mut rel = Element::new(doc.root.child_name("Relationship"));
            rel.set("Id", &rel_id);
            rel.set("Type", format!("{RELATIONSHIPS}/worksheet"));
            rel.set("Target", format!("/{part}"));
            doc.root.push(rel);
        })?;
        edit_part(&mut self.book.package, CONTENT_TYPES, |doc| {
            let mut entry = Element::new(doc.root.child_name("Override"));
            entry.set("PartName", format!("/{part}"));
            entry.set("ContentType", WORKSHEET_TYPE);
            doc.root.push(entry);
        })?;
        self.book.rels = relationships(&mut self.book.package, &self.book.part)?;

        let sheets = self.book.doc.root.child_mut("sheets").ok_or(Corrupt)?;
        let id = sheets
            .elements()
            .filter_map(|s| s.number("sheetId"))
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let id_key = sheets
            .elements()
            .flat_map(|s| &s.attrs)
            .map(|(key, _)| key.clone())
            .find(|key| key.ends_with(":id"));
        let mut sheet = Element::new(sheets.child_name("sheet"));
        sheet.set("name", name);
        sheet.set("sheetId", id.to_string());
        match id_key {
            Some(key) => sheet.set(&key, &rel_id),
            None => {
                sheet.set("xmlns:r", RELATIONSHIPS);
                sheet.set("r:id", &rel_id);
            }
        }
        sheets.push(sheet);
        self.book.sheets.push(Sheet {
            name: name.to_owned(),
            rel_id,
            part,
            is_worksheet: true,
            hidden: false,
        });
        self.recalculate = true;
        self.notes.push("Yeni sayfa eklendi.".to_owned());
        Ok(())
    }

    /// The XML parts that may hold references, apart from the workbook itself.
    fn referencing_parts(&mut self) -> Vec<String> {
        let workbook = self.book.part.to_lowercase();
        self.book
            .package
            .names()
            .into_iter()
            .filter(|name| {
                let lower = name.to_lowercase();
                lower.ends_with(".xml") && lower.starts_with("xl/") && lower != workbook
            })
            .collect()
    }

    pub(super) fn rename_sheet(&mut self, sheet: &str, name: &str) -> Result<(), ExcelError> {
        self.structure_is_open()?;
        let index = self.book.sheet_index(sheet)?;
        check_name(name)?;
        self.name_is_free(name, Some(index))?;
        let old = self.book.sheets[index].name.clone();
        if old == name {
            return Ok(());
        }
        self.flush();
        let mut edit = |text: &str| {
            if formula::builds_references(text) {
                return Err(Refused(INDIRECT));
            }
            match formula::rename(text, &old, name) {
                Renamed::Unchanged => Ok(None),
                Renamed::Changed(new) => Ok(Some(new)),
                Renamed::Spanning => Err(Refused(SPANNING)),
            }
        };
        for part in self.referencing_parts() {
            let mut doc = self.book.package.xml(&part)?;
            let mut changed = for_each_reference(&mut doc.root, &mut edit)?;
            if let Some(source) = pivot_source(&mut doc.root)
                && source.attr("sheet").is_some_and(|s| s == old)
            {
                source.set("sheet", name);
                changed = true;
            }
            if changed {
                self.book.package.write(&part, doc.bytes());
            }
        }
        for_each_reference(&mut self.book.doc.root, &mut edit)?;
        let sheets = self.book.doc.root.child_mut("sheets").ok_or(Corrupt)?;
        sheets
            .elements_mut()
            .nth(index)
            .ok_or(Corrupt)?
            .set("name", name);
        self.book.sheets[index].name = name.to_owned();
        self.recalculate = true;
        self.notes
            .push("Sayfa adı değişti; ona başvuran formüller güncellendi.".to_owned());
        Ok(())
    }

    pub(super) fn delete_sheet(&mut self, sheet: &str) -> Result<(), ExcelError> {
        self.structure_is_open()?;
        let index = self.book.sheet_index(sheet)?;
        let others_visible = self
            .book
            .sheets
            .iter()
            .enumerate()
            .any(|(at, s)| at != index && !s.hidden);
        if !others_visible {
            return Err(Refused("Son görünür sayfa silinemez."));
        }
        self.flush();
        let Sheet {
            name, part, rel_id, ..
        } = self.book.sheets[index].clone();

        // What goes away with the sheet: the part and whatever only it uses.
        let kept = reachable(&mut self.book.package, "", &part)?;
        let mut gone = reachable(&mut self.book.package, &part, "")?;
        gone.insert(part.to_lowercase());
        gone.retain(|p| !kept.contains(p));

        let mut edit = |text: &str| {
            if formula::builds_references(text) {
                return Err(Refused(INDIRECT));
            }
            match formula::rename(text, &name, &name) {
                Renamed::Unchanged => Ok(None),
                _ => Err(Refused(
                    "Başka sayfalardaki formül, grafik veya adlar bu sayfayı kullanıyor. \
                     Önce onları kaldır.",
                )),
            }
        };
        for other in self.referencing_parts() {
            if gone.contains(&other.to_lowercase()) {
                continue;
            }
            let mut doc = self.book.package.xml(&other)?;
            for_each_reference(&mut doc.root, &mut edit)?;
            if pivot_source(&mut doc.root)
                .is_some_and(|s| s.attr("sheet").is_some_and(|s| s == name))
            {
                return Err(Refused(
                    "Bir özet tablo bu sayfadan veri alıyor. Önce onu kaldır.",
                ));
            }
        }

        let root = &mut self.book.doc.root;
        if let Some(names) = root.child_mut("definedNames") {
            let local_id = |e: &Element| e.number("localSheetId").map(|id| id as usize);
            names
                .children
                .retain(|n| !matches!(n, Node::Element(e) if local_id(e) == Some(index)));
            for defined in names.elements_mut() {
                if let Some(id) = local_id(defined)
                    && id > index
                {
                    defined.set("localSheetId", (id - 1).to_string());
                }
            }
            for_each_reference(names, &mut edit)?;
        }
        if root
            .child("definedNames")
            .is_some_and(|n| n.elements().next().is_none())
        {
            root.remove_children("definedNames");
        }
        let sheets = root.child_mut("sheets").ok_or(Corrupt)?;
        let mut position = 0;
        sheets.children.retain(|node| {
            let keep = !matches!(node, Node::Element(_)) || position != index;
            position += usize::from(matches!(node, Node::Element(_)));
            keep
        });
        self.book.sheets.remove(index);
        let shown = self.book.sheets.iter().position(|s| !s.hidden).unwrap_or(0);
        if let Some(views) = self.book.doc.root.child_mut("bookViews") {
            for view in views.elements_mut() {
                view.set("activeTab", shown.to_string());
                view.unset("firstSheet");
            }
        }

        edit_part(&mut self.book.package, &rels_name(&self.book.part), |doc| {
            doc.root.children.retain(
                |n| !matches!(n, Node::Element(e) if e.attr("Id").is_some_and(|id| id == rel_id)),
            );
        })?;
        edit_part(&mut self.book.package, CONTENT_TYPES, |doc| {
            doc.root.children.retain(|n| {
                !matches!(n, Node::Element(e) if e.attr("PartName").is_some_and(|p| {
                    gone.contains(&p.trim_start_matches('/').to_lowercase())
                }))
            });
        })?;
        for name in self.book.package.names() {
            let lower = name.to_lowercase();
            if gone.contains(&lower) {
                self.book.package.remove(&rels_name(&name));
                self.book.package.remove(&name);
            }
        }
        self.book.rels = relationships(&mut self.book.package, &self.book.part)?;
        self.recalculate = true;
        self.notes
            .push("Sayfa, üzerindeki grafik, resim ve açıklamalarla birlikte silindi.".to_owned());
        Ok(())
    }
}
