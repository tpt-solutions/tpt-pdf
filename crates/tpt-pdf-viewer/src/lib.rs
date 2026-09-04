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
pub mod compliance_report;
pub mod editing;
pub mod extras;
pub mod eyedropper;
pub mod fixtures;
pub mod measurement;
pub mod navigation;
pub mod ocr;
pub mod outlines;
pub mod password;
pub mod persist;
pub mod render_pipeline;
pub mod search;
pub mod shell;

pub mod mcp;

pub use annotations::{
    annotations, annotations_on_page, form_fields, Annotation, FormFieldKind, ShapeKind,
    TextMarkupKind,
};
pub use app::{DisplayMode, GpuRenderer, PdfViewer, RenderTargetSize, ViewerErrorKind, Viewport};
pub use compliance_report::{run_compliance_report, ComplianceReport};
pub use editing::{
    build_accessible_summary, character_index, fill_form, form_tab_order, handle_file_drop,
    handle_file_drops, select_text_on_page, AccessibleHeading, AccessibleSummary, CharacterHit,
    CommentReply, EditingOverlay, FileDropEvent, FileDropOutcome, FormFiller, FormValue, InkStroke,
    OverlayAnnotation, PresentationMode, PresentationState, Rect, Rgb,
    ShapeKind as OverlayShapeKind, StampImage, TextSelection, VisualSignatureKind,
};
pub use extras::{
    build_reflow_view, compare_documents, extract_to_csv, flatten_overlay, identify_fonts,
    make_sign_request, revision_overlay, run_batch, self_sign_in_viewer, Autosave, AutosaveEntry,
    BatchEntry, BatchOp, DiffEntry, DocumentDiff, DocumentLibrary, ExtractionRule, FlattenReport,
    FontMatch, LibraryEntry, ReflowParagraph, ReflowView, SelfSignResult, SignRequest, UndoStack,
};
pub use eyedropper::{pdf_point_to_device, sample_bitmap, sample_bitmap_3x3, ColorSample, Rgba8};
pub use fixtures::{
    encrypted_with_password, form_like, load as load_fixture, malformed, multi_page, simple,
    vector_heavy, FIXTURE_NAMES,
};
pub use measurement::{
    format_area, format_length, to_geojson, Calibration, GeoJsonFeature, GeoJsonFeatureCollection,
    GeoJsonGeometry, GeoJsonProperties, GeoJsonValue, Measurement, MeasurementController,
    MeasurementDraft, MeasurementKind, MeasurementSet, Unit,
};
pub use navigation::{
    all_links, links_on_page, thumbnail_for_page, thumbnails, History, HistoryEntry, LinkTarget,
    PageLink, Thumbnail,
};
pub use ocr::{ocr_page, NullOcrEngine, OcrEngine, OcrError, OcrLine, OcrPageResult};
#[cfg(feature = "ocr-tesseract")]
pub use ocr::TesseractOcrEngine;
pub use outlines::{outlines, OutlineEntry};
pub use password::{remove_open_password, set_open_password, OwnerPermissions, SetPasswordResult};
pub use persist::{persist_overlay, persist_overlay_to_bytes, AnnotationWriteReport};
pub use render_pipeline::{
    render_tile, CacheStats, JobPriority, PageCache, Prefetcher, RenderConfig, RenderPool,
    RenderRequest, RenderedBitmap, RenderedPage, TileGrid, TileSpec,
};
pub use search::{search, search_page, SearchController, SearchHit};
pub use shell::{
    apply_action, classify_drop, decode_file_uri, default_keymap, looks_like_pdf,
    open_dropped_path, open_dropped_paths, DarkMode, DropKind, KeyAction, RecentFiles, Tab,
    TabManager,
};
pub use tpt_pdf_core::{PdfError, PdfResult};
