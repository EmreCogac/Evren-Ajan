//! Refuses files that would make the PDF parser allocate without limit.
//!
//! [`streams_are_bounded`] bounds what every stream can unpack to, before the
//! parser sees the file.
//!
//! The parser decodes without limits and already does so while opening a file
//! (object and cross-reference streams), so this works on the raw bytes. It
//! finds each `/Filter` that belongs to a stream and measures the decoded size.
//! `limits` only covers data that starts with a zlib header.
//!
//! [`fonts_are_bounded`] runs on the parsed file, as font dictionaries are
//! often packed inside object streams.

use hayro_syntax::{
    Filter as PdfFilter, Pdf,
    object::{Dict, MaybeRef, Object, dict::keys},
};
use miniz_oxide::inflate::{
    TINFLStatus,
    core::{DecompressorOxide, decompress},
};

const MAX_STREAM: u64 = 64 * 1024 * 1024;
const MAX_TOTAL: u64 = 200 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    Hex,
    Ascii85,
    Flate,
    Lzw,
    RunLength,
    /// Image codecs, encryption and unknown names: nothing to measure.
    Other,
}

enum Value {
    Chain(Vec<Filter>),
    /// The filter is named through a reference, so it cannot be checked here.
    Reference,
}

/// The parser reserves a width for every code below `FirstChar`.
const MAX_FIRST_CHAR: usize = 0xFFFF;

/// `false` if a font names a character range large enough to exhaust memory.
pub(super) fn fonts_are_bounded(pdf: &Pdf) -> bool {
    pdf.objects().into_iter().all(|object| is_bounded(&object))
}

/// Looks through direct values only, referenced ones are objects of their own.
/// The parser limits how deep they nest.
fn is_bounded(object: &Object<'_>) -> bool {
    let dict = |dict: &Dict<'_>| {
        dict.get::<usize>(keys::FIRST_CHAR)
            .is_none_or(|first| first <= MAX_FIRST_CHAR)
            && dict.entries().all(|(_, value)| match value {
                MaybeRef::NotRef(value) => is_bounded(&value),
                MaybeRef::Ref(_) => true,
            })
    };
    match object {
        Object::Dict(d) => dict(d),
        Object::Stream(s) => dict(s.dict()),
        Object::Array(a) => a.raw_iter().all(|value| match value {
            MaybeRef::NotRef(value) => is_bounded(&value),
            MaybeRef::Ref(_) => true,
        }),
        _ => true,
    }
}

/// The same bound for one stream the parser has already found.
pub(super) fn unpacks_within_limit(data: &[u8], filters: &[PdfFilter]) -> bool {
    let chain: Vec<Filter> = filters
        .iter()
        .map(|filter| match filter {
            PdfFilter::AsciiHexDecode => Filter::Hex,
            PdfFilter::Ascii85Decode => Filter::Ascii85,
            PdfFilter::FlateDecode => Filter::Flate,
            PdfFilter::LzwDecode => Filter::Lzw,
            PdfFilter::RunLengthDecode => Filter::RunLength,
            _ => Filter::Other,
        })
        .collect();
    measure(data, &chain, &mut { MAX_TOTAL }).is_some()
}

/// `false` if a stream could unpack beyond the limits, or cannot be judged.
pub(super) fn streams_are_bounded(bytes: &[u8]) -> bool {
    let mut total = 0;
    // Bounds the work when crafted input makes scans overlap.
    let mut work = 4 * bytes.len() as u64 + MAX_STREAM;
    for at in (0..bytes.len()).filter(|&i| bytes[i] == b'/') {
        let mut lexer = Lexer { bytes, at };
        let name = lexer.name();
        if name != b"Filter" && name != b"F" {
            continue;
        }
        let Some(value) = lexer.filter_value() else {
            continue;
        };
        let start = lexer.at;
        let data = lexer.stream_data();
        work = match work.checked_sub((lexer.at - start) as u64) {
            Some(rest) => rest,
            None => return false,
        };
        let Some(data) = data else {
            continue;
        };
        let Value::Chain(chain) = value else {
            return false;
        };
        let Some(size) = measure(&bytes[data..], &chain, &mut work) else {
            return false;
        };
        total += size;
        if total > MAX_TOTAL {
            return false;
        }
    }
    true
}

/// The unpacked size, or `None` if it is too large or there are two layers of
/// compression, which multiply each other.
fn measure(data: &[u8], chain: &[Filter], work: &mut u64) -> Option<u64> {
    let mut decoded: Option<Vec<u8>> = None;
    let mut size = None;
    for filter in chain {
        let input = decoded.as_deref().unwrap_or(data);
        let out = match filter {
            Filter::Other => continue,
            _ if size.is_some() => match filter {
                Filter::Hex | Filter::Ascii85 => continue,
                _ => return None,
            },
            Filter::Hex => {
                decoded = Some(ascii_hex(input));
                None
            }
            Filter::Ascii85 => {
                decoded = Some(ascii_85(input));
                None
            }
            Filter::Flate => Some(flate_len(input)),
            Filter::Lzw => Some(lzw_len(input)),
            Filter::RunLength => Some(run_length_len(input)),
        };
        // ASCII layers are read in full, so they are what can repeat.
        if let Some(decoded) = decoded.as_ref().filter(|_| out.is_none()) {
            *work = work.checked_sub(decoded.len() as u64)?;
        }
        size = size.or(out);
    }
    let size = size.unwrap_or(0);
    (size <= MAX_STREAM).then_some(size)
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut digits = data
        .iter()
        .take_while(|&&b| b != b'>')
        .filter(|b| !b.is_ascii_whitespace() && **b != 0)
        .map_while(|&b| char::from(b).to_digit(16).map(|d| d as u8));
    let mut out = Vec::new();
    while let Some(high) = digits.next() {
        out.push(high << 4 | digits.next().unwrap_or(0));
    }
    out
}

fn ascii_85(data: &[u8]) -> Vec<u8> {
    let data = data.strip_prefix(b"<~").unwrap_or(data);
    let mut out = Vec::new();
    let (mut group, mut len) = (0u32, 0);
    for &byte in data {
        match byte {
            b'z' if len == 0 => out.extend([0; 4]),
            b'!'..=b'u' => {
                group = group.wrapping_mul(85).wrapping_add(u32::from(byte - b'!'));
                len += 1;
                if len == 5 {
                    out.extend(group.to_be_bytes());
                    (group, len) = (0, 0);
                }
            }
            b if b.is_ascii_whitespace() || b == 0 => {}
            _ => break,
        }
        if out.len() as u64 > MAX_STREAM {
            return out;
        }
    }
    if len > 1 {
        for _ in len..5 {
            group = group.wrapping_mul(85).wrapping_add(84);
        }
        out.extend(&group.to_be_bytes()[..len - 1]);
    }
    out
}

/// Like the parser: skips a zlib header if there is one, reads raw deflate
/// otherwise, and treats references before the start as zeros.
fn flate_len(data: &[u8]) -> u64 {
    let zlib = matches!(data, [cmf, flg, ..]
        if cmf & 0x0f == 8 && (u16::from(*cmf) << 8 | u16::from(*flg)) % 31 == 0 && flg & 0x20 == 0);
    let mut input = if zlib { &data[2..] } else { data };
    let mut inflater = Box::<DecompressorOxide>::default();
    let mut window = vec![0; 32 * 1024];
    let (mut at, mut size) = (0, 0u64);
    loop {
        let (status, read, written) = decompress(&mut inflater, input, &mut window, at, 0);
        size += written as u64;
        at = (at + written) % window.len();
        input = &input[read..];
        if status != TINFLStatus::HasMoreOutput || size > MAX_STREAM {
            return size;
        }
    }
}

fn run_length_len(mut data: &[u8]) -> u64 {
    let mut size = 0;
    while let Some((&length, rest)) = data.split_first() {
        let (out, used) = match length {
            128 => break,
            0..=127 => (usize::from(length) + 1, usize::from(length) + 1),
            _ => (257 - usize::from(length), 1),
        };
        let Some(rest) = rest.get(used..) else { break };
        size += out as u64;
        data = rest;
        if size > MAX_STREAM {
            break;
        }
    }
    size
}

/// Output length of LZW data, tracking only the length of each table entry.
/// Takes the larger result of the two code-width conventions.
fn lzw_len(data: &[u8]) -> u64 {
    let run = |early: usize| {
        let mut lengths: Vec<u32> = vec![1; 258];
        let (mut bits, mut count) = (0u32, 0);
        let mut bytes = data.iter();
        let (mut width, mut previous, mut size) = (9, None, 0u64);
        while size <= MAX_STREAM {
            while count < width {
                let Some(&byte) = bytes.next() else {
                    return size;
                };
                bits = bits << 8 | u32::from(byte);
                count += 8;
            }
            count -= width;
            let code = (bits >> count) as usize & ((1 << width) - 1);
            match code {
                256 => {
                    lengths.truncate(258);
                    (width, previous) = (9, None);
                    continue;
                }
                257 => break,
                _ => {}
            }
            let length = match (lengths.get(code), previous) {
                (Some(&length), _) => length,
                (None, Some(previous)) if code == lengths.len() => previous + 1,
                _ => break,
            };
            size += u64::from(length);
            if let Some(previous) = previous
                && lengths.len() < 4096
            {
                lengths.push(previous + 1);
            }
            previous = Some(length);
            if width < 12 && lengths.len() + early >= 1 << width {
                width += 1;
            }
        }
        size
    };
    run(0).max(run(1))
}

struct Lexer<'a> {
    bytes: &'a [u8],
    at: usize,
}

fn is_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace() || b"\0()<>[]{}/%".contains(&byte)
}

impl Lexer<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn skip_comment(&mut self) {
        while self.peek().is_some_and(|b| b != b'\n' && b != b'\r') {
            self.at += 1;
        }
    }

    fn skip_space(&mut self) {
        while let Some(byte) = self.peek() {
            match byte {
                b'%' => self.skip_comment(),
                b if b.is_ascii_whitespace() || b == 0 => self.at += 1,
                _ => break,
            }
        }
    }

    /// A name starting at `/`, with `#xx` escapes resolved.
    fn name(&mut self) -> Vec<u8> {
        self.at += 1;
        let mut name = Vec::new();
        while let Some(byte) = self.peek().filter(|&b| !is_delimiter(b)) {
            self.at += 1;
            let escaped = (byte == b'#')
                .then(|| self.bytes.get(self.at..self.at + 2))
                .flatten()
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok());
            if escaped.is_some() {
                self.at += 2;
            }
            // Longer than any filter name, so the rest cannot matter.
            if name.len() < 32 {
                name.push(escaped.unwrap_or(byte));
            }
        }
        name
    }

    fn number(&mut self) -> bool {
        self.skip_space();
        let start = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        self.at > start
    }

    fn reference(&mut self) -> bool {
        self.number() && self.number() && {
            self.skip_space();
            self.peek() == Some(b'R')
        }
    }

    fn filter(&mut self) -> Filter {
        match self.name().as_slice() {
            b"ASCIIHexDecode" | b"AHx" => Filter::Hex,
            b"ASCII85Decode" | b"A85" => Filter::Ascii85,
            b"FlateDecode" | b"Fl" => Filter::Flate,
            b"LZWDecode" | b"LZW" => Filter::Lzw,
            b"RunLengthDecode" | b"RL" => Filter::RunLength,
            _ => Filter::Other,
        }
    }

    fn filter_value(&mut self) -> Option<Value> {
        self.skip_space();
        match self.peek()? {
            b'/' => Some(Value::Chain(vec![self.filter()])),
            b'[' => {
                self.at += 1;
                let mut chain = Vec::new();
                loop {
                    self.skip_space();
                    match self.peek()? {
                        b']' => break,
                        b'/' if chain.len() < 8 => chain.push(self.filter()),
                        b'n' if self.bytes[self.at..].starts_with(b"null") => self.at += 4,
                        _ => return Some(Value::Reference),
                    }
                }
                self.at += 1;
                Some(Value::Chain(chain))
            }
            b'0'..=b'9' => self.reference().then_some(Value::Reference),
            _ => None,
        }
    }

    /// Walks to the end of the current dictionary and returns where its stream
    /// data starts, if it has any.
    fn stream_data(&mut self) -> Option<usize> {
        let mut depth = 0u32;
        loop {
            let rest = self.bytes.get(self.at..)?;
            match *rest.first()? {
                b'%' => self.skip_comment(),
                b'(' => self.skip_string()?,
                b'<' if rest.starts_with(b"<<") => {
                    depth += 1;
                    self.at += 2;
                }
                b'<' => self.at += rest.iter().position(|&b| b == b'>')? + 1,
                b'>' if rest.starts_with(b">>") => {
                    self.at += 2;
                    match depth.checked_sub(1) {
                        Some(outer) => depth = outer,
                        None => break,
                    }
                }
                _ => self.at += 1,
            }
        }
        self.skip_space();
        if !self.bytes[self.at..].starts_with(b"stream") {
            return None;
        }
        self.at += b"stream".len();
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.at += 1;
        }
        if self.peek() == Some(b'\r') {
            self.at += 1;
        }
        if self.peek() == Some(b'\n') {
            self.at += 1;
        }
        Some(self.at)
    }

    fn skip_string(&mut self) -> Option<()> {
        let mut depth = 0u32;
        loop {
            match self.peek()? {
                b'\\' => self.at += 1,
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            self.at += 1;
            if depth == 0 {
                return Some(());
            }
        }
    }
}
