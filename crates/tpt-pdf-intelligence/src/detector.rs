use crate::extractor::{Table, TableCell, TextBlock};
use tpt_pdf_core::object::Rect;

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
        if rows.len() < 2 {
            return Vec::new();
        }

        let column_boundaries = self.compute_column_boundaries(&rows);
        if column_boundaries.len() < 2 {
            return Vec::new();
        }

        let mut row_data: Vec<(f64, Vec<TableCell>)> = Vec::new();
        for row in rows {
            let cells = self.assign_cells_to_columns(&row, &column_boundaries);
            if cells.is_empty() {
                continue;
            }
            let y = row
                .iter()
                .map(|b| b.bbox.y1)
                .reduce(f64::min)
                .unwrap_or(0.0);
            row_data.push((y, cells));
        }

        if row_data.len() < 2 {
            return Vec::new();
        }

        let gaps: Vec<f64> = row_data.windows(2).map(|w| w[1].0 - w[0].0).collect();

        let median_gap = {
            let mut gaps = gaps.clone();
            gaps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            if gaps.len().is_multiple_of(2) {
                (gaps[gaps.len() / 2 - 1] + gaps[gaps.len() / 2]) / 2.0
            } else {
                gaps[gaps.len() / 2]
            }
        };

        let split_threshold = (median_gap * 3.0).max(self.min_row_gap * 4.0);

        let mut tables = Vec::new();
        let mut current_rows: Vec<Vec<TableCell>> = Vec::new();

        for (i, (_, cells)) in row_data.iter().enumerate() {
            if i > 0 {
                let gap = row_data[i].0 - row_data[i - 1].0;
                if gap > split_threshold && current_rows.len() >= 2 {
                    tables.push(self.finalize_table(current_rows));
                    current_rows = Vec::new();
                }
            }
            current_rows.push(cells.clone());
        }

        if current_rows.len() >= 2 {
            tables.push(self.finalize_table(current_rows));
        }

        tables
    }

    fn finalize_table(&self, table_rows: Vec<Vec<TableCell>>) -> Table {
        let y1 = table_rows
            .iter()
            .flat_map(|r| r.iter().map(|c| c.bbox.y1))
            .reduce(f64::min)
            .unwrap_or(0.0);
        let y2 = table_rows
            .iter()
            .flat_map(|r| r.iter().map(|c| c.bbox.y2))
            .reduce(f64::max)
            .unwrap_or(0.0);
        let x1 = table_rows
            .iter()
            .flat_map(|r| r.iter().map(|c| c.bbox.x1))
            .reduce(f64::min)
            .unwrap_or(0.0);
        let x2 = table_rows
            .iter()
            .flat_map(|r| r.iter().map(|c| c.bbox.x2))
            .reduce(f64::max)
            .unwrap_or(0.0);

        let has_header = table_rows
            .first()
            .map(|r| r.iter().any(|c| c.is_bold))
            .unwrap_or(false);

        Table {
            bbox: Rect { x1, y1, x2, y2 },
            rows: table_rows,
            has_header,
        }
    }

    fn compute_column_boundaries(&self, rows: &[Vec<TextBlock>]) -> Vec<f64> {
        let mut boundaries: Vec<f64> = Vec::new();
        for row in rows {
            for block in row {
                boundaries.push(block.bbox.x1);
                boundaries.push(block.bbox.x2);
            }
        }
        boundaries.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        boundaries.dedup_by(|a, b| (*a - *b).abs() < self.alignment_tolerance);
        boundaries
    }

    fn assign_cells_to_columns(&self, row: &[TextBlock], boundaries: &[f64]) -> Vec<TableCell> {
        if row.is_empty() || boundaries.len() < 2 {
            return Vec::new();
        }

        let mut cells = Vec::new();
        for i in 0..boundaries.len() - 1 {
            let col_x1 = boundaries[i];
            let col_x2 = boundaries[i + 1];
            let mut merged_text = String::new();
            let mut merged_bbox = Rect {
                x1: col_x1,
                y1: f64::MAX,
                x2: col_x2,
                y2: f64::MIN,
            };
            let mut has_bold = false;
            let mut has_italic = false;
            let mut font = String::new();
            let mut font_size = 12.0;
            let span = 1;
            let mut consumed = false;

            for block in row {
                if block.bbox.x2 <= col_x1 + self.alignment_tolerance {
                    continue;
                }
                if block.bbox.x1 >= col_x2 - self.alignment_tolerance {
                    continue;
                }
                if !merged_text.is_empty() {
                    merged_text.push(' ');
                }
                merged_text.push_str(&block.text);
                merged_bbox.x1 = merged_bbox.x1.min(block.bbox.x1);
                merged_bbox.y1 = merged_bbox.y1.min(block.bbox.y1);
                merged_bbox.x2 = merged_bbox.x2.max(block.bbox.x2);
                merged_bbox.y2 = merged_bbox.y2.max(block.bbox.y2);
                has_bold = has_bold || block.is_bold;
                has_italic = has_italic || block.is_italic;
                if font.is_empty() {
                    font = block.font.clone();
                }
                if font_size == 12.0 {
                    font_size = block.font_size;
                }
                consumed = true;
            }

            if consumed && !merged_text.trim().is_empty() {
                cells.push(TableCell {
                    text: merged_text,
                    bbox: merged_bbox,
                    row_span: 1,
                    col_span: span,
                    is_bold: has_bold,
                    is_italic: has_italic,
                    font,
                    font_size,
                });
            }
        }

        cells
    }
}
