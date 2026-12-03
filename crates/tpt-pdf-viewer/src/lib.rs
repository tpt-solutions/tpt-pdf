//! `tpt-pdf-viewer` — framework-agnostic, headless building blocks for a
//! PDF viewer. The crate has no window, GPU surface or event loop: an
//! embedder owns the window and drives [`PdfViewer`] through its API. The
//! `tpt-pdf-viewer` binary only renders page 1 to a PNG.
//!
// Phase 10.0–10.4 surface:
// - [`PdfViewer`] / [`GpuRenderer`] — the headless viewer controller
//   (Phase 10.1) and a software bitmap adapter.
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
pub mod table_overlay;
pub mod tabs;

pub mod mcp;

pub use annotations::{
    annotations, annotations_on_page, form_fields, Annotation, FormFieldKind, ShapeKind,
    TextMarkupKind,
};
pub use app::{DisplayMode, GpuRenderer, PdfViewer, RenderTargetSize, ViewerErrorKind, Viewport};
pub use compliance_report::{run_compliance_report, ComplianceReport};
pub use editing::{
    build_accessible_summary, character_index, fill_form, form_tab_order, handle_file_drop,
    handle_file_drops, select_text_on_page, write_form_fields_to_pdf, AccessibleHeading,
    AccessibleSummary, CharacterHit, CommentFilter, CommentReply, CommentRow, EditingOverlay,
    FileDropEvent, FileDropOutcome, FormFiller, FormValue, InkStroke, OverlayAnnotation,
    PresentationMode, PresentationState, Rect, Rgb, ShapeKind as OverlayShapeKind, StampImage,
    TextSelection, VisualSignatureKind, STAMP_LIBRARY,
};
pub use extras::{
    build_reflow_view, compare_documents, extract_to_csv, flatten_overlay, identify_fonts,
    make_sign_request, revision_overlay, run_batch, self_sign_in_viewer, sign_request_sidecar_path,
    write_sign_request, Autosave, AutosaveEntry, BatchEntry, BatchOp, DiffEntry, DocumentDiff,
    DocumentLibrary, ExtractionRule, FlattenReport, FontMatch, LibraryEntry, LibrarySearchHit,
    LibrarySearchReport, ReflowParagraph, ReflowView, SelfSignResult, SignRequest, UndoStack,
};
pub use eyedropper::{pdf_point_to_device, sample_bitmap, sample_bitmap_3x3, ColorSample, Rgba8};
pub use fixtures::{
    encrypted_with_password, form_like, load as load_fixture, malformed, multi_page, simple,
    vector_heavy, FIXTURE_NAMES,
};
pub use measurement::{
    format_area, format_length, to_geojson, Calibration, ClosedPathReading, GeoJsonFeature,
    GeoJsonFeatureCollection, GeoJsonGeometry, GeoJsonProperties, GeoJsonValue, GeometryClick,
    Measurement, MeasurementController, MeasurementDraft, MeasurementKind, MeasurementSet, Unit,
};
pub use navigation::{
    all_links, links_on_page, thumbnail_for_page, thumbnails, History, HistoryEntry, LinkTarget,
    PageLink, Thumbnail,
};
#[cfg(feature = "ocr-tesseract")]
pub use ocr::TesseractOcrEngine;
pub use ocr::{
    default_ocr_engine, ocr_page, tesseract_available, NullOcrEngine, OcrEngine, OcrError, OcrLine,
    OcrPageResult,
};
pub use outlines::{outlines, OutlineEntry};
pub use password::{remove_open_password, set_open_password, OwnerPermissions, SetPasswordResult};
pub use persist::{persist_overlay, persist_overlay_to_bytes, AnnotationWriteReport};
pub use render_pipeline::{
    render_tile, CacheStats, JobPriority, PageCache, Prefetcher, RenderConfig, RenderPool,
    RenderRequest, RenderedBitmap, RenderedPage, TileGrid, TileSpec,
};
pub use search::{search, search_page, SearchController, SearchHit, SearchSession};
pub use shell::{
    apply_action, classify_drop, decode_file_uri, default_keymap, looks_like_pdf,
    open_dropped_path, open_dropped_paths, DarkMode, DropKind, KeyAction, RecentFiles, Tab,
    TabManager,
};
pub use table_overlay::{draw_table_grid, table_grid_preview, GRID_RGBA};
pub use tabs::TabbedViewer;
pub use tpt_pdf_core::{PdfError, PdfResult};
