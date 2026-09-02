use crate::extractor::{Table, TableCell, TextBlock};
use tpt_pdf_core::document::Rect;

pub struct TableDetector {
    pub min_row_gap: f64,
    pub min_col_gap: f64,
    pub alignment_tolerance: f64,
    pub min_cells: usize,
}

impl TableDetector {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            min_row_gap: 5.0,
            min_col_gap: 10.0,
            alignment_tolerance: 2.0,
            min_cells: 2,
        }
    }

    pub fn detect(&self, text_blocks: &[TextBlock]) -> crate::PdfResult<Vec<Table>> {
        if text_blocks.len() < self.min_cells {
            return Ok(Vec::new());
        }

        let rows = self.group_into_rows(text_blocks);
        if rows.len() < 2 {
            return Ok(Vec::new());
        }

        let tables = self.build_tables(rows);
        Ok(tables)
    }

    fn group_into_rows(&self, blocks: &[TextBlock]) -> Vec<Vec<TextBlock>> {
        if blocks.is_empty() {
            return Vec::new();
        }

        let mut sorted = blocks.to_vec();
        sorted.sort_by(|a, b| {
            a.bbox
                .y1
                .partial_cmp(&b.bbox.y1)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut rows: Vec<Vec<TextBlock>> = Vec::new();
        let mut current_row: Vec<TextBlock> = Vec::new();

        for block in sorted {
            if current_row.is_empty() {
                current_row.push(block);
                continue;
            }

            let last_y = current_row.last().unwrap().bbox.y1;
            if (block.bbox.y1 - last_y).abs() < self.alignment_tolerance
                || block.bbox.y1 - last_y < self.min_row_gap
            {
                current_row.push(block);
            } else {
                current_row.sort_by(|a, b| {
                    a.bbox
                        .x1
                        .partial_cmp(&b.bbox.x1)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                rows.push(std::mem::take(&mut current_row));
                current_row.push(block);
            }
        }

        if !current_row.is_empty() {
            current_row.sort_by(|a, b| {
                a.bbox
                    .x1
                    .partial_cmp(&b.bbox.x1)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            rows.push(current_row);
        }

        rows
    }

    fn build_tables(&self, rows: Vec<Vec<TextBlock>>) -> Vec<Table> {
        let mut tables = Vec::new();

        for row in rows {
            if row.len() < self.min_cells {
                continue;
            }

            let cells: Vec<TableCell> = row
                .iter()
                .map(|block| TableCell {
                    text: block.text.clone(),
                    bbox: block.bbox,
                    row_span: 1,
                    col_span: 1,
                })
                .collect();

            let y1 = row
                .iter()
                .map(|b| b.bbox.y1)
                .reduce(f64::min)
                .unwrap_or(0.0);
            let y2 = row
                .iter()
                .map(|b| b.bbox.y2)
                .reduce(f64::max)
                .unwrap_or(0.0);
            let x1 = row
                .iter()
                .map(|b| b.bbox.x1)
                .reduce(f64::min)
                .unwrap_or(0.0);
            let x2 = row
                .iter()
                .map(|b| b.bbox.x2)
                .reduce(f64::max)
                .unwrap_or(0.0);

            tables.push(Table {
                bbox: Rect { x1, y1, x2, y2 },
                rows: vec![cells],
                has_header: false,
            });
        }

        tables
    }
}
