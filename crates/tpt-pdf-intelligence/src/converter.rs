use crate::TextExtractor;
use tpt_pdf_core::PdfDocument;

pub struct FormatConverter;

impl FormatConverter {
    pub fn pdf_to_markdown(doc: &PdfDocument) -> crate::PdfResult<String> {
        let mut result = String::new();
        result.push_str("# PDF Document\n\n");
        for i in 1..=doc.page_count() {
            let page = doc.get_page(i)?;
            let extractor = TextExtractor::new();
            let text = extractor.extract_to_markdown(&page, doc)?;
            result.push_str(&format!("## Page {}\n\n{}\n\n", i, text));
        }
        Ok(result)
    }

    pub fn pdf_to_html(doc: &PdfDocument) -> crate::PdfResult<String> {
        let mut result = String::new();
        result.push_str("<!DOCTYPE html>\n<html>\n<head><title>PDF</title></head>\n<body>\n");
        for i in 1..=doc.page_count() {
            let page = doc.get_page(i)?;
            let extractor = TextExtractor::new();
            let text = extractor.extract_to_html(&page, doc)?;
            result.push_str(&format!(
                "<div class=\"page\" data-page=\"{}\">{}</div>\n",
                i, text
            ));
        }
        result.push_str("</body>\n</html>");
        Ok(result)
    }

    pub fn pdf_to_json(doc: &PdfDocument) -> crate::PdfResult<serde_json::Value> {
        let mut pages = Vec::new();
        for i in 1..=doc.page_count() {
            let page = doc.get_page(i)?;
            let extractor = TextExtractor::new();
            let text = extractor.extract_to_string(&page, doc)?;
            let blocks = extractor.extract_text_blocks(&page, doc)?;
            let page_json = serde_json::json!({
                "page": i,
                "text": text,
                "blocks": blocks.iter().map(|b| {
                    serde_json::json!({
                        "text": b.text,
                        "bbox": [b.bbox.x1, b.bbox.y1, b.bbox.x2, b.bbox.y2],
                        "font": b.font,
                        "font_size": b.font_size,
                        "is_bold": b.is_bold,
                        "is_italic": b.is_italic,
                    })
                }).collect::<Vec<_>>(),
            });
            pages.push(page_json);
        }
        Ok(serde_json::json!({
            "pages": pages,
            "page_count": doc.page_count(),
        }))
    }

    pub fn pdf_to_text(doc: &PdfDocument) -> crate::PdfResult<String> {
        let mut result = String::new();
        for i in 1..=doc.page_count() {
            let page = doc.get_page(i)?;
            let extractor = TextExtractor::new();
            let text = extractor.extract_to_string(&page, doc)?;
            result.push_str(&format!("--- Page {} ---\n{}\n\n", i, text));
        }
        Ok(result)
    }
}
