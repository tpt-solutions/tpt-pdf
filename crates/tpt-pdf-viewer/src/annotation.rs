//! PDF annotations — high-level, framework-agnostic representation of
//! the standard PDF annotation types used by the viewer's editor.
//!
//! Each variant maps to a PDF annotation `/Subtype` (ISO 32000-1 §12.5).
//! Persistence into a real PDF is handled by `crate::annotation_io`
//! using the underlying `lopdf::Document`; this module is pure data.
//!
//! Coordinates are in PDF user-space units (1/72 inch), y-up.

use serde::{Deserialize, Serialize};
use tpt_pdf_core::object::{Color, Rect};
use tpt_pdf_render::color::Color as RenderColor;

/// Timestamp string in ISO 8601 / RFC 3339 form (e.g. `"2026-09-02T04:14:45Z"`).
/// We avoid pulling in a date/time crate just for the data model; readers
/// can parse it as needed and writers should use `now_iso8601()`.
pub type Timestamp = String;

/// Returns the current UTC time as an RFC 3339 / ISO 8601 string.
pub fn now_iso8601() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_iso8601_utc(secs)
}

/// Minimal RFC 3339 formatter (no leap-second tables; uses the standard
/// 365.25-day approximation only for the year/month/day split, which is
/// fine for human-facing annotation timestamps).
fn format_iso8601_utc(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let secs_in_day = (unix_secs % 86_400) as u32;
    let hour = secs_in_day / 3600;
    let minute = (secs_in_day % 3600) / 60;
    let second = secs_in_day % 60;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, month, day, hour, minute, second
    )
}

/// Howard Hinnant's `days_from_civil` algorithm, inverted. Returns
/// (year, month, day) in the proleptic Gregorian calendar.
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i32 + (era * 400) as i32;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

/// Stable, in-process identifier for an annotation. Distinct from the
/// PDF object number, which is only assigned at save time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AnnotationId(pub u64);

/// Blend mode for highlight-like annotations. `Multiply` is the PDF default
/// (`/BM /Multiply`) and is what the spec calls for; `Normal` ignores the
/// blend-mode and just paints the colour as-is. `Screen` is provided for
/// users who want a brighter overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlendMode {
    Multiply,
    Normal,
    Screen,
}

impl Default for BlendMode {
    fn default() -> Self {
        BlendMode::Multiply
    }
}

/// One annotation attached to one page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PdfAnnotation {
    pub id: AnnotationId,
    pub page: u32,
    pub kind: AnnotationKind,
    pub author: String,
    pub created: Timestamp,
    pub modified: Timestamp,
    /// Bounding rectangle in page user-space (y-up, origin lower-left).
    pub rect: Rect,
    /// Opacity in [0.0, 1.0]. For highlights this multiplies the colour
    /// against the underlying text so legibility is preserved.
    pub opacity: f32,
    /// Optional free-text comment / popup contents. Empty string = no note.
    pub contents: String,
}

impl PdfAnnotation {
    pub fn new(page: u32, kind: AnnotationKind, rect: Rect) -> Self {
        let now = now_iso8601();
        Self {
            id: AnnotationId(0),
            page,
            kind,
            author: String::new(),
            created: now.clone(),
            modified: now,
            rect,
            opacity: 1.0,
            contents: String::new(),
        }
    }

    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        self.author = author.into();
        self
    }

    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    pub fn with_contents(mut self, contents: impl Into<String>) -> Self {
        self.contents = contents.into();
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AnnotationKind {
    /// Text highlight (multi-color). Rect is the text bounding box.
    Highlight {
        color: Color,
        blend: BlendMode,
    },
    /// Straight underline under a word/line.
    Underline { color: Color },
    /// Squiggly (spell-check style) underline — stored as the rect of the
    /// squiggle band; rendering decomposes the path from the rect + page.
    Squiggly { color: Color },
    /// Strikethrough line.
    Strikethrough { color: Color },
    /// Sticky-note / popup annotation anchored at a point.
    Note {
        position: Point,
        color: Color,
        /// Optional icon style. `None` uses the standard "Note" icon.
        icon: Option<NoteIcon>,
    },
    /// Free-form text placed anywhere on the page ("typewriter").
    FreeText {
        text: String,
        font: String,
        font_size: f64,
        color: Color,
    },
    /// Hand-drawn ink (multiple polylines, one per stroke).
    Ink {
        color: Color,
        width: f64,
        /// Each inner Vec is one stroke (sampled points in page user-space).
        strokes: Vec<Vec<Point>>,
    },
    /// Shape annotations.
    Shape(ShapeAnnotation),
    /// Rubber-stamp.
    Stamp { kind: StampKind },
    /// Visual (drawn/typed/image) signature — distinct from a PKCS#7
    /// digital signature. `Appearance` is opaque; the renderer is
    /// responsible for producing the visual.
    VisualSignature { appearance: SignatureAppearance },
    /// File-attachment annotation (paperclip). Bytes are stored on the
    /// annotation until save time; UI is expected to keep them small.
    FileAttachment {
        position: Point,
        filename: String,
        data: Vec<u8>,
        color: Color,
    },
    /// Redaction overlay. The `applied` flag is set once the underlying
    /// content has been physically removed from the page (a separate
    /// `RedactionEngine` operation); the annotation itself remains as a
    /// visual marker until the next save.
    Redaction { applied: bool },
}

impl AnnotationKind {
    /// PDF `/Subtype` name for this kind, suitable for writing into the
    /// annotation dictionary.
    pub fn subtype_name(&self) -> &'static str {
        match self {
            AnnotationKind::Highlight { .. } => "Highlight",
            AnnotationKind::Underline { .. } => "Underline",
            AnnotationKind::Squiggly { .. } => "Squiggly",
            AnnotationKind::Strikethrough { .. } => "StrikeOut",
            AnnotationKind::Note { .. } => "Text",
            AnnotationKind::FreeText { .. } => "FreeText",
            AnnotationKind::Ink { .. } => "Ink",
            AnnotationKind::Shape(_) => "Square",
            AnnotationKind::Stamp { .. } => "Stamp",
            AnnotationKind::VisualSignature { .. } => "Stamp",
            AnnotationKind::FileAttachment { .. } => "FileAttachment",
            AnnotationKind::Redaction { .. } => "Square",
        }
    }

    /// The most specific subtype for a shape — needed so we can write
    /// `/Subtype /Circle` instead of `/Square` for ovals, etc.
    pub fn shape_specific_subtype(&self) -> Option<&'static str> {
        if let AnnotationKind::Shape(s) = self {
            Some(s.subtype_name())
        } else {
            None
        }
    }
}

/// 2D point in PDF page user-space (y-up, units of 1/72 inch).
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    pub fn distance_to(&self, other: &Point) -> f64 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
}

/// Note / sticky annotation icon name (PDF standard names).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteIcon {
    Comment,
    Key,
    Note,
    Help,
    NewParagraph,
    Paragraph,
    Insert,
    Check,
    Circle,
    Cross,
    Star,
    RightArrow,
    LeftArrow,
    UpArrow,
    DownArrow,
}

impl NoteIcon {
    pub fn pdf_name(self) -> &'static str {
        match self {
            NoteIcon::Comment => "Comment",
            NoteIcon::Key => "Key",
            NoteIcon::Note => "Note",
            NoteIcon::Help => "Help",
            NoteIcon::NewParagraph => "NewParagraph",
            NoteIcon::Paragraph => "Paragraph",
            NoteIcon::Insert => "Insert",
            NoteIcon::Check => "Check",
            NoteIcon::Circle => "Circle",
            NoteIcon::Cross => "Cross",
            NoteIcon::Star => "Star",
            NoteIcon::RightArrow => "RightArrow",
            NoteIcon::LeftArrow => "LeftArrow",
            NoteIcon::UpArrow => "UpArrow",
            NoteIcon::DownArrow => "DownArrow",
        }
    }
}

/// Standard stamp name + custom user-image stamp.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum StampKind {
    Approved,
    Confidential,
    Draft,
    Expired,
    Final,
    NotApproved,
    NotForPublicRelease,
    ForComment,
    ForPublicRelease,
    Reviewed,
    Void,
    /// Custom stamp image. Bytes are the raw image (PNG/JPEG); the
    /// viewer/renderer is expected to embed them in a Form XObject.
    Custom { name: String, image: StampImage },
}

impl StampKind {
    /// Standard PDF stamp `/Name` (as used in `/AP /N` and `/H`).
    pub fn standard_name(&self) -> Option<&'static str> {
        match self {
            StampKind::Approved => Some("Approved"),
            StampKind::Confidential => Some("Confidential"),
            StampKind::Draft => Some("Draft"),
            StampKind::Expired => Some("Expired"),
            StampKind::Final => Some("Final"),
            StampKind::NotApproved => Some("NotApproved"),
            StampKind::NotForPublicRelease => Some("NotForPublicRelease"),
            StampKind::ForComment => Some("ForComment"),
            StampKind::ForPublicRelease => Some("ForPublicRelease"),
            StampKind::Reviewed => Some("Reviewed"),
            StampKind::Void => Some("Void"),
            StampKind::Custom { .. } => None,
        }
    }
}

/// Raw stamp image. We avoid dragging the `image` crate into the viewer
/// just for the data-model side; the renderer/embedder decodes the bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StampImage {
    pub mime: StampImageFormat,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StampImageFormat {
    Png,
    Jpeg,
    RgbaPremultiplied,
}

/// Visual (non-cryptographic) signature — drawn, typed, or image.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SignatureAppearance {
    /// Hand-drawn strokes, same shape as `Ink` but with semantic meaning.
    Drawn {
        color: Color,
        width: f64,
        strokes: Vec<Vec<Point>>,
    },
    /// Typed signature.
    Typed {
        text: String,
        font: String,
        font_size: f64,
        color: Color,
    },
    /// Image-based (e.g. scanned signature).
    Image(StampImage),
}

/// Geometric / shape annotations.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ShapeAnnotation {
    Line {
        start: Point,
        end: Point,
        color: Color,
        width: f64,
        /// `true` draws arrowheads on the line (start and end).
        arrow: ArrowHeads,
    },
    Arrow {
        start: Point,
        end: Point,
        color: Color,
        width: f64,
    },
    Rectangle {
        rect: Rect,
        color: Color,
        width: f64,
        fill: Option<Color>,
    },
    Oval {
        rect: Rect,
        color: Color,
        width: f64,
        fill: Option<Color>,
    },
    Polygon {
        points: Vec<Point>,
        color: Color,
        width: f64,
        fill: Option<Color>,
        closed: bool,
    },
    /// Revision / redline cloud — series of arcs that surround an area.
    Cloud {
        rect: Rect,
        color: Color,
        width: f64,
    },
    /// Speech / callout bubble.
    Callout {
        anchor: Point,
        tail_end: Point,
        bubble_rect: Rect,
        text: String,
        color: Color,
        fill: Option<Color>,
    },
}

impl ShapeAnnotation {
    pub fn subtype_name(&self) -> &'static str {
        match self {
            ShapeAnnotation::Line { .. } => "Line",
            ShapeAnnotation::Arrow { .. } => "Line",
            ShapeAnnotation::Rectangle { .. } => "Square",
            ShapeAnnotation::Oval { .. } => "Circle",
            ShapeAnnotation::Polygon { .. } => "Polygon",
            ShapeAnnotation::Cloud { .. } => "Square",
            ShapeAnnotation::Callout { .. } => "FreeText",
        }
    }
}

/// Arrowhead configuration for line annotations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ArrowHeads {
    pub start: bool,
    pub end: bool,
}

/// Convert a render `Color` (RGBA f32) to a core `Color` (RGB f64) for
/// persistence. The alpha channel is intentionally dropped — PDF colour
/// arrays for annotations are RGB and opacity lives in `/CA`.
pub fn render_to_core_color(c: RenderColor) -> Color {
    Color::new(c.r as f64, c.g as f64, c.b as f64)
}

/// Convert a core `Color` (RGB f64) to a render `Color` (RGBA f32).
pub fn core_to_render_color(c: Color) -> RenderColor {
    RenderColor::rgb(c.r, c.g, c.b)
}
