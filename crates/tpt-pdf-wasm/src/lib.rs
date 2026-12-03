//! WebAssembly bindings for tpt-pdf.
//!
//! The exported functions take the raw bytes of a PDF (for example from a
//! `Uint8Array` returned by `File.arrayBuffer()`) and return text, JSON or
//! Markdown, and `render_page_png` returns a PNG of one page.
//!
//! The logic lives in plain Rust functions returning `Result<_, String>` so it
//! can be unit-tested on the host; the `#[wasm_bindgen]` wrappers only convert
//! errors into JavaScript exceptions.

use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::{table_export::table_to_rows, FormatConverter, TextExtractor};
use wasm_bindgen::prelude::*;

fn load(bytes: &[u8]) -> Result<PdfDocument, String> {
    PdfDocument::load(bytes).map_err(|e| format!("cannot parse PDF: {e}"))
}

fn page(doc: &PdfDocument, page_1_indexed: u32) -> Result<tpt_pdf_core::Page, String> {
    doc.get_page(page_1_indexed as usize)
        .map_err(|e| format!("cannot read page {page_1_indexed}: {e}"))
}

/// Number of pages in the document.
pub fn page_count_impl(bytes: &[u8]) -> Result<u32, String> {
    Ok(load(bytes)?.page_count() as u32)
}

/// Plain text of every page, separated by form feeds (`\f`).
pub fn extract_text_impl(bytes: &[u8]) -> Result<String, String> {
    let doc = load(bytes)?;
    let extractor = TextExtractor::new();
    let mut pages = Vec::with_capacity(doc.page_count());
    for n in 1..=doc.page_count() {
        let p = page(&doc, n as u32)?;
        pages.push(
            extractor
                .extract_to_string(&p, &doc)
                .map_err(|e| format!("cannot extract text from page {n}: {e}"))?,
        );
    }
    Ok(pages.join("\u{000c}"))
}

/// Tables on one page (1-based) as JSON: `[[["cell", ...], ...], ...]`.
pub fn detect_tables_json_impl(bytes: &[u8], page_1_indexed: u32) -> Result<String, String> {
    let doc = load(bytes)?;
    let p = page(&doc, page_1_indexed)?;
    let tables = TextExtractor::new()
        .with_table_detection(true)
        .extract_tables(&p, &doc)
        .map_err(|e| format!("cannot detect tables: {e}"))?;
    let rows: Vec<Vec<Vec<String>>> = tables.iter().map(table_to_rows).collect();
    serde_json::to_string(&rows).map_err(|e| e.to_string())
}

/// Whole document as Markdown.
pub fn to_markdown_impl(bytes: &[u8]) -> Result<String, String> {
    let doc = load(bytes)?;
    FormatConverter::pdf_to_markdown(&doc).map_err(|e| format!("markdown conversion failed: {e}"))
}

/// Number of pages in the PDF.
#[wasm_bindgen]
pub fn page_count(bytes: &[u8]) -> Result<u32, JsError> {
    page_count_impl(bytes).map_err(|e| JsError::new(&e))
}

/// Plain text of every page, separated by form feeds (`\f`).
#[wasm_bindgen]
pub fn extract_text(bytes: &[u8]) -> Result<String, JsError> {
    extract_text_impl(bytes).map_err(|e| JsError::new(&e))
}

/// Tables on one page (1-based) as a JSON string.
#[wasm_bindgen]
pub fn detect_tables_json(bytes: &[u8], page: u32) -> Result<String, JsError> {
    detect_tables_json_impl(bytes, page).map_err(|e| JsError::new(&e))
}

/// Whole document as Markdown.
#[wasm_bindgen]
pub fn to_markdown(bytes: &[u8]) -> Result<String, JsError> {
    to_markdown_impl(bytes).map_err(|e| JsError::new(&e))
}

/// Render one page (1-based) at `dpi` and return it as PNG bytes.
pub fn render_page_png_impl(
    bytes: &[u8],
    page_1_indexed: u32,
    dpi: f64,
) -> Result<Vec<u8>, String> {
    if !(dpi.is_finite() && dpi > 0.0) {
        return Err(format!("dpi must be a positive number, got {dpi}"));
    }
    let doc = load(bytes)?;
    let page = page(&doc, page_1_indexed)?;
    let renderer = tpt_pdf_render::page::PageRenderer::new();
    let bitmap = renderer
        .render_to_bitmap(&doc, &page, dpi)
        .map_err(|e| format!("render failed: {e}"))?;
    bitmap
        .to_png_bytes()
        .map_err(|e| format!("PNG encode failed: {e}"))
}

/// Render one page (1-based) at `dpi` (for example 96 or 150) as PNG bytes.
#[wasm_bindgen]
pub fn render_page_png(bytes: &[u8], page: u32, dpi: f64) -> Result<Vec<u8>, JsError> {
    render_page_png_impl(bytes, page, dpi).map_err(|e| JsError::new(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../tpt-pdf-viewer/fixtures")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    #[test]
    fn page_count_matches_fixture() {
        assert_eq!(page_count_impl(&fixture("simple.pdf")).unwrap(), 1);
        assert!(page_count_impl(&fixture("multi_page.pdf")).unwrap() > 1);
    }

    #[test]
    fn render_page_png_returns_png_bytes() {
        let png = render_page_png_impl(&fixture("simple.pdf"), 1, 72.0).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert!(render_page_png_impl(&fixture("simple.pdf"), 1, 0.0).is_err());
        assert!(render_page_png_impl(&fixture("simple.pdf"), 99, 72.0).is_err());
    }

    #[test]
    fn rejects_garbage() {
        assert!(page_count_impl(b"not a pdf").is_err());
        assert!(extract_text_impl(b"not a pdf").is_err());
    }

    #[test]
    fn markdown_and_tables_run() {
        let bytes = fixture("simple.pdf");
        assert!(to_markdown_impl(&bytes).is_ok());
        let json = detect_tables_json_impl(&bytes, 1).unwrap();
        assert!(json.starts_with('['));
        assert!(detect_tables_json_impl(&bytes, 99).is_err());
    }
}
