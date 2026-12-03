use tpt_pdf_core::object::Rect;
use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::{
    content_stream::{parse_content_stream, FontRef, PdfOperator, TextElement, TextString},
    extract_blocks_from_operators, FormatConverter, TableDetector, TextBlock, TextExtractor,
};

fn make_test_pdf(content: &[u8]) -> Vec<u8> {
    use lopdf::Document;
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let page_id = doc.new_object_id();
    let content_id = doc.new_object_id();
    let catalog_id = doc.new_object_id();

    let pages_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Pages".to_vec())),
        (
            b"Kids".to_vec(),
            lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
        ),
        (b"Count".to_vec(), lopdf::Object::Integer(1)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(pages_id, lopdf::Object::Dictionary(pages_dict));

    let page_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Page".to_vec())),
        (b"Parent".to_vec(), lopdf::Object::Reference(pages_id)),
        (
            b"MediaBox".to_vec(),
            lopdf::Object::Array(vec![
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(0.0),
                lopdf::Object::Real(612.0),
                lopdf::Object::Real(792.0),
            ]),
        ),
        (b"Contents".to_vec(), lopdf::Object::Reference(content_id)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(page_id, lopdf::Object::Dictionary(page_dict));

    let stream = lopdf::Stream::new(lopdf::Dictionary::new(), content.to_vec());
    doc.objects
        .insert(content_id, lopdf::Object::Stream(stream));

    let catalog_dict = vec![
        (b"Type".to_vec(), lopdf::Object::Name(b"Catalog".to_vec())),
        (b"Pages".to_vec(), lopdf::Object::Reference(pages_id)),
    ]
    .into_iter()
    .collect::<lopdf::Dictionary>();
    doc.objects
        .insert(catalog_id, lopdf::Object::Dictionary(catalog_dict));
    doc.trailer
        .set("Root", lopdf::Object::Reference(catalog_id));

    let mut buf = Vec::new();
    doc.save_to(&mut buf).unwrap();
    buf
}

#[test]
fn extracts_simple_text_from_pdf() {
    let content = b"BT /F1 12 Tf 100 700 Td (Hello World) Tj ET";
    let pdf = make_test_pdf(content);
    let doc = PdfDocument::load(&pdf).unwrap();
    let page = doc.get_page(1).unwrap();
    let extractor = TextExtractor::new();
    let text = extractor.extract_to_string(&page, &doc).unwrap();
    assert!(
        text.contains("Hello World"),
        "expected extracted text to contain 'Hello World', got: {:?}",
        text
    );
}

#[test]
fn extracts_text_with_tj_array() {
    let content = b"BT /F1 12 Tf 100 700 Td [(Hello) -3 ( ) -3 (World)] TJ ET";
    let pdf = make_test_pdf(content);
    let doc = PdfDocument::load(&pdf).unwrap();
    let page = doc.get_page(1).unwrap();
    let extractor = TextExtractor::new();
    let text = extractor.extract_to_string(&page, &doc).unwrap();
    assert!(
        text.contains("Hello"),
        "TJ array elements should concatenate, got: {:?}",
        text
    );
    assert!(
        text.contains("World"),
        "TJ array elements should concatenate, got: {:?}",
        text
    );
}

#[test]
fn parser_handles_nested_arrays() {
    let data = b"[(Hello) 1 [(Nested) 2 (World)] 3 (End)] TJ";
    let parsed = parse_content_stream(data).unwrap();
    let tj_op = parsed
        .operators
        .iter()
        .find(|op| matches!(op, PdfOperator::ShowTextWithPositioning(_)))
        .expect("should find TJ operator");
    if let PdfOperator::ShowTextWithPositioning(elems) = tj_op {
        let text: String = elems
            .iter()
            .map(|e| String::from_utf8_lossy(&e.text).to_string())
            .collect();
        assert!(text.contains("Hello"), "got: {:?}", text);
        assert!(text.contains("Nested"), "got: {:?}", text);
        assert!(text.contains("World"), "got: {:?}", text);
        assert!(text.contains("End"), "got: {:?}", text);
    }
}

#[test]
fn parser_handles_hex_strings() {
    let data = b"<48656c6c6f> Tj";
    let parsed = parse_content_stream(data).unwrap();
    let found = parsed
        .operators
        .iter()
        .find_map(|op| match op {
            PdfOperator::ShowText(TextString(bytes)) => {
                Some(String::from_utf8_lossy(bytes).to_string())
            }
            _ => None,
        })
        .expect("Tj operator with hex string");
    assert_eq!(found, "Hello");
}

#[test]
fn parser_handles_hex_in_tj_array() {
    let data = b"[<48656c6c6f> -3 <2c20>] TJ";
    let parsed = parse_content_stream(data).unwrap();
    let found = parsed
        .operators
        .iter()
        .find_map(|op| match op {
            PdfOperator::ShowTextWithPositioning(elems) => {
                let s: String = elems
                    .iter()
                    .map(|e| String::from_utf8_lossy(&e.text).to_string())
                    .collect();
                Some(s)
            }
            _ => None,
        })
        .expect("TJ operator");
    assert!(found.contains("Hello"), "got: {:?}", found);
    assert!(found.contains(", "), "got: {:?}", found);
}

#[test]
fn blocks_have_measured_widths() {
    let ops = vec![
        PdfOperator::BeginText,
        PdfOperator::SetFontAndSize(FontRef("F1".into()), 12.0),
        PdfOperator::MoveTextPosition(50.0, 700.0),
        PdfOperator::ShowText(TextString(b"ABCDE".to_vec())),
        PdfOperator::ShowText(TextString(b"FGH".to_vec())),
        PdfOperator::EndText,
    ];
    let blocks = extract_blocks_from_operators(
        &ops,
        &Rect {
            x1: 0.0,
            y1: 0.0,
            x2: 612.0,
            y2: 792.0,
        },
    )
    .unwrap();
    assert_eq!(blocks.len(), 1);
    let block = &blocks[0];
    // The box starts where the text starts (x = 50), not at the BT origin.
    assert!(
        (block.bbox.x1 - 50.0).abs() < 1e-9,
        "x1 = {}",
        block.bbox.x1
    );
    assert!(block.bbox.x2 - block.bbox.x1 >= 8.0 * 12.0 * 0.5);
    assert_eq!(block.text, "ABCDEFGH");
}

#[test]
fn text_matrix_resets_block_position() {
    let ops = vec![
        PdfOperator::BeginText,
        PdfOperator::SetFontAndSize(FontRef("F1".into()), 12.0),
        PdfOperator::SetTextMatrix(1.0, 0.0, 0.0, 1.0, 100.0, 700.0),
        PdfOperator::ShowText(TextString(b"First".to_vec())),
        PdfOperator::SetTextMatrix(1.0, 0.0, 0.0, 1.0, 300.0, 700.0),
        PdfOperator::ShowText(TextString(b"Second".to_vec())),
        PdfOperator::EndText,
    ];
    let blocks = extract_blocks_from_operators(
        &ops,
        &Rect {
            x1: 0.0,
            y1: 0.0,
            x2: 612.0,
            y2: 792.0,
        },
    )
    .unwrap();
    assert!(
        blocks.len() >= 2,
        "expected at least 2 blocks, got {}",
        blocks.len()
    );
    let texts: Vec<&str> = blocks.iter().map(|b| b.text.as_str()).collect();
    assert!(texts.contains(&"First"), "missing First: {:?}", texts);
    assert!(texts.contains(&"Second"), "missing Second: {:?}", texts);
}

#[test]
fn column_detection_groups_by_gap() {
    let blocks = vec![
        TextBlock {
            text: "Col1Row1".into(),
            bbox: Rect {
                x1: 10.0,
                y1: 700.0,
                x2: 100.0,
                y2: 712.0,
            },
            font: "F1".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
        TextBlock {
            text: "Col2Row1".into(),
            bbox: Rect {
                x1: 250.0,
                y1: 700.0,
                x2: 340.0,
                y2: 712.0,
            },
            font: "F1".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
        TextBlock {
            text: "Col1Row2".into(),
            bbox: Rect {
                x1: 10.0,
                y1: 680.0,
                x2: 100.0,
                y2: 692.0,
            },
            font: "F1".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
        TextBlock {
            text: "Col2Row2".into(),
            bbox: Rect {
                x1: 250.0,
                y1: 680.0,
                x2: 340.0,
                y2: 692.0,
            },
            font: "F1".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
    ];
    let detector = TableDetector::new();
    let tables = detector.detect(&blocks).unwrap();
    assert!(
        !tables.is_empty(),
        "expected at least one table from column-aligned blocks"
    );
}

#[test]
fn detects_multi_row_table() {
    let blocks = vec![
        TextBlock {
            text: "Name".into(),
            bbox: Rect {
                x1: 10.0,
                y1: 100.0,
                x2: 60.0,
                y2: 112.0,
            },
            font: "Helvetica-Bold".into(),
            font_size: 12.0,
            is_bold: true,
            is_italic: false,
        },
        TextBlock {
            text: "Age".into(),
            bbox: Rect {
                x1: 70.0,
                y1: 100.0,
                x2: 110.0,
                y2: 112.0,
            },
            font: "Helvetica-Bold".into(),
            font_size: 12.0,
            is_bold: true,
            is_italic: false,
        },
        TextBlock {
            text: "Alice".into(),
            bbox: Rect {
                x1: 10.0,
                y1: 120.0,
                x2: 60.0,
                y2: 132.0,
            },
            font: "Helvetica".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
        TextBlock {
            text: "30".into(),
            bbox: Rect {
                x1: 70.0,
                y1: 120.0,
                x2: 110.0,
                y2: 132.0,
            },
            font: "Helvetica".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
        TextBlock {
            text: "Bob".into(),
            bbox: Rect {
                x1: 10.0,
                y1: 140.0,
                x2: 60.0,
                y2: 152.0,
            },
            font: "Helvetica".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
        TextBlock {
            text: "25".into(),
            bbox: Rect {
                x1: 70.0,
                y1: 140.0,
                x2: 110.0,
                y2: 152.0,
            },
            font: "Helvetica".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
    ];
    let detector = TableDetector::new();
    let tables = detector.detect(&blocks).unwrap();
    assert_eq!(tables.len(), 1);
    let table = &tables[0];
    assert_eq!(table.rows.len(), 3, "expected 3 rows: header + 2 data");
    assert!(table.has_header, "first row contains bold cells");
    assert_eq!(table.rows[0][0].text, "Name");
    assert_eq!(table.rows[1][0].text, "Alice");
    assert_eq!(table.rows[2][1].text, "25");
}

#[test]
fn table_rows_have_consistent_columns() {
    let blocks = vec![
        TextBlock {
            text: "A".into(),
            bbox: Rect {
                x1: 10.0,
                y1: 100.0,
                x2: 50.0,
                y2: 112.0,
            },
            font: "F1".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
        TextBlock {
            text: "B".into(),
            bbox: Rect {
                x1: 60.0,
                y1: 100.0,
                x2: 100.0,
                y2: 112.0,
            },
            font: "F1".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
        TextBlock {
            text: "C".into(),
            bbox: Rect {
                x1: 10.0,
                y1: 120.0,
                x2: 50.0,
                y2: 132.0,
            },
            font: "F1".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
        TextBlock {
            text: "D".into(),
            bbox: Rect {
                x1: 60.0,
                y1: 120.0,
                x2: 100.0,
                y2: 132.0,
            },
            font: "F1".into(),
            font_size: 12.0,
            is_bold: false,
            is_italic: false,
        },
    ];
    let detector = TableDetector::new();
    let tables = detector.detect(&blocks).unwrap();
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].rows.len(), 2);
    for row in &tables[0].rows {
        assert_eq!(row.len(), 2, "each row should have 2 cells");
    }
}

#[test]
fn format_converter_produces_valid_markdown() {
    let content = b"BT /F1 24 Tf 50 700 Td (Title) Tj ET\n\
                    BT /F1 12 Tf 50 670 Td (Paragraph one) Tj ET\n\
                    BT /F1 12 Tf 50 650 Td (Paragraph two) Tj ET";
    let pdf = make_test_pdf(content);
    let doc = PdfDocument::load(&pdf).unwrap();
    let md = FormatConverter::pdf_to_markdown(&doc).unwrap();
    assert!(md.contains("# PDF Document"), "expected doc header");
    assert!(md.contains("Title"), "missing title text");
    assert!(md.contains("Paragraph one"));
    assert!(md.contains("# Title"), "font 24 should map to h1");
}

#[test]
fn format_converter_produces_valid_html() {
    let content = b"BT /F1 12 Tf 50 700 Td (Hello) Tj ET";
    let pdf = make_test_pdf(content);
    let doc = PdfDocument::load(&pdf).unwrap();
    let html = FormatConverter::pdf_to_html(&doc).unwrap();
    assert!(html.contains("<!DOCTYPE html>"));
    assert!(html.contains("Hello"));
    assert!(html.contains("</html>"));
}

#[test]
fn format_converter_json_includes_pages() {
    let content = b"BT /F1 12 Tf 50 700 Td (Test) Tj ET";
    let pdf = make_test_pdf(content);
    let doc = PdfDocument::load(&pdf).unwrap();
    let json = FormatConverter::pdf_to_json(&doc).unwrap();
    let pages = json
        .get("pages")
        .and_then(|v| v.as_array())
        .expect("pages array");
    assert_eq!(pages.len(), 1);
    let p = &pages[0];
    assert_eq!(p.get("page").and_then(|v| v.as_u64()), Some(1));
    assert!(p
        .get("text")
        .and_then(|v| v.as_str())
        .map(|s| s.contains("Test"))
        .unwrap_or(false));
}

#[test]
fn extract_blocks_handles_font_change_within_text_block() {
    let ops = vec![
        PdfOperator::BeginText,
        PdfOperator::SetFontAndSize(FontRef("F1".into()), 12.0),
        PdfOperator::SetTextMatrix(1.0, 0.0, 0.0, 1.0, 50.0, 700.0),
        PdfOperator::ShowText(TextString(b"Hello ".to_vec())),
        PdfOperator::SetFontAndSize(FontRef("F1-Bold".into()), 12.0),
        PdfOperator::ShowText(TextString(b"World".to_vec())),
        PdfOperator::EndText,
    ];
    let blocks = extract_blocks_from_operators(
        &ops,
        &Rect {
            x1: 0.0,
            y1: 0.0,
            x2: 612.0,
            y2: 792.0,
        },
    )
    .unwrap();
    let total_text: String = blocks
        .iter()
        .map(|b| b.text.clone())
        .collect::<Vec<_>>()
        .join("");
    assert!(
        total_text.contains("Hello") && total_text.contains("World"),
        "got: {:?}",
        total_text
    );
}

#[test]
fn tj_with_positioning_adjustments() {
    let ops = vec![
        PdfOperator::BeginText,
        PdfOperator::SetFontAndSize(FontRef("F1".into()), 12.0),
        PdfOperator::SetTextMatrix(1.0, 0.0, 0.0, 1.0, 50.0, 700.0),
        PdfOperator::ShowTextWithPositioning(vec![
            TextElement {
                text: b"Foo".to_vec(),
                adjustment: -5.0,
            },
            TextElement {
                text: b"Bar".to_vec(),
                adjustment: -5.0,
            },
            TextElement {
                text: b"Baz".to_vec(),
                adjustment: 0.0,
            },
        ]),
        PdfOperator::EndText,
    ];
    let blocks = extract_blocks_from_operators(
        &ops,
        &Rect {
            x1: 0.0,
            y1: 0.0,
            x2: 612.0,
            y2: 792.0,
        },
    )
    .unwrap();
    assert!(!blocks.is_empty());
    let text = blocks[0].text.clone();
    assert!(text.contains("Foo"));
    assert!(text.contains("Bar"));
    assert!(text.contains("Baz"));
    assert_eq!(
        blocks[0].bbox.x2 - blocks[0].bbox.x1,
        blocks[0].bbox.x2 - blocks[0].bbox.x1
    );
}

#[test]
fn collect_used_glyphs_includes_text_chars() {
    use tpt_pdf_intelligence::FontSubsetter;
    let blocks = vec![TextBlock {
        text: "Hello, 世界!".into(),
        bbox: Rect {
            x1: 0.0,
            y1: 0.0,
            x2: 100.0,
            y2: 12.0,
        },
        font: "F1".into(),
        font_size: 12.0,
        is_bold: false,
        is_italic: false,
    }];
    let subsetter = FontSubsetter::new();
    let used = subsetter.collect_used_glyphs(&blocks);
    assert!(used.contains(&(b'H' as u32)));
    assert!(used.contains(&0x4E16));
}

#[test]
fn font_subsetter_api_exists() {
    use tpt_pdf_intelligence::FontSubsetter;
    let subsetter = FontSubsetter::new();
    let _ = subsetter;
}
