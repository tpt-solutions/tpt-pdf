use tpt_pdf_generation::{DocumentMetadata, PageBuilder, PageDimension, PdfBuilder};
use tpt_pdf_intelligence::FormatConverter;

#[test]
fn can_build_pdf() {
    let mut builder = PdfBuilder::new();
    let page = PageBuilder::new().size(PageDimension::A4).text(
        "Hello, World!",
        tpt_pdf_generation::TextStyle {
            font: "F1".to_string(),
            size: 24.0,
            color: tpt_pdf_generation::Color,
            bold: false,
            italic: false,
            underline: false,
        },
    );
    builder.add_page(page);
    builder.set_metadata(DocumentMetadata {
        title: Some("Test Document".to_string()),
        author: Some("tpt-pdf".to_string()),
        ..DocumentMetadata::default()
    });
    let doc = match builder.build() {
        Ok(d) => d,
        Err(e) => panic!("build failed: {}", e),
    };
    assert_eq!(doc.page_count(), 1);
    let text = FormatConverter::pdf_to_text(&doc).unwrap();
    assert!(text.contains("Hello, World!"));
}
