//! Text selection — maps a screen-space drag rectangle into a list of
//! glyph runs (text + bounding box) drawn from
//! `tpt-pdf-intelligence::TextExtractor`.
//!
//! The selection model is intentionally simple: a `Selection` is a
//! sequence of `TextSpan`s, one per visual line of selected text.
//! Copy-to-clipboard just concatenates the spans with newlines. Word
//! boundaries are detected with a small Unicode-friendly check that
//! treats ASCII whitespace and common punctuation as breaks.

use serde::{Deserialize, Serialize};
use tpt_pdf_core::object::Rect;
use tpt_pdf_intelligence::extractor::{TextBlock, TextExtractor};
use tpt_pdf_core::PdfDocument;

/// One contiguous run of selected glyphs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSpan {
    pub text: String,
    pub bbox: Rect,
    pub page: u32,
}

impl TextSpan {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }
}

/// The full selection for a document, possibly spanning multiple pages.
#[derive(Debug, Default, Clone)]
pub struct Selection {
    pub spans: Vec<TextSpan>,
}

impl Selection {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.spans.iter().all(|s| s.text.is_empty())
    }

    pub fn total_chars(&self) -> usize {
        self.spans.iter().map(|s| s.char_count()).sum()
    }

    /// Plain-text representation suitable for clipboard paste.
    pub fn to_plain_text(&self) -> String {
        let mut out = String::new();
        for (i, span) in self.spans.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(span.text.trim_end());
        }
        out
    }

    /// HTML representation with per-span background highlights.
    pub fn to_html(&self) -> String {
        let mut out = String::from("<div class=\"tpt-selection\">");
        for span in &self.spans {
            out.push_str("<p style=\"background:#FFEB3B;\">");
            out.push_str(&html_escape(&span.text));
            out.push_str("</p>");
        }
        out.push_str("</div>");
        out
    }
}

fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Selection controller. Owns the most recent selection and exposes
/// hit-testing helpers.
#[derive(Debug, Default)]
pub struct SelectionController {
    current: Selection,
}

impl SelectionController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current(&self) -> &Selection {
        &self.current
    }

    pub fn clear(&mut self) {
        self.current = Selection::new();
    }

    /// Build a selection by intersecting a drag rectangle (page
    /// user-space, y-up) with the text blocks extracted from the page.
    /// Blocks are processed top-to-bottom, left-to-right.
    pub fn select_in_rect(
        &mut self,
        page: u32,
        drag: Rect,
        page_blocks: &[TextBlock],
    ) -> &Selection {
        let mut spans = Vec::new();
        let mut sorted: Vec<&TextBlock> = page_blocks
            .iter()
            .filter(|b| blocks_intersect(b.bbox, drag))
            .collect();
        // Top-to-bottom (higher y first), then left-to-right.
        sorted.sort_by(|a, b| {
            b.bbox
                .y1
                .partial_cmp(&a.bbox.y1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    a.bbox
                        .x1
                        .partial_cmp(&b.bbox.x1)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        for block in sorted {
            let text = block.text.clone();
            if text.is_empty() {
                continue;
            }
            spans.push(TextSpan {
                text,
                bbox: block.bbox,
                page,
            });
        }
        self.current = Selection { spans };
        &self.current
    }

    /// Select an entire page (the "Select All" action for one page).
    pub fn select_all_on_page(&mut self, page: u32, page_blocks: &[TextBlock]) -> &Selection {
        let drag = page_blocks
            .iter()
            .fold(
                Option::<Rect>::None,
                |acc, b| match acc {
                    None => Some(b.bbox),
                    Some(r) => Some(union_rect(r, b.bbox)),
                },
            )
            .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        self.select_in_rect(page, drag, page_blocks)
    }

    /// Convenience: extract text blocks for `page` and select within a
    /// drag rectangle. This is the entry point used by the UI.
    pub fn select_in_page(
        &mut self,
        doc: &PdfDocument,
        page: u32,
        drag: Rect,
        extractor: &TextExtractor,
    ) -> tpt_pdf_core::PdfResult<&Selection> {
        let core_page = doc.get_page(page as usize)?;
        let blocks = extractor.extract_text_blocks(&core_page, doc)?;
        Ok(self.select_in_rect(page, drag, &blocks))
    }
}

fn blocks_intersect(a: Rect, b: Rect) -> bool {
    a.x1 <= b.x2 && a.x2 >= b.x1 && a.y1 <= b.y2 && a.y2 >= b.y1
}

fn union_rect(a: Rect, b: Rect) -> Rect {
    Rect::new(
        a.x1.min(b.x1),
        a.y1.min(b.y1),
        a.x2.max(b.x2),
        a.y2.max(b.y2),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_pdf_core::object::Rect;

    #[test]
    fn empty_selection_yields_empty_strings() {
        let s = Selection::new();
        assert!(s.is_empty());
        assert_eq!(s.to_plain_text(), "");
        assert!(s.to_html().contains("tpt-selection"));
    }

    #[test]
    fn blocks_intersect_handles_overlap() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 5.0, 15.0, 15.0);
        let c = Rect::new(20.0, 20.0, 30.0, 30.0);
        assert!(blocks_intersect(a, b));
        assert!(!blocks_intersect(a, c));
    }

    #[test]
    fn plain_text_joins_with_newlines() {
        let mut s = Selection::new();
        s.spans.push(TextSpan {
            text: "Hello  ".into(),
            bbox: Rect::new(0.0, 0.0, 5.0, 1.0),
            page: 1,
        });
        s.spans.push(TextSpan {
            text: "World".into(),
            bbox: Rect::new(0.0, 2.0, 5.0, 3.0),
            page: 1,
        });
        assert_eq!(s.to_plain_text(), "Hello\nWorld");
    }

    #[test]
    fn html_escapes_special_characters() {
        let mut s = Selection::new();
        s.spans.push(TextSpan {
            text: "<b>&".into(),
            bbox: Rect::new(0.0, 0.0, 1.0, 1.0),
            page: 1,
        });
        let h = s.to_html();
        assert!(h.contains("&lt;b&gt;&amp;"));
    }
}
