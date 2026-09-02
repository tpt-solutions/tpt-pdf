use lopdf::{Dictionary, Document, Object, Stream as LoStream};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::PageRenderer;

/// A 200x100pt page with a red filled rectangle, a black stroked line, and
/// (optionally) blue text drawn with a real embedded TrueType font.
fn build_test_pdf(embedded_font: Option<&[u8]>) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();

    let content = b"1 0 0 rg 40 20 100 50 re f\n\
                     0 0 0 RG 4 w 0 0 m 200 100 l S\n\
                     0 0 1 rg BT /F1 36 Tf 10 10 Td (Hi) Tj ET\n"
        .to_vec();
    let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));

    let mut font_dict = Dictionary::new();
    if let Some(font_bytes) = embedded_font {
        let font_file_id = doc.add_object(LoStream::new(Dictionary::new(), font_bytes.to_vec()));

        let mut descriptor = Dictionary::new();
        descriptor.set("Type", Object::Name(b"FontDescriptor".to_vec()));
        descriptor.set("FontName", Object::Name(b"EmbeddedSans".to_vec()));
        descriptor.set("Flags", Object::Integer(32));
        descriptor.set(
            "FontBBox",
            Object::Array(vec![0.into(), 0.into(), 1000.into(), 1000.into()]),
        );
        descriptor.set("ItalicAngle", Object::Integer(0));
        descriptor.set("Ascent", Object::Integer(900));
        descriptor.set("Descent", Object::Integer(-200));
        descriptor.set("CapHeight", Object::Integer(700));
        descriptor.set("StemV", Object::Integer(80));
        descriptor.set("FontFile2", Object::Reference(font_file_id));
        let descriptor_id = doc.add_object(descriptor);

        font_dict.set("Type", Object::Name(b"Font".to_vec()));
        font_dict.set("Subtype", Object::Name(b"TrueType".to_vec()));
        font_dict.set("BaseFont", Object::Name(b"EmbeddedSans".to_vec()));
        font_dict.set("FontDescriptor", Object::Reference(descriptor_id));
    } else {
        // A standard (non-embedded) font: no FontDescriptor/FontFile2 at all,
        // exercising the system-fallback font path instead.
        font_dict.set("Type", Object::Name(b"Font".to_vec()));
        font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
        font_dict.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    }
    let font_id = doc.add_object(font_dict);

    let mut fonts = Dictionary::new();
    fonts.set("F1", Object::Reference(font_id));
    let mut resources = Dictionary::new();
    resources.set("Font", Object::Dictionary(fonts));

    let mut page = Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![0.into(), 0.into(), 200.into(), 100.into()]),
    );
    page.set("Resources", Object::Dictionary(resources));
    page.set("Contents", Object::Reference(content_id));
    let page_id = doc.add_object(Object::Dictionary(page));

    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
    pages.set("Count", Object::Integer(1));
    doc.objects.insert(pages_id, Object::Dictionary(pages));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let catalog_id = doc.add_object(Object::Dictionary(catalog));

    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut buf = Vec::new();
    doc.save_to(&mut buf).expect("serialize fixture pdf");
    buf
}

#[test]
fn can_render_page() {
    let bytes = build_test_pdf(None);
    let doc = PdfDocument::load(&bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    let renderer = PageRenderer::new();

    let bitmap = renderer.render_to_bitmap(&doc, &page, 72.0).expect("render page");
    assert_eq!(bitmap.width, 200);
    assert_eq!(bitmap.height, 100);

    let non_white = bitmap
        .data
        .chunks_exact(4)
        .filter(|px| *px != [255, 255, 255, 255])
        .count();
    assert!(
        non_white > 0,
        "expected the filled rectangle and stroked line to paint non-white pixels"
    );
}

#[test]
fn fills_rectangle_with_the_requested_color() {
    let bytes = build_test_pdf(None);
    let doc = PdfDocument::load(&bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    let renderer = PageRenderer::new();
    let bitmap = renderer.render_to_bitmap(&doc, &page, 72.0).expect("render page");

    // The rectangle is filled red (1 0 0 rg) at PDF coords x:[40,140] y:[20,70],
    // i.e. device pixels roughly x:[40,140] y:[30,80] after the y-flip. Sample
    // its center, well away from the diagonal stroke and the text baseline.
    let x = 90u32;
    let y = 50u32;
    let idx = ((y * bitmap.width + x) * 4) as usize;
    let px = &bitmap.data[idx..idx + 4];
    assert!(
        px[0] > 200 && px[1] < 60 && px[2] < 60,
        "expected a red pixel at the rectangle's center, got {:?}",
        px
    );
}

#[test]
fn renders_embedded_truetype_glyphs_when_a_system_font_is_available() {
    // Uses a real installed TrueType font as the "embedded" program, so this
    // exercises actual FontFile2 extraction + outline rasterization rather
    // than only the system-fallback path.
    const CANDIDATES: &[&str] = &[
        "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ];
    let Some(font_bytes) = CANDIDATES.iter().find_map(|p| std::fs::read(p).ok()) else {
        eprintln!("skipping: no system TrueType font found to embed in the test fixture");
        return;
    };

    let bytes = build_test_pdf(Some(&font_bytes));
    let doc = PdfDocument::load(&bytes).expect("load fixture pdf");
    let page = doc.get_page(1).expect("page 1");
    let renderer = PageRenderer::new();
    let bitmap = renderer.render_to_bitmap(&doc, &page, 144.0).expect("render page");

    let has_blue_glyph_pixel = bitmap
        .data
        .chunks_exact(4)
        .any(|px| px[2] > 180 && px[0] < 80 && px[1] < 80);
    assert!(
        has_blue_glyph_pixel,
        "expected blue text pixels from the embedded-font glyph rendering"
    );
}
