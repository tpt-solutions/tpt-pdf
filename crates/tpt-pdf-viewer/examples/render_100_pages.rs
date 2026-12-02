//! Times rendering every page of a generated 100-page PDF at 96 DPI.
//!
//! Usage: `cargo run --release -p tpt-pdf-viewer --example render_100_pages`
//!
//! This is a measurement, not a pass/fail test. The 100-page target is
//! "under 2 seconds on modern hardware" (todo.md, Ongoing / Release).

use std::time::Instant;

use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::page::PageRenderer;
use tpt_pdf_viewer::fixtures;

fn main() {
    let pages = 100;
    let bytes = fixtures::multi_page(pages);
    let load_start = Instant::now();
    let doc = PdfDocument::load(&bytes).expect("load generated fixture");
    let load_elapsed = load_start.elapsed();
    assert_eq!(doc.page_count(), pages, "fixture page count");

    let renderer = PageRenderer::new();
    let render_start = Instant::now();
    let mut total_pixels: u64 = 0;
    for n in 1..=pages {
        let page = doc.get_page(n).expect("page");
        let bitmap = renderer
            .render_to_bitmap(&doc, &page, 96.0)
            .expect("render page");
        total_pixels += u64::from(bitmap.width) * u64::from(bitmap.height);
    }
    let render_elapsed = render_start.elapsed();

    println!("pages: {pages}");
    println!("load: {:.3} s", load_elapsed.as_secs_f64());
    println!(
        "render (96 DPI, all pages): {:.3} s",
        render_elapsed.as_secs_f64()
    );
    println!("pixels rendered: {total_pixels}");
    let target = 2.0;
    let verdict = if render_elapsed.as_secs_f64() < target {
        "PASS"
    } else {
        "FAIL"
    };
    println!("target < {target} s: {verdict}");
}
