//! PDF creation with font embedding, digital signatures, and compliance.
//!
//! This crate sits on top of [`tpt_pdf_core`] and [`tpt_pdf_intelligence`]
//! and exposes:
//!
//! * [`PdfBuilder`], [`PageBuilder`], [`TableBuilder`] — a fluent builder
//!   for assembling pages with text, lines, rectangles, tables, and images.
//! * [`FontEmbedder`] and the [`embed_true_type`] / [`FontProgram`] helpers
//!   for embedding real TrueType programs into a PDF via the canonical
//!   Type0 / CIDFontType2 / FontDescriptor / FontFile2 hierarchy with a
//!   `ToUnicode` CMap.
//! * [`DigitalSigner`] for producing a PDF digital signature with a
//!   real `/ByteRange` and `/Contents` (PKCS#7 detached, ECDSA-P256 +
//!   SHA-256).
//! * [`PdfAValidator`] and [`PdfUAValidator`] for the basic conformance
//!   passes: validators emit a [`ValidationReport`] (errors + warnings)
//!   and the `make_compliant` / `make_accessible` helpers add the
//!   `pdfaid` and `pdfuaid` XMP identifiers plus `MarkInfo` to the
//!   catalog.
//!
//! Errors are surfaced as [`tpt_pdf_core::PdfError::Generation`].

mod afm;
mod builder;
mod compliance;
mod der;
mod embedder;
mod font_program;
pub mod preflight;
pub mod signatures;
mod signer;
mod structtree;
pub mod to_unicode;
mod type1;
pub mod watermark;

pub use builder::{
    Color, ContentElement, DocumentMetadata, ImageData, LineStyle, PageBuilder, PageDimension,
    PdfBuilder, Point, ShapeStyle, TableBuilder, TableStyle, TextStyle,
};
pub use compliance::{
    PdfAConformance, PdfAValidator, PdfUAValidator, ValidationError, ValidationReport,
    ValidationWarning,
};
pub use embedder::{EmbeddedFont, FontEmbedder};
pub use font_program::{embed_true_type, EmbeddedFontObjects, EmbeddedGlyph, FontProgram};
pub use preflight::{
    run_preflight, PreflightConfig, PreflightIssue, PreflightKind, PreflightReport,
};
pub use signatures::{signature_status, SignatureReport};
pub use signer::{DigitalSigner, PrivateKey, SignatureStatus, X509Certificate};
pub use structtree::build_structure_tree;
pub use to_unicode::{add_missing_to_unicode, ToUnicodeReport};
pub use tpt_pdf_core::{PdfError, PdfResult};
pub use watermark::{apply_bates_numbering, apply_text_watermark, Watermark};
