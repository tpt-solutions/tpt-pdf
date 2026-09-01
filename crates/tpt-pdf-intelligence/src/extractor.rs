use tpt_pdf_core::document::Rect;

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
        todo!("Initialize TextExtractor")
    }

    pub fn with_column_detection(mut self, _enabled: bool) -> Self {
        self.column_detection = _enabled;
        self
    }

    pub fn with_table_detection(mut self, _enabled: bool) -> Self {
        self.table_detection = _enabled;
        self
    }

    pub fn with_formatting(mut self, _enabled: bool) -> Self {
        self.preserve_formatting = _enabled;
        self
    }

    pub fn extract_to_string(&self, _page: &tpt_pdf_core::Page) -> crate::PdfResult<String> {
        todo!("Implement text extraction")
    }

    pub fn extract_to_markdown(&self, _page: &tpt_pdf_core::Page) -> crate::PdfResult<String> {
        todo!("Implement Markdown extraction")
    }

    pub fn extract_to_html(&self, _page: &tpt_pdf_core::Page) -> crate::PdfResult<String> {
        todo!("Implement HTML extraction")
    }

    pub fn extract_tables(&self, _page: &tpt_pdf_core::Page) -> crate::PdfResult<Vec<Table>> {
        todo!("Implement table extraction")
    }
}

pub struct TextBlock {
    pub text: String,
    pub bbox: Rect,
    pub font: String,
    pub font_size: f64,
    pub is_bold: bool,
    pub is_italic: bool,
}

pub struct Table {
    pub bbox: Rect,
    pub rows: Vec<Vec<TableCell>>,
    pub has_header: bool,
}

pub struct TableCell {
    pub text: String,
    pub bbox: Rect,
    pub row_span: usize,
    pub col_span: usize,
}
