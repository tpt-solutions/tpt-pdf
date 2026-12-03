//! Phase 10.2 — full-text search controller.
//!
//! Streams every page's text (extracted via `tpt-pdf-intelligence`) and
//! records every match as `(page_1_indexed, char_offset, length)`. The
//! search is single-threaded and synchronous; embedders that need
//! higher throughput should chunk the page range and call `search`
//! in parallel.

use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::TextExtractor;

/// One hit returned by [`search`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub page_1_indexed: usize,
    /// Character offset of the match within the page's extracted text.
    pub char_offset: usize,
    /// Length of the match in characters.
    pub length: usize,
    /// Surrounding context (up to 32 chars on either side).
    pub context: String,
}

/// A reusable search controller. Holds a [`TextExtractor`] and a
/// configuration knob for table detection (off by default — searches
/// run faster with it disabled).
pub struct SearchController {
    extractor: TextExtractor,
}

impl Default for SearchController {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchController {
    pub fn new() -> Self {
        Self {
            extractor: TextExtractor::new(),
        }
    }

    /// Search every page for `needle` (case-insensitive). Returns hits
    /// in document order. Empty needle matches nothing.
    pub fn search(&self, doc: &PdfDocument, needle: &str) -> Vec<SearchHit> {
        if needle.is_empty() {
            return Vec::new();
        }
        let needle_lower = needle.to_lowercase();
        let total = doc.page_count();
        let mut hits = Vec::new();
        for page_idx in 0..total {
            let page_no = page_idx + 1;
            let page = match doc.get_page(page_no) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let text = match self.extractor.extract_to_string(&page, doc) {
                Ok(t) => t,
                Err(_) => continue,
            };
            let text_lower = text.to_lowercase();
            let mut start = 0;
            while let Some(pos) = text_lower[start..].find(&needle_lower) {
                let abs = start + pos;
                let end = abs + needle.len();
                let context_start = abs.saturating_sub(32);
                let context_end = (end + 32).min(text.len());
                let context = text[context_start..context_end].to_string();
                hits.push(SearchHit {
                    page_1_indexed: page_no,
                    char_offset: abs,
                    length: needle.len(),
                    context,
                });
                start = end;
                if start >= text_lower.len() {
                    break;
                }
            }
        }
        hits
    }

    /// Search a single page only.
    pub fn search_page(
        &self,
        doc: &PdfDocument,
        page_1_indexed: usize,
        needle: &str,
    ) -> Vec<SearchHit> {
        if needle.is_empty() {
            return Vec::new();
        }
        let page = match doc.get_page(page_1_indexed) {
            Ok(p) => p,
            Err(_) => return Vec::new(),
        };
        let text = match self.extractor.extract_to_string(&page, doc) {
            Ok(t) => t,
            Err(_) => return Vec::new(),
        };
        let needle_lower = needle.to_lowercase();
        let text_lower = text.to_lowercase();
        let mut hits = Vec::new();
        let mut start = 0;
        while let Some(pos) = text_lower[start..].find(&needle_lower) {
            let abs = start + pos;
            let end = abs + needle.len();
            let context_start = abs.saturating_sub(32);
            let context_end = (end + 32).min(text.len());
            let context = text[context_start..context_end].to_string();
            hits.push(SearchHit {
                page_1_indexed,
                char_offset: abs,
                length: needle.len(),
                context,
            });
            start = end;
        }
        hits
    }
}

/// Next/previous navigation over a result list (the Ctrl+G / Shift+Ctrl+G
/// behaviour in a viewer). Stepping wraps at both ends. The current hit is
/// `None` until the first step, so the first `next()` returns hit 0.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchSession {
    hits: Vec<SearchHit>,
    current: Option<usize>,
}

impl SearchSession {
    pub fn new(hits: Vec<SearchHit>) -> Self {
        Self {
            hits,
            current: None,
        }
    }

    pub fn len(&self) -> usize {
        self.hits.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }

    pub fn hits(&self) -> &[SearchHit] {
        &self.hits
    }

    /// Index of the current hit, if any step has been taken.
    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current(&self) -> Option<&SearchHit> {
        self.current.and_then(|i| self.hits.get(i))
    }

    /// Advance to the next hit, wrapping from the last to the first.
    pub fn next_hit(&mut self) -> Option<&SearchHit> {
        if self.hits.is_empty() {
            return None;
        }
        self.current = Some(match self.current {
            None => 0,
            Some(i) => (i + 1) % self.hits.len(),
        });
        self.current()
    }

    /// Step back to the previous hit, wrapping from the first to the last.
    pub fn prev_hit(&mut self) -> Option<&SearchHit> {
        if self.hits.is_empty() {
            return None;
        }
        let n = self.hits.len();
        self.current = Some(match self.current {
            None => n - 1,
            Some(i) => (i + n - 1) % n,
        });
        self.current()
    }

    /// Hits on `page_1_indexed`, for highlight drawing.
    pub fn hits_on_page(&self, page_1_indexed: usize) -> Vec<&SearchHit> {
        self.hits
            .iter()
            .filter(|h| h.page_1_indexed == page_1_indexed)
            .collect()
    }
}

/// Convenience wrapper: build a default controller and run a search.
pub fn search(doc: &PdfDocument, needle: &str) -> Vec<SearchHit> {
    SearchController::new().search(doc, needle)
}

/// Convenience wrapper: build a default controller and run a single-page
/// search.
pub fn search_page(doc: &PdfDocument, page_1_indexed: usize, needle: &str) -> Vec<SearchHit> {
    SearchController::new().search_page(doc, page_1_indexed, needle)
}

/// Highlight rectangles for `needle` on one page, in PDF user space, one per
/// match (case-insensitive).
///
/// Each match is the union of the boxes of the glyphs it covers. The glyph
/// boxes come from [`tpt_pdf_intelligence::page_glyphs`], which advances glyphs
/// by the font's widths. Boxes are one font size tall from the baseline, not
/// the font's real ascent and descent. Type0 (two-byte) fonts are positioned
/// by a fallback width and do not match text, since their glyphs have no
/// character mapping yet.
pub fn highlight_rects(
    doc: &PdfDocument,
    page_1_indexed: usize,
    needle: &str,
) -> tpt_pdf_core::PdfResult<Vec<[f64; 4]>> {
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let page = doc.get_page(page_1_indexed)?;
    let glyphs = tpt_pdf_intelligence::page_glyphs(doc, &page)?;

    // Lowercased text, with the glyph each lowercase character came from.
    let mut text: Vec<char> = Vec::new();
    let mut owner: Vec<usize> = Vec::new();
    for (index, glyph) in glyphs.iter().enumerate() {
        for lower in glyph.ch.to_lowercase() {
            text.push(lower);
            owner.push(index);
        }
    }
    let needle: Vec<char> = needle.to_lowercase().chars().collect();
    let n = needle.len();
    let mut rects = Vec::new();
    let mut i = 0;
    while i + n <= text.len() {
        if text[i..i + n] == needle[..] {
            let first = owner[i];
            let last = owner[i + n - 1];
            let covered = &glyphs[first..=last];
            let x1 = covered
                .iter()
                .map(|g| g.bbox[0])
                .fold(f64::INFINITY, f64::min);
            let y1 = covered
                .iter()
                .map(|g| g.bbox[1])
                .fold(f64::INFINITY, f64::min);
            let x2 = covered
                .iter()
                .map(|g| g.bbox[2])
                .fold(f64::NEG_INFINITY, f64::max);
            let y2 = covered
                .iter()
                .map(|g| g.bbox[3])
                .fold(f64::NEG_INFINITY, f64::max);
            rects.push([x1, y1, x2, y2]);
            i += n;
        } else {
            i += 1;
        }
    }
    Ok(rects)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Dictionary, Document, Object, Stream};
    use tpt_pdf_core::PdfDocument;

    fn build_pdf_with_text(pages: &[&str]) -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();

        let mut page_ids = Vec::new();
        for text in pages {
            let content = format!(
                "BT /F1 12 Tf 50 700 Td ({}) Tj ET",
                text.replace('\\', "\\\\").replace(')', "\\)")
            )
            .into_bytes();
            let mut font = Dictionary::new();
            font.set("Type", Object::Name(b"Font".to_vec()));
            font.set("Subtype", Object::Name(b"Type1".to_vec()));
            font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
            let font_id = doc.add_object(Object::Dictionary(font));
            let mut fonts = Dictionary::new();
            fonts.set("F1", Object::Reference(font_id));
            let mut resources = Dictionary::new();
            resources.set("Font", Object::Dictionary(fonts));
            let content_id = doc.add_object(Stream::new(Dictionary::new(), content));
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(pages_id));
            page.set(
                "MediaBox",
                Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
            );
            page.set("Resources", Object::Dictionary(resources));
            page.set("Contents", Object::Reference(content_id));
            let pid = doc.add_object(Object::Dictionary(page));
            page_ids.push(pid);
        }

        let mut pages_dict = Dictionary::new();
        pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
        pages_dict.set(
            "Kids",
            Object::Array(page_ids.iter().map(|id| Object::Reference(*id)).collect()),
        );
        pages_dict.set("Count", Object::Integer(page_ids.len() as i64));
        doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let cid = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(cid));

        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    #[test]
    fn finds_hits_across_multiple_pages() {
        let bytes = build_pdf_with_text(&["hello world", "world peace", "goodbye"]);
        let doc = PdfDocument::load(&bytes).expect("load");
        let hits = search(&doc, "world");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].page_1_indexed, 1);
        assert_eq!(hits[1].page_1_indexed, 2);
    }

    #[test]
    fn empty_needle_matches_nothing() {
        let bytes = build_pdf_with_text(&["anything"]);
        let doc = PdfDocument::load(&bytes).unwrap();
        assert!(search(&doc, "").is_empty());
    }

    #[test]
    fn search_page_scopes_to_one_page() {
        let bytes = build_pdf_with_text(&["apple", "apple"]);
        let doc = PdfDocument::load(&bytes).unwrap();
        let hits = search_page(&doc, 2, "apple");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].page_1_indexed, 2);
    }
}
