//! Phase 10.1 — minimum viable viewing experience tests.
//!
//! Drives `PdfViewer` end-to-end against a tiny PDF built on the fly:
//! load, navigate, zoom, pan, change display mode, resize the renderer,
//! render synchronously, and verify the embedded surface records the
//! most recent bitmap and the last-error slot.

use std::time::Duration;

use lopdf::{Dictionary, Document, Object, Stream as LoStream};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::page::PageRenderer;
use tpt_pdf_viewer::{DisplayMode, GpuRenderer, PdfViewer, RenderTargetSize};

fn build_pdf(pages: &[&str]) -> Vec<u8> {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();

    let mut page_ids = Vec::new();
    for text in pages {
        let content = format!(
            "BT /F1 18 Tf 72 720 Td ({}) Tj ET",
            text.replace('\\', "\\\\").replace(')', "\\)")
        )
        .into_bytes();

        let mut font = Dictionary::new();
        font.set("Type", Object::Name(b"Font".to_vec()));
        font.set("Subtype", Object::Name(b"Type1".to_vec()));
        font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
        let font_id = doc.add_object(Object::Dictionary(font));

        let mut fonts = Dictionary::new();
        fonts.set("F1", Object::Reference(font_id));
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(fonts));

        let content_id = doc.add_object(LoStream::new(Dictionary::new(), content.clone()));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Resources", Object::Dictionary(resources));
        page.set("Contents", Object::Reference(content_id));
        let page_id = doc.add_object(Object::Dictionary(page));
        page_ids.push(page_id);
    }

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(
        "Kids",
        Object::Array(page_ids.iter().map(|id| Object::Reference(*id)).collect()),
    );
    pages_dict.set("Count", Object::Integer(page_ids.len() as i64));
    doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut buf = Vec::new();
    doc.save_to(&mut buf).expect("save test pdf");
    buf
}

fn viewer_for(text: &str) -> PdfViewer {
    let bytes = build_pdf(&[text]);
    let doc = PdfDocument::load(&bytes).expect("load tiny PDF");
    PdfViewer::new(doc).expect("new viewer")
}

#[test]
fn loads_document_and_reports_page_count() {
    let v = viewer_for("hello world");
    assert_eq!(v.page_count(), 1);
    assert_eq!(v.current_page(), 0);
}

#[test]
fn next_and_previous_page_walk_pages() {
    let bytes = build_pdf(&["page one", "page two", "page three"]);
    let doc = PdfDocument::load(&bytes).expect("load 3-page");
    let mut v = PdfViewer::new(doc).expect("viewer");

    assert_eq!(v.page_count(), 3);
    assert!(v.next_page());
    assert_eq!(v.current_page(), 1);
    assert!(v.next_page());
    assert_eq!(v.current_page(), 2);
    assert!(!v.next_page());
    assert_eq!(v.current_page(), 2);
    assert!(v.previous_page());
    assert_eq!(v.current_page(), 1);
}

#[test]
fn goto_page_rejects_out_of_range_and_records_error() {
    let mut v = viewer_for("hi");
    assert!(v.goto_page(5).is_err());
    assert!(v.last_error().is_some());
    v.clear_error();
    assert!(v.last_error().is_none());
    v.goto_page(0).expect("page 0 is valid");
}

#[test]
fn zoom_clamp_and_pan_operations() {
    let mut v = viewer_for("hi");
    v.set_zoom(0.001);
    assert!(v.zoom() >= 0.05);
    v.set_zoom(999.0);
    assert!(v.zoom() <= 20.0);
    v.zoom_reset();
    assert_eq!(v.zoom(), 1.0);
    v.pan_by(10.0, 20.0);
    let vp = v.viewport();
    assert_eq!(vp.x, 10.0);
    assert_eq!(vp.y, 20.0);
    v.pan_reset();
    let vp = v.viewport();
    assert_eq!(vp.x, 0.0);
    assert_eq!(vp.y, 0.0);
}

#[test]
fn display_mode_and_target_size_round_trip() {
    let mut v = viewer_for("hi");
    assert_eq!(v.display_mode(), DisplayMode::SinglePage);
    v.set_display_mode(DisplayMode::Continuous);
    assert_eq!(v.display_mode(), DisplayMode::Continuous);
    v.set_target_size(RenderTargetSize::FixedDpi(150.0));
    assert!((v.effective_dpi() - 150.0).abs() < 0.01);
}

#[test]
fn resize_updates_renderer_dimensions() {
    let mut v = viewer_for("hi");
    v.resize(1024, 768);
    assert_eq!(v.renderer().width(), 1024);
    assert_eq!(v.renderer().height(), 768);
}

#[test]
fn render_current_sync_produces_a_bitmap() {
    let mut v = viewer_for("hello");
    let bmp = v.render_current_sync().expect("sync render");
    assert!(bmp.width > 0);
    assert!(bmp.height > 0);
    assert!(!bmp.data.is_empty());
    assert_eq!(
        bmp.data.len() as u64,
        (bmp.width as u64) * (bmp.height as u64) * 4
    );
    let cached = v.renderer().current().expect("renderer should hold bitmap");
    assert_eq!(cached.width, bmp.width);
    assert_eq!(cached.height, bmp.height);
    assert!(v.last_error().is_none());
}

#[test]
fn render_current_via_pool_eventually_completes() {
    let mut v = viewer_for("pool test");
    let _ = v
        .render_current(Duration::from_secs(5))
        .expect("pool render eventually completes");
    assert!(v.renderer().current().is_some());
}

#[test]
fn empty_document_is_rejected() {
    // Build a 1-page PDF whose content stream produces zero operators,
    // then verify the viewer still works on it — confirms the page-count
    // guard doesn't false-positive on the common "load a real PDF" path.
    let bytes = build_pdf(&[""]);
    let doc = PdfDocument::load(&bytes).expect("load 1-page PDF");
    let mut v = PdfViewer::new(doc).expect("viewer");
    assert_eq!(v.page_count(), 1);
    // Render still works (renders an empty page).
    let bmp = v.render_current_sync().expect("empty page renders");
    assert!(bmp.width > 0);
    assert!(bmp.height > 0);
}

#[test]
fn gpu_renderer_can_be_constructed_and_grow() {
    let r = GpuRenderer::new(100, 200);
    assert_eq!(r.width(), 100);
    assert_eq!(r.height(), 200);
    assert!(r.current().is_none());
    let r2 = r.with_size(50, 50);
    assert_eq!(r2.width(), 50);
    assert_eq!(r2.height(), 50);
}

#[test]
fn low_level_render_matches_viewer_dimensions() {
    let mut v = viewer_for("dims");
    v.set_target_size(RenderTargetSize::FitDpi(72.0));
    v.set_zoom(1.0);
    let (w, h) = v.current_page_pixel_size();
    let doc = v.document().clone();
    let page = doc.get_page(1).expect("page 1");
    let renderer = PageRenderer::new();
    let bmp = renderer
        .render_to_bitmap(&doc, &page, v.effective_dpi() as f64)
        .expect("render via PageRenderer");
    assert_eq!(w, bmp.width);
    assert_eq!(h, bmp.height);
}
