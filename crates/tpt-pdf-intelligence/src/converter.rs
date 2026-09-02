use crate::extractor::{Table, TextBlock};
use crate::TextExtractor;
use tpt_pdf_core::PdfDocument;

pub struct FormatConverter;

impl FormatConverter {
    pub fn pdf_to_markdown(doc: &PdfDocument) -> crate::PdfResult<String> {
        let mut result = String::new();
        result.push_str("# PDF Document\n\n");
        let extractor = &mut TextExtractor::new();
        extractor.set_table_detection(true);
        let plain = TextExtractor::new();
        for i in 1..=doc.page_count() {
            let page = doc.get_page(i)?;
            let blocks = plain.extract_text_blocks(&page, doc)?;
            let tables = extractor.extract_tables(&page, doc)?;
            result.push_str(&format!("## Page {}\n\n", i));
            result.push_str(&blocks_to_markdown(&blocks, &tables));
            result.push('\n');
        }
        Ok(result)
    }

    pub fn pdf_to_html(doc: &PdfDocument) -> crate::PdfResult<String> {
        let mut result = String::new();
        result.push_str(
            "<!DOCTYPE html>\n<html>\n<head><meta charset=\"utf-8\"><title>PDF</title></head>\n<body>\n",
        );
        let extractor = &mut TextExtractor::new();
        extractor.set_table_detection(true);
        let plain = TextExtractor::new();
        for i in 1..=doc.page_count() {
            let page = doc.get_page(i)?;
            let blocks = plain.extract_text_blocks(&page, doc)?;
            let tables = extractor.extract_tables(&page, doc)?;
            result.push_str(&format!("<section class=\"page\" data-page=\"{}\">", i));
            result.push_str(&blocks_to_html(&blocks, &tables));
            result.push_str("</section>\n");
        }
        result.push_str("</body>\n</html>");
        Ok(result)
    }

    pub fn pdf_to_json(doc: &PdfDocument) -> crate::PdfResult<serde_json::Value> {
        let mut pages = Vec::new();
        let extractor = &mut TextExtractor::new();
        extractor.set_table_detection(true);
        let plain = TextExtractor::new();
        for i in 1..=doc.page_count() {
            let page = doc.get_page(i)?;
            let text = plain.extract_to_string(&page, doc)?;
            let blocks = plain.extract_text_blocks(&page, doc)?;
            let tables = extractor.extract_tables(&page, doc)?;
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
                "tables": tables.iter().map(|t| {
                    serde_json::json!({
                        "bbox": [t.bbox.x1, t.bbox.y1, t.bbox.x2, t.bbox.y2],
                        "has_header": t.has_header,
                        "rows": t.rows.iter().map(|r| r.iter().map(|c| {
                            serde_json::json!({
                                "text": c.text,
                                "bbox": [c.bbox.x1, c.bbox.y1, c.bbox.x2, c.bbox.y2],
                                "is_bold": c.is_bold,
                                "is_italic": c.is_italic,
                            })
                        }).collect::<Vec<_>>()).collect::<Vec<_>>(),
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
        let plain = TextExtractor::new();
        for i in 1..=doc.page_count() {
            let page = doc.get_page(i)?;
            let text = plain.extract_to_string(&page, doc)?;
            result.push_str(&format!("--- Page {} ---\n{}\n\n", i, text));
        }
        Ok(result)
    }
}

fn blocks_to_markdown(blocks: &[TextBlock], tables: &[Table]) -> String {
    let mut out = String::new();
    let mut sorted: Vec<&TextBlock> = blocks.iter().collect();
    sorted.sort_by(|a, b| {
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

    for block in sorted {
        let text = block.text.trim();
        if text.is_empty() {
            continue;
        }
        let styled = apply_markdown_style(text, block);
        if block.font_size >= 24.0 {
            out.push_str(&format!("# {}\n\n", styled));
        } else if block.font_size >= 18.0 {
            out.push_str(&format!("## {}\n\n", styled));
        } else if block.font_size >= 14.0 {
            out.push_str(&format!("### {}\n\n", styled));
        } else {
            out.push_str(&format!("{}\n\n", styled));
        }
    }

    for (i, table) in tables.iter().enumerate() {
        out.push_str(&format!("\n_Table {}_\n\n", i + 1));
        for row in &table.rows {
            let cells: Vec<String> = row
                .iter()
                .map(|c| {
                    let t = c.text.replace('|', "\\|").replace('\n', " ");
                    if table.has_header && row.iter().any(|cc| cc.is_bold) {
                        format!("**{}**", t)
                    } else {
                        t
                    }
                })
                .collect();
            out.push_str(&format!("| {} |\n", cells.join(" | ")));
            if table.has_header {
                out.push_str(&format!(
                    "|{}|\n",
                    cells
                        .iter()
                        .map(|_| "---".to_string())
                        .collect::<Vec<_>>()
                        .join("|")
                ));
            }
        }
        out.push('\n');
    }

    out
}

fn apply_markdown_style(text: &str, block: &TextBlock) -> String {
    let mut out = text.to_string();
    if block.is_bold && block.is_italic {
        out = format!("***{}***", out);
    } else if block.is_bold {
        out = format!("**{}**", out);
    } else if block.is_italic {
        out = format!("*{}*", out);
    }
    out
}

fn blocks_to_html(blocks: &[TextBlock], tables: &[Table]) -> String {
    let mut out = String::new();
    let mut sorted: Vec<&TextBlock> = blocks.iter().collect();
    sorted.sort_by(|a, b| {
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

    for block in sorted {
        let text = escape_html(&block.text.trim());
        if text.is_empty() {
            continue;
        }
        let styled = apply_html_style(&text, block.is_bold, block.is_italic);
        if block.font_size >= 24.0 {
            out.push_str(&format!("<h1>{}</h1>\n", styled));
        } else if block.font_size >= 18.0 {
            out.push_str(&format!("<h2>{}</h2>\n", styled));
        } else if block.font_size >= 14.0 {
            out.push_str(&format!("<h3>{}</h3>\n", styled));
        } else {
            out.push_str(&format!("<p>{}</p>\n", styled));
        }
    }

    for (i, table) in tables.iter().enumerate() {
        out.push_str(&format!(
            "<table class=\"tpt-table\" data-index=\"{}\">\n",
            i
        ));
        for (r, row) in table.rows.iter().enumerate() {
            let tag = if table.has_header && r == 0 {
                "th"
            } else {
                "td"
            };
            out.push_str("<tr>");
            for c in row {
                let txt = escape_html(&c.text);
                let styled = apply_html_style(&txt, c.is_bold, c.is_italic);
                out.push_str(&format!("<{tag}>{}</{tag}>", styled));
            }
            out.push_str("</tr>\n");
        }
        out.push_str("</table>\n");
    }

    out
}

fn apply_html_style(text: &str, is_bold: bool, is_italic: bool) -> String {
    let mut out = text.to_string();
    if is_bold {
        out = format!("<strong>{}</strong>", out);
    }
    if is_italic {
        out = format!("<em>{}</em>", out);
    }
    out
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
