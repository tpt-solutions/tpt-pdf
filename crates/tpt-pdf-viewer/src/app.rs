//! Phase 10.1 — winit/wgpu event loop.
//!
//! The real implementation is a Phase 10.1 follow-up. The viewer
//! crate is structured so all Phase 10.2 (navigation/wayfinding) and
//! Phase 10.3 (annotations/forms/etc.) work lands in framework-agnostic
//! modules that don't depend on this one. This stub keeps the public
//! `app::{PdfViewer, GpuRenderer, Window}` re-exports in
//! [`crate::lib`] compiling until the event loop is wired up.

use tpt_pdf_core::PdfDocument;
use tpt_pdf_core::PdfResult;

pub struct PdfViewer {
    pub document: PdfDocument,
    pub current_page: usize,
    pub zoom_level: f64,
    pub scroll_offset: (f32, f32),
}

impl PdfViewer {
    pub fn new(_document: PdfDocument) -> PdfResult<Self> {
        // The real Phase 10.1 implementation builds a winit Window +
        // wgpu surface here. Until that lands, callers should use the
        // pure-Rust controllers in `crate::interactive`, `crate::search`,
        // `crate::history`, etc. directly.
        Err(tpt_pdf_core::PdfError::Viewer(
            "PdfViewer event loop is a Phase 10.1 stub".into(),
        ))
    }

    pub fn run(&mut self) -> PdfResult<()> {
        Err(tpt_pdf_core::PdfError::Viewer(
            "PdfViewer event loop is a Phase 10.1 stub".into(),
        ))
    }
}

pub struct GpuRenderer;
pub struct Window;
pub struct Point(pub f32, pub f32);
