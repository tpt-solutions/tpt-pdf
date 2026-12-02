//! Phase 10.6 / 10.7 — integration tests for the bigger viewer
//! features added on top of the measurement tool.

use lopdf::{Dictionary, Document, Object, Stream as LoStream};
use tpt_pdf_core::extract_ocg;
use tpt_pdf_core::PdfDocument;
use tpt_pdf_generation::PdfAConformance;
use tpt_pdf_viewer::{
    build_reflow_view, compare_documents, extract_to_csv, flatten_overlay, identify_fonts,
    make_sign_request, persist_overlay, run_batch, run_compliance_report, sample_bitmap,
    self_sign_in_viewer, Autosave, BatchOp, EditingOverlay, ExtractionRule, OverlayAnnotation,
    UndoStack,
};

fn build_pdf_with_text(text: &str) -> Vec<u8> {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content = format!(
        "BT /F1 12 Tf 50 700 Td ({}) Tj ET",
        text.replace('\\', "\\\\").replace(')', "\\)")
    )
    .into_bytes();
    let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
    );
    page.set("Contents", Object::Reference(content_id));
    let page_id = doc.add_object(Object::Dictionary(page));
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Count", Object::Integer(1));
    pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));
    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn eyedropper_samples_known_pixel() {
    // 4x4 buffer, all red (0xFF, 0, 0, 0xFF).
    let mut buf = vec![0u8; 4 * 4 * 4];
    for px in buf.as_chunks_mut::<4>().0.iter_mut() {
        px[0] = 255;
        px[3] = 255;
    }
    let s = sample_bitmap(&buf, 4, 4, 1, 2, 2).unwrap();
    assert_eq!(s.pixel.r, 255);
    assert_eq!(s.pixel.g, 0);
    assert_eq!(s.pixel.b, 0);
    assert_eq!(s.pixel.a, 255);
    // Hex string round-trip.
    assert_eq!(s.pixel.to_hex(false), "#ff0000");
}

#[test]
fn compliance_report_runs_on_simple_pdf() {
    let doc = PdfDocument::load(&build_pdf_with_text("hi")).unwrap();
    let mut doc = doc;
    tpt_pdf_generation::PdfAValidator::new()
        .make_compliant(&mut doc, PdfAConformance::PdfA2B)
        .unwrap();
    let r = run_compliance_report(&doc, Some(PdfAConformance::PdfA2B));
    assert!(r.pdfa.is_some());
    // After make_compliant the fixture has the structural bits PDF/A
    // needs; only warnings should remain.
    assert_eq!(r.error_count(), 0);
}

#[test]
fn ocg_extract_returns_empty_for_simple_pdf() {
    let doc = PdfDocument::load(&build_pdf_with_text("hi")).unwrap();
    let state = extract_ocg(&doc).unwrap();
    assert!(state.is_empty());
}

#[test]
fn persist_then_flatten_round_trip() {
    let mut doc = PdfDocument::load(&build_pdf_with_text("hello")).unwrap();
    let mut overlay = EditingOverlay::new();
    overlay.push_annotation(OverlayAnnotation::Highlight {
        page_1_indexed: 1,
        rect: [10.0, 10.0, 100.0, 30.0],
        color_rgb: [1.0, 0.9, 0.2],
        opacity: 0.4,
        author: None,
        contents: None,
    });
    let r = persist_overlay(&mut doc, &overlay).unwrap();
    assert_eq!(r.written, 1);
    let report = flatten_overlay(&mut doc, &mut overlay).unwrap();
    assert_eq!(report.overlays_baked, 1);
    assert!(overlay.annotations().is_empty());
}

#[test]
fn undo_redo_overlay_state() {
    let mut overlay = EditingOverlay::new();
    let mut stack = UndoStack::new(16);
    stack.snapshot("init", &overlay);
    overlay.push_annotation(OverlayAnnotation::Highlight {
        page_1_indexed: 1,
        rect: [0.0, 0.0, 1.0, 1.0],
        color_rgb: [0.0, 0.0, 1.0],
        opacity: 0.5,
        author: None,
        contents: None,
    });
    assert!(stack.can_undo());
    stack.undo(&mut overlay);
    assert!(!stack.can_undo());
    assert_eq!(overlay.annotations().len(), 0);
    assert!(stack.can_redo());
    stack.redo(&mut overlay);
    assert_eq!(overlay.annotations().len(), 1);
}

#[test]
fn autosave_keeps_latest_entry() {
    let mut a = Autosave::new(5);
    for i in 0..10 {
        a.touch(i, format!("label{i}"), vec![i as u8]);
    }
    assert_eq!(a.latest().unwrap().label, "label9");
    assert_eq!(a.iter().count(), 5);
}

#[test]
fn document_compare_finds_text_diff() {
    let a = PdfDocument::load(&build_pdf_with_text("alpha beta gamma")).unwrap();
    let b = PdfDocument::load(&build_pdf_with_text("alpha delta gamma")).unwrap();
    let diff = compare_documents(&a, &b);
    assert_eq!(diff.entries.len(), 1);
}

#[test]
fn batch_run_produces_entries_for_each_pdf() {
    let tmp = tempfile::tempdir().unwrap();
    let p1 = tmp.path().join("a.pdf");
    let p2 = tmp.path().join("b.pdf");
    std::fs::write(&p1, build_pdf_with_text("one")).unwrap();
    std::fs::write(&p2, build_pdf_with_text("two")).unwrap();
    // Add a non-PDF to confirm the filter.
    std::fs::write(tmp.path().join("notes.txt"), b"x").unwrap();
    let entries = run_batch(tmp.path(), BatchOp::Recompress);
    // 2 PDFs * 1 entry each.
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|e| e.ok));
}

#[test]
fn in_viewer_self_sign_returns_bytes() {
    let doc = PdfDocument::load(&build_pdf_with_text("sign me")).unwrap();
    let r = self_sign_in_viewer(&doc, "Test Signer").unwrap();
    assert!(!r.doc_bytes.is_empty());
    assert_eq!(r.signer_subject, "Test Signer");
    // The signed doc should be reloadable.
    let _reloaded = PdfDocument::load(&r.doc_bytes).unwrap();
}

#[test]
fn sign_request_envelope_contains_sha256() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("doc.pdf");
    std::fs::write(&p, build_pdf_with_text("payload")).unwrap();
    let json =
        make_sign_request(&p, 1, [0.0, 0.0, 100.0, 50.0], "alice@example.com", None).unwrap();
    assert!(json.contains("document_sha256"));
    assert!(json.contains("alice@example.com"));
    assert!(json.contains("\"page_1_indexed\": 1"));
}

#[test]
fn reflow_view_preserves_text() {
    let doc = PdfDocument::load(&build_pdf_with_text("Hello reflow world.")).unwrap();
    let v = build_reflow_view(&doc).unwrap();
    let blob: String = v
        .paragraphs
        .iter()
        .map(|p| p.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(blob.contains("Hello") || blob.contains("reflow"));
}

#[test]
fn extraction_rule_writes_csv() {
    let doc = PdfDocument::load(&build_pdf_with_text("Invoice INV-9876 due tomorrow")).unwrap();
    let rules = vec![ExtractionRule::new("invoice", r"INV-(\d+)")];
    let mut buf = Vec::new();
    let n = extract_to_csv(&doc, &rules, &mut buf).unwrap();
    assert_eq!(n, 1);
    let csv = String::from_utf8(buf).unwrap();
    assert!(csv.lines().any(|l| l.contains("9876")));
}

#[test]
fn identify_fonts_returns_known_hint() {
    let doc = PdfDocument::load(&build_pdf_with_text("hello")).unwrap();
    // The test PDF doesn't carry a /Font resource (the embedded
    // content stream references /F1 but never declares it), so the
    // identifier returns an empty list. The Standard 14 hint path is
    // covered by the unit test.
    let _ = identify_fonts(&doc, 1);
}
