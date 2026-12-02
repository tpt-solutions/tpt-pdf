//! Phase 10.6 — pluggable OCR hook for scanned pages.
//!
//! PDF text extraction works on the embedded text layer; scanned
//! pages have no text layer, so anything that needs text (search,
//! copy/paste, accessibility tools) needs OCR. This module exposes
//! a small trait so the viewer can plug in any backend — the default
//! [`NullOcrEngine`] returns nothing, and a real backend (e.g.
//! Tesseract) can be enabled behind a feature flag.
//!
//! Two integration points in the viewer:
//!
//!   1. **Per-page OCR** — [`PdfViewer::ocr_page`] renders a page to a
//!      bitmap at the requested DPI and runs the active engine.
//!   2. **Search across scanned documents** — the search controller
//!      can be told to fall back to OCR when text extraction yields
//!      empty results (handled in the caller, not here).
//!
//! The OCR engine receives the page already rasterised — callers
//! don't need to know how the bitmap got there, only that it's a
//! straight (non-premultiplied) RGBA8 buffer.

use serde::{Deserialize, Serialize};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::{Bitmap, PageRenderer};

/// A single line of recognised text with its bounding box in PDF
/// user-space points. Coords follow the PDF convention (origin at
/// lower-left, y-up) so callers can overlay the line directly on the
/// page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    /// `[x1, y1, x2, y2]` in PDF user-space points (PDF origin at
    /// bottom-left, MediaBox y range).
    pub bbox: [f64; 4],
    /// Engine confidence in `[0.0, 1.0]`. `None` if the engine
    /// doesn't surface per-line confidence.
    pub confidence: Option<f32>,
}

/// The result of OCR'ing a single page.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OcrPageResult {
    pub lines: Vec<OcrLine>,
    /// Engine-reported overall confidence in `[0.0, 1.0]`, or `None`.
    pub confidence: Option<f32>,
    /// Engine-specific metadata (e.g. Tesseract version, language).
    /// Free-form so engines can surface their own diagnostics.
    pub engine_metadata: Option<String>,
}

impl OcrPageResult {
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&line.text);
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

/// A pluggable OCR backend.
///
/// Implementations are expected to be cheap to construct (the
/// viewer holds one for the lifetime of a `PdfViewer`). The trait
/// is object-safe so engines can be swapped at runtime via
/// [`PdfViewer::set_ocr_engine`].
pub trait OcrEngine: Send + Sync {
    /// Engine name for diagnostics / logging.
    fn name(&self) -> &str;

    /// Run OCR on the supplied bitmap (already rasterised, RGBA8).
    /// `pdf_width_pt` / `pdf_height_pt` are the page dimensions in
    /// PDF points so the engine can convert pixel coords back to
    /// user-space. `dpi` is the DPI the bitmap was rendered at.
    fn recognise(
        &self,
        bitmap: &Bitmap,
        pdf_width_pt: f64,
        pdf_height_pt: f64,
        dpi: f64,
    ) -> Result<OcrPageResult, OcrError>;
}

/// Errors surfaced by an OCR engine.
#[derive(Debug, thiserror::Error)]
pub enum OcrError {
    #[error("OCR engine not configured")]
    NotConfigured,
    #[error("OCR subprocess failed: {0}")]
    Subprocess(String),
    #[error("OCR output could not be parsed: {0}")]
    Parse(String),
    #[error("OCR I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("OCR engine error: {0}")]
    Other(String),
}

/// The default no-op engine. Always returns an empty result.
pub struct NullOcrEngine;

impl OcrEngine for NullOcrEngine {
    fn name(&self) -> &str {
        "null"
    }
    fn recognise(
        &self,
        _bitmap: &Bitmap,
        _pdf_width_pt: f64,
        _pdf_height_pt: f64,
        _dpi: f64,
    ) -> Result<OcrPageResult, OcrError> {
        Ok(OcrPageResult::default())
    }
}

// =====================================================================
// Tesseract backend (feature-gated)
// =====================================================================

#[cfg(feature = "ocr-tesseract")]
mod ocr_tesseract;

#[cfg(feature = "ocr-tesseract")]
pub use ocr_tesseract::TesseractOcrEngine;

/// The engine a viewer uses unless one is set explicitly.
///
/// With the `ocr-tesseract` feature this is [`TesseractOcrEngine`] (which
/// needs the `tesseract` CLI on `PATH`); without it, [`NullOcrEngine`].
pub fn default_ocr_engine() -> std::sync::Arc<dyn OcrEngine> {
    #[cfg(feature = "ocr-tesseract")]
    {
        std::sync::Arc::new(TesseractOcrEngine::new())
    }
    #[cfg(not(feature = "ocr-tesseract"))]
    {
        std::sync::Arc::new(NullOcrEngine)
    }
}

/// `true` when this build includes the Tesseract backend.
pub const fn tesseract_available() -> bool {
    cfg!(feature = "ocr-tesseract")
}

// =====================================================================
// Engine registry + viewer integration helpers
// =====================================================================

/// Render `page` at `dpi` and run OCR. Returns the engine result.
pub fn ocr_page(
    doc: &PdfDocument,
    page_1_indexed: usize,
    dpi: f64,
    engine: &dyn OcrEngine,
) -> Result<OcrPageResult, OcrError> {
    let page = doc
        .get_page(page_1_indexed)
        .map_err(|e| OcrError::Other(format!("get_page failed: {e}")))?;
    let bitmap = PageRenderer::new()
        .render_to_bitmap(doc, &page, dpi)
        .map_err(|e| OcrError::Other(format!("render_to_bitmap failed: {e}")))?;
    let mb = page.media_box();
    let w = (mb.x2 - mb.x1).abs();
    let h = (mb.y2 - mb.y1).abs();
    engine.recognise(&bitmap, w, h, dpi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_pdf_core::Page;
    use tpt_pdf_render::Bitmap;

    #[test]
    fn null_engine_returns_empty() {
        let engine = NullOcrEngine;
        let bitmap = Bitmap {
            width: 100,
            height: 100,
            data: vec![0u8; 100 * 100 * 4],
        };
        let r = engine.recognise(&bitmap, 612.0, 792.0, 72.0).unwrap();
        assert!(r.is_empty());
        assert_eq!(engine.name(), "null");
    }

    #[test]
    fn page_result_text_concatenates_lines() {
        let r = OcrPageResult {
            lines: vec![
                OcrLine {
                    text: "hello".into(),
                    bbox: [0.0, 0.0, 100.0, 20.0],
                    confidence: Some(0.9),
                },
                OcrLine {
                    text: "world".into(),
                    bbox: [0.0, 20.0, 100.0, 40.0],
                    confidence: None,
                },
            ],
            confidence: Some(0.85),
            engine_metadata: None,
        };
        assert_eq!(r.text(), "hello\nworld");
        assert!(!r.is_empty());
    }

    #[test]
    fn ocr_page_rejects_out_of_range_page() {
        let doc = PdfDocument::load(&[]).unwrap_or_else(|_| {
            // Build a minimal one-page doc on the fly.
            use lopdf::{Dictionary, Document, Object, Stream as LoStream};
            let mut doc = Document::with_version("1.4");
            let pages_id = doc.new_object_id();
            let content_id = doc.add_object(LoStream::new(Dictionary::new(), b"".to_vec()));
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(pages_id));
            page.set(
                "MediaBox",
                Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
            );
            page.set("Contents", Object::Reference(content_id));
            let page_id = doc.add_object(Object::Dictionary(page));
            let mut pages = Dictionary::new();
            pages.set("Type", Object::Name(b"Pages".to_vec()));
            pages.set("Count", Object::Integer(1));
            pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
            doc.objects
                .insert(pages_id, Object::Dictionary(pages));
            let mut catalog = Dictionary::new();
            catalog.set("Type", Object::Name(b"Catalog".to_vec()));
            catalog.set("Pages", Object::Reference(pages_id));
            let catalog_id = doc.add_object(Object::Dictionary(catalog));
            doc.trailer.set("Root", Object::Reference(catalog_id));
            let mut buf = Vec::new();
            doc.save_to(&mut buf).unwrap();
            PdfDocument::load(&buf).unwrap()
        });
        let r = ocr_page(&doc, 99, 72.0, &NullOcrEngine);
        assert!(r.is_err());
    }

    #[test]
    fn unused_page_import() {
        // Avoid unused-import warning when the test above builds a
        // minimal doc inline and doesn't reach for `Page`.
        let _ = std::mem::size_of::<Page>();
    }
}
