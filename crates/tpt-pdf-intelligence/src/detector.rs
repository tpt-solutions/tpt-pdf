use crate::extractor::TextBlock;

pub struct TableDetector {
    pub min_row_gap: f64,
    pub min_col_gap: f64,
    pub alignment_tolerance: f64,
    pub min_cells: usize,
}

impl TableDetector {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        todo!("Initialize TableDetector")
    }

    pub fn detect(&self, _text_blocks: &[TextBlock]) -> crate::PdfResult<Vec<crate::Table>> {
        todo!("Implement table detection algorithm")
    }
}
