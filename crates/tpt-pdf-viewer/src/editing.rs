//! Phase 10.3 — interactive editing surface for the viewer.
//!
//! All edits live in an in-memory overlay. Persisting edits back into the
//! PDF on disk is a later phase; this module exposes the data model and
//! the helpers an embedder needs to build annotation, highlight, ink,
//! shape, stamp, typewriter, comment, signature, and form-fill UIs on
//! top of `PdfViewer`.
//!
//! Public surface:
//!
//! - [`EditingOverlay`] — owns every edit a user has made against the
//!   loaded document. Add/remove annotations, ink, shapes, stamps,
//!   typewriter text, signatures, and form-field values; iterate
//!   everything for repaint; serialize for an eventual write-back pass.
//! - [`FormFiller`] — form-field value book. Pairs cleanly with the
//!   read-only [`crate::annotations::form_fields`] walker.
//! - [`TextSelection`] / [`CharacterHit`] — character-level text
//!   selection (built on top of [`tpt_pdf_intelligence::TextExtractor`])
//!   for highlight tools and copy-to-clipboard.
//! - [`PresentationMode`] — minimal fullscreen / presentation-mode shell
//!   (10.5 polish).
//! - [`FileDropEvent`] / [`handle_file_drop`] — wraps the existing
//!   `shell::classify_drop` for an embedder that wants a single entry
//!   point from a winit-style drop event.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::extractor::TextExtractor;

// =====================================================================
// Editing overlay
// =====================================================================

/// Common rect in PDF user-space (origin bottom-left). Pages in the
/// overlay are addressed 1-indexed, matching the rest of the crate.
pub type Rect = [f64; 4];

/// RGB color in `[0, 1]`.
pub type Rgb = [f32; 3];

/// One thing a user has put on top of a page. The overlay is a flat
/// `Vec<OverlayAnnotation>`; rendering iterates in insertion order
/// (z-on-top). The variants mirror the read-only [`crate::Annotation`]
/// enum so the overlay can be reasoned about as a superset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum OverlayAnnotation {
    Highlight {
        page_1_indexed: usize,
        rect: Rect,
        color_rgb: Rgb,
        opacity: f32,
        author: Option<String>,
        contents: Option<String>,
    },
    Underline {
        page_1_indexed: usize,
        rect: Rect,
        color_rgb: Rgb,
        author: Option<String>,
        contents: Option<String>,
    },
    StrikeOut {
        page_1_indexed: usize,
        rect: Rect,
        color_rgb: Rgb,
        author: Option<String>,
        contents: Option<String>,
    },
    Squiggly {
        page_1_indexed: usize,
        rect: Rect,
        color_rgb: Rgb,
        author: Option<String>,
        contents: Option<String>,
    },
    FreeText {
        page_1_indexed: usize,
        rect: Rect,
        text: String,
        font_size: f32,
        color_rgb: Rgb,
        author: Option<String>,
    },
    Ink {
        page_1_indexed: usize,
        rect: Rect,
        strokes: Vec<InkStroke>,
        color_rgb: Rgb,
        width_pt: f32,
        author: Option<String>,
    },
    Shape {
        page_1_indexed: usize,
        rect: Rect,
        kind: ShapeKind,
        stroke_rgb: Rgb,
        fill_rgb: Option<Rgb>,
        stroke_width_pt: f32,
        cloud: bool,
        author: Option<String>,
    },
    Stamp {
        page_1_indexed: usize,
        rect: Rect,
        name: String,
        custom_image: Option<StampImage>,
        author: Option<String>,
    },
    Typewriter {
        page_1_indexed: usize,
        rect: Rect,
        text: String,
        font_size: f32,
        color_rgb: Rgb,
        author: Option<String>,
    },
    Signature {
        page_1_indexed: usize,
        rect: Rect,
        kind: VisualSignatureKind,
        author: Option<String>,
    },
    Comment {
        page_1_indexed: usize,
        /// Optional rect on the page the comment is anchored to. `None`
        /// for page-level comments.
        anchor: Option<Rect>,
        body: String,
        author: String,
        created_at_unix: i64,
        resolved: bool,
        /// IDs of comments that are replies to this one (Phase 10.3
        /// comment panel data model).
        replies: Vec<CommentReply>,
    },
    Callout {
        page_1_indexed: usize,
        anchor: Rect,
        tip: [f64; 2],
        text: String,
        color_rgb: Rgb,
        author: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InkStroke {
    pub points: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StampImage {
    pub width_px: u32,
    pub height_px: u32,
    /// RGBA8 raster, top-to-bottom.
    pub rgba: Vec<u8>,
}

/// Drawing primitive kinds, mirrored from [`crate::ShapeKind`] so the
/// overlay can carry authoring data (cloud, fill, stroke width).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeKind {
    Square,
    Circle,
    Line,
    PolyLine,
    Polygon,
    Arrow,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VisualSignatureKind {
    /// A typed (or pasted) name rendered in a script-like font.
    Typed { font_size_pt: f32 },
    /// A free-form drawn signature captured as ink strokes.
    Drawn { strokes: Vec<InkStroke> },
    /// A user-uploaded signature image (PNG/JPEG bytes decoded to RGBA).
    Image {
        width_px: u32,
        height_px: u32,
        rgba: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommentReply {
    pub id: u64,
    pub body: String,
    pub author: String,
    pub created_at_unix: i64,
}

/// All user edits against a loaded document. Thread-unsafe; embedders
/// that share a viewer across threads should wrap it in `Mutex` or
/// `RwLock`.
#[derive(Debug, Default, Clone)]
pub struct EditingOverlay {
    annotations: Vec<OverlayAnnotation>,
    form_values: HashMap<String, FormValue>,
    next_comment_id: u64,
    presentation: PresentationState,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentationState {
    pub enabled: bool,
    pub loop_pages: bool,
}

impl EditingOverlay {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_annotation(&mut self, a: OverlayAnnotation) -> u64 {
        let id = self.annotations.len() as u64;
        self.annotations.push(a);
        id
    }

    pub fn annotations(&self) -> &[OverlayAnnotation] {
        &self.annotations
    }

    pub fn annotations_on_page(&self, page_1_indexed: usize) -> Vec<&OverlayAnnotation> {
        self.annotations
            .iter()
            .filter(|a| matches_page(a, page_1_indexed))
            .collect()
    }

    pub fn remove_annotation(&mut self, index: usize) -> Option<OverlayAnnotation> {
        if index < self.annotations.len() {
            Some(self.annotations.remove(index))
        } else {
            None
        }
    }

    pub fn clear_page(&mut self, page_1_indexed: usize) {
        self.annotations
            .retain(|a| !matches_page(a, page_1_indexed));
    }

    pub fn clear_all(&mut self) {
        self.annotations.clear();
        self.form_values.clear();
    }

    pub fn set_form_value(&mut self, field: impl Into<String>, value: FormValue) {
        self.form_values.insert(field.into(), value);
    }

    pub fn form_value(&self, field: &str) -> Option<&FormValue> {
        self.form_values.get(field)
    }

    pub fn form_values(&self) -> &HashMap<String, FormValue> {
        &self.form_values
    }

    pub fn clear_form_value(&mut self, field: &str) {
        self.form_values.remove(field);
    }

    pub fn next_comment_id(&mut self) -> u64 {
        let id = self.next_comment_id;
        self.next_comment_id += 1;
        id
    }

    pub fn presentation(&self) -> PresentationState {
        self.presentation
    }

    pub fn enter_presentation(&mut self) {
        self.presentation.enabled = true;
    }

    pub fn exit_presentation(&mut self) {
        self.presentation.enabled = false;
    }

    pub fn set_presentation_loop(&mut self, yes: bool) {
        self.presentation.loop_pages = yes;
    }

    /// All comments, ordered by `created_at_unix`. Comments on the same
    /// page are emitted in insertion order.
    pub fn comments(&self) -> Vec<&OverlayAnnotation> {
        let mut out: Vec<&OverlayAnnotation> = self
            .annotations
            .iter()
            .filter(|a| matches!(a, OverlayAnnotation::Comment { .. }))
            .collect();
        out.sort_by_key(|a| {
            if let OverlayAnnotation::Comment {
                created_at_unix, ..
            } = a
            {
                *created_at_unix
            } else {
                0
            }
        });
        out
    }

    /// Comments that are not yet marked resolved.
    pub fn open_comments(&self) -> Vec<&OverlayAnnotation> {
        self.comments()
            .into_iter()
            .filter(|a| {
                if let OverlayAnnotation::Comment { resolved, .. } = a {
                    !resolved
                } else {
                    false
                }
            })
            .collect()
    }
}

/// Standard stamp names offered by the built-in stamp library. Stamps
/// created with [`OverlayAnnotation::library_stamp`] must use one of these.
pub const STAMP_LIBRARY: &[&str] = &[
    "Approved",
    "Not Approved",
    "Draft",
    "Final",
    "Confidential",
    "For Comment",
    "Received",
    "Reviewed",
    "Rejected",
    "Void",
];

/// Filter for the comment review panel. `None` fields match everything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommentFilter {
    pub author: Option<String>,
    pub page_1_indexed: Option<usize>,
    pub resolved: Option<bool>,
}

/// One row in the comment review panel. `index` is the annotation index,
/// which is the handle used by the other comment operations.
#[derive(Debug, Clone, PartialEq)]
pub struct CommentRow {
    pub index: usize,
    pub page_1_indexed: usize,
    /// Anchor rect for jump-to-location; `None` for page-level comments.
    pub anchor: Option<Rect>,
    pub author: String,
    pub body: String,
    pub created_at_unix: i64,
    pub resolved: bool,
    pub reply_count: usize,
}

impl OverlayAnnotation {
    /// A stamp using one of the names in [`STAMP_LIBRARY`]. Returns `None`
    /// for names outside the library.
    pub fn library_stamp(
        page_1_indexed: usize,
        rect: Rect,
        name: &str,
        author: Option<String>,
    ) -> Option<Self> {
        STAMP_LIBRARY
            .contains(&name)
            .then(|| OverlayAnnotation::Stamp {
                page_1_indexed,
                rect,
                name: name.to_string(),
                custom_image: None,
                author,
            })
    }
}

impl EditingOverlay {
    /// Add a comment and return its annotation index (the comment handle).
    pub fn add_comment(
        &mut self,
        page_1_indexed: usize,
        anchor: Option<Rect>,
        body: impl Into<String>,
        author: impl Into<String>,
        created_at_unix: i64,
    ) -> usize {
        self.annotations.push(OverlayAnnotation::Comment {
            page_1_indexed,
            anchor,
            body: body.into(),
            author: author.into(),
            created_at_unix,
            resolved: false,
            replies: Vec::new(),
        });
        self.annotations.len() - 1
    }

    /// Append a reply to the comment at `index`. Returns the new reply id,
    /// or `None` if `index` is not a comment.
    pub fn add_comment_reply(
        &mut self,
        index: usize,
        body: impl Into<String>,
        author: impl Into<String>,
        created_at_unix: i64,
    ) -> Option<u64> {
        let id = self.next_comment_id();
        match self.annotations.get_mut(index)? {
            OverlayAnnotation::Comment { replies, .. } => {
                replies.push(CommentReply {
                    id,
                    body: body.into(),
                    author: author.into(),
                    created_at_unix,
                });
                Some(id)
            }
            _ => None,
        }
    }

    /// Mark the comment at `index` resolved or open. Returns `false` if
    /// `index` is not a comment.
    pub fn set_comment_resolved(&mut self, index: usize, resolved: bool) -> bool {
        match self.annotations.get_mut(index) {
            Some(OverlayAnnotation::Comment { resolved: r, .. }) => {
                *r = resolved;
                true
            }
            _ => false,
        }
    }

    /// Comment review panel rows, oldest first, after applying `filter`.
    pub fn comment_panel(&self, filter: &CommentFilter) -> Vec<CommentRow> {
        let mut rows: Vec<CommentRow> = self
            .annotations
            .iter()
            .enumerate()
            .filter_map(|(index, a)| match a {
                OverlayAnnotation::Comment {
                    page_1_indexed,
                    anchor,
                    body,
                    author,
                    created_at_unix,
                    resolved,
                    replies,
                } => Some(CommentRow {
                    index,
                    page_1_indexed: *page_1_indexed,
                    anchor: *anchor,
                    author: author.clone(),
                    body: body.clone(),
                    created_at_unix: *created_at_unix,
                    resolved: *resolved,
                    reply_count: replies.len(),
                }),
                _ => None,
            })
            .filter(|row| {
                filter.author.as_deref().is_none_or(|a| row.author == a)
                    && filter
                        .page_1_indexed
                        .is_none_or(|p| row.page_1_indexed == p)
                    && filter.resolved.is_none_or(|r| row.resolved == r)
            })
            .collect();
        rows.sort_by_key(|r| (r.created_at_unix, r.index));
        rows
    }

    /// Where the panel should jump for the comment at `index`: its page and
    /// anchor rect (`None` anchor means the top of the page).
    pub fn comment_jump_target(&self, index: usize) -> Option<(usize, Option<Rect>)> {
        match self.annotations.get(index)? {
            OverlayAnnotation::Comment {
                page_1_indexed,
                anchor,
                ..
            } => Some((*page_1_indexed, *anchor)),
            _ => None,
        }
    }
}

fn matches_page(a: &OverlayAnnotation, page_1_indexed: usize) -> bool {
    match a {
        OverlayAnnotation::Highlight {
            page_1_indexed: p, ..
        }
        | OverlayAnnotation::Underline {
            page_1_indexed: p, ..
        }
        | OverlayAnnotation::StrikeOut {
            page_1_indexed: p, ..
        }
        | OverlayAnnotation::Squiggly {
            page_1_indexed: p, ..
        }
        | OverlayAnnotation::FreeText {
            page_1_indexed: p, ..
        }
        | OverlayAnnotation::Ink {
            page_1_indexed: p, ..
        }
        | OverlayAnnotation::Shape {
            page_1_indexed: p, ..
        }
        | OverlayAnnotation::Stamp {
            page_1_indexed: p, ..
        }
        | OverlayAnnotation::Typewriter {
            page_1_indexed: p, ..
        }
        | OverlayAnnotation::Signature {
            page_1_indexed: p, ..
        }
        | OverlayAnnotation::Callout {
            page_1_indexed: p, ..
        } => *p == page_1_indexed,
        OverlayAnnotation::Comment {
            page_1_indexed: p,
            anchor,
            ..
        } => *p == page_1_indexed || anchor.is_none(),
    }
}

/// Form-field value book. `FormFiller` is a thin wrapper around
/// `EditingOverlay::set_form_value` that pairs with the read-only
/// [`crate::annotations::form_fields`] walker to build a fillable
/// form UI.
#[derive(Debug, Default, Clone)]
pub struct FormFiller {
    values: HashMap<String, FormValue>,
}

impl OverlayAnnotation {
    /// 1-indexed page this annotation lives on. Used by
    /// `persist_overlay` to map an annotation back to a page dict.
    pub fn page_1_indexed(&self) -> usize {
        match self {
            OverlayAnnotation::Highlight { page_1_indexed, .. }
            | OverlayAnnotation::Underline { page_1_indexed, .. }
            | OverlayAnnotation::StrikeOut { page_1_indexed, .. }
            | OverlayAnnotation::Squiggly { page_1_indexed, .. }
            | OverlayAnnotation::FreeText { page_1_indexed, .. }
            | OverlayAnnotation::Ink { page_1_indexed, .. }
            | OverlayAnnotation::Shape { page_1_indexed, .. }
            | OverlayAnnotation::Stamp { page_1_indexed, .. }
            | OverlayAnnotation::Typewriter { page_1_indexed, .. }
            | OverlayAnnotation::Signature { page_1_indexed, .. }
            | OverlayAnnotation::Callout { page_1_indexed, .. }
            | OverlayAnnotation::Comment { page_1_indexed, .. } => *page_1_indexed,
        }
    }
}

impl FormFiller {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_text(&mut self, field: impl Into<String>, text: impl Into<String>) {
        self.values
            .insert(field.into(), FormValue::Text(text.into()));
    }

    pub fn set_checked(&mut self, field: impl Into<String>, on: bool) {
        self.values.insert(field.into(), FormValue::Checkbox(on));
    }

    pub fn set_choice(&mut self, field: impl Into<String>, choice: impl Into<String>) {
        self.values
            .insert(field.into(), FormValue::Choice(choice.into()));
    }

    pub fn set_choice_index(&mut self, field: impl Into<String>, index: usize) {
        self.values
            .insert(field.into(), FormValue::ChoiceIndex(index));
    }

    pub fn set_radio(&mut self, field: impl Into<String>, option: impl Into<String>) {
        self.values
            .insert(field.into(), FormValue::Radio(option.into()));
    }

    pub fn get(&self, field: &str) -> Option<&FormValue> {
        self.values.get(field)
    }

    pub fn into_values(self) -> HashMap<String, FormValue> {
        self.values
    }
}

/// Typed value for a single form field. Mirrors the common PDF form
/// widgets so callers don't have to keep raw strings around.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FormValue {
    Text(String),
    Checkbox(bool),
    Choice(String),
    ChoiceIndex(usize),
    Radio(String),
}

/// Field-by-field fill: take the read-only widgets from
/// [`crate::annotations::form_fields`] and apply a [`FormFiller`] in
/// document order. Returns the number of fields actually changed.
///
/// Note: this is an in-memory apply step only — write-back into the
/// PDF on disk is a later phase.
pub fn fill_form(doc: &PdfDocument, filler: &FormFiller) -> usize {
    use crate::annotations::{form_fields, Annotation};
    let widgets = form_fields(doc);
    let mut count = 0;
    for w in widgets {
        if let Annotation::Widget { field_name, .. } = w {
            if filler.get(&field_name).is_some() {
                count += 1;
            }
        }
    }
    count
}

/// Build the per-field tab order for a form, in document order, ready
/// to feed to a UI that wants to wire `Tab` keys to widgets.
pub fn form_tab_order(doc: &PdfDocument) -> Vec<String> {
    use crate::annotations::{form_fields, Annotation};
    let mut out: Vec<(usize, f64, String)> = Vec::new();
    for w in form_fields(doc) {
        if let Annotation::Widget {
            page_1_indexed,
            rect,
            field_name,
            ..
        } = w
        {
            out.push((page_1_indexed, rect[1], field_name));
        }
    }
    out.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
    });
    out.into_iter().map(|(_, _, name)| name).collect()
}

// =====================================================================
// Text selection / copy-to-clipboard
// =====================================================================

/// One character on a page, with a rect in PDF user space and a
/// running offset into the page's concatenated extracted text.
#[derive(Debug, Clone, PartialEq)]
pub struct CharacterHit {
    /// 0-indexed offset into the page's extracted text.
    pub char_offset: usize,
    /// The character.
    pub ch: char,
    /// Rect `[x1, y1, x2, y2]` in PDF user space, in points.
    pub rect: Rect,
}

/// A character-level selection across one page. Build with
/// [`select_text_on_page`]; convert back to a UTF-8 string for the
/// clipboard with [`Selection::to_string`].
#[derive(Debug, Clone)]
pub struct TextSelection {
    /// Page the selection lives on (1-indexed).
    pub page_1_indexed: usize,
    /// First character offset (inclusive).
    pub start: usize,
    /// Last character offset (exclusive).
    pub end: usize,
    /// Pre-extracted characters on this page, so `to_string` doesn't
    /// re-run the extractor.
    chars: Vec<CharacterHit>,
}

impl TextSelection {
    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    #[allow(clippy::inherent_to_string)]
    pub fn to_string(&self) -> String {
        if self.chars.is_empty() {
            return String::new();
        }
        let start = self.start.min(self.chars.len());
        let end = self.end.min(self.chars.len()).max(start);
        self.chars[start..end].iter().map(|c| c.ch).collect()
    }

    /// Bounding rect of the entire selection. Multiple lines collapse
    /// to a single union rect.
    pub fn bounding_rect(&self) -> Option<Rect> {
        if self.is_empty() || self.chars.is_empty() {
            return None;
        }
        let start = self.start.min(self.chars.len());
        let end = self.end.min(self.chars.len()).max(start);
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for c in &self.chars[start..end] {
            min_x = min_x.min(c.rect[0]);
            min_y = min_y.min(c.rect[1]);
            max_x = max_x.max(c.rect[2]);
            max_y = max_y.max(c.rect[3]);
        }
        Some([min_x, min_y, max_x, max_y])
    }
}

/// Select characters on a page within a click-and-drag rectangle.
/// The result is normalized so `start <= end`; an empty selection has
/// `start == end`.
///
/// The implementation uses the read-only [`TextExtractor`] to compute
/// block-level bounding boxes; each character is approximated as one
/// advance-width slot. This is good enough for "highlight this
/// passage" / "copy this string" but is *not* glyph-perfect — a real
/// viewer with a glyph cache can do better later.
pub fn select_text_on_page(
    doc: &PdfDocument,
    page_1_indexed: usize,
    drag_rect: Rect,
) -> PdfResult<TextSelection> {
    let extractor = TextExtractor::new();
    let page = doc
        .get_page(page_1_indexed)
        .map_err(|e| tpt_pdf_core::PdfError::Render(format!("select_text: {e}")))?;
    let blocks = extractor
        .extract_text_blocks(&page, doc)
        .map_err(|e| tpt_pdf_core::PdfError::Render(format!("select_text: {e}")))?;

    let mut chars: Vec<CharacterHit> = Vec::new();
    let mut offset = 0usize;
    let drag = normalize_rect(drag_rect);

    for block in &blocks {
        let block_rect = [block.bbox.x1, block.bbox.y1, block.bbox.x2, block.bbox.y2];
        if !rects_intersect(block_rect, drag) {
            offset += block.text.chars().count();
            continue;
        }
        let line_w = (block.bbox.x2 - block.bbox.x1).max(1.0);
        let line_h = (block.bbox.y2 - block.bbox.y1)
            .max(block.font_size)
            .max(1.0);
        for ch in block.text.chars() {
            let char_x1 =
                block.bbox.x1 + (offset as f64 / block.text.chars().count().max(1) as f64) * line_w;
            let char_x2 = char_x1 + line_w / block.text.chars().count().max(1) as f64;
            let char_y1 = block.bbox.y1;
            let char_y2 = block.bbox.y1 + line_h;
            let cr = [char_x1, char_y1, char_x2, char_y2];
            if rects_intersect(cr, drag) {
                chars.push(CharacterHit {
                    char_offset: offset,
                    ch,
                    rect: cr,
                });
            }
            offset += 1;
        }
    }

    if chars.is_empty() {
        return Ok(TextSelection {
            page_1_indexed,
            start: 0,
            end: 0,
            chars,
        });
    }
    let start = chars.first().map(|c| c.char_offset).unwrap_or(0);
    let end = chars.last().map(|c| c.char_offset + 1).unwrap_or(0);
    Ok(TextSelection {
        page_1_indexed,
        start,
        end,
        chars,
    })
}

/// Walk every page and collect every character hit so an embedder can
/// build a single-document text-search index. Useful for hit testing.
pub fn character_index(doc: &PdfDocument) -> Vec<(usize, CharacterHit)> {
    let extractor = TextExtractor::new();
    let mut out = Vec::new();
    for page_idx in 0..doc.page_count() {
        let page_no = page_idx + 1;
        let page = match doc.get_page(page_no) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let blocks = match extractor.extract_text_blocks(&page, doc) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let mut offset = 0usize;
        for block in &blocks {
            for ch in block.text.chars() {
                let n = block.text.chars().count().max(1);
                let w = (block.bbox.x2 - block.bbox.x1).max(0.0);
                let h = (block.bbox.y2 - block.bbox.y1)
                    .max(block.font_size)
                    .max(1.0);
                let char_w = w / n as f64;
                let idx_in_block = offset;
                let char_x1 = block.bbox.x1 + (idx_in_block as f64) * char_w;
                let cr = [char_x1, block.bbox.y1, char_x1 + char_w, block.bbox.y1 + h];
                out.push((
                    page_no,
                    CharacterHit {
                        char_offset: offset,
                        ch,
                        rect: cr,
                    },
                ));
                offset += 1;
            }
        }
    }
    out
}

fn normalize_rect(r: Rect) -> Rect {
    [
        r[0].min(r[2]),
        r[1].min(r[3]),
        r[0].max(r[2]),
        r[1].max(r[3]),
    ]
}

fn rects_intersect(a: Rect, b: Rect) -> bool {
    let an = normalize_rect(a);
    let bn = normalize_rect(b);
    an[0] <= bn[2] && bn[0] <= an[2] && an[1] <= bn[3] && bn[1] <= an[3]
}

// =====================================================================
// Presentation mode shell
// =====================================================================

/// Minimal fullscreen / presentation-mode shell. Embedders drive the
/// actual fullscreen transition via the host window system; this type
/// just tracks the state the rest of the viewer needs (looping, what
/// page we're on, whether to hide chrome).
#[derive(Debug, Clone)]
pub struct PresentationMode {
    page_1_indexed: usize,
    page_count: usize,
    state: PresentationState,
}

impl PresentationMode {
    pub fn new(page_count: usize) -> Self {
        let pc = page_count.max(1);
        Self {
            page_1_indexed: pc.min(1),
            page_count: pc,
            state: PresentationState {
                enabled: false,
                loop_pages: false,
            },
        }
    }

    pub fn enter(&mut self) {
        self.state.enabled = true;
    }

    pub fn exit(&mut self) {
        self.state.enabled = false;
    }

    pub fn is_active(&self) -> bool {
        self.state.enabled
    }

    pub fn current_page(&self) -> usize {
        self.page_1_indexed
    }

    pub fn set_loop(&mut self, loop_pages: bool) {
        self.state.loop_pages = loop_pages;
    }

    pub fn looping(&self) -> bool {
        self.state.loop_pages
    }

    /// Advance one slide. Returns `true` if a slide change happened,
    /// `false` if we hit the end (and are not looping).
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> bool {
        if !self.state.enabled {
            return false;
        }
        if self.page_1_indexed >= self.page_count {
            if self.state.loop_pages {
                self.page_1_indexed = 1;
                true
            } else {
                false
            }
        } else {
            self.page_1_indexed += 1;
            true
        }
    }

    pub fn previous(&mut self) -> bool {
        if !self.state.enabled {
            return false;
        }
        if self.page_1_indexed <= 1 {
            if self.state.loop_pages {
                self.page_1_indexed = self.page_count;
                true
            } else {
                false
            }
        } else {
            self.page_1_indexed -= 1;
            true
        }
    }

    pub fn goto(&mut self, page_1_indexed: usize) -> bool {
        if (1..=self.page_count).contains(&page_1_indexed) {
            self.page_1_indexed = page_1_indexed;
            true
        } else {
            false
        }
    }
}

// =====================================================================
// Drag-and-drop event wiring
// =====================================================================

/// One dropped path payload. Mirrors winit's `WindowEvent::FileDrop`
/// item without depending on winit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDropEvent {
    pub payload: String,
}

impl FileDropEvent {
    pub fn new(payload: impl Into<String>) -> Self {
        Self {
            payload: payload.into(),
        }
    }
}

/// Result of feeding a winit-style drop payload to the viewer.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum FileDropOutcome {
    /// The drop was a PDF; the embedder should load it.
    Open(tpt_pdf_core::PdfDocument, std::path::PathBuf),
    /// The drop was a recognised non-PDF.
    NonPdf(std::path::PathBuf),
    /// The drop was junk and should be ignored.
    Ignored,
}

/// Convenience: classify a single [`FileDropEvent`] and (for paths
/// that look like one) attempt to open the PDF on disk.
pub fn handle_file_drop(event: &FileDropEvent) -> FileDropOutcome {
    use crate::shell::{classify_drop, open_dropped_path, DropKind};
    match classify_drop(&event.payload) {
        DropKind::Pdf(path) => match open_dropped_path(&path) {
            Ok(doc) => FileDropOutcome::Open(doc, path),
            Err(_) => FileDropOutcome::NonPdf(path),
        },
        DropKind::FileUri(path) => match open_dropped_path(&path) {
            Ok(doc) => FileDropOutcome::Open(doc, path),
            Err(_) => FileDropOutcome::NonPdf(path),
        },
        DropKind::NonPdf(path) => FileDropOutcome::NonPdf(path),
        DropKind::Bytes | DropKind::Unknown => FileDropOutcome::Ignored,
    }
}

/// Batch version of [`handle_file_drop`].
pub fn handle_file_drops(events: &[FileDropEvent]) -> Vec<FileDropOutcome> {
    events.iter().map(handle_file_drop).collect()
}

// =====================================================================
// Screen-reader / accessibility summary
// =====================================================================

/// One heading extracted from the page's text blocks. Headings are
/// tagged heuristically by font-size jumps; the embedder can override
/// or post-process.
#[derive(Debug, Clone, PartialEq)]
pub struct AccessibleHeading {
    pub level: u8,
    pub text: String,
    pub rect: Rect,
    pub page_1_indexed: usize,
}

/// Flat screen-reader summary of a page, in reading order. Used by
/// embedders feeding a TTS / accessibility framework.
///
/// This is a *summary*, not a tagged structure tree: PDF/UA's full
/// structure-tree machinery is wired into `tpt-pdf-generation`'s
/// `make_accessible` (which mutates the document), while
/// [`build_accessible_summary`] is the read-only mirror that the
/// in-viewer screen reader can use without rewriting the file.
#[derive(Debug, Clone)]
pub struct AccessibleSummary {
    pub page_1_indexed: usize,
    pub headings: Vec<AccessibleHeading>,
    pub body_text: String,
    pub link_count: usize,
}

/// Build a screen-reader-friendly summary of one page.
pub fn build_accessible_summary(
    doc: &PdfDocument,
    page_1_indexed: usize,
) -> PdfResult<AccessibleSummary> {
    let extractor = TextExtractor::new();
    let page = doc
        .get_page(page_1_indexed)
        .map_err(|e| tpt_pdf_core::PdfError::Render(format!("accessible_summary: {e}")))?;
    let blocks = extractor
        .extract_text_blocks(&page, doc)
        .map_err(|e| tpt_pdf_core::PdfError::Render(format!("accessible_summary: {e}")))?;
    let mut body = String::new();
    let mut headings = Vec::new();
    for b in &blocks {
        body.push_str(&b.text);
        body.push('\n');
        if b.font_size >= 24.0 {
            headings.push(AccessibleHeading {
                level: 1,
                text: b.text.clone(),
                rect: [b.bbox.x1, b.bbox.y1, b.bbox.x2, b.bbox.y2],
                page_1_indexed,
            });
        } else if b.font_size >= 18.0 {
            headings.push(AccessibleHeading {
                level: 2,
                text: b.text.clone(),
                rect: [b.bbox.x1, b.bbox.y1, b.bbox.x2, b.bbox.y2],
                page_1_indexed,
            });
        }
    }
    let link_count = crate::navigation::links_on_page(doc, page_1_indexed).len();
    Ok(AccessibleSummary {
        page_1_indexed,
        headings,
        body_text: body,
        link_count,
    })
}

// PdfResult alias kept private to the module to avoid leaking types.
use tpt_pdf_core::PdfResult;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_push_and_remove() {
        let mut ov = EditingOverlay::new();
        let id = ov.push_annotation(OverlayAnnotation::Highlight {
            page_1_indexed: 1,
            rect: [0.0, 0.0, 10.0, 10.0],
            color_rgb: [1.0, 0.8, 0.0],
            opacity: 0.4,
            author: Some("me".into()),
            contents: None,
        });
        assert_eq!(id, 0);
        assert_eq!(ov.annotations().len(), 1);
        assert_eq!(ov.annotations_on_page(1).len(), 1);
        assert_eq!(ov.annotations_on_page(2).len(), 0);
        let popped = ov.remove_annotation(0);
        assert!(popped.is_some());
        assert!(ov.annotations().is_empty());
    }

    #[test]
    fn overlay_clear_page_keeps_other_pages() {
        let mut ov = EditingOverlay::new();
        ov.push_annotation(OverlayAnnotation::Highlight {
            page_1_indexed: 1,
            rect: [0.0, 0.0, 1.0, 1.0],
            color_rgb: [1.0, 0.0, 0.0],
            opacity: 1.0,
            author: None,
            contents: None,
        });
        ov.push_annotation(OverlayAnnotation::Highlight {
            page_1_indexed: 2,
            rect: [0.0, 0.0, 1.0, 1.0],
            color_rgb: [1.0, 0.0, 0.0],
            opacity: 1.0,
            author: None,
            contents: None,
        });
        ov.clear_page(1);
        assert_eq!(ov.annotations().len(), 1);
        assert_eq!(ov.annotations_on_page(2).len(), 1);
    }

    #[test]
    fn form_filler_basic_round_trip() {
        let mut ff = FormFiller::new();
        ff.set_text("email", "hi@example.com");
        ff.set_checked("agree", true);
        ff.set_choice("country", "NZ");
        assert_eq!(
            ff.get("email"),
            Some(&FormValue::Text("hi@example.com".into()))
        );
        assert_eq!(ff.get("agree"), Some(&FormValue::Checkbox(true)));
        assert_eq!(ff.get("country"), Some(&FormValue::Choice("NZ".into())));
    }

    #[test]
    fn presentation_mode_walks_pages() {
        let mut p = PresentationMode::new(3);
        assert!(!p.is_active());
        p.enter();
        assert!(p.is_active());
        assert_eq!(p.current_page(), 1);
        assert!(p.next());
        assert_eq!(p.current_page(), 2);
        assert!(p.next());
        assert_eq!(p.current_page(), 3);
        assert!(!p.next()); // at end, not looping
        assert_eq!(p.current_page(), 3);
        p.set_loop(true);
        assert!(p.next()); // wraps to 1
        assert_eq!(p.current_page(), 1);
    }

    #[test]
    fn presentation_mode_goto_validates_range() {
        let mut p = PresentationMode::new(2);
        p.enter();
        assert!(p.goto(2));
        assert!(!p.goto(99));
    }

    #[test]
    fn file_drop_classifier_handles_empty() {
        let ev = FileDropEvent::new("");
        match handle_file_drop(&ev) {
            FileDropOutcome::Ignored => {}
            other => panic!("expected Ignored, got {other:?}"),
        }
    }

    #[test]
    fn text_selection_normalizes_empty_drag() {
        let bytes = {
            let mut doc = lopdf::Document::with_version("1.4");
            let pages_id = doc.new_object_id();
            let content = b"BT /F1 12 Tf 50 700 Td (hello world) Tj ET".to_vec();
            let content_id = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), content));
            let mut font = lopdf::Dictionary::new();
            font.set("Type", lopdf::Object::Name(b"Font".to_vec()));
            font.set("Subtype", lopdf::Object::Name(b"Type1".to_vec()));
            font.set("BaseFont", lopdf::Object::Name(b"Helvetica".to_vec()));
            let font_id = doc.add_object(lopdf::Object::Dictionary(font));
            let mut fonts = lopdf::Dictionary::new();
            fonts.set("F1", lopdf::Object::Reference(font_id));
            let mut resources = lopdf::Dictionary::new();
            resources.set("Font", lopdf::Object::Dictionary(fonts));
            let mut page = lopdf::Dictionary::new();
            page.set("Type", lopdf::Object::Name(b"Page".to_vec()));
            page.set("Parent", lopdf::Object::Reference(pages_id));
            page.set(
                "MediaBox",
                lopdf::Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
            );
            page.set("Resources", lopdf::Object::Dictionary(resources));
            page.set("Contents", lopdf::Object::Reference(content_id));
            let page_id = doc.add_object(lopdf::Object::Dictionary(page));
            let mut pages_dict = lopdf::Dictionary::new();
            pages_dict.set("Type", lopdf::Object::Name(b"Pages".to_vec()));
            pages_dict.set(
                "Kids",
                lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
            );
            pages_dict.set("Count", lopdf::Object::Integer(1));
            doc.objects
                .insert(pages_id, lopdf::Object::Dictionary(pages_dict));
            let mut catalog = lopdf::Dictionary::new();
            catalog.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
            catalog.set("Pages", lopdf::Object::Reference(pages_id));
            let cid = doc.add_object(lopdf::Object::Dictionary(catalog));
            doc.trailer.set("Root", lopdf::Object::Reference(cid));
            let mut buf = Vec::new();
            doc.save_to(&mut buf).unwrap();
            buf
        };
        let doc = PdfDocument::load(&bytes).unwrap();
        let sel = select_text_on_page(&doc, 1, [-1000.0, -1000.0, 1000.0, 1000.0]).unwrap();
        assert_eq!(sel.page_1_indexed, 1);
        let s = sel.to_string();
        assert!(s.contains("hello") || s.contains("world"));
    }
}

/// Write form values into the AcroForm field dictionaries of `doc` and return
/// the result as a new [`PdfDocument`].
///
/// Each field dictionary whose `/T` matches a key in `filler` (either the
/// partial name or the dotted fully-qualified name built from `/Parent`
/// ancestors) gets its `/V` set:
/// - `Text` and `Choice` become text strings (UTF-16BE when non-ASCII),
/// - `Radio` becomes a name,
/// - `Checkbox(true)` becomes `/Yes` and `Checkbox(false)` becomes `/Off`,
/// - `ChoiceIndex(i)` becomes the i-th `/Opt` entry as a text string.
///
/// `/NeedAppearances` is set on the AcroForm so viewers regenerate widget
/// appearances. Widget appearance streams (`/AP`) are not rebuilt here.
///
/// The input is not modified. The returned document is serialised and
/// re-parsed, so it is independent of `doc`. As with [`PdfDocument::save`],
/// the output keeps the trailer `/Encrypt` entry if `doc` had one.
pub fn write_form_fields_to_pdf(doc: &PdfDocument, filler: &FormFiller) -> PdfResult<PdfDocument> {
    use tpt_pdf_core::PdfError;

    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| PdfError::Parse("No inner document".into()))?;
    let mut lo = inner.clone();

    let field_ids: Vec<lopdf::ObjectId> = lo
        .objects
        .iter()
        .filter(|(_, obj)| obj.as_dict().map(|d| d.get(b"T").is_ok()).unwrap_or(false))
        .map(|(id, _)| *id)
        .collect();

    for id in field_ids {
        let dict = match lo.get_object(id).and_then(|o| o.as_dict()) {
            Ok(d) => d.clone(),
            Err(_) => continue,
        };
        let partial = match dict.get(b"T").ok().and_then(|t| t.as_str().ok()) {
            Some(t) => String::from_utf8_lossy(t).into_owned(),
            None => continue,
        };
        let full = fully_qualified_name(&lo, &dict, &partial);
        let Some(value) = filler.get(&full).or_else(|| filler.get(&partial)).cloned() else {
            continue;
        };
        let new_v = form_value_to_object(&lo, &dict, &value);
        if let Ok(d) = lo.get_object_mut(id).and_then(|o| o.as_dict_mut()) {
            d.set("V", new_v);
        }
    }

    // Ask viewers to regenerate widget appearances.
    if let Some(acro_id) = catalog_acroform_id(&lo) {
        if let Ok(d) = lo.get_object_mut(acro_id).and_then(|o| o.as_dict_mut()) {
            d.set("NeedAppearances", lopdf::Object::Boolean(true));
        }
    }

    let mut buf = Vec::new();
    lo.save_to(&mut buf).map_err(PdfError::Io)?;
    PdfDocument::load(&buf)
}

/// Dotted name built from `/T` of the field and its `/Parent` ancestors.
fn fully_qualified_name(lo: &lopdf::Document, dict: &lopdf::Dictionary, partial: &str) -> String {
    let mut parts = vec![partial.to_string()];
    let mut parent = dict.get(b"Parent").ok().and_then(|p| p.as_reference().ok());
    let mut hops = 0;
    while let Some(pid) = parent {
        hops += 1;
        if hops > 64 {
            break;
        }
        let Ok(pdict) = lo.get_object(pid).and_then(|o| o.as_dict()) else {
            break;
        };
        if let Ok(t) = pdict.get(b"T").and_then(|t| t.as_str()) {
            parts.push(String::from_utf8_lossy(t).into_owned());
        }
        parent = pdict
            .get(b"Parent")
            .ok()
            .and_then(|p| p.as_reference().ok());
    }
    parts.reverse();
    parts.join(".")
}

fn form_value_to_object(
    lo: &lopdf::Document,
    dict: &lopdf::Dictionary,
    value: &FormValue,
) -> lopdf::Object {
    use lopdf::{Object, StringFormat};
    let text_string = |s: &str| -> Object {
        if s.is_ascii() {
            Object::String(s.as_bytes().to_vec(), StringFormat::Literal)
        } else {
            let mut bytes = vec![0xFE, 0xFF];
            for unit in s.encode_utf16() {
                bytes.extend_from_slice(&unit.to_be_bytes());
            }
            Object::String(bytes, StringFormat::Literal)
        }
    };
    match value {
        FormValue::Text(s) | FormValue::Choice(s) => text_string(s),
        FormValue::Radio(s) => Object::Name(s.as_bytes().to_vec()),
        FormValue::Checkbox(on) => Object::Name(if *on {
            b"Yes".to_vec()
        } else {
            b"Off".to_vec()
        }),
        FormValue::ChoiceIndex(i) => {
            let opts: Vec<Object> = match dict.get(b"Opt").ok() {
                Some(Object::Array(a)) => a.clone(),
                Some(Object::Reference(id)) => lo
                    .get_object(*id)
                    .ok()
                    .and_then(|o| o.as_array().ok())
                    .cloned()
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            let entry = opts.get(*i).map(|o| match o {
                // [export display] pairs: the export value is first.
                Object::Array(pair) => pair.first().cloned().unwrap_or(Object::Null),
                other => other.clone(),
            });
            match entry.and_then(|o| o.as_str().ok().map(|s| s.to_vec())) {
                Some(bytes) => Object::String(bytes, StringFormat::Literal),
                None => text_string(&i.to_string()),
            }
        }
    }
}

fn catalog_acroform_id(lo: &lopdf::Document) -> Option<lopdf::ObjectId> {
    let root = lo.trailer.get(b"Root").ok()?.as_reference().ok()?;
    let catalog = lo.get_object(root).ok()?.as_dict().ok()?;
    catalog.get(b"AcroForm").ok()?.as_reference().ok()
}

#[cfg(test)]
mod form_writeback_tests {
    use super::*;
    use crate::annotations::{form_fields, Annotation};
    use lopdf::{Dictionary, Document, Object};

    /// One page with one text widget named "email" (value "old").
    fn form_pdf() -> Vec<u8> {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut widget = Dictionary::new();
        widget.set("Type", Object::Name(b"Annot".to_vec()));
        widget.set("Subtype", Object::Name(b"Widget".to_vec()));
        widget.set(
            "Rect",
            Object::Array(vec![10.into(), 10.into(), 200.into(), 30.into()]),
        );
        widget.set("T", Object::string_literal("email"));
        widget.set("FT", Object::Name(b"Tx".to_vec()));
        widget.set("V", Object::string_literal("old"));
        let widget_id = doc.add_object(Object::Dictionary(widget));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 300.into(), 300.into()]),
        );
        page.set("Annots", Object::Array(vec![Object::Reference(widget_id)]));
        let page_id = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        pages.set("Count", 1);
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut acro = Dictionary::new();
        acro.set("Fields", Object::Array(vec![Object::Reference(widget_id)]));
        let acro_id = doc.add_object(Object::Dictionary(acro));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        catalog.set("AcroForm", Object::Reference(acro_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    fn widget_value(doc: &PdfDocument, name: &str) -> Option<String> {
        form_fields(doc).into_iter().find_map(|a| match a {
            Annotation::Widget {
                field_name, value, ..
            } if field_name == name => value,
            _ => None,
        })
    }

    #[test]
    fn writes_text_value_and_reloads() {
        let doc = PdfDocument::load(&form_pdf()).unwrap();
        assert_eq!(widget_value(&doc, "email").as_deref(), Some("old"));

        let mut filler = FormFiller::new();
        filler.set_text("email", "hi@example.com");
        let out = write_form_fields_to_pdf(&doc, &filler).unwrap();
        assert_eq!(
            widget_value(&out, "email").as_deref(),
            Some("hi@example.com")
        );
        // The input document is untouched.
        assert_eq!(widget_value(&doc, "email").as_deref(), Some("old"));
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let doc = PdfDocument::load(&form_pdf()).unwrap();
        let mut filler = FormFiller::new();
        filler.set_text("nope", "x");
        let out = write_form_fields_to_pdf(&doc, &filler).unwrap();
        assert_eq!(widget_value(&out, "email").as_deref(), Some("old"));
    }

    #[test]
    fn non_ascii_text_is_utf16be() {
        let doc = PdfDocument::load(&form_pdf()).unwrap();
        let mut filler = FormFiller::new();
        filler.set_text("email", "J\u{f6}rg");
        let out = write_form_fields_to_pdf(&doc, &filler).unwrap();
        let inner = out.inner.as_ref().unwrap();
        let widget = inner
            .objects
            .values()
            .filter_map(|o| o.as_dict().ok())
            .find(|d| d.get(b"T").is_ok())
            .unwrap();
        let v = widget.get(b"V").unwrap().as_str().unwrap();
        assert_eq!(&v[..2], &[0xFE, 0xFF]);
        assert_eq!(v.len(), 2 + 2 * 4);
    }
}
