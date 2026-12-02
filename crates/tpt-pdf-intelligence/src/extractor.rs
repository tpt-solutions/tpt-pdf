use crate::content_stream::parse_content_stream;
use crate::detector::TableDetector;
use tpt_pdf_core::compression::decode_stream;
use tpt_pdf_core::object::Rect;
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

    pub fn set_table_detection(&mut self, enabled: bool) {
        self.table_detection = enabled;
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

pub fn extract_blocks_from_operators(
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
    let mut block_min_x = f64::MAX;
    let mut block_max_x = f64::MIN;
    let mut block_min_y = f64::MAX;
    let mut block_max_y = f64::MIN;
    let mut has_text_in_block = false;

    let emit = |blocks: &mut Vec<TextBlock>,
                text: &mut String,
                font: &str,
                font_size: f64,
                is_bold: bool,
                is_italic: bool,
                min_x: f64,
                max_x: f64,
                min_y: f64,
                max_y: f64| {
        if !text.is_empty() {
            let x1 = min_x;
            let x2 = max_x;
            let y1 = min_y;
            let y2 = max_y.max(min_y + font_size);
            blocks.push(TextBlock {
                text: std::mem::take(text),
                bbox: Rect { x1, y1, x2, y2 },
                font: font.to_string(),
                font_size,
                is_bold,
                is_italic,
            });
        }
    };

    for op in ops {
        match op {
            crate::PdfOperator::BeginText => {
                in_text = true;
                block_min_x = current_x;
                block_max_x = current_x;
                block_min_y = current_y;
                block_max_y = current_y + font_size;
                has_text_in_block = false;
            }
            crate::PdfOperator::EndText => {
                if in_text && has_text_in_block {
                    emit(
                        &mut blocks,
                        &mut current_text,
                        &font,
                        font_size,
                        is_bold,
                        is_italic,
                        block_min_x,
                        block_max_x,
                        block_min_y,
                        block_max_y,
                    );
                }
                in_text = false;
            }
            crate::PdfOperator::SetFontAndSize(name, size) => {
                if in_text && has_text_in_block && !current_text.is_empty() {
                    emit(
                        &mut blocks,
                        &mut current_text,
                        &font,
                        font_size,
                        is_bold,
                        is_italic,
                        block_min_x,
                        block_max_x,
                        block_min_y,
                        block_max_y,
                    );
                    block_min_x = current_x;
                    block_max_x = current_x;
                    block_min_y = current_y;
                    block_max_y = current_y + size;
                }
                font = name.0.clone();
                font_size = *size;
                is_bold = name.0.contains("Bold") || name.0.contains("Heavy");
                is_italic = name.0.contains("Italic") || name.0.contains("Oblique");
            }
            crate::PdfOperator::SetTextMatrix(_, _, _, _, e, f) => {
                if in_text {
                    let (new_x, new_y) = (*e, *f);
                    if has_text_in_block && !current_text.is_empty() {
                        emit(
                            &mut blocks,
                            &mut current_text,
                            &font,
                            font_size,
                            is_bold,
                            is_italic,
                            block_min_x,
                            block_max_x,
                            block_min_y,
                            block_max_y,
                        );
                        block_min_x = new_x;
                        block_max_x = new_x;
                        block_min_y = new_y;
                        block_max_y = new_y + font_size;
                        current_x = new_x;
                        current_y = new_y;
                    } else {
                        current_x = new_x;
                        current_y = new_y;
                        if !has_text_in_block {
                            block_min_x = new_x;
                            block_max_x = new_x;
                            block_min_y = new_y;
                            block_max_y = new_y + font_size;
                        }
                    }
                }
            }
            crate::PdfOperator::MoveTextPosition(tx, ty) => {
                if in_text {
                    let new_x = current_x + tx;
                    let new_y = current_y + ty;
                    if has_text_in_block && !current_text.is_empty() {
                        emit(
                            &mut blocks,
                            &mut current_text,
                            &font,
                            font_size,
                            is_bold,
                            is_italic,
                            block_min_x,
                            block_max_x,
                            block_min_y,
                            block_max_y,
                        );
                        block_min_x = new_x;
                        block_max_x = new_x;
                        block_min_y = new_y;
                        block_max_y = new_y + font_size;
                    } else {
                        if !has_text_in_block {
                            block_min_x = new_x;
                            block_max_x = new_x;
                            block_min_y = new_y;
                            block_max_y = new_y + font_size;
                        }
                    }
                    current_x = new_x;
                    current_y = new_y;
                }
            }
            crate::PdfOperator::ShowText(data) => {
                if in_text {
                    let text = std::str::from_utf8(&data.0).unwrap_or("");
                    let width = estimate_text_width(text, font_size);
                    if !has_text_in_block {
                        block_min_x = current_x;
                        block_max_x = current_x;
                        block_min_y = current_y;
                        block_max_y = current_y + font_size;
                    }
                    let start_x = current_x;
                    current_text.push_str(text);
                    current_x += width;
                    block_min_x = block_min_x.min(start_x);
                    block_max_x = block_max_x.max(current_x);
                    block_min_y = block_min_y.min(current_y);
                    block_max_y = block_max_y.max(current_y + font_size);
                    has_text_in_block = true;
                }
            }
            crate::PdfOperator::InlineImageData(data) => {
                if in_text {
                    let text = std::str::from_utf8(data).unwrap_or("");
                    let width = estimate_text_width(text, font_size);
                    if !has_text_in_block {
                        block_min_x = current_x;
                        block_max_x = current_x;
                        block_min_y = current_y;
                        block_max_y = current_y + font_size;
                    }
                    let start_x = current_x;
                    current_text.push_str(text);
                    current_x += width;
                    block_min_x = block_min_x.min(start_x);
                    block_max_x = block_max_x.max(current_x);
                    has_text_in_block = true;
                }
            }
            crate::PdfOperator::ShowTextWithPositioning(elements) if in_text => {
                for element in elements {
                    let text = std::str::from_utf8(&element.text).unwrap_or("");
                    let width = estimate_text_width(text, font_size);
                    if !has_text_in_block {
                        block_min_x = current_x;
                        block_max_x = current_x;
                        block_min_y = current_y;
                        block_max_y = current_y + font_size;
                    }
                    let start_x = current_x;
                    current_text.push_str(text);
                    current_x += width + element.adjustment;
                    block_min_x = block_min_x.min(start_x);
                    block_max_x = block_max_x.max(current_x);
                    block_min_y = block_min_y.min(current_y);
                    block_max_y = block_max_y.max(current_y + font_size);
                    has_text_in_block = true;
                }
            }
            _ => {}
        }
    }
    if in_text && has_text_in_block && !current_text.is_empty() {
        blocks.push(TextBlock {
            text: current_text,
            bbox: Rect {
                x1: block_min_x,
                y1: block_min_y,
                x2: block_max_x,
                y2: block_max_y.max(block_min_y + font_size),
            },
            font,
            font_size,
            is_bold,
            is_italic,
        });
    }
    Ok(blocks)
}

fn estimate_text_width(text: &str, font_size: f64) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    let char_count = text.chars().count();
    let avg_char_width = font_size * 0.5;
    char_count as f64 * avg_char_width
}

fn detect_columns(blocks: Vec<TextBlock>) -> Vec<TextBlock> {
    if blocks.len() < 2 {
        return blocks;
    }

    let page_width = blocks
        .iter()
        .map(|b| b.bbox.x2.max(b.bbox.x1))
        .fold(f64::MIN, f64::max);
    let page_left = blocks.iter().map(|b| b.bbox.x1).fold(f64::MAX, f64::min);
    let page_right = page_width;

    let mut centers: Vec<(f64, usize)> = blocks
        .iter()
        .enumerate()
        .map(|(i, b)| ((b.bbox.x1 + b.bbox.x2) / 2.0, i))
        .collect();
    centers.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let gaps: Vec<f64> = centers
        .windows(2)
        .map(|w| w[1].0 - w[0].0)
        .filter(|g| *g > 0.0)
        .collect();

    if gaps.is_empty() {
        return sort_within_columns(blocks);
    }

    let median_gap = {
        let mut sorted = gaps.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mid = sorted.len() / 2;
        if sorted.len().is_multiple_of(2) {
            (sorted[mid - 1] + sorted[mid]) / 2.0
        } else {
            sorted[mid]
        }
    };

    let min_gap_threshold = (median_gap * 3.0).max(40.0);
    let page_based_threshold = (page_right - page_left) * 0.08;
    let split_threshold = min_gap_threshold.max(page_based_threshold);

    let mut columns: Vec<Vec<TextBlock>> = Vec::new();
    let mut current: Vec<TextBlock> = Vec::new();
    let mut last_x_center = f64::NAN;

    for (x_center, idx) in &centers {
        if current.is_empty() {
            current.push(blocks[*idx].clone());
            last_x_center = *x_center;
            continue;
        }
        let gap = x_center - last_x_center;
        if gap > split_threshold {
            columns.push(std::mem::take(&mut current));
        }
        current.push(blocks[*idx].clone());
        last_x_center = *x_center;
    }
    if !current.is_empty() {
        columns.push(current);
    }

    let mut result = Vec::new();
    for mut column in columns {
        column.sort_by(|a, b| {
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
        result.extend(column);
    }
    result
}

fn sort_within_columns(blocks: Vec<TextBlock>) -> Vec<TextBlock> {
    let mut blocks = blocks;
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
    pub is_bold: bool,
    pub is_italic: bool,
    pub font: String,
    pub font_size: f64,
}
