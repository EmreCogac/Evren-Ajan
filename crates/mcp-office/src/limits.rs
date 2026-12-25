//! Gate for untrusted office files, run on bytes before any parser sees them.
//!
//! [`inspect`] identifies the container from its content, never from the file
//! name, and refuses archives that are too large, inflate too far, are
//! ambiguous between ZIP readers, are encrypted, or carry XML with a DTD or
//! very deep nesting. Sizes are measured by inflating, not read from headers.
//!
//! # Macros and external links
//!
//! Files with macros are accepted and reported in [`FileInfo::has_macros`].
//! Nothing here or in the parsers can execute them. A tool that writes must
//! not modify such a file in place, because a writer may keep the macros in
//! the new file or silently drop them.
//!
//! [`FileInfo::has_external_links`] reports references that leave the file.
//! They are never followed.
//!
//! # What this does not cover
//!
//! - PDF structure is not parsed. Only the size, the encryption marker and the
//!   unpacked size of streams that start with zlib data are checked. Streams
//!   behind another filter first (ASCII85, hex, LZW), and deeply nested
//!   objects, are not.
//! - Archives embedded inside an archive are not opened.
//! - Sheet dimensions are not checked: a tiny sheet may name a cell so far
//!   away that a reader building a dense grid allocates gigabytes.
//!
//! [`run_bounded`] is the second line of defence for the parser itself.

use std::{
    collections::HashSet,
    io::{BufReader, Read},
    sync::{
        Once,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use flate2::{Crc, bufread::DeflateDecoder, bufread::ZlibDecoder};
use thiserror::Error;

const MIB: u64 = 1024 * 1024;
/// Below this size a high compression ratio is harmless and common.
const RATIO_FLOOR: u64 = MIB;
const MAX_PDF_STREAMS: usize = 100_000;

const PARSER_THREAD: &str = "evren-parser";
const PARSER_STACK: usize = 16 * 1024 * 1024;
const MAX_PARSERS: usize = 4;
/// Work that reads no document has its own slots, so it never waits for them.
const MAX_LIGHT: usize = 4;

/// The container format found in the content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Xlsx,
    Ods,
    Docx,
    Pdf,
}

/// What an accepted file is and what the user should be told about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileInfo {
    pub kind: Kind,
    pub has_macros: bool,
    pub has_external_links: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_file_bytes: u64,
    pub max_entries: usize,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
    /// Unpacked to packed size of one part, applied above 1 MiB.
    pub max_ratio: u64,
    pub max_xml_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_file_bytes: 50 * MIB,
            max_entries: 2000,
            max_entry_bytes: 64 * MIB,
            max_total_bytes: 200 * MIB,
            max_ratio: 200,
            max_xml_depth: 128,
        }
    }
}

/// Why a file was refused. Messages never repeat anything from the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LimitError {
    #[error("Dosya çok büyük olduğu için açılmadı.")]
    FileTooLarge,
    #[error("Dosya türü desteklenmiyor. Excel (.xlsx), .ods, Word (.docx) veya PDF olmalı.")]
    Unsupported,
    #[error(
        "Eski biçimli (.xls, .doc) dosyalar açılamıyor. Dosyayı .xlsx veya .docx olarak \
         kaydet; şifresi varsa kaydederken kaldır."
    )]
    LegacyFormat,
    #[error("Dosya şifreli. Şifreyi kaldırıp kaydettikten sonra tekrar dene.")]
    Encrypted,
    #[error("Dosya bozuk veya yarım görünüyor, bu yüzden açılmadı.")]
    Corrupt,
    #[error("Dosyanın içinde çok fazla parça var, bu yüzden açılmadı.")]
    TooManyEntries,
    #[error("Dosya açıldığında aşırı yer kapladığı için güvenlik nedeniyle açılmadı.")]
    Expansion,
    #[error("Dosyanın iç yapısında güvenli olmayan adlar var, bu yüzden açılmadı.")]
    UnsafeName,
    #[error("Dosyada güvenli olmayan XML tanımları var, bu yüzden açılmadı.")]
    Doctype,
    #[error("Dosyanın iç yapısı aşırı derin olduğu için açılmadı.")]
    TooDeep,
}

use LimitError::{Corrupt, Doctype, Encrypted, Expansion, TooDeep, Unsupported};

/// Checks `bytes` against the default [`Limits`].
pub fn inspect(bytes: &[u8]) -> Result<FileInfo, LimitError> {
    inspect_with(bytes, &Limits::default())
}

pub fn inspect_with(bytes: &[u8], limits: &Limits) -> Result<FileInfo, LimitError> {
    if bytes.len() as u64 > limits.max_file_bytes {
        return Err(LimitError::FileTooLarge);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        inspect_zip(bytes, limits)
    } else if bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
        // Password-protected OOXML is an OLE file holding this UTF-16 stream name.
        let marker: Vec<u8> = "EncryptedPackage".bytes().flat_map(|b| [b, 0]).collect();
        Err(if find(bytes, &marker).is_some() {
            Encrypted
        } else {
            LimitError::LegacyFormat
        })
    } else if find(&bytes[..bytes.len().min(1024)], b"%PDF-").is_some() {
        inspect_pdf(bytes, limits)
    } else {
        Err(Unsupported)
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

// ---- ZIP ----

struct Entry<'a> {
    name: &'a str,
    method: u16,
    crc: u32,
    size: u64,
    data: &'a [u8],
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, LimitError> {
    let b = bytes.get(at..at + 2).ok_or(Corrupt)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, LimitError> {
    let b = bytes.get(at..at + 4).ok_or(Corrupt)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Reads the central directory, accepting only the plain layout that office
/// suites write, so that every ZIP reader sees the same entries.
fn entries<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Vec<Entry<'a>>, LimitError> {
    // No archive comment: the end record must be the last 22 bytes.
    let end = bytes.len().checked_sub(22).ok_or(Corrupt)?;
    if u32_at(bytes, end)? != 0x0605_4b50 || u16_at(bytes, end + 20)? != 0 {
        return Err(Corrupt);
    }
    let zip64 = end >= 20 && u32_at(bytes, end - 20)? == 0x0706_4b50;
    let count = u16_at(bytes, end + 10)?;
    if zip64 || u16_at(bytes, end + 4)? != 0 || u16_at(bytes, end + 8)? != count {
        return Err(Corrupt);
    }
    if usize::from(count) > limits.max_entries {
        return Err(LimitError::TooManyEntries);
    }
    let dir_size = u32_at(bytes, end + 12)? as usize;
    let dir_start = u32_at(bytes, end + 16)? as usize;
    if dir_start.checked_add(dir_size) != Some(end) {
        return Err(Corrupt);
    }

    let mut at = dir_start;
    let mut names = HashSet::new();
    let mut spans = Vec::new();
    let mut found = Vec::new();
    for _ in 0..count {
        if u32_at(bytes, at)? != 0x0201_4b50 {
            return Err(Corrupt);
        }
        let flags = u16_at(bytes, at + 8)?;
        if flags & (1 | 1 << 6 | 1 << 13) != 0 {
            return Err(Encrypted);
        }
        let method = u16_at(bytes, at + 10)?;
        let crc = u32_at(bytes, at + 16)?;
        let packed = u32_at(bytes, at + 20)?;
        let size = u32_at(bytes, at + 24)?;
        let name_len = usize::from(u16_at(bytes, at + 28)?);
        let extra_len = usize::from(u16_at(bytes, at + 30)?);
        let comment_len = usize::from(u16_at(bytes, at + 32)?);
        let local = u32_at(bytes, at + 42)? as usize;
        if packed == u32::MAX || size == u32::MAX || !matches!(method, 0 | 8) {
            return Err(Corrupt);
        }
        let name_bytes = bytes.get(at + 46..at + 46 + name_len).ok_or(Corrupt)?;
        let extra = at + 46 + name_len;
        check_extra(bytes.get(extra..extra + extra_len).ok_or(Corrupt)?)?;
        at = extra + extra_len + comment_len;

        let name = std::str::from_utf8(name_bytes).map_err(|_| LimitError::UnsafeName)?;
        check_name(name)?;
        // Part names are case-insensitive in OOXML.
        if !names.insert(name.to_lowercase()) {
            return Err(LimitError::UnsafeName);
        }

        if u32_at(bytes, local)? != 0x0403_4b50 || u16_at(bytes, local + 8)? != method {
            return Err(Corrupt);
        }
        let local_name_len = usize::from(u16_at(bytes, local + 26)?);
        let local_extra_len = usize::from(u16_at(bytes, local + 28)?);
        if bytes.get(local + 30..local + 30 + local_name_len) != Some(name_bytes) {
            return Err(LimitError::UnsafeName);
        }
        let local_extra = local + 30 + local_name_len;
        let start = local_extra + local_extra_len;
        check_extra(bytes.get(local_extra..start).ok_or(Corrupt)?)?;
        let stop = start.checked_add(packed as usize).ok_or(Corrupt)?;
        if stop > dir_start {
            return Err(Corrupt);
        }
        spans.push((local, stop));
        found.push(Entry {
            name,
            method,
            crc,
            size: u64::from(size),
            data: &bytes[start..stop],
        });
    }
    if at != end {
        return Err(Corrupt);
    }
    // Overlapping entries let a few bytes unpack many times over.
    spans.sort_unstable();
    if spans.windows(2).any(|w| w[1].0 < w[0].1) {
        return Err(Expansion);
    }
    Ok(found)
}

/// The Unicode path field replaces the entry name in some readers.
fn check_extra(mut extra: &[u8]) -> Result<(), LimitError> {
    while extra.len() >= 4 {
        if u16_at(extra, 0)? == 0x7075 {
            return Err(LimitError::UnsafeName);
        }
        let len = usize::from(u16_at(extra, 2)?);
        extra = extra.get(4 + len..).ok_or(Corrupt)?;
    }
    Ok(())
}

fn check_name(name: &str) -> Result<(), LimitError> {
    let path = name.strip_suffix('/').unwrap_or(name);
    let bad_char = |c: char| c.is_control() || c == '\\' || c == ':';
    if path.contains(bad_char) || path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return Err(LimitError::UnsafeName);
    }
    Ok(())
}

/// Inflates one entry, stopping as soon as it passes what it may produce.
fn unpack(entry: &Entry, limits: &Limits, total: &mut u64) -> Result<Vec<u8>, LimitError> {
    if entry.size > limits.max_entry_bytes {
        return Err(Expansion);
    }
    let by_ratio = (entry.data.len() as u64)
        .saturating_mul(limits.max_ratio)
        .max(RATIO_FLOOR);
    if entry.size > by_ratio {
        return Err(Expansion);
    }
    let out = if entry.method == 0 {
        entry.data.to_vec()
    } else {
        let mut decoder = DeflateDecoder::new(entry.data);
        let mut out = Vec::new();
        (&mut decoder)
            .take(entry.size + 1)
            .read_to_end(&mut out)
            .map_err(|_| Corrupt)?;
        if out.len() as u64 > entry.size {
            return Err(Expansion);
        }
        if decoder.total_in() != entry.data.len() as u64 {
            return Err(Corrupt);
        }
        out
    };
    let mut crc = Crc::new();
    crc.update(&out);
    if out.len() as u64 != entry.size || crc.sum() != entry.crc {
        return Err(Corrupt);
    }
    *total += entry.size;
    if *total > limits.max_total_bytes {
        return Err(Expansion);
    }
    Ok(out)
}

fn inspect_zip(bytes: &[u8], limits: &Limits) -> Result<FileInfo, LimitError> {
    let entries = entries(bytes, limits)?;
    let named = |name: &str| entries.iter().find(|e| e.name == name);

    // Encrypted OpenDocument parts are noise, so this has to be settled first.
    if named("encrypted-package").is_some() {
        return Err(Encrypted);
    }
    if let Some(manifest) = named("META-INF/manifest.xml") {
        let mut encrypted = false;
        let text = xml_text(unpack(manifest, limits, &mut 0)?)?;
        scan_xml(&text, limits.max_xml_depth, |tag, _| {
            encrypted |= local_name(tag) == b"encryption-data";
        })?;
        if encrypted {
            return Err(Encrypted);
        }
    }

    let mut total = 0;
    let mut kind = None;
    let mut has_macros = false;
    let mut has_external_links = false;
    let ods = named("mimetype").is_some();
    for entry in &entries {
        let lower = entry.name.to_ascii_lowercase();
        has_macros |= lower.ends_with("vbaproject.bin")
            || lower.starts_with("xl/macrosheets/")
            || (ods && (lower.starts_with("basic/") || lower.starts_with("scripts/")));
        has_external_links |= lower.starts_with("xl/externallinks/");

        let data = unpack(entry, limits, &mut total)?;
        if entry.name == "mimetype" {
            if data.starts_with(b"application/vnd.oasis.opendocument.spreadsheet") {
                kind = Some(Kind::Ods);
            } else {
                return Err(Unsupported);
            }
        }
        let by_name = [".xml", ".rels", ".vml", ".rdf"]
            .iter()
            .any(|ext| lower.ends_with(ext));
        // Relationships may point a parser at a part with any name.
        if !by_name && !looks_like_xml(&data) {
            continue;
        }
        let text = xml_text(data)?;
        let rels = lower.ends_with(".rels");
        scan_xml(&text, limits.max_xml_depth, |_, attributes| {
            for (name, value) in Attributes(attributes) {
                has_external_links |=
                    (rels && name == b"TargetMode" && unescape(value) == "External")
                        || (ods && local_name(name) == b"href" && leaves_package(&unescape(value)));
            }
        })?;
        if entry.name == "[Content_Types].xml" {
            let has = |needle: &str| find(&text, needle.as_bytes()).is_some();
            let sheet = has("spreadsheetml.sheet.main")
                || has("spreadsheetml.template.main")
                || has("ms-excel.sheet.macroEnabled.main")
                || has("ms-excel.template.macroEnabled.main");
            let word = has("wordprocessingml.document.main")
                || has("wordprocessingml.template.main")
                || has("ms-word.document.macroEnabled.main")
                || has("ms-word.template.macroEnabledTemplate.main");
            has_macros |= has("macroEnabled") || has("vbaProject");
            if !ods {
                kind = match (sheet, word) {
                    (true, false) => Some(Kind::Xlsx),
                    (false, true) => Some(Kind::Docx),
                    _ => None,
                };
            }
        }
    }
    Ok(FileInfo {
        kind: kind.ok_or(Unsupported)?,
        has_macros,
        has_external_links,
    })
}

fn leaves_package(href: &str) -> bool {
    let first = href.split('/').next().unwrap_or("");
    !href.starts_with('#')
        && (first.contains(':') || first == ".." || href.starts_with('/') || href.starts_with('\\'))
}

// ---- XML ----

fn looks_like_xml(data: &[u8]) -> bool {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    data.starts_with(b"\xFF\xFE")
        || data.starts_with(b"\xFE\xFF")
        || data.starts_with(b"<\0")
        || data.starts_with(b"\0<")
        || data.trim_ascii_start().starts_with(b"<")
}

/// Turns a part into UTF-8 and refuses encodings that could hide markup from
/// the scanner.
fn xml_text(data: Vec<u8>) -> Result<Vec<u8>, LimitError> {
    let utf16 = match data.get(..2) {
        Some([0xFF, 0xFE]) => Some((2, u16::from_le_bytes as fn([u8; 2]) -> u16)),
        Some([0xFE, 0xFF]) => Some((2, u16::from_be_bytes as fn([u8; 2]) -> u16)),
        Some([b'<', 0]) => Some((0, u16::from_le_bytes as fn([u8; 2]) -> u16)),
        Some([0, b'<']) => Some((0, u16::from_be_bytes as fn([u8; 2]) -> u16)),
        _ => None,
    };
    let text = match utf16 {
        Some((skip, read)) => {
            let body = &data[skip..];
            let (pairs, rest) = body.as_chunks::<2>();
            if !rest.is_empty() {
                return Err(Corrupt);
            }
            let units = pairs.iter().map(|&pair| read(pair));
            char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .map_err(|_| Corrupt)?
                .into_bytes()
        }
        None => data,
    };
    if text.contains(&0) {
        return Err(Corrupt);
    }
    let body = text.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&text);
    if body.starts_with(b"<?xml") {
        let end = find(body, b"?>").ok_or(Corrupt)?;
        for (name, value) in Attributes(&body[5..end]) {
            let value = value.to_ascii_lowercase();
            let known = [
                &b"utf-"[..],
                b"us-ascii",
                b"ascii",
                b"iso-8859-",
                b"windows-125",
            ];
            let safe = value != b"utf-7" && known.iter().any(|k| value.starts_with(k));
            if name == b"encoding" && !safe {
                return Err(Unsupported);
            }
        }
    }
    Ok(text)
}

/// Walks the markup without building a tree. `on_tag` gets each start tag's
/// name and the raw text holding its attributes.
fn scan_xml(
    text: &[u8],
    max_depth: usize,
    mut on_tag: impl FnMut(&[u8], &[u8]),
) -> Result<(), LimitError> {
    let mut depth = 0usize;
    let mut rest = text;
    while let Some(start) = rest.iter().position(|&b| b == b'<') {
        rest = &rest[start..];
        let skip_past = |open: usize, close: &[u8]| {
            find(&rest[open..], close)
                .map(|at| open + at + close.len())
                .ok_or(Corrupt)
        };
        let used = if rest.starts_with(b"<!--") {
            skip_past(4, b"-->")?
        } else if rest.starts_with(b"<![CDATA[") {
            skip_past(9, b"]]>")?
        } else if rest.starts_with(b"<!") {
            // DOCTYPE and every declaration inside it, entities included.
            return Err(Doctype);
        } else if rest.starts_with(b"<?") {
            skip_past(2, b"?>")?
        } else if rest.starts_with(b"</") {
            depth = depth.checked_sub(1).ok_or(Corrupt)?;
            skip_past(2, b">")?
        } else {
            let mut quote = None;
            let end = rest
                .iter()
                .position(|&b| match quote {
                    Some(q) => {
                        if b == q {
                            quote = None;
                        }
                        false
                    }
                    None => {
                        if b == b'"' || b == b'\'' {
                            quote = Some(b);
                        }
                        b == b'>'
                    }
                })
                .ok_or(Corrupt)?;
            let tag = &rest[1..end];
            let (tag, empty) = match tag.strip_suffix(b"/") {
                Some(tag) => (tag, true),
                None => (tag, false),
            };
            let split = tag
                .iter()
                .position(u8::is_ascii_whitespace)
                .unwrap_or(tag.len());
            if depth >= max_depth {
                return Err(TooDeep);
            }
            if !empty {
                depth += 1;
            }
            on_tag(&tag[..split], &tag[split..]);
            end + 1
        };
        rest = &rest[used..];
    }
    if depth != 0 {
        return Err(Corrupt);
    }
    Ok(())
}

struct Attributes<'a>(&'a [u8]);

impl<'a> Iterator for Attributes<'a> {
    type Item = (&'a [u8], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let equals = self.0.iter().position(|&b| b == b'=')?;
        let name = self.0[..equals].trim_ascii();
        let value = self.0[equals + 1..].trim_ascii_start();
        let (&quote, value) = value.split_first()?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let end = value.iter().position(|&b| b == quote)?;
        self.0 = &value[end + 1..];
        Some((name, &value[..end]))
    }
}

fn local_name(name: &[u8]) -> &[u8] {
    name.rsplit(|&b| b == b':').next().unwrap_or(name)
}

/// Resolves the references that could disguise a short attribute value.
fn unescape(value: &[u8]) -> String {
    let text = String::from_utf8_lossy(value);
    let mut parts = text.split('&');
    let mut out = parts.next().unwrap_or("").to_owned();
    for part in parts {
        let decoded = part.split_once(';').and_then(|(reference, tail)| {
            let c = match reference.strip_prefix('#') {
                Some(number) => match number.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => number.parse().ok(),
                }
                .and_then(char::from_u32),
                None => match reference {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => None,
                },
            };
            c.map(|c| (c, tail))
        });
        match decoded {
            Some((c, tail)) => {
                out.push(c);
                out.push_str(tail);
            }
            None => {
                out.push('&');
                out.push_str(part);
            }
        }
    }
    out
}

// ---- PDF ----

fn inspect_pdf(bytes: &[u8], limits: &Limits) -> Result<FileInfo, LimitError> {
    if find(&bytes[bytes.len().saturating_sub(4096)..], b"%%EOF").is_none() {
        return Err(Corrupt);
    }
    let mut has_macros = false;
    let mut has_external_links = false;
    for (at, _) in bytes.iter().enumerate().filter(|&(_, &b)| b == b'/') {
        match pdf_name(&bytes[at + 1..]).as_slice() {
            b"Encrypt" => return Err(Encrypted),
            b"JavaScript" | b"JS" => has_macros = true,
            b"URI" | b"GoToR" | b"Launch" => has_external_links = true,
            _ => {}
        }
    }
    check_pdf_streams(bytes, limits)?;
    Ok(FileInfo {
        kind: Kind::Pdf,
        has_macros,
        has_external_links,
    })
}

/// A name object with its `#xx` escapes resolved, cut off after 16 bytes.
fn pdf_name(mut rest: &[u8]) -> Vec<u8> {
    let mut name = Vec::new();
    while let Some((&first, tail)) = rest.split_first() {
        if first.is_ascii_whitespace() || b"\0()<>[]{}/%".contains(&first) || name.len() > 16 {
            break;
        }
        let escaped = (first == b'#')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                name.push(byte);
                rest = &tail[2..];
            }
            None => {
                name.push(first);
                rest = tail;
            }
        }
    }
    name
}

/// Inflates whatever follows each `stream` keyword, keeping nothing, to bound
/// what a reader would have to hold.
fn check_pdf_streams(bytes: &[u8], limits: &Limits) -> Result<(), LimitError> {
    let mut total = 0;
    let mut work = 0;
    let mut streams = 0;
    let mut at = 0;
    while let Some(found) = find(&bytes[at..], b"stream") {
        at += found + b"stream".len();
        let data = &bytes[at..];
        let Some(data) = data
            .strip_prefix(b"\r\n")
            .or_else(|| data.strip_prefix(b"\n"))
        else {
            continue;
        };
        streams += 1;
        if streams > MAX_PDF_STREAMS {
            return Err(LimitError::TooManyEntries);
        }
        // A second layer of Flate is the cheap way to square the ratio.
        let outer = ZlibDecoder::new(data).take(limits.max_entry_bytes);
        let mut inner = ZlibDecoder::new(BufReader::new(outer));
        let twice = drain(&mut inner, limits.max_entry_bytes);
        let mut decoder = ZlibDecoder::new(data);
        let once = drain(&mut decoder, limits.max_entry_bytes);
        let size = once.max(twice);
        let by_ratio = decoder
            .total_in()
            .saturating_mul(limits.max_ratio)
            .max(RATIO_FLOOR);
        total += size;
        // Bounds the work when `stream` keywords point into one another.
        work += decoder.total_in();
        if size > limits.max_entry_bytes
            || once > by_ratio
            || total > limits.max_total_bytes
            || work > 2 * bytes.len() as u64
        {
            return Err(Expansion);
        }
    }
    Ok(())
}

/// Counts output up to one byte past `max`. A decoding error ends the count,
/// since a reader could not get further either.
fn drain(reader: &mut impl Read, max: u64) -> u64 {
    let mut buffer = [0; 16 * 1024];
    let mut size = 0;
    while size <= max {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => size += read as u64,
        }
    }
    size
}

// ---- Running parsers ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum RunError {
    #[error("Dosya okunurken bir sorun oluştu. Dosya bozuk olabilir.")]
    Failed,
    #[error("Dosyayı okumak çok uzun sürdüğü için vazgeçildi.")]
    TimedOut,
    #[error("Önceki dosyalar hâlâ işleniyor. Biraz bekle veya uygulamayı yeniden başlat.")]
    Busy,
}

/// Runs a parser on its own thread so that a panic or a hang is reported as an
/// error. It blocks, so async callers wrap it in `spawn_blocking`.
///
/// What it cannot do: stop the parser after `timeout` (the thread keeps its
/// CPU and memory until it returns or the process exits, and only
/// [`Busy`](RunError::Busy) limits how many pile up), limit memory, or survive
/// an abort such as stack overflow or a failed allocation. Panic messages from
/// these threads are not printed, as they may quote the file.
pub fn run_bounded<T: Send + 'static>(
    timeout: Duration,
    parse: impl FnOnce() -> T + Send + 'static,
) -> Result<T, RunError> {
    static RUNNING: AtomicUsize = AtomicUsize::new(0);
    run_in(&RUNNING, MAX_PARSERS, timeout, parse)
}

/// [`run_bounded`] for work that reads no document: the server's handshake and
/// its approval summaries. It has its own slots, so such work never waits for
/// document parsers, and a hung call of this kind cannot take their slots.
pub fn run_light<T: Send + 'static>(
    timeout: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, RunError> {
    static RUNNING: AtomicUsize = AtomicUsize::new(0);
    run_in(&RUNNING, MAX_LIGHT, timeout, work)
}

struct Slot(&'static AtomicUsize);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn run_in<T: Send + 'static>(
    running: &'static AtomicUsize,
    max: usize,
    timeout: Duration,
    parse: impl FnOnce() -> T + Send + 'static,
) -> Result<T, RunError> {
    static QUIET: Once = Once::new();
    QUIET.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if thread::current().name() != Some(PARSER_THREAD) {
                previous(info);
            }
        }));
    });

    if running.fetch_add(1, Ordering::SeqCst) >= max {
        running.fetch_sub(1, Ordering::SeqCst);
        return Err(RunError::Busy);
    }
    let slot = Slot(running);
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        .name(PARSER_THREAD.to_owned())
        .stack_size(PARSER_STACK)
        .spawn(move || {
            let result = {
                let _slot = slot;
                parse()
            };
            // The receiver is gone after a timeout.
            let _ = sender.send(result);
        })
        .map_err(|_| RunError::Failed)?;
    receiver.recv_timeout(timeout).map_err(|error| match error {
        mpsc::RecvTimeoutError::Timeout => RunError::TimedOut,
        mpsc::RecvTimeoutError::Disconnected => RunError::Failed,
    })
}

#[cfg(test)]
mod tests {
    use std::{io::Write, time::Instant};

    use flate2::{
        Compression,
        write::{DeflateEncoder, ZlibEncoder},
    };

    use super::*;
    use LimitError::{FileTooLarge, LegacyFormat, TooManyEntries, UnsafeName};

    #[derive(Clone)]
    struct Part {
        name: String,
        packed: Vec<u8>,
        method: u16,
        crc: u32,
        size: u32,
        flags: u16,
        extra: Vec<u8>,
    }

    fn deflate(data: &[u8]) -> Vec<u8> {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn zlib(data: &[u8]) -> Vec<u8> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn part(name: &str, data: impl AsRef<[u8]>) -> Part {
        let data = data.as_ref();
        let mut crc = Crc::new();
        crc.update(data);
        Part {
            name: name.to_owned(),
            packed: deflate(data),
            method: 8,
            crc: crc.sum(),
            size: data.len() as u32,
            flags: 0,
            extra: Vec::new(),
        }
    }

    fn zip(parts: &[Part]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for p in parts {
            let offset = out.len() as u32;
            let mut common = Vec::new();
            for v in [20, p.flags, p.method, 0, 0] {
                common.extend(v.to_le_bytes());
            }
            for v in [p.crc, p.packed.len() as u32, p.size] {
                common.extend(v.to_le_bytes());
            }
            common.extend((p.name.len() as u16).to_le_bytes());
            common.extend((p.extra.len() as u16).to_le_bytes());

            out.extend(0x0403_4b50u32.to_le_bytes());
            out.extend(&common);
            out.extend(p.name.as_bytes());
            out.extend(&p.extra);
            out.extend(&p.packed);

            directory.extend(0x0201_4b50u32.to_le_bytes());
            directory.extend(20u16.to_le_bytes());
            directory.extend(&common);
            directory.extend([0; 10]);
            directory.extend(offset.to_le_bytes());
            directory.extend(p.name.as_bytes());
            directory.extend(&p.extra);
        }
        let start = out.len() as u32;
        out.extend(&directory);
        out.extend(0x0605_4b50u32.to_le_bytes());
        for v in [0, 0, parts.len() as u16, parts.len() as u16] {
            out.extend(v.to_le_bytes());
        }
        out.extend((directory.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    const SHEET_TYPE: &str =
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
    const WORD_TYPE: &str =
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";

    fn types(main: &str) -> Part {
        part(
            "[Content_Types].xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Types><Override ContentType="{main}"/></Types>"#
            ),
        )
    }

    fn xlsx_with(extra: Part) -> Vec<u8> {
        zip(&[
            types(SHEET_TYPE),
            part("xl/workbook.xml", "<workbook><sheets/></workbook>"),
            extra,
        ])
    }

    fn ods_with(manifest: &str, content: &str) -> Vec<u8> {
        zip(&[
            part("mimetype", "application/vnd.oasis.opendocument.spreadsheet"),
            part("META-INF/manifest.xml", manifest),
            part("content.xml", content),
        ])
    }

    fn refused(bytes: &[u8]) -> LimitError {
        let started = Instant::now();
        let error = inspect(bytes).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(10));
        error
    }

    fn pdf(body: &[u8]) -> Vec<u8> {
        [b"%PDF-1.7\n", body, b"\n%%EOF\n"].concat()
    }

    fn pdf_stream(data: &[u8]) -> Vec<u8> {
        pdf(&[b"1 0 obj << >> stream\n", data, b"\nendstream endobj"].concat())
    }

    #[test]
    fn identifies_each_kind_from_content() {
        let plain = |kind| FileInfo {
            kind,
            has_macros: false,
            has_external_links: false,
        };
        let docx = zip(&[types(WORD_TYPE), part("word/document.xml", "<document/>")]);
        let ods = ods_with("<manifest/>", "<content><a href='#S.A1:B2'/></content>");
        assert_eq!(
            inspect(&xlsx_with(part("a.bin", "x"))),
            Ok(plain(Kind::Xlsx))
        );
        assert_eq!(inspect(&docx), Ok(plain(Kind::Docx)));
        assert_eq!(inspect(&ods), Ok(plain(Kind::Ods)));
        assert_eq!(inspect(&pdf_stream(&zlib(b"BT ET"))), Ok(plain(Kind::Pdf)));
    }

    #[test]
    fn refuses_other_content() {
        assert_eq!(refused(b""), Unsupported);
        assert_eq!(refused(b"ad,soyad\n"), Unsupported);
        assert_eq!(refused(&zip(&[part("a.txt", "x")])), Unsupported);
        let odt = zip(&[part("mimetype", "application/vnd.oasis.opendocument.text")]);
        assert_eq!(refused(&odt), Unsupported);
    }

    #[test]
    fn refuses_truncated_and_random_bytes() {
        let whole = xlsx_with(part("a.bin", "x"));
        for len in 0..whole.len() {
            assert!(inspect(&whole[..len]).is_err(), "length {len}");
        }
        let mut seed = 0x9E37_79B9u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        };
        for head in [
            &b""[..],
            b"PK\x03\x04",
            b"%PDF-",
            b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1",
        ] {
            let mut bytes = head.to_vec();
            bytes.extend((0..4096).map(|_| next()));
            assert!(inspect(&bytes).is_err());
        }
        // Flipping any byte must never panic.
        for at in 0..whole.len() {
            let mut bytes = whole.clone();
            bytes[at] ^= 0xFF;
            let _ = inspect(&bytes);
        }
    }

    #[test]
    fn refuses_oversized_files_and_archives() {
        let file = xlsx_with(part("a.bin", vec![7; 4000]));
        let limits = Limits::default();
        let with = |limits| inspect_with(&file, &limits);
        assert_eq!(
            with(Limits {
                max_file_bytes: 10,
                ..limits
            }),
            Err(FileTooLarge)
        );
        assert_eq!(
            with(Limits {
                max_entries: 2,
                ..limits
            }),
            Err(TooManyEntries)
        );
        assert_eq!(
            with(Limits {
                max_entry_bytes: 3999,
                ..limits
            }),
            Err(Expansion)
        );
        assert_eq!(
            with(Limits {
                max_total_bytes: 4000,
                ..limits
            }),
            Err(Expansion)
        );
    }

    #[test]
    fn refuses_zip_bombs_and_lying_headers() {
        let bomb = part("a.bin", vec![0; 30 << 20]);
        assert_eq!(refused(&xlsx_with(bomb.clone())), Expansion);

        let mut small_claim = bomb;
        small_claim.size = 100;
        assert_eq!(refused(&xlsx_with(small_claim)), Expansion);

        let mut big_claim = part("a.bin", "abc");
        big_claim.size = 1000;
        assert_eq!(refused(&xlsx_with(big_claim)), Corrupt);

        let mut stored = part("a.bin", "abc");
        stored.method = 0;
        assert_eq!(refused(&xlsx_with(stored)), Corrupt);
    }

    #[test]
    fn refuses_entries_sharing_data() {
        let mut bytes = xlsx_with(part("a.bin", "abc"));
        let end = bytes.len() - 22;
        let start = u32_at(&bytes, end + 16).unwrap() as usize;
        let first = bytes[start..start + 46 + "[Content_Types].xml".len()].to_vec();
        // A fourth record pointing at the first entry's data again.
        bytes.splice(end..end, first);
        let end = bytes.len() - 22;
        bytes[end + 8] = 4;
        bytes[end + 10] = 4;
        let size = (end - start) as u32;
        bytes[end + 12..end + 16].copy_from_slice(&size.to_le_bytes());
        assert!(matches!(refused(&bytes), UnsafeName | Expansion));
    }

    #[test]
    fn refuses_unsafe_and_duplicate_names() {
        for name in [
            "../a",
            "/a",
            "a/../../b",
            "a\\b",
            "C:/a",
            "a//b",
            "./a",
            "a\0b",
            "",
        ] {
            assert_eq!(refused(&xlsx_with(part(name, "x"))), UnsafeName, "{name:?}");
        }
        assert_eq!(
            refused(&xlsx_with(part("XL/Workbook.xml", "<a/>"))),
            UnsafeName
        );
        let mut renamed = part("a.bin", "x");
        renamed.extra = vec![0x75, 0x70, 1, 0, 1];
        assert_eq!(refused(&xlsx_with(renamed)), UnsafeName);
    }

    #[test]
    fn refuses_encrypted_files() {
        let mut locked = part("a.bin", "x");
        locked.flags = 1;
        assert_eq!(refused(&xlsx_with(locked)), Encrypted);

        let manifest = "<manifest:manifest><manifest:file-entry><manifest:encryption-data/>\
                        </manifest:file-entry></manifest:manifest>";
        assert_eq!(refused(&ods_with(manifest, "\u{1}noise")), Encrypted);

        let mut ole = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".to_vec();
        assert_eq!(refused(&ole), LegacyFormat);
        ole.extend("EncryptedPackage".bytes().flat_map(|b| [b, 0]));
        assert_eq!(refused(&ole), Encrypted);

        assert_eq!(refused(&pdf(b"trailer << /Encrypt 5 0 R >>")), Encrypted);
        assert_eq!(refused(&pdf(b"trailer << /En#63rypt 5 0 R >>")), Encrypted);
        assert!(inspect(&pdf(b"<< /EncryptMetadata false >>")).is_ok());
    }

    #[test]
    fn refuses_doctype_and_entities() {
        let xxe = r#"<?xml version="1.0"?><!DOCTYPE a [<!ENTITY x SYSTEM "file:///etc/passwd">]><a>&x;</a>"#;
        let laughs = r#"<!DOCTYPE a [<!ENTITY a "ha"><!ENTITY b "&a;&a;&a;&a;&a;">]><a>&b;</a>"#;
        let utf16: Vec<u8> = std::iter::once(0xFEFF)
            .chain(xxe.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        for body in [xxe.as_bytes(), laughs.as_bytes(), &utf16] {
            assert_eq!(refused(&xlsx_with(part("xl/s.xml", body))), Doctype);
            // A part with an innocent extension is still XML.
            assert_eq!(refused(&xlsx_with(part("xl/s.dat", body))), Doctype);
        }
        let utf7 = r#"<?xml version="1.0" encoding="UTF-7"?><a/>"#;
        assert_eq!(refused(&xlsx_with(part("xl/s.xml", utf7))), Unsupported);
        let harmless = "<a b='>'><!-- <!DOCTYPE> --><![CDATA[<!ENTITY>]]></a>";
        assert!(inspect(&xlsx_with(part("xl/s.xml", harmless))).is_ok());
    }

    #[test]
    fn refuses_deep_nesting_and_broken_xml() {
        let nested = |n| "<a>".repeat(n) + &"</a>".repeat(n);
        assert!(inspect(&xlsx_with(part("xl/s.xml", nested(128)))).is_ok());
        assert_eq!(refused(&xlsx_with(part("xl/s.xml", nested(129)))), TooDeep);
        assert_eq!(
            refused(&xlsx_with(part("xl/s.xml", nested(20_000)))),
            TooDeep
        );
        for broken in ["<a>", "</a><a>", "<a b='", "<!-- x"] {
            assert_eq!(refused(&xlsx_with(part("xl/s.xml", broken))), Corrupt);
        }
    }

    #[test]
    fn reports_macros() {
        let has_macros = |bytes: Vec<u8>| inspect(&bytes).unwrap().has_macros;
        assert!(has_macros(xlsx_with(part("xl/vbaProject.bin", "x"))));
        assert!(has_macros(zip(&[types(
            "application/vnd.ms-word.document.macroEnabled.main+xml"
        ),])));
        assert!(has_macros(zip(&[
            part("mimetype", "application/vnd.oasis.opendocument.spreadsheet"),
            part("Basic/Standard/Module1.xml", "<module/>"),
        ])));
        assert!(has_macros(pdf(b"<< /S /JavaScript >>")));
    }

    #[test]
    fn reports_external_links() {
        let links = |bytes: Vec<u8>| inspect(&bytes).unwrap().has_external_links;
        let rels = |mode: &str| {
            part(
                "xl/_rels/workbook.xml.rels",
                format!(
                    r#"<R><Relationship Target="http://x.invalid" TargetMode = "{mode}"/></R>"#
                ),
            )
        };
        assert!(links(xlsx_with(rels("External"))));
        assert!(links(xlsx_with(rels("&#69;xter&#x6E;al"))));
        assert!(!links(xlsx_with(rels("Internal"))));
        for href in [
            "http://x.invalid/a",
            "../other.ods",
            "file:///c",
            "\\\\host\\s",
        ] {
            let content = format!(r#"<c><t xlink:href="{href}"/></c>"#);
            assert!(links(ods_with("<m/>", &content)), "{href}");
        }
        assert!(!links(ods_with(
            "<m/>",
            r#"<c><t xlink:href="./Object 1"/></c>"#
        )));
        assert!(links(pdf(b"<< /S /URI >>")));
    }

    #[test]
    fn refuses_pdf_bombs_and_truncation() {
        let bomb = zlib(&vec![0; 80 << 20]);
        assert_eq!(refused(&pdf_stream(&bomb)), Expansion);
        assert_eq!(
            refused(&pdf_stream(&zlib(&zlib(&vec![0; 80 << 20])))),
            Expansion
        );
        assert_eq!(refused(b"%PDF-1.7\n1 0 obj"), Corrupt);
    }

    #[test]
    fn run_bounded_reports_results_panics_and_timeouts() {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        let second = Duration::from_secs(5);
        assert_eq!(run_in(&RUNNING, MAX_PARSERS, second, || 7), Ok(7));
        let panics = run_in(&RUNNING, MAX_PARSERS, second, || -> u8 { panic!("boom") });
        assert_eq!(panics, Err(RunError::Failed));

        let mut releases = Vec::new();
        for _ in 0..MAX_PARSERS {
            let (release, wait) = mpsc::channel::<()>();
            releases.push(release);
            let hung = run_in(
                &RUNNING,
                MAX_PARSERS,
                Duration::from_millis(10),
                move || {
                    let _ = wait.recv();
                },
            );
            assert_eq!(hung, Err(RunError::TimedOut));
        }
        assert_eq!(
            run_in(&RUNNING, MAX_PARSERS, second, || 1),
            Err(RunError::Busy)
        );

        drop(releases);
        let started = Instant::now();
        while RUNNING.load(Ordering::SeqCst) > 0 {
            assert!(started.elapsed() < second);
            thread::yield_now();
        }
        assert_eq!(run_in(&RUNNING, MAX_PARSERS, second, || 2), Ok(2));
    }

    #[test]
    fn light_work_has_slots_of_its_own() {
        static PARSERS: AtomicUsize = AtomicUsize::new(0);
        static LIGHT: AtomicUsize = AtomicUsize::new(0);
        let second = Duration::from_secs(5);
        let mut releases = Vec::new();
        for _ in 0..MAX_PARSERS {
            let (release, wait) = mpsc::channel::<()>();
            releases.push(release);
            let hung = run_in(
                &PARSERS,
                MAX_PARSERS,
                Duration::from_millis(10),
                move || {
                    let _ = wait.recv();
                },
            );
            assert_eq!(hung, Err(RunError::TimedOut));
        }
        assert_eq!(
            run_in(&PARSERS, MAX_PARSERS, second, || 1),
            Err(RunError::Busy)
        );
        // Full parser slots leave the light ones free, and the light ones stop
        // at their own limit.
        assert_eq!(run_in(&LIGHT, MAX_LIGHT, second, || 2), Ok(2));
        let mut light_holds = Vec::new();
        for _ in 0..MAX_LIGHT {
            let (release, wait) = mpsc::channel::<()>();
            light_holds.push(release);
            let hung = run_in(&LIGHT, MAX_LIGHT, Duration::from_millis(10), move || {
                let _ = wait.recv();
            });
            assert_eq!(hung, Err(RunError::TimedOut));
        }
        assert_eq!(run_in(&LIGHT, MAX_LIGHT, second, || 3), Err(RunError::Busy));
        drop(light_holds);
        drop(releases);
    }
}
