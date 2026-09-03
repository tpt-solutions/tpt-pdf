//! Fixture builders for downstream integration tests.
//!
//! These functions produce PDF bytes for the categories called out in
//! Phase 10.8 #224:
//!
//! | Fixture       | Purpose                                              |
//! |---------------|------------------------------------------------------|
//! | `simple()`    | One-page, single-font text + a rectangle. Sanity.    |
//! | `multi_page()`| 100-page doc, ~2 KB each. Used by cache/prefetch.    |
//! | `vector()`    | Heavy vector graphics (lines, rects, paths).          |
//! | `form()`      | A page with a simple table (form-like).               |
//! | `encrypted()` | A Standard-handler encrypted PDF with a known password.|
//! | `malformed()` | Bytes that look like a PDF header but fail parsing.  |
//!
//! Every builder returns `Vec<u8>` so callers can hand the bytes
//! straight to `PdfDocument::load` or write them to disk. Pre-built
//! copies of these are written into `crates/tpt-pdf-viewer/fixtures/`
//! by the `build_fixtures` example; the builders here are the source
//! of truth.
//!
//! The `malformed()` fixture is intentionally not parseable; tests
//! that want to assert on graceful failure paths should load it via
//! `PdfDocument::load` and check the error variant.

use std::io::Cursor;

use tpt_pdf_core::encryption::encrypt_document;
use tpt_pdf_core::object::Rect;
use tpt_pdf_core::{PdfDocument, PdfError};
use tpt_pdf_generation::{
    Color, DocumentMetadata, LineStyle, PageBuilder, PdfBuilder, Point, ShapeStyle, TableBuilder,
    TextStyle,
};

/// Write a `PdfDocument` to an in-memory buffer and return the bytes.
fn save_bytes(doc: &PdfDocument) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    doc.save(&mut buf).expect("PdfDocument::save");
    buf.into_inner()
}

/// Build a one-page PDF with text + a filled rectangle.
pub fn simple() -> Vec<u8> {
    let mut doc = PdfBuilder::new();
    doc.set_metadata(DocumentMetadata {
        title: Some("tpt-pdf fixture: simple".into()),
        ..Default::default()
    });
    let mut page = PageBuilder::new();
    page = page.text(
        "Hello from the simple fixture",
        TextStyle {
            font: "F1".into(),
            size: 14.0,
            ..TextStyle::default()
        },
    );
    page = page.rectangle(
        Rect {
            x1: 50.0,
            y1: 600.0,
            x2: 300.0,
            y2: 700.0,
        },
        ShapeStyle {
            fill: Some(Color::rgb(0.8, 0.9, 1.0)),
            stroke: Some(Color::black()),
            stroke_width: 1.0,
        },
    );
    doc.add_page(page);
    save_bytes(&doc.build().expect("simple fixture builds"))
}

/// Build a multi-page PDF, default 100 pages (~2 KB each), used by
/// render-cache / prefetch regression tests.
pub fn multi_page(page_count: usize) -> Vec<u8> {
    let mut doc = PdfBuilder::new();
    doc.set_metadata(DocumentMetadata {
        title: Some(format!("tpt-pdf fixture: multi_page ({page_count})")),
        ..Default::default()
    });
    for i in 0..page_count {
        let mut page = PageBuilder::new();
        page = page.text(
            format!("Page {} of {}", i + 1, page_count).as_str(),
            TextStyle {
                font: "F1".into(),
                size: 12.0,
                ..TextStyle::default()
            },
        );
        doc.add_page(page);
    }
    save_bytes(&doc.build().expect("multi_page fixture builds"))
}

/// Build a PDF with a lot of vector graphics (lines, rectangles) so
/// render-pipeline tests have something to chew on.
pub fn vector_heavy() -> Vec<u8> {
    let mut doc = PdfBuilder::new();
    doc.set_metadata(DocumentMetadata {
        title: Some("tpt-pdf fixture: vector_heavy".into()),
        ..Default::default()
    });
    let mut page = PageBuilder::new();
    for row in 0..6 {
        for col in 0..4 {
            let x = 60.0 + col as f64 * 110.0;
            let y = 100.0 + row as f64 * 110.0;
            page = page.rectangle(
                Rect {
                    x1: x,
                    y1: y,
                    x2: x + 100.0,
                    y2: y + 100.0,
                },
                ShapeStyle {
                    fill: Some(Color::rgb(
                        col as f32 / 4.0,
                        row as f32 / 6.0,
                        0.5,
                    )),
                    stroke: Some(Color::black()),
                    stroke_width: 0.5,
                },
            );
        }
    }
    for i in 0..20 {
        let f = i as f64 * 10.0;
        page = page.line(
            Point { x: 50.0 + f, y: 50.0 },
            Point { x: 50.0 + f + 80.0, y: 130.0 },
            LineStyle {
                color: Color::rgb(0.2, 0.2, 0.2),
                width: 0.5,
            },
        );
    }
    doc.add_page(page);
    save_bytes(&doc.build().expect("vector_heavy fixture builds"))
}

/// Build a PDF that includes a 3x3 table — covers the table-rendering
/// path in both generation and render.
pub fn form_like() -> Vec<u8> {
    let mut doc = PdfBuilder::new();
    doc.set_metadata(DocumentMetadata {
        title: Some("tpt-pdf fixture: form_like".into()),
        ..Default::default()
    });
    let mut page = PageBuilder::new();
    page = page.text(
        "Quarterly summary",
        TextStyle {
            font: "F1".into(),
            size: 16.0,
            bold: true,
            ..TextStyle::default()
        },
    );
    let table = TableBuilder::new(
        vec!["Quarter".into(), "Revenue".into(), "Notes".into()],
        vec![
            vec!["Q1".into(), "$1.2M".into(), "on plan".into()],
            vec!["Q2".into(), "$1.4M".into(), "beat forecast".into()],
            vec!["Q3".into(), "$1.1M".into(), "slowdown".into()],
        ],
    );
    page = page.table(table);
    doc.add_page(page);
    save_bytes(&doc.build().expect("form_like fixture builds"))
}

/// Build a Standard-handler encrypted PDF with a known password.
/// Returns `(bytes, password)`. The encryption uses RC4 with V=2 / R=3
/// and a 128-bit file key.
pub fn encrypted_with_password() -> (Vec<u8>, String) {
    let mut doc = PdfBuilder::new();
    doc.set_metadata(DocumentMetadata {
        title: Some("tpt-pdf fixture: encrypted".into()),
        ..Default::default()
    });
    let mut page = PageBuilder::new();
    page = page.text(
        "Encrypted fixture — password is 'opensesame'",
        TextStyle {
            font: "F1".into(),
            size: 12.0,
            ..TextStyle::default()
        },
    );
    doc.add_page(page);
    let pdf = doc.build().expect("encrypted fixture builds");

    let password = "opensesame".to_string();
    let mut encrypted = pdf;
    encrypt_document(&mut encrypted, &password, 0b1111_1111_1111_1111)
        .expect("encrypt_document");
    (save_bytes(&encrypted), password)
}

/// Bytes that begin with `%PDF-1.4` but are otherwise truncated.
/// `PdfDocument::load` should reject this with a `PdfError::Parse`.
pub fn malformed() -> Vec<u8> {
    let mut bytes = b"%PDF-1.4\n".to_vec();
    bytes.extend_from_slice(b"this is not a valid PDF body\n");
    bytes.extend_from_slice(b"%%EOF\n");
    bytes
}

/// Load bytes through `PdfDocument::load`. A round-trip sanity check
/// used by tests that want to confirm a fixture actually loads.
pub fn load(bytes: &[u8]) -> Result<PdfDocument, PdfError> {
    PdfDocument::load(bytes)
}

/// Names of every fixture this module knows how to produce.
pub const FIXTURE_NAMES: &[&str] = &[
    "simple.pdf",
    "multi_page.pdf",
    "vector_heavy.pdf",
    "form_like.pdf",
    "encrypted.pdf",
    "malformed.pdf",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_round_trips() {
        let bytes = simple();
        let doc = load(&bytes).expect("simple fixture loads");
        assert!(doc.page_count() >= 1);
    }

    #[test]
    fn multi_page_round_trips() {
        let bytes = multi_page(10);
        let doc = load(&bytes).expect("multi_page fixture loads");
        assert_eq!(doc.page_count(), 10);
    }

    #[test]
    fn vector_heavy_round_trips() {
        let bytes = vector_heavy();
        let doc = load(&bytes).expect("vector_heavy fixture loads");
        assert!(doc.page_count() >= 1);
    }

    #[test]
    fn form_like_round_trips() {
        let bytes = form_like();
        let doc = load(&bytes).expect("form_like fixture loads");
        assert!(doc.page_count() >= 1);
    }

    #[test]
    fn encrypted_round_trips() {
        let (bytes, password) = encrypted_with_password();
        let mut doc = load(&bytes).expect("encrypted fixture loads");
        use tpt_pdf_core::encryption::decrypt_document;
        decrypt_document(&mut doc, &password).expect("decrypt");
        assert!(doc.page_count() >= 1);
    }

    #[test]
    fn malformed_is_rejected() {
        let bytes = malformed();
        let err = load(&bytes).expect_err("malformed must fail to load");
        assert!(
            matches!(err, PdfError::Parse(_) | PdfError::Io(_)),
            "unexpected error variant: {err:?}"
        );
    }
}