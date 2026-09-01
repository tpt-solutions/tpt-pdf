pub struct FormatConverter;

impl FormatConverter {
    pub fn pdf_to_markdown(_doc: &tpt_pdf_core::PdfDocument) -> crate::PdfResult<String> {
        todo!("Implement PDF to Markdown conversion")
    }

    pub fn pdf_to_html(_doc: &tpt_pdf_core::PdfDocument) -> crate::PdfResult<String> {
        todo!("Implement PDF to HTML conversion")
    }

    pub fn pdf_to_json(_doc: &tpt_pdf_core::PdfDocument) -> crate::PdfResult<serde_json::Value> {
        todo!("Implement PDF to JSON conversion")
    }

    pub fn pdf_to_text(_doc: &tpt_pdf_core::PdfDocument) -> crate::PdfResult<String> {
        todo!("Implement PDF to text conversion")
    }
}
