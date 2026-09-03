//! `tpt-pdf-viewer` — framework-agnostic building blocks for the
//! tpt-pdf desktop viewer, plus the `bin/tpt-pdf-viewer` binary
//! that drives the winit event loop.
//!
// Phase 10.0–10.4 surface:
// - [`PdfViewer`] / [`GpuRenderer`] — the MVP event loop (Phase 10.1)
//   plus the wgpu rendering scaffolding it builds on.
// - [`render_pipeline`] — `RenderPool`, `PageCache`, `Prefetcher`,
//   `TileGrid` for background rendering, bounded cache, prefetch, and
//!   high-zoom tiling (Phase 10.4).
//!
// The advanced Phase 10.2/10.3/10.6 controllers (annotations, comments,
// forms, OCR/MCP integration, etc.) live in their own feature-gated
//! crates once they are migrated from the previous viewer skeleton.

pub mod app;
pub mod render_pipeline;

pub use app::{GpuRenderer, PdfViewer};
pub use render_pipeline::{
    CacheStats, JobPriority, PageCache, Prefetcher, RenderConfig, RenderPool, RenderRequest,
    RenderedBitmap, RenderedPage, TileGrid, TileSpec, render_tile,
};
pub use tpt_pdf_core::{PdfError, PdfResult};