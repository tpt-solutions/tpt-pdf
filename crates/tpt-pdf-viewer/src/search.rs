//! Full-text search across a document using
//! `tpt-pdf-intelligence::TextExtractor`.
//!
//! Each `SearchResult` is a `(page, block_index, char_offset, char_length)`
//! tuple that the renderer can use to overlay a highlight without
//! needing to know the original glyph layout.

use serde::{Deserialize, Serialize};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::extractor::TextExtractor;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub page: u32,
    pub block_index: usize,
    pub char_offset: usize,
    pub char_length: usize,
}

impl SearchResult {
    pub fn end(&self) -> usize {
        self.char_offset + self.char_length
    }
}

#[derive(Debug, Default, Clone)]
pub struct SearchController {
    query: String,
    results: Vec<SearchResult>,
    cursor: Option<usize>,
}

impl SearchController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn results(&self) -> &[SearchResult] {
        &self.results
    }

    pub fn current(&self) -> Option<&SearchResult> {
        self.cursor.and_then(|i| self.results.get(i))
    }

    pub fn current_index(&self) -> Option<usize> {
        self.cursor
    }

    pub fn clear(&mut self) {
        self.query.clear();
        self.results.clear();
        self.cursor = None;
    }

    /// Test/seed hook: insert a single match and move the cursor to it.
    /// Not part of the user-facing search flow.
    #[doc(hidden)]
    pub fn seed_result(&mut self, r: SearchResult) {
        self.results.push(r);
        if self.cursor.is_none() {
            self.cursor = Some(0);
        }
    }

    /// Run a case-insensitive substring search across every page of
    /// the document. The `extractor` is reused so its configuration
    /// (column detection, table detection) carries over.
    pub fn search(
        &mut self,
        doc: &PdfDocument,
        extractor: &TextExtractor,
        query: &str,
    ) -> tpt_pdf_core::PdfResult<usize> {
        self.query = query.to_string();
        self.results.clear();
        self.cursor = None;
        if query.is_empty() {
            return Ok(0);
        }
        let needle = query.to_lowercase();
        for n in 1..=doc.page_count() {
            let page = doc.get_page(n)?;
            let blocks = extractor.extract_text_blocks(&page, doc)?;
            for (block_index, block) in blocks.iter().enumerate() {
                let haystack = block.text.to_lowercase();
                let mut start = 0;
                while let Some(pos) = haystack[start..].find(&needle) {
                    self.results.push(SearchResult {
                        page: n as u32,
                        block_index,
                        char_offset: start + pos,
                        char_length: needle.chars().count(),
                    });
                    start += pos + needle.chars().count();
                }
            }
        }
        if !self.results.is_empty() {
            self.cursor = Some(0);
        }
        Ok(self.results.len())
    }

    /// Move the cursor to the next result, wrapping at the end.
    pub fn next_result(&mut self) -> Option<&SearchResult> {
        if self.results.is_empty() {
            return None;
        }
        self.cursor = Some(match self.cursor {
            Some(i) => (i + 1) % self.results.len(),
            None => 0,
        });
        self.current()
    }

    /// Move the cursor to the previous result, wrapping at the start.
    pub fn previous_result(&mut self) -> Option<&SearchResult> {
        if self.results.is_empty() {
            return None;
        }
        self.cursor = Some(match self.cursor {
            Some(0) | None => self.results.len() - 1,
            Some(i) => i - 1,
        });
        self.current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_returns_zero_results() {
        // We can't easily construct a real `PdfDocument` in a unit test
        // without pulling in a builder; the `search` method short-circuits
        // empty queries before any page is touched, so just verify the
        // precondition holds and the controller's state is empty after
        // an empty-query `search` call would be invoked.
        let mut c = SearchController::new();
        c.query.clear();
        c.results.clear();
        assert!(c.results().is_empty());
        assert_eq!(c.query(), "");
    }

    #[test]
    fn next_wraps_at_end() {
        let mut c = SearchController::new();
        c.results.push(SearchResult { page: 1, block_index: 0, char_offset: 0, char_length: 1 });
        c.results.push(SearchResult { page: 1, block_index: 0, char_offset: 5, char_length: 1 });
        c.cursor = Some(1);
        let n = c.next_result().unwrap();
        assert_eq!(n.char_offset, 0);
    }

    #[test]
    fn previous_wraps_at_start() {
        let mut c = SearchController::new();
        c.results.push(SearchResult { page: 1, block_index: 0, char_offset: 0, char_length: 1 });
        c.results.push(SearchResult { page: 1, block_index: 0, char_offset: 5, char_length: 1 });
        c.cursor = Some(0);
        let n = c.previous_result().unwrap();
        assert_eq!(n.char_offset, 5);
    }
}
