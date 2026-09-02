use crate::content_stream::parse_content_stream;
use crate::detector::TableDetector;
use tpt_pdf_core::compression::decode_stream;
use tpt_pdf_core::document::Rect;
use tpt_pdf_core::PdfDocument;

pub struct TextExtractor {
    pub column_detection: bool,
    pub table_detection: bool,
    pub preserve_formatting: bool,
    pub reading_order: ReadingOrder,
}

pub enum ReadingOrder {
    LeftToRight,
    RightToLeft,
    TopToBottom,
}

impl TextExtractor {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            column_detection: true,
            table_detection: false,
            preserve_formatting: true,
            reading_order: ReadingOrder::TopToBottom,
        }
    }

    pub fn with_column_detection(mut self, enabled: bool) -> Self {
        self.column_detection = enabled;
        self
    }

    pub fn with_table_detection(mut self, enabled: bool) -> Self {
        self.table_detection = enabled;
        self
    }

    pub fn with_formatting(mut self, enabled: bool) -> Self {
        self.preserve_formatting = enabled;
        self
    }

    pub fn extract_to_string(
        &self,
        page: &tpt_pdf_core::Page,
        document: &PdfDocument,
    ) -> crate::PdfResult<String> {
        let doc = document
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Parse("No inner document".into()))?;
        let streams = page.extract_content_streams(doc)?;
        let mut text = String::new();
        for stream in streams {
            let decoded = decode_stream(&stream)?;
            let content = parse_content_stream(&decoded)?;
            text.push_str(&extract_text_from_operators(&content.operators)?);
        }
        Ok(text)
    }

    pub fn extract_to_markdown(
        &self,
        page: &tpt_pdf_core::Page,
        document: &PdfDocument,
    ) -> crate::PdfResult<String> {
        let text = self.extract_to_string(page, document)?;
        Ok(text_to_markdown(&text))
    }

    pub fn extract_to_html(
        &self,
        page: &tpt_pdf_core::Page,
        document: &PdfDocument,
    ) -> crate::PdfResult<String> {
        let text = self.extract_to_string(page, document)?;
        Ok(text_to_html(&text))
    }

    pub fn extract_tables(
        &self,
        page: &tpt_pdf_core::Page,
        document: &PdfDocument,
    ) -> crate::PdfResult<Vec<Table>> {
        if !self.table_detection {
            return Ok(Vec::new());
        }
        let _text = self.extract_to_string(page, document)?;
        let blocks = self.extract_text_blocks(page, document)?;
        let detector = TableDetector::new();
        detector.detect(&blocks)
    }

    pub fn extract_text_blocks(
        &self,
        page: &tpt_pdf_core::Page,
        document: &PdfDocument,
    ) -> crate::PdfResult<Vec<TextBlock>> {
        let doc = document
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Parse("No inner document".into()))?;
        let streams = page.extract_content_streams(doc)?;
        let mut blocks = Vec::new();
        for stream in streams {
            let decoded = decode_stream(&stream)?;
            let content = parse_content_stream(&decoded)?;
            blocks.extend(extract_blocks_from_operators(
                &content.operators,
                &page.media_box,
            )?);
        }
        if self.column_detection {
            blocks = detect_columns(blocks);
        }
        sort_blocks_by_reading_order(&mut blocks, &self.reading_order);
        Ok(blocks)
    }
}

fn extract_text_from_operators(ops: &[crate::PdfOperator]) -> crate::PdfResult<String> {
    let mut text = String::new();
    let mut in_text = false;
    for op in ops {
        match op {
            crate::PdfOperator::BeginText => in_text = true,
            crate::PdfOperator::EndText => in_text = false,
            crate::PdfOperator::ShowText(data) => {
                if in_text {
                    text.push_str(std::str::from_utf8(&data.0).unwrap_or(""));
                }
            }
            crate::PdfOperator::InlineImageData(data) => {
                if in_text {
                    text.push_str(std::str::from_utf8(data).unwrap_or(""));
                }
            }
            crate::PdfOperator::ShowTextWithPositioning(elements) => {
                if in_text {
                    for element in elements {
                        text.push_str(std::str::from_utf8(&element.text).unwrap_or(""));
                    }
                }
            }
            crate::PdfOperator::MoveTextPosition(tx, ty) => {
                if in_text && *ty > 0.0 {
                    text.push('\n');
                } else if in_text && *tx > 0.0 {
                    text.push(' ');
                }
            }
            _ => {}
        }
    }
    Ok(text)
}

fn extract_blocks_from_operators(
    ops: &[crate::PdfOperator],
    _media_box: &Rect,
) -> crate::PdfResult<Vec<TextBlock>> {
    let mut blocks = Vec::new();
    let mut current_text = String::new();
    let mut current_x = 0.0;
    let mut current_y = 0.0;
    let mut in_text = false;
    let mut font = String::new();
    let mut font_size = 12.0;
    let mut is_bold = false;
    let mut is_italic = false;

    for op in ops {
        match op {
            crate::PdfOperator::BeginText => in_text = true,
            crate::PdfOperator::EndText => {
                if in_text && !current_text.is_empty() {
                    blocks.push(TextBlock {
                        text: std::mem::take(&mut current_text),
                        bbox: Rect {
                            x1: current_x,
                            y1: current_y,
                            x2: current_x + 100.0,
                            y2: current_y + font_size,
                        },
                        font: font.clone(),
                        font_size,
                        is_bold,
                        is_italic,
                    });
                }
                in_text = false;
            }
            crate::PdfOperator::SetFontAndSize(name, size) => {
                font = name.0.clone();
                font_size = *size;
                is_bold = name.0.contains("Bold") || name.0.contains("Heavy");
                is_italic = name.0.contains("Italic") || name.0.contains("Oblique");
            }
            crate::PdfOperator::MoveTextPosition(tx, ty) => {
                if in_text {
                    current_x += tx;
                    current_y += ty;
                    if *ty > 0.0 && !current_text.is_empty() {
                        blocks.push(TextBlock {
                            text: std::mem::take(&mut current_text),
                            bbox: Rect {
                                x1: current_x,
                                y1: current_y,
                                x2: current_x + 100.0,
                                y2: current_y + font_size,
                            },
                            font: font.clone(),
                            font_size,
                            is_bold,
                            is_italic,
                        });
                    }
                }
            }
            crate::PdfOperator::ShowText(data) => {
                if in_text {
                    current_text.push_str(std::str::from_utf8(&data.0).unwrap_or(""));
                }
            }
            crate::PdfOperator::InlineImageData(data) => {
                if in_text {
                    current_text.push_str(std::str::from_utf8(data).unwrap_or(""));
                }
            }
            crate::PdfOperator::ShowTextWithPositioning(elements) if in_text => {
                for element in elements {
                    current_text.push_str(std::str::from_utf8(&element.text).unwrap_or(""));
                }
            }
            _ => {}
        }
    }
    if in_text && !current_text.is_empty() {
        blocks.push(TextBlock {
            text: current_text,
            bbox: Rect {
                x1: current_x,
                y1: current_y,
                x2: current_x + 100.0,
                y2: current_y + font_size,
            },
            font,
            font_size,
            is_bold,
            is_italic,
        });
    }
    Ok(blocks)
}

fn detect_columns(mut blocks: Vec<TextBlock>) -> Vec<TextBlock> {
    if blocks.len() < 2 {
        return blocks;
    }
    blocks.sort_by(|a, b| {
        a.bbox
            .x1
            .partial_cmp(&b.bbox.x1)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    blocks
}

fn sort_blocks_by_reading_order(blocks: &mut [TextBlock], order: &ReadingOrder) {
    match order {
        ReadingOrder::TopToBottom => {
            blocks.sort_by(|a, b| {
                b.bbox
                    .y1
                    .partial_cmp(&a.bbox.y1)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(
                        a.bbox
                            .x1
                            .partial_cmp(&b.bbox.x1)
                            .unwrap_or(std::cmp::Ordering::Equal),
                    )
            });
        }
        ReadingOrder::LeftToRight => {
            blocks.sort_by(|a, b| {
                a.bbox
                    .x1
                    .partial_cmp(&b.bbox.x1)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(
                        a.bbox
                            .y1
                            .partial_cmp(&b.bbox.y1)
                            .unwrap_or(std::cmp::Ordering::Equal),
                    )
            });
        }
        ReadingOrder::RightToLeft => {
            blocks.sort_by(|a, b| {
                b.bbox
                    .x1
                    .partial_cmp(&a.bbox.x1)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(
                        a.bbox
                            .y1
                            .partial_cmp(&b.bbox.y1)
                            .unwrap_or(std::cmp::Ordering::Equal),
                    )
            });
        }
    }
}

fn text_to_markdown(text: &str) -> String {
    text.lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn text_to_html(text: &str) -> String {
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!("<p>{}</p>", escaped.replace("\n\n", "</p><p>"))
}

#[derive(Debug, Clone)]
pub struct TextBlock {
    pub text: String,
    pub bbox: Rect,
    pub font: String,
    pub font_size: f64,
    pub is_bold: bool,
    pub is_italic: bool,
}

#[derive(Debug, Clone)]
pub struct Table {
    pub bbox: Rect,
    pub rows: Vec<Vec<TableCell>>,
    pub has_header: bool,
}

#[derive(Debug, Clone)]
pub struct TableCell {
    pub text: String,
    pub bbox: Rect,
    pub row_span: usize,
    pub col_span: usize,
}
