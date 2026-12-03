//! Per-glyph positions from `page_glyphs`, on PDFs built with known widths.

use lopdf::{Dictionary, Document, Object, Stream};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::page_glyphs;

/// One page whose content is `content`, with font F1 = `font` and F2 = Courier.
fn pdf(content: &str, font: Dictionary) -> PdfDocument {
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let content_id = doc.add_object(Stream::new(Dictionary::new(), content.as_bytes().to_vec()));
    let f1 = doc.add_object(font);
    let mut courier = Dictionary::new();
    courier.set("Type", Object::Name(b"Font".to_vec()));
    courier.set("Subtype", Object::Name(b"Type1".to_vec()));
    courier.set("BaseFont", Object::Name(b"Courier".to_vec()));
    let f2 = doc.add_object(courier);
    let mut fonts = Dictionary::new();
    fonts.set("F1", Object::Reference(f1));
    fonts.set("F2", Object::Reference(f2));
    let mut resources = Dictionary::new();
    resources.set("Font", Object::Dictionary(fonts));
    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
    );
    page.set("Contents", Object::Reference(content_id));
    page.set("Resources", Object::Dictionary(resources));
    let page_id = doc.add_object(page);
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages.set("Count", Object::Integer(1));
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(catalog);
    doc.trailer.set("Root", Object::Reference(catalog_id));
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    PdfDocument::load(&bytes).unwrap()
}

fn helvetica_with_widths(first: i64, widths: &[i64]) -> Dictionary {
    let mut font = Dictionary::new();
    font.set("Type", Object::Name(b"Font".to_vec()));
    font.set("Subtype", Object::Name(b"Type1".to_vec()));
    font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    font.set("FirstChar", Object::Integer(first));
    font.set(
        "Widths",
        Object::Array(widths.iter().map(|w| Object::Integer(*w)).collect()),
    );
    font
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn glyph_advances_come_from_the_widths_array() {
    // A is 700 units, B is 300 units, at 10 pt from x = 50.
    let doc = pdf(
        "BT /F1 10 Tf 50 100 Td (AB) Tj ET",
        helvetica_with_widths(65, &[700, 300]),
    );
    let page = doc.get_page(1).unwrap();
    let glyphs = page_glyphs(&doc, &page).unwrap();
    assert_eq!(glyphs.len(), 2);
    assert_eq!(glyphs[0].ch, 'A');
    assert!(
        close(glyphs[0].bbox[0], 50.0) && close(glyphs[0].bbox[2], 57.0),
        "{:?}",
        glyphs[0]
    );
    assert_eq!(glyphs[1].ch, 'B');
    assert!(
        close(glyphs[1].bbox[0], 57.0) && close(glyphs[1].bbox[2], 60.0),
        "{:?}",
        glyphs[1]
    );
    // Boxes span one font size from the baseline.
    assert!(close(glyphs[0].bbox[1], 100.0) && close(glyphs[0].bbox[3], 110.0));
}

#[test]
fn courier_without_widths_is_monospaced() {
    // F2 is Courier with no widths: 600 units per glyph.
    let doc = pdf(
        "BT /F2 12 Tf 100 700 Td (Hi) Tj ET",
        helvetica_with_widths(0, &[]),
    );
    let page = doc.get_page(1).unwrap();
    let glyphs = page_glyphs(&doc, &page).unwrap();
    assert_eq!(glyphs.len(), 2);
    assert!(close(glyphs[0].bbox[0], 100.0) && close(glyphs[0].bbox[2], 107.2));
    assert!(close(glyphs[1].bbox[0], 107.2) && close(glyphs[1].bbox[2], 114.4));
}

#[test]
fn tj_adjustments_move_the_next_glyph() {
    // A TJ number of -1000 moves right by one em (10 pt at 10 pt).
    let doc = pdf(
        "BT /F1 10 Tf 50 100 Td [(A) -1000 (B)] TJ ET",
        helvetica_with_widths(65, &[500, 500]),
    );
    let page = doc.get_page(1).unwrap();
    let glyphs = page_glyphs(&doc, &page).unwrap();
    assert_eq!(glyphs.len(), 2);
    // A spans 50..55; the adjustment adds 10 pt; B starts at 50 + 5 + 10 = 65.
    assert!(close(glyphs[1].bbox[0], 65.0), "{:?}", glyphs[1]);
}

#[test]
fn ctm_scales_and_moves_glyph_boxes() {
    // cm doubles the scale and moves by (10, 20).
    let doc = pdf(
        "2 0 0 2 10 20 cm BT /F1 10 Tf 5 5 Td (A) Tj ET",
        helvetica_with_widths(65, &[500]),
    );
    let page = doc.get_page(1).unwrap();
    let glyphs = page_glyphs(&doc, &page).unwrap();
    assert_eq!(glyphs.len(), 1);
    // Origin (5,5) -> (15, 30) after cm; width 5 -> 10 after cm.
    assert!(
        close(glyphs[0].bbox[0], 20.0) && close(glyphs[0].bbox[2], 30.0),
        "{:?}",
        glyphs[0]
    );
}
