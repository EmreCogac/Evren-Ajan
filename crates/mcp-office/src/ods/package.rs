//! The ZIP container: reading parts and writing the package back.

use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Read, Write},
};

use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use super::{
    OdsError::{self, Corrupt, TooBig},
    xml::{Document, Element},
};

const MIMETYPE: &str = "mimetype";
const CONTENT: &str = "content.xml";

pub(super) struct Package {
    archive: ZipArchive<Cursor<Vec<u8>>>,
    /// Parts to write in place of the original ones.
    replaced: HashMap<String, Vec<u8>>,
    removed: HashSet<String>,
}

impl Package {
    pub fn open(bytes: Vec<u8>) -> Result<Self, OdsError> {
        Ok(Self {
            archive: ZipArchive::new(Cursor::new(bytes)).map_err(|_| Corrupt)?,
            replaced: HashMap::new(),
            removed: HashSet::new(),
        })
    }

    pub fn names(&self) -> Vec<String> {
        self.archive
            .file_names()
            .filter_map(Result::ok)
            .map(std::borrow::Cow::into_owned)
            .filter(|n| !self.removed.contains(n))
            .collect()
    }

    pub fn xml(&mut self, name: &str) -> Result<Document, OdsError> {
        if let Some(data) = self.replaced.get(name) {
            return Document::parse(data);
        }
        let mut part = self.archive.by_name(name).map_err(|_| Corrupt)?;
        let mut data = Vec::new();
        part.read_to_end(&mut data).map_err(|_| Corrupt)?;
        Document::parse(&data)
    }

    /// The main part, with the prefixes this code relies on checked.
    pub fn content(&mut self) -> Result<Document, OdsError> {
        let doc = self.xml(CONTENT)?;
        let urn = "urn:oasis:names:tc:opendocument:xmlns:";
        let declared = ["office", "table", "text"].iter().all(|prefix| {
            doc.root.attr(&format!("xmlns:{prefix}")) == Some(format!("{urn}{prefix}:1.0"))
        });
        if !declared || spreadsheet(&doc.root).is_none() {
            return Err(Corrupt);
        }
        Ok(doc)
    }

    pub fn replace(&mut self, name: &str, doc: &Document) {
        self.replaced.insert(name.to_owned(), doc.bytes());
    }

    pub fn remove(&mut self, name: &str) {
        self.removed.insert(name.to_owned());
    }

    pub fn replace_content(&mut self, doc: &Document) {
        self.replace(CONTENT, doc);
    }

    /// The new package: `mimetype` first and stored, untouched parts copied
    /// without recompression, in their original order.
    pub fn save(mut self) -> Result<Vec<u8>, OdsError> {
        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        let mut mimetype = Vec::new();
        self.archive
            .by_name(MIMETYPE)
            .map_err(|_| Corrupt)?
            .read_to_end(&mut mimetype)
            .map_err(|_| Corrupt)?;
        out.start_file(MIMETYPE, stored).map_err(|_| TooBig)?;
        out.write_all(&mimetype).map_err(|_| TooBig)?;

        for index in 0..self.archive.len() {
            let part = self.archive.by_index_raw(index).map_err(|_| Corrupt)?;
            let name = part.name().map_err(|_| Corrupt)?.into_owned();
            if name == MIMETYPE || self.removed.contains(&name) {
                continue;
            }
            match self.replaced.get(&name) {
                Some(data) => {
                    drop(part);
                    out.start_file(name, deflated).map_err(|_| TooBig)?;
                    out.write_all(data).map_err(|_| TooBig)?;
                }
                None => out.raw_copy_file(part).map_err(|_| TooBig)?,
            }
        }
        Ok(out.finish().map_err(|_| TooBig)?.into_inner())
    }
}

/// The element holding the sheets.
pub(super) fn spreadsheet(root: &Element) -> Option<&Element> {
    root.child("office:body")?.child("office:spreadsheet")
}

pub(super) fn spreadsheet_mut(root: &mut Element) -> Result<&mut Element, OdsError> {
    root.child_mut("office:body")
        .and_then(|body| body.child_mut("office:spreadsheet"))
        .ok_or(Corrupt)
}
