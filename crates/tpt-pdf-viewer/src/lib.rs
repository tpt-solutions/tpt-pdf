mod app;
mod batch;
mod compliance_report;
mod crypto_sign;
mod eyedropper;
mod font_identifier;
mod form;
mod interactive;
mod measurement;
mod metadata;
mod ocg;
mod optimizer;
mod page_organizer;
mod pattern_extract;
mod preflight;
mod redaction;
mod table_export;
mod watermark;

pub use app::{GpuRenderer, PdfViewer};
pub use batch::{batch, list_pdfs, BatchOutcome, BatchSummary};
pub use compliance_report::{run as run_compliance_report, ComplianceReport};
pub use crypto_sign::{pkcs8_signer, self_signed_signer, sign_and_save, CertSource, SignerHandle};
pub use eyedropper::{sample as sample_color, SampledColor};
pub use font_identifier::{identify as identify_fonts, FontMatch};
pub use form::{FormAction, FormField, FormFiller};
pub use interactive::{
    AnnotationController, InteractiveFeatures, SearchController, ZoomController,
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
pub use preflight::{check as preflight_check, PreflightIssue, PreflightOptions, PreflightReport, Severity};
pub use redaction::{apply as apply_redactions, coverage_check, RedactionRect, RedactionReport};
pub use table_export::{write_csv, write_xlsx};
pub use watermark::{
    add_bates, add_image as add_image_watermark, add_text as add_text_watermark, BatesConfig,
    BatesPosition, ImageWatermark, TextWatermark,
};
pub use tpt_pdf_core::{PdfError, PdfResult};
