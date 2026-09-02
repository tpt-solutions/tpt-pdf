use tpt_pdf_core::object::Rect;
use tpt_pdf_intelligence::{
    content_stream::{FontRef, PdfOperator, TextString},
    extract_blocks_from_operators, TableDetector, TextBlock,
};

#[test]
fn can_extract_text_blocks_with_measured_bboxes() {
    let ops = vec![
        PdfOperator::BeginText,
        PdfOperator::SetFontAndSize(FontRef("F1".into()), 12.0),
        PdfOperator::MoveTextPosition(100.0, 700.0),
        PdfOperator::ShowText(TextString(b"Hello World".to_vec())),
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
    assert!(
        block.bbox.x2 > block.bbox.x1,
        "x2 should be greater than x1"
    );
    assert!(
        block.bbox.y2 > block.bbox.y1,
        "y2 should be greater than y1"
    );
    assert_eq!(block.text, "Hello World");
}

#[test]
fn can_detect_table_from_blocks() {
    let blocks = vec![
        TextBlock {
            text: "Name".into(),
            bbox: Rect {
                x1: 10.0,
                y1: 100.0,
                x2: 60.0,
                y2: 112.0,
            },
            font: "Helvetica".into(),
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
            font: "Helvetica".into(),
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
    ];
    let detector = TableDetector::new();
    let tables = detector.detect(&blocks).unwrap();
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].rows.len(), 2);
    assert!(tables[0].has_header);
}
