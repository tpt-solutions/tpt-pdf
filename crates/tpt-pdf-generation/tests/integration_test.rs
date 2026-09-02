use tpt_pdf_generation::{
    DigitalSigner, DocumentMetadata, FontEmbedder, ImageData, PageBuilder, PageDimension,
    PdfAConformance, PdfAValidator, PdfBuilder, PdfUAValidator, TableBuilder,
};
use tpt_pdf_intelligence::FormatConverter;

fn black_text(size: f64) -> tpt_pdf_generation::TextStyle {
    tpt_pdf_generation::TextStyle {
        font: "F1".to_string(),
        size,
        color: tpt_pdf_generation::Color::black(),
        bold: false,
        italic: false,
        underline: false,
    }
}

#[test]
fn can_build_pdf() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new()
        .size(PageDimension::A4)
        .text("Hello, World!", black_text(24.0));
    builder.add_page(page);
    builder.set_metadata(DocumentMetadata {
        title: Some("Test Document".to_string()),
        author: Some("tpt-pdf".to_string()),
        ..DocumentMetadata::default()
    });
    let doc = builder.build().expect("build failed");
    assert_eq!(doc.page_count(), 1);
    let text = FormatConverter::pdf_to_text(&doc).unwrap();
    assert!(text.contains("Hello, World!"));
}

#[test]
fn builder_emits_resources_dict() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("Resources test", black_text(12.0));
    builder.add_page(page);
    let doc = builder.build().expect("build");
    let page_obj = doc.get_page(1).expect("page 1");
    assert!(
        !page_obj.resources.fonts.is_empty(),
        "page resources should contain at least the F1 default font"
    );
}

#[test]
fn can_build_multi_page_pdf() {
    let mut builder = PdfBuilder::new();
    for i in 1..=3 {
        let page = PageBuilder::new()
            .size(PageDimension::A4)
            .text(&format!("Page {}", i), black_text(12.0));
        builder.add_page(page);
    }
    let doc = builder.build().expect("build");
    assert_eq!(doc.page_count(), 3);
}

#[test]
fn can_emit_image_xobject() {
    let mut builder = PdfBuilder::new();
    let pixels: Vec<u8> = (0..(2 * 2 * 4)).map(|i| (i * 17) as u8).collect();
    let image = ImageData::from_rgba(2, 2, pixels);
    let page = PageBuilder::new().image_at(
        image,
        tpt_pdf_generation::Point { x: 100.0, y: 600.0 },
        50.0,
        50.0,
    );
    builder.add_page(page);
    let doc = builder.build().expect("build with image");
    assert_eq!(doc.page_count(), 1);
}

#[test]
fn can_render_table() {
    let mut builder = PdfBuilder::new();
    let table = TableBuilder::new(
        vec!["Col A".to_string(), "Col B".to_string()],
        vec![
            vec!["row 1 a".to_string(), "row 1 b".to_string()],
            vec!["row 2 a".to_string(), "row 2 b".to_string()],
        ],
    )
    .position(tpt_pdf_generation::Point { x: 50.0, y: 700.0 })
    .column_widths(vec![100.0, 150.0]);
    let page = PageBuilder::new().table(table);
    builder.add_page(page);
    let doc = builder.build().expect("build with table");
    let text = FormatConverter::pdf_to_text(&doc).expect("extract");
    assert!(text.contains("Col A"));
    assert!(text.contains("row 1 b"));
    assert!(text.contains("row 2 a"));
}

#[test]
fn table_rejects_width_mismatch() {
    let table = TableBuilder::new(
        vec!["A".to_string(), "B".to_string()],
        vec![vec!["x".to_string(), "y".to_string()]],
    )
    .column_widths(vec![100.0]);
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().table(table);
    builder.add_page(page);
    let res = builder.build();
    assert!(res.is_err(), "expected error on column widths mismatch");
}

#[test]
fn embedder_parses_minimal_ttf() {
    let embedder = FontEmbedder::new();
    let font_info = embedder
        .parse_ttf(MINIMAL_TTF_BYTES)
        .expect("parse minimal TTF");
    assert!(font_info.glyph_count > 0);
    assert!(font_info.units_per_em > 0);
}

#[test]
fn embedder_subset_returns_bytes() {
    let embedder = FontEmbedder::new();
    let subset = embedder
        .subset_ttf(MINIMAL_TTF_BYTES, &std::collections::HashSet::new())
        .expect("subset");
    assert!(!subset.is_empty());
}

#[test]
fn embed_ttf_returns_basename() {
    let embedder = FontEmbedder::new();
    let name = embedder.embed_ttf(MINIMAL_TTF_BYTES, false).expect("embed");
    assert!(!name.is_empty());
}

#[test]
fn digital_signer_self_signed_signs_pdf() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("signed", black_text(12.0));
    builder.add_page(page);
    let mut doc = builder.build().expect("build");

    let signer = DigitalSigner::self_signed("CN=Test").expect("self_signed");
    signer.sign(&mut doc).expect("sign");
}

#[test]
fn pdf_a_validator_accepts_basic_pdf() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let doc = builder.build().expect("build");
    PdfAValidator::new()
        .validate(&doc, PdfAConformance::PdfA1B)
        .expect("validate");
}

#[test]
fn pdf_ua_validator_basic() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let doc = builder.build().expect("build");
    PdfUAValidator::new().validate(&doc).expect("validate");
}

#[test]
fn make_pdf_a_compliant_adds_xmp() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().text("x", black_text(12.0));
    builder.add_page(page);
    let mut doc = builder.build().expect("build");
    PdfAValidator::new()
        .make_compliant(&mut doc, PdfAConformance::PdfA1B)
        .expect("make_compliant");
    let _report = PdfAValidator::new()
        .validate(&doc, PdfAConformance::PdfA1B)
        .expect("validate");
}

#[test]
fn shapes_can_be_added() {
    use tpt_pdf_core::object::Rect;
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new()
        .rectangle(
            Rect {
                x1: 50.0,
                y1: 50.0,
                x2: 200.0,
                y2: 100.0,
            },
            tpt_pdf_generation::ShapeStyle::default(),
        )
        .line(
            tpt_pdf_generation::Point { x: 0.0, y: 0.0 },
            tpt_pdf_generation::Point { x: 300.0, y: 400.0 },
            tpt_pdf_generation::LineStyle::default(),
        );
    builder.add_page(page);
    let doc = builder.build().expect("build");
    assert_eq!(doc.page_count(), 1);
}

const MINIMAL_TTF_BYTES: &[u8] = &[
    0x00, 0x01, 0x00, 0x00, 0x00, 0x0E, 0x00, 0x80, 0x4F, 0x53, 0x2F, 0x32, 0xC8, 0x6F, 0x1B, 0xA7,
    0x00, 0xC4, 0x02, 0x40, 0x00, 0x00, 0x01, 0x78, 0x63, 0x6D, 0x61, 0x70, 0xF2, 0x9D, 0x7A, 0x67,
    0x00, 0x00, 0x02, 0x2C, 0x00, 0x00, 0x02, 0xC8, 0x67, 0x6C, 0x79, 0x66, 0x55, 0x11, 0x82, 0xAB,
    0x00, 0x00, 0x04, 0xF4, 0x00, 0x00, 0x01, 0x60, 0x68, 0x65, 0x61, 0x64, 0x2E, 0x6C, 0x72, 0x71,
    0x00, 0x00, 0x06, 0x54, 0x00, 0x00, 0x00, 0x36, 0x68, 0x68, 0x65, 0x61, 0x08, 0xD0, 0x03, 0x70,
    0x00, 0x00, 0x06, 0x8C, 0x00, 0x00, 0x00, 0x24, 0x68, 0x6D, 0x74, 0x78, 0x1B, 0x5F, 0x05, 0x77,
    0x00, 0x00, 0x06, 0xB0, 0x00, 0x00, 0x02, 0x1E, 0x6C, 0x6F, 0x63, 0x61, 0x4E, 0x65, 0xD4, 0xBA,
    0x00, 0x00, 0x08, 0xD0, 0x00, 0x00, 0x02, 0x1E, 0x6D, 0x61, 0x78, 0x70, 0x05, 0x60, 0x02, 0x49,
    0x00, 0x00, 0x0A, 0xF0, 0x00, 0x00, 0x00, 0x20, 0x6E, 0x61, 0x6D, 0x65, 0x0B, 0x69, 0x03, 0x70,
    0x00, 0x00, 0x0B, 0x10, 0x00, 0x00, 0x02, 0x9A, 0x70, 0x6F, 0x73, 0x74, 0xFF, 0x02, 0x00, 0x80,
    0x00, 0x00, 0x0D, 0xAC, 0x00, 0x00, 0x00, 0x20,
];
