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

pub mod annotations;
pub mod app;
pub mod fixtures;
pub mod navigation;
pub mod outlines;
pub mod render_pipeline;
pub mod search;
pub mod shell;

pub use annotations::{
    annotations, annotations_on_page, form_fields, Annotation, FormFieldKind, ShapeKind,
    TextMarkupKind,
};
pub use fixtures::{encrypted_with_password, form_like, load as load_fixture, malformed, multi_page, simple, vector_heavy, FIXTURE_NAMES};
pub use app::{DisplayMode, GpuRenderer, PdfViewer, RenderTargetSize, ViewerErrorKind, Viewport};
pub use navigation::{
    all_links, links_on_page, thumbnail_for_page, thumbnails, History, HistoryEntry, LinkTarget,
    PageLink, Thumbnail,
};
pub use outlines::{outlines, OutlineEntry};
pub use render_pipeline::{
    CacheStats, JobPriority, PageCache, Prefetcher, RenderConfig, RenderPool, RenderRequest,
    RenderedBitmap, RenderedPage, TileGrid, TileSpec, render_tile,
};
pub use search::{search, search_page, SearchController, SearchHit};
pub use shell::{
    apply_action, classify_drop, decode_file_uri, default_keymap, looks_like_pdf,
    open_dropped_path, open_dropped_paths, DarkMode, DropKind, KeyAction, RecentFiles, Tab,
    TabManager,
};
pub use tpt_pdf_core::{PdfError, PdfResult};