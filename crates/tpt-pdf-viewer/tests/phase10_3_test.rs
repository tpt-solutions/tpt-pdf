//! Phase 10.3 — in-memory editing surface integration tests.
//!
//! Drives the overlay + form-filler + text-selection + presentation + drop
//! paths against PDFs built on the fly. Does NOT exercise persistence
//! to disk; that's deferred.

use lopdf::{Dictionary, Document, Object, Stream as LoStream};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_viewer::{
    build_accessible_summary, fill_form, handle_file_drop, handle_file_drops, select_text_on_page,
    EditingOverlay, FileDropEvent, FileDropOutcome, FormFiller, FormValue, OverlayAnnotation,
    OverlayShapeKind as ShapeKind, PdfViewer, PresentationMode,
};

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
        let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Resources", Object::Dictionary(resources));
        page.set("Contents", Object::Reference(content_id));
        let pid = doc.add_object(Object::Dictionary(page));
        page_ids.push(pid);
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
    let cid = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(cid));
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

fn build_pdf_with_widget(field_name: &str) -> Vec<u8> {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content = b"BT /F1 12 Tf 50 700 Td (Name:) Tj ET".to_vec();
    let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));
    let mut annot = Dictionary::new();
    annot.set("Subtype", Object::Name(b"Widget".to_vec()));
    annot.set(
        "Rect",
        Object::Array(vec![100.into(), 695.into(), 300.into(), 715.into()]),
    );
    annot.set("T", Object::string_literal(field_name));
    annot.set("FT", Object::Name(b"Tx".to_vec()));
    let annot_id = doc.add_object(Object::Dictionary(annot));
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
    );
    page.set("Contents", Object::Reference(content_id));
    page.set("Annots", Object::Array(vec![Object::Reference(annot_id)]));
    let page_id = doc.add_object(Object::Dictionary(page));
    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages_dict.set("Count", Object::Integer(1));
    doc.objects.insert(pages_id, Object::Dictionary(pages_dict));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let cid = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(cid));
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn editing_overlay_round_trips_annotations() {
    let mut ov = EditingOverlay::new();
    let id = ov.push_annotation(OverlayAnnotation::Highlight {
        page_1_indexed: 1,
        rect: [10.0, 20.0, 30.0, 40.0],
        color_rgb: [1.0, 0.85, 0.0],
        opacity: 0.4,
        author: Some("test".into()),
        contents: Some("note".into()),
    });
    assert_eq!(id, 0);
    assert_eq!(ov.annotations().len(), 1);

    ov.push_annotation(OverlayAnnotation::Shape {
        page_1_indexed: 1,
        rect: [10.0, 20.0, 30.0, 40.0],
        kind: ShapeKind::Square,
        stroke_rgb: [1.0, 0.0, 0.0],
        fill_rgb: None,
        stroke_width_pt: 1.5,
        cloud: false,
        author: None,
    });
    assert_eq!(ov.annotations_on_page(1).len(), 2);
    assert_eq!(ov.annotations_on_page(2).len(), 0);

    ov.remove_annotation(0);
    assert_eq!(ov.annotations().len(), 1);
}

#[test]
fn form_filler_applies_to_viewer_overlay() {
    let bytes = build_pdf_with_widget("email");
    let doc = PdfDocument::load(&bytes).unwrap();
    let mut viewer = PdfViewer::new(doc).unwrap();
    let mut ff = FormFiller::new();
    ff.set_text("email", "test@example.com");
    let applied = viewer.apply_form_filler(&ff);
    assert!(applied >= 1);
    assert_eq!(
        viewer.overlay().form_value("email"),
        Some(&FormValue::Text("test@example.com".into()))
    );
}

#[test]
fn fill_form_counts_widgets() {
    let bytes = build_pdf_with_widget("email");
    let doc = PdfDocument::load(&bytes).unwrap();
    let mut ff = FormFiller::new();
    ff.set_text("email", "test@example.com");
    let n = fill_form(&doc, &ff);
    assert_eq!(n, 1);
}

#[test]
fn text_selection_returns_substring() {
    let bytes = build_pdf(&["hello world"]);
    let doc = PdfDocument::load(&bytes).unwrap();
    let sel = select_text_on_page(&doc, 1, [-1000.0, -1000.0, 1000.0, 1000.0]).unwrap();
    let s = sel.to_string();
    assert!(
        s.contains("hello") || s.contains("world"),
        "selection text was: {s:?}"
    );
    assert!(sel.bounding_rect().is_some());
}

#[test]
fn text_selection_empty_drag_yields_empty_selection() {
    let bytes = build_pdf(&["a"]);
    let doc = PdfDocument::load(&bytes).unwrap();
    let sel = select_text_on_page(&doc, 1, [5000.0, 5000.0, 6000.0, 6000.0]).unwrap();
    assert_eq!(sel.len(), 0);
    assert!(sel.bounding_rect().is_none());
}

#[test]
fn presentation_mode_through_viewer() {
    let bytes = build_pdf(&["a", "b", "c"]);
    let doc = PdfDocument::load(&bytes).unwrap();
    let mut viewer = PdfViewer::new(doc).unwrap();
    assert!(!viewer.is_presentation_active());
    viewer.enter_presentation();
    assert!(viewer.is_presentation_active());
    assert!(viewer.presentation_next());
    assert_eq!(viewer.current_page(), 1);
    assert!(viewer.presentation_next());
    assert_eq!(viewer.current_page(), 2);
    assert!(!viewer.presentation_next()); // last page
    viewer.exit_presentation();
    assert!(!viewer.is_presentation_active());
}

#[test]
fn presentation_mode_object_independently() {
    let mut p = PresentationMode::new(2);
    assert!(!p.is_active());
    p.enter();
    assert!(p.is_active());
    assert!(p.next());
    assert_eq!(p.current_page(), 2);
    assert!(!p.next());
    p.set_loop(true);
    assert!(p.next());
    assert_eq!(p.current_page(), 1);
}

#[test]
fn handle_file_drop_distinguishes_pdf_vs_junk() {
    let pdf = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
    std::fs::write(pdf.path(), b"%PDF-1.4\nnot a real pdf\n").unwrap();
    let payload = pdf.path().to_string_lossy().into_owned();
    match handle_file_drop(&FileDropEvent::new(payload.clone())) {
        FileDropOutcome::NonPdf(_) | FileDropOutcome::Open(_, _) => {}
        other => panic!("expected NonPdf/Open, got {other:?}"),
    }
    match handle_file_drop(&FileDropEvent::new("")) {
        FileDropOutcome::Ignored => {}
        other => panic!("expected Ignored, got {other:?}"),
    }
    let outcomes = handle_file_drops(&[FileDropEvent::new(payload), FileDropEvent::new("")]);
    assert_eq!(outcomes.len(), 2);
    assert!(matches!(outcomes[1], FileDropOutcome::Ignored));
}

#[test]
fn accessible_summary_returns_headings_and_body() {
    let bytes = build_pdf(&["Title goes here", "body paragraph"]);
    let doc = PdfDocument::load(&bytes).unwrap();
    let summary = build_accessible_summary(&doc, 1).unwrap();
    assert_eq!(summary.page_1_indexed, 1);
    assert!(!summary.body_text.is_empty());
}
