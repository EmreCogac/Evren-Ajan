//! Text extraction from PDF files.
//!
//! Parsing is done by `hayro`, which is pure Rust, forbids `unsafe` in its
//! interpreter, runs no JavaScript, opens no external references and caps
//! object, form, colour space and cross-reference nesting. It never runs an
//! image codec while reading text. What it does not cap, [`guard`] and the per
//! page budget do: how far a stream unpacks, table sizes named by a font and
//! how often nested forms repeat. `lopdf` was passed over because it leaves
//! fonts and text positions to the caller.
//!
//! Not covered: the parser has no memory limit and cannot be stopped from
//! outside, so a file that finds a new way to make it allocate or loop can
//! still take the process down or keep a thread busy.

mod guard;
mod layout;

use std::{
    fmt::Write,
    panic::{AssertUnwindSafe, catch_unwind, panic_any},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageData, ImageDrawProps,
    InterpreterCache, InterpreterSettings, InterpreterWarning, SoftMask,
    font::{Glyph, GlyphRun},
    hayro_cmap::BfString,
    interpret_page,
    kurbo::{Affine, BezPath, Point, Rect, Shape},
};
use hayro_syntax::{
    Filter, Pdf,
    object::{Dict, Object, Stream, dict::keys},
    page::Page as PdfPage,
};
use thiserror::Error;

use crate::limits::{self, Kind, LimitError, RunError};

const TIMEOUT: Duration = Duration::from_secs(30);
/// Pages stop being read after this, so the parser thread ends before the
/// timeout gives up on it.
const WORK_TIME: Duration = Duration::from_secs(20);
const MAX_PAGES_PER_CALL: usize = 50;
const MAX_GLYPHS: usize = 200_000;
/// A Unicode map may give a glyph any text; real ones give a ligature or so.
const MAX_GLYPH_TEXT: usize = 32;
const MAX_DRAW_CALLS: usize = 1_000_000;
const MAX_IMAGE_PIXELS: u64 = 40_000_000;
const MAX_IMAGE_SIDE: u32 = 20_000;
/// Share of the page an image must cover to count as a scan of it.
const SCAN_COVERAGE: f64 = 0.5;
/// Below this many characters, a page covered by an image is a scan with a
/// stamp or page number on it.
const SCAN_TEXT: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PdfError {
    #[error(transparent)]
    Limit(#[from] LimitError),
    #[error(transparent)]
    Run(#[from] RunError),
    #[error("Bu dosya bir PDF değil.")]
    NotPdf,
    #[error("PDF dosyası bozuk görünüyor, okunamadı.")]
    Damaged,
    #[error("PDF açıldığında aşırı yer kaplayabilecek parçalar içerdiği için açılmadı.")]
    Unsafe,
    #[error("İstediğin sayfa bu PDF'te yok.")]
    NoSuchPage,
    #[error("Bu sayfa tek bir resimden oluşmuyor, resmi çıkarılamadı.")]
    NoPageImage,
    #[error("Bu sayfadaki resmin biçimi desteklenmiyor veya resim çok büyük.")]
    UnsupportedImage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    /// Has a text layer that could be read.
    Text,
    /// Only a picture: OCR can help.
    Scanned,
    /// Has text whose letters cannot be told: OCR can help.
    Undecodable,
    /// Nothing to read and no picture.
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Counting from 1.
    pub number: usize,
    pub kind: PageKind,
    /// Empty unless the kind is [`PageKind::Text`] (or a short stamp on a scan).
    pub text: String,
    /// The text was longer than the limit.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    /// Counting from 1.
    pub first_page: usize,
    /// Inclusive; `None` reads to the end, within the limits.
    pub last_page: Option<usize>,
    /// Characters of page text to return in total.
    pub max_chars: usize,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            first_page: 1,
            last_page: None,
            max_chars: 30_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub page_count: usize,
    pub pages: Vec<Page>,
    /// The first requested page that did not fit, to ask for next.
    pub next_page: Option<usize>,
}

impl Document {
    /// Compact plain text for the model.
    pub fn to_text(&self) -> String {
        let mut out = format!("PDF, {} sayfa.\n", self.page_count);
        for page in &self.pages {
            let note = match page.kind {
                PageKind::Text => "",
                PageKind::Scanned => " (taranmış görüntü, okumak için OCR gerekir)",
                PageKind::Undecodable => " (yazılar çözülemiyor, okumak için OCR gerekir)",
                PageKind::Empty => " (boş veya okunacak yazı yok)",
            };
            let _ = writeln!(out, "--- Sayfa {}{note} ---", page.number);
            if !page.text.is_empty() {
                let _ = writeln!(out, "{}", page.text);
            }
            if page.truncated {
                let _ = writeln!(
                    out,
                    "[Sayfa {} tam değil: çok uzun veya karmaşık. Karakter sınırını \
                     yükseltip yalnızca bu sayfayı tekrar isteyebilirsin.]",
                    page.number
                );
            }
        }
        if let Some(next) = self.next_page {
            let _ = writeln!(
                out,
                "[Devamı için {next}. sayfadan başlayarak tekrar iste.]"
            );
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageImage {
    pub media_type: &'static str,
    pub bytes: Vec<u8>,
    /// Degrees the viewer turns the page clockwise; the bytes are not turned.
    pub rotation: u16,
}

/// Reads the text of the requested pages.
pub fn read(bytes: &[u8], request: Request) -> Result<Document, PdfError> {
    run(bytes, move |pdf| extract(&pdf, request))
}

/// The picture of a page (counting from 1) that is covered by a single embedded
/// image, without rendering anything.
pub fn page_image(bytes: &[u8], number: usize) -> Result<PageImage, PdfError> {
    run(bytes, move |pdf| {
        let page = number
            .checked_sub(1)
            .and_then(|i| pdf.pages().get(i))
            .ok_or(PdfError::NoSuchPage)?;
        let seen = scan(&pdf, page, true, Instant::now() + WORK_TIME);
        match (seen.images, seen.covered, seen.image) {
            (1, true, Some(image)) => image,
            _ => Err(PdfError::NoPageImage),
        }
    })
}

fn run<T: Send + 'static>(
    bytes: &[u8],
    work: impl FnOnce(Pdf) -> Result<T, PdfError> + Send + 'static,
) -> Result<T, PdfError> {
    if limits::inspect(bytes)?.kind != Kind::Pdf {
        return Err(PdfError::NotPdf);
    }
    let bytes = bytes.to_vec();
    limits::run_bounded(TIMEOUT, move || {
        if !guard::streams_are_bounded(&bytes) {
            return Err(PdfError::Unsafe);
        }
        let pdf = Pdf::new(bytes).map_err(|_| PdfError::Damaged)?;
        if !guard::fonts_are_bounded(&pdf) {
            return Err(PdfError::Unsafe);
        }
        work(pdf)
    })?
}

fn extract(pdf: &Pdf, request: Request) -> Result<Document, PdfError> {
    let page_count = pdf.pages().len();
    let first = request.first_page;
    let last = request.last_page.unwrap_or(page_count).min(page_count);
    if first == 0 || first > last {
        return Err(PdfError::NoSuchPage);
    }
    let mut room = request.max_chars;
    let mut pages = Vec::new();
    let mut next_page = None;
    let deadline = Instant::now() + WORK_TIME;
    for number in first..=last {
        let late = !pages.is_empty() && Instant::now() >= deadline;
        if late || pages.len() == MAX_PAGES_PER_CALL {
            next_page = Some(number);
            break;
        }
        let seen = scan(pdf, &pdf.pages()[number - 1], false, deadline);
        let mut page = seen.page(number);
        let length = page.text.chars().count();
        if length > room {
            // A page is only cut when it cannot fit in a call of its own.
            if !pages.is_empty() {
                next_page = Some(number);
                break;
            }
            let end = page
                .text
                .char_indices()
                .nth(room)
                .map_or(page.text.len(), |(i, _)| i);
            page.text.truncate(end);
            page.truncated = true;
            next_page = (number < last).then_some(number + 1);
            pages.push(page);
            break;
        }
        room -= length;
        pages.push(page);
    }
    Ok(Document {
        page_count,
        pages,
        next_page,
    })
}

struct Collector {
    area: Rect,
    want_image: bool,
    glyphs: Vec<layout::Glyph>,
    characters: usize,
    unreadable: usize,
    images: usize,
    covered: bool,
    image: Option<Result<PageImage, PdfError>>,
    rotation: u16,
    calls: usize,
    deadline: Instant,
    /// The page was too complex or broke the parser.
    failed: bool,
    bad_font: bool,
}

/// Thrown to leave the interpreter, which offers no way to stop it.
struct OverBudget;

fn scan(pdf: &Pdf, page: &PdfPage<'_>, want_image: bool, deadline: Instant) -> Collector {
    let (width, height) = page.render_dimensions();
    let area = Rect::new(0.0, 0.0, width.into(), height.into());
    let bad_font = Arc::new(AtomicBool::new(false));
    let warned = bad_font.clone();
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |warning| {
            if matches!(warning, InterpreterWarning::UnsupportedFont) {
                warned.store(true, Ordering::Relaxed);
            }
        }),
        ..InterpreterSettings::default()
    };
    let mut collector = Collector {
        area,
        want_image,
        glyphs: Vec::new(),
        characters: 0,
        unreadable: 0,
        images: 0,
        covered: false,
        image: None,
        rotation: match page.rotation() {
            hayro_syntax::page::Rotation::None => 0,
            hayro_syntax::page::Rotation::Horizontal => 90,
            hayro_syntax::page::Rotation::Flipped => 180,
            hayro_syntax::page::Rotation::FlippedHorizontal => 270,
        },
        calls: 0,
        deadline,
        failed: false,
        bad_font: false,
    };
    let finished = catch_unwind(AssertUnwindSafe(|| {
        let cache = InterpreterCache::new();
        let mut context = Context::new(
            Affine::new(page.initial_transform(true).as_coeffs()),
            area,
            &cache,
            pdf.xref(),
            settings,
        );
        interpret_page(page, &mut context, &mut collector);
    }));
    collector.failed = finished.is_err();
    collector.bad_font = bad_font.load(Ordering::Relaxed);
    collector
}

impl Collector {
    fn page(self, number: usize) -> Page {
        let text = layout::layout(&self.glyphs);
        let many_unreadable =
            self.unreadable > 0 && self.unreadable * 5 >= self.characters + self.unreadable;
        let kind = if self.covered && self.characters < SCAN_TEXT {
            PageKind::Scanned
        } else if many_unreadable || (self.characters == 0 && (self.failed || self.bad_font)) {
            PageKind::Undecodable
        } else if self.characters > 0 {
            PageKind::Text
        } else if self.images > 0 {
            PageKind::Scanned
        } else {
            PageKind::Empty
        };
        Page {
            number,
            kind,
            text: match kind {
                PageKind::Text | PageKind::Scanned => text,
                PageKind::Undecodable | PageKind::Empty => String::new(),
            },
            truncated: self.failed && kind == PageKind::Text,
        }
    }

    fn count_call(&mut self) {
        self.calls += 1;
        if self.calls > MAX_DRAW_CALLS || Instant::now() > self.deadline {
            panic_any(OverBudget);
        }
    }
}

/// A character that says nothing about what was printed.
fn is_unreadable(c: char) -> bool {
    matches!(c, '\u{FFFD}' | '\u{E000}'..='\u{F8FF}') || (c.is_control() && !c.is_whitespace())
}

impl<'a> Device<'a> for Collector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {
        self.count_call();
    }

    fn push_clip_path(&mut self, _: &ClipPath) {
        self.count_call();
    }

    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
        self.count_call();
    }

    // A glyph both filled and stroked arrives twice; layout drops the copy.
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        self.count_call();
        for glyph in run.glyphs() {
            if self.glyphs.len() >= MAX_GLYPHS || Instant::now() > self.deadline {
                panic_any(OverBudget);
            }
            let transform = props.transform * glyph.transform();
            let origin = transform * Point::ZERO;
            if !self.area.inflate(2.0, 2.0).contains(origin) {
                continue;
            }
            let (unicode, advance) = match &**glyph {
                Glyph::Outline(g) => (g.as_unicode(), g.advance_width()),
                Glyph::Type3(g) => (g.as_unicode(), g.advance_width()),
            };
            let text = match unicode {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => String::new(),
            };
            if text.is_empty() || text.len() > MAX_GLYPH_TEXT || text.chars().any(is_unreadable) {
                self.unreadable += 1;
                continue;
            }
            self.characters += text.chars().filter(|c| !c.is_whitespace()).count();
            let end = transform * Point::new(advance.unwrap_or(500.0).into(), 0.0);
            let size = (transform * Point::new(0.0, 1000.0) - origin).hypot();
            self.glyphs.push(layout::Glyph {
                text: if text.chars().all(char::is_whitespace) {
                    " ".into()
                } else {
                    text
                },
                x: origin.x,
                y: origin.y,
                end: (end.x, end.y),
                size,
            });
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        self.count_call();
        self.images += 1;
        let pixels = Rect::new(0.0, 0.0, image.width().into(), image.height().into());
        let shown = (props.transform * pixels.to_path(0.1))
            .bounding_box()
            .intersect(self.area);
        self.covered |= shown.area() >= SCAN_COVERAGE * self.area.area();
        if self.want_image && self.images == 1 {
            self.image = Some(encode(&image, self.rotation));
        }
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {}
}

fn encode(image: &Image<'_, '_>, rotation: u16) -> Result<PageImage, PdfError> {
    let (width, height) = (image.width(), image.height());
    if width > MAX_IMAGE_SIDE
        || height > MAX_IMAGE_SIDE
        || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS
    {
        return Err(PdfError::UnsupportedImage);
    }
    let stream: &Stream<'_> = match image {
        Image::Raster(raster) => raster.stream(),
        Image::Stencil(stencil) => stencil.stream(),
    };
    let filters = stream.filters();
    if filters.as_slice() == [Filter::DctDecode] {
        return Ok(PageImage {
            media_type: "image/jpeg",
            bytes: stream.raw_data().into_owned(),
            rotation,
        });
    }
    // These size their buffers from numbers inside the image data or their
    // parameters, which the checks above do not see. A mask is a second image
    // with its own, and an inline image was hidden from the guard.
    let dict = stream.dict();
    if filters.iter().any(|f| {
        matches!(
            f,
            Filter::DctDecode | Filter::JpxDecode | Filter::Jbig2Decode
        )
    }) || [keys::SMASK, keys::MASK]
        .iter()
        .any(|key| dict.contains_key(key))
        || (filters.contains(&Filter::CcittFaxDecode) && !fax_is_bounded(dict, height))
        || !guard::unpacks_within_limit(&stream.raw_data(), &filters)
    {
        return Err(PdfError::UnsupportedImage);
    }
    let mut png = None;
    match image {
        Image::Raster(raster) => raster.with_rgba(
            |data, _| {
                png = match data {
                    ImageData::Luma(l) => {
                        to_png(l.width, l.height, png::ColorType::Grayscale, &l.data)
                    }
                    ImageData::Rgb(rgb) => {
                        to_png(rgb.width, rgb.height, png::ColorType::Rgb, &rgb.data)
                    }
                };
            },
            None,
        ),
        // A stencil marks where ink goes, so it is inverted to read as print.
        Image::Stencil(stencil) => stencil.with_stencil(
            |mut mask, _| {
                mask.data.iter_mut().for_each(|p| *p = 255 - *p);
                png = to_png(
                    mask.width,
                    mask.height,
                    png::ColorType::Grayscale,
                    &mask.data,
                );
            },
            None,
        ),
    }
    png.map(|bytes| PageImage {
        media_type: "image/png",
        bytes,
        rotation,
    })
    .ok_or(PdfError::UnsupportedImage)
}

fn fax_is_bounded(dict: &Dict<'_>, height: u32) -> bool {
    // The parser and this check must not disagree on which key wins.
    let params = [keys::DECODE_PARMS, keys::DP]
        .into_iter()
        .filter_map(|key| dict.get::<Object<'_>>(key))
        .flat_map(|value| match value {
            Object::Array(a) => a
                .iter::<Object<'_>>()
                .filter_map(|o| o.into_dict())
                .collect(),
            other => other.into_dict().into_iter().collect::<Vec<_>>(),
        });
    let fits = |columns: u32| u64::from(columns) * u64::from(height) <= MAX_IMAGE_PIXELS;
    params
        .into_iter()
        .all(|p| match p.get::<u32>(keys::COLUMNS) {
            Some(columns) => columns <= MAX_IMAGE_SIDE && fits(columns),
            None => !p.contains_key(keys::COLUMNS),
        })
        && fits(1728)
}

fn to_png(width: u32, height: u32, color: png::ColorType, pixels: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(color);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(pixels).ok()?;
    writer.finish().ok()?;
    Some(out)
}
