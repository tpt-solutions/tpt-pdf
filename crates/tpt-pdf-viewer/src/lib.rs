//! `tpt-pdf-viewer` — framework-agnostic building blocks for the
//! tpt-pdf desktop viewer, plus the `bin/tpt-pdf-viewer` binary
//! that drives the winit event loop.
//!
//! Phase 10.2 (navigation & wayfinding) lands:
//! - [`BookmarkController`] reads the PDF's own `/Outlines` tree.
//! - [`LinkController`] extracts clickable `/Link` annotations and
//!   hit-tests them against a viewport point.
//! - [`SearchController`] does full-text search across every page.
//! - [`History`] is a back/forward navigation stack.
//! - [`ThumbnailCache`] lazily renders small per-page rasters for the
//!   sidebar.
//!
//! Phase 10.3 (interactivity & annotation) layers the annotation data
//! model, [`AnnotationStore`], [`CommentStore`], [`FormFiller`],
//! [`SelectionController`], and friends.
//!
//! Phase 10.4 (performance & rendering architecture) lands
//! [`RenderPool`], [`PageCache`], [`Prefetcher`], and [`TileGrid`].

mod annotation;
mod annotation_store;
mod app;
mod batch;
mod comment;
mod compliance_report;
mod crypto_sign;
mod eyedropper;
mod font_identifier;
mod form;
mod history;
mod interactive;
mod measurement;
mod metadata;
mod ocg;
mod optimizer;
mod page_organizer;
mod pattern_extract;
mod preflight;
mod print;
mod redaction;
mod render_pipeline;
mod search;
mod selection;
mod signature;
mod table_export;
mod thumbnail;
mod watermark;

pub use annotation::{
    AnnotationId, AnnotationKind, ArrowHeads, BlendMode, NoteIcon, PdfAnnotation, Point,
    ShapeAnnotation, SignatureAppearance, StampImage, StampImageFormat, StampKind, Timestamp,
    now_iso8601,
};
pub use annotation_store::{annotation_dict, AnnotationStore, ColorExt};
pub use app::{GpuRenderer, PdfViewer};
pub use batch::{batch, list_pdfs, BatchOutcome, BatchSummary};
pub use comment::{Comment, CommentId, CommentStore};
pub use compliance_report::{run as run_compliance_report, ComplianceReport};
pub use crypto_sign::{pkcs8_signer, self_signed_signer, sign_and_save, CertSource, SignerHandle};
pub use eyedropper::{sample as sample_color, SampledColor};
pub use font_identifier::{identify as identify_fonts, FontMatch};
pub use form::{FormAction, FormField, FormFiller};
pub use history::{History, HistoryEntry};
pub use interactive::{
    AnnotationController, BookmarkController, InteractiveFeatures, LinkController, LinkKind,
    LinkTarget, PanController, SearchController, SearchResult, ZoomController,
};
pub use measurement::{
    blocks_within, load_scale, save_scale, scale_from_table, sidecar_path, AreaMeasurement,
    Measurement, MeasurementScale, UnitSystem,
};
pub use metadata::{now_pdf_date, set_xmp_packet, DocumentMetadata};
pub use ocg::{list as list_ocgs, set_visibility as set_ocg_visibility, OcgInfo};
pub use optimizer::{object_count, optimize, unused_objects, OptimizeStats};
pub use page_organizer::{
    delete_pages, extract_pages, insert_blank_page, merge, reorder, rotate_page, split,
};
pub use pattern_extract::{
    apply_rules, extract_from_pdf, extract_text, write_csv as write_extraction_csv, ExtractionRow,
    PatternRule,
};
pub use preflight::{
    check as preflight_check, PreflightIssue, PreflightOptions, PreflightReport, Severity,
};
pub use print::{PrintJob, PrintJobStatus, PrintPageRange, PrintPaper, PrintQueue};
pub use redaction::{apply as apply_redactions, coverage_check, RedactionRect, RedactionReport};
pub use render_pipeline::{
    CacheStats, JobPriority, PageCache, Prefetcher, RenderConfig, RenderPool, RenderRequest,
    RenderedBitmap, RenderedPage, TileGrid, TileSpec, render_tile,
};
pub use search::{SearchController as SearchEngine, SearchResult as SearchHit};
pub use selection::{Selection, SelectionController, TextSpan};
pub use signature::{SignatureEntry, SignatureInspector, SignatureStatus, VisualSignatureStore};
pub use table_export::{write_csv, write_xlsx};
pub use thumbnail::{Thumbnail, ThumbnailCache, ThumbnailConfig, ThumbnailStats};
pub use watermark::{
    add_bates, add_image as add_image_watermark, add_text as add_text_watermark, BatesConfig,
    BatesPosition, ImageWatermark, TextWatermark,
};
pub use tpt_pdf_core::{PdfError, PdfResult};
