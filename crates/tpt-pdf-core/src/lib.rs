//! `tpt-pdf-core` — PDF object model, cross-reference tables, compression,
//! and Standard security-handler encryption.
//!
//! ## Quick start
//!
//! ```no_run
//! use tpt_pdf_core::PdfDocument;
//!
//! let bytes = std::fs::read("example.pdf").unwrap();
//! let doc = PdfDocument::load(&bytes).unwrap();
//! assert!(doc.page_count() >= 1);
//! ```
//!
//! ## Architecture
//!
//! - [`PdfDocument`] wraps the parsed PDF. The underlying lopdf document
//!   is preserved for full-fidelity round-trips; the public surface
//!   exposes parsed pages, resources, and the document catalog.
//! - [`compression::decode_stream`] / [`compression::encode_stream`] apply
//!   the standard PDF stream filters (Flate, LZW, ASCII85, ASCIIHex).
//! - [`encryption`] implements the Standard security handler with
//!   RC4 (revisions 2-3) and AES-128 (revisions 4-5) primitives.
//! - [`xref`] parses the classic `xref` table and the `startxref` /
//!   `trailer` blocks, including multi-section incremental updates.
//!
//! ## Phase 1 status
//!
//! - LZW decode + encode (round-trip verified)
//! - Flate, ASCII85, ASCIIHex round-trip verified
//! - Standard security handler encryption + decryption round-trip verified
//! - `/Resources`-missing pages load cleanly
//! - Multi-section xref parsing (incremental updates) supported
//! - LZW, JBIG2, JPX decoders: Flate/LZW/ASCII85/ASCIIHex implemented in-core;
//!   JBIG2 / JPX surfaced as `Unsupported` errors so callers can plug in
//!   external decoders without losing the rest of the document.

pub mod compression;
pub mod document;
pub mod encryption;
pub mod error;
pub mod metadata;
pub mod object;
pub mod ocg;
pub mod optimize;
pub mod pages;
pub mod redact;
pub mod xref;

pub use compression::{decode_stream, encode_stream, encode_stream_with_level};
/// The underlying PDF object model, re-exported so downstream crates can
/// read `Page::inner_page` and the document's objects without their own
/// dependency on the same version.
pub use lopdf;
pub use document::{Catalog, Page, PdfDocument, ResourceDictionary};
pub use encryption::{
    aes128_cbc_decrypt, aes128_cbc_encrypt, decrypt_document, encrypt_document, rc4_encrypt,
    Encryption, EncryptionVersion,
};
pub use error::{PdfError, PdfResult};
pub use metadata::{set_metadata, DocumentInfo, XmpPacket};
pub use object::{
    Annotation, Color, ColorSpace, Dictionary, Filter, ObjRef, PagesRef, PdfObject, PdfString,
    PropertiesDict, Rect, Stream,
};
pub use ocg::{apply as apply_ocg_state, extract as extract_ocg, Layer, LayerState};
pub use optimize::{recompress_streams, strip_unused_objects, SizeReport};
pub use pages::{
    delete_page, extract_page, insert_blank_page, merge, reorder_pages, rotate_page, PageSize,
    Rotation,
};
pub use redact::{
    commit as commit_redactions, commit_report as commit_redactions_report, coverage_report,
    CommitReport, CoverageReport, PageRedactions, RedactRect,
};
pub use xref::{
    find_xref_offset, parse_trailer_dict, parse_xref, ParsedTrailer, XrefEntry, XrefSection,
    XrefTable,
};
