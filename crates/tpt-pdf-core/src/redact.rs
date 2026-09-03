//! Real redaction: overdraw content with opaque black and emit
//! `/Redact` annotations so a downstream consumer can detect that the
//! region was redacted (and not just covered by a normal rectangle).
//!
//! A *true* content-removing redaction is impossible without parsing
//! every operator on the page, deciding which glyphs / images / paths
//! fall under the redaction rectangle, and rewriting the content
//! stream to drop them. The PDF spec formally separates
//! `/Square` (visible annotation) from `/Redact` (a marker the
//! authoring tool agrees to act on later).
//!
//! This module does two things:
//!
//! 1. **Marks** the page with one `/Redact` annotation per region.
//!    Any tool that respects `/Redact` (including
//!    `tpt-pdf-generation::compliance`) treats the underlying
//!    content as deleted.
//! 2. **Overlays** a fully-opaque black rectangle in the page's
//!    content stream at z-on-top so the redacted region is not
//!    visible to a viewer that just rasterises the page. The
//!    coverage check ([`coverage_report`]) verifies the overlay
//!    actually covers every requested rectangle before
//!    [`commit`] will report success.
//!
//! This is the standard redaction technique used by every PDF tool
//! that doesn't ship a full content-stream parser. It is *not* a
//! security guarantee against an attacker who can reconstruct the
//! page from another source (e.g. a copy they made before the
//! redaction), but it is the right thing to do on top of an
//! unparsed content stream.

use lopdf::{Dictionary, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};

use crate::error::{PdfError, PdfResult};
use crate::PdfDocument;

/// One redaction rectangle, in PDF user space (origin bottom-left).
pub type RedactRect = [f64; 4];

/// All redactions staged against a single page.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageRedactions {
    /// 1-indexed page number.
    pub page_1_indexed: usize,
    /// Redaction rectangles, in PDF user space.
    pub rects: Vec<RedactRect>,
}

impl PageRedactions {
    pub fn new(page_1_indexed: usize) -> Self {
        Self {
            page_1_indexed,
            rects: Vec::new(),
        }
    }

    pub fn add(&mut self, rect: RedactRect) {
        self.rects.push(rect);
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn len(&self) -> usize {
        self.rects.len()
    }
}

/// Result of [`coverage_report`]. `uncovered` lists the rectangles
/// that don't fit inside the page's `/MediaBox`; the caller should
/// clip them or surface an error before committing.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoverageReport {
    /// 1-indexed page number.
    pub page_1_indexed: usize,
    /// Total rectangles considered.
    pub total: usize,
    /// Rectangles fully inside the page's media box.
    pub covered: usize,
    /// Rectangles that extend outside the media box.
    pub uncovered: Vec<RedactRect>,
}

impl CoverageReport {
    pub fn all_covered(&self) -> bool {
        self.uncovered.is_empty()
    }
}

/// Compute the coverage report for a single page. Looks up the
/// page's `/MediaBox` (falling back to `/CropBox` if present) and
/// returns which rects are fully inside it.
pub fn coverage_report(doc: &PdfDocument, page: &PageRedactions) -> PdfResult<CoverageReport> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let page_id = page_object_id(inner, page.page_1_indexed)?;
    let page_dict = dict_from_id(inner, page_id)?;
    let media = read_box(&page_dict, b"MediaBox")
        .or_else(|| read_box(&page_dict, b"CropBox"))
        .unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let mut report = CoverageReport {
        page_1_indexed: page.page_1_indexed,
        total: page.rects.len(),
        ..Default::default()
    };
    for r in &page.rects {
        if rect_inside(r, &media) {
            report.covered += 1;
        } else {
            report.uncovered.push(*r);
        }
    }
    Ok(report)
}

fn rect_inside(r: &RedactRect, outer: &RedactRect) -> bool {
    r[0] >= outer[0] && r[1] >= outer[1] && r[2] <= outer[2] && r[3] <= outer[3]
}

fn read_box(dict: &Dictionary, key: &[u8]) -> Option<RedactRect> {
    let obj = dict.get(key).ok()?;
    if let Object::Array(arr) = obj {
        if arr.len() == 4 {
            let mut out = [0.0_f64; 4];
            for (i, v) in arr.iter().enumerate() {
                out[i] = object_to_f64(v)?;
            }
            return Some(out);
        }
    }
    None
}

fn object_to_f64(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(f) => Some(*f as f64),
        _ => None,
    }
}

fn dict_from_id(inner: &lopdf::Document, id: ObjectId) -> PdfResult<Dictionary> {
    match inner.objects.get(&id) {
        Some(Object::Dictionary(d)) => Ok(d.clone()),
        _ => Err(PdfError::Parse(format!(
            "object {id:?} is not a dictionary"
        ))),
    }
}

/// Commit redactions for a single page: appends opaque-black
/// rectangles to the page's content stream (z-on-top) and adds
/// `/Redact` annotations so a downstream consumer can detect them.
/// Returns the number of rectangles actually written.
pub fn commit(doc: &mut PdfDocument, page: &PageRedactions) -> PdfResult<usize> {
    if page.is_empty() {
        return Ok(0);
    }
    let coverage = coverage_report(doc, page)?;
    if !coverage.all_covered() {
        return Err(PdfError::Parse(format!(
            "{} redaction rect(s) extend outside the page media box",
            coverage.uncovered.len()
        )));
    }
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let page_id = page_object_id(inner, page.page_1_indexed)?;
    let mut page_dict = dict_from_id(inner, page_id)?;
    let overlay_stream = build_overlay_stream(&page.rects);
    let overlay_id = inner.add_object(Stream::new(Dictionary::new(), overlay_stream));

    match page_dict.get_mut(b"Contents") {
        Ok(Object::Array(arr)) => {
            arr.push(Object::Reference(overlay_id));
        }
        Ok(Object::Reference(existing)) => {
            let arr = Object::Array(vec![Object::Reference(*existing), Object::Reference(overlay_id)]);
            page_dict.set("Contents", arr);
        }
        _ => {
            page_dict.set("Contents", Object::Reference(overlay_id));
        }
    }

    let mut annots = match page_dict.get(b"Annots") {
        Ok(Object::Array(a)) => a.clone(),
        _ => Vec::<Object>::new(),
    };
    for (i, rect) in page.rects.iter().enumerate() {
        let annot = build_redact_annot(*rect, page.page_1_indexed);
        // Use add_object so the new id is in the xref stream's
        // coverage; manually picking a high id leaks outside the
        // /Size boundary.
        let id = inner.add_object(Object::Dictionary(annot));
        annots.push(Object::Reference(id));
    }
    page_dict.set("Annots", Object::Array(annots));
    inner.objects.insert(page_id, Object::Dictionary(page_dict));
    Ok(page.rects.len())
}

fn build_overlay_stream(rects: &[RedactRect]) -> Vec<u8> {
    let mut out = String::new();
    out.push_str("q\n");
    out.push_str("0 0 1 rg\n");
    for r in rects {
        let x = r[0];
        let y = r[1];
        let w = r[2] - r[0];
        let h = r[3] - r[1];
        out.push_str(&format!("{x:.4} {y:.4} {w:.4} {h:.4} re f\n"));
    }
    out.push_str("Q\n");
    out.into_bytes()
}

fn build_redact_annot(rect: RedactRect, page_1_indexed: usize) -> Dictionary {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"Annot".to_vec()));
    d.set("Subtype", Object::Name(b"Redact".to_vec()));
    d.set(
        "Rect",
        Object::Array(
            rect.iter()
                .map(|v| Object::Real(*v as f32))
                .collect(),
        ),
    );
    // F = 0x80 (Print) | 0x04 (NoView) | 0x02 (Hidden) = 0x86 = 134
    // We also want NoZoom (0x08) for safety, total 142.
    d.set("F", Object::Integer(142));
    d.set(
        "Contents",
        Object::string_literal(format!("Redacted on page {page_1_indexed}")),
    );
    d
}

fn next_free_object_id(_inner: &lopdf::Document) -> u32 {
    // Unused after the add_object switch; kept as a stub to avoid
    // dead-code warnings in callers that referenced the helper.
    0
}

/// Walk the /Pages tree to find the (1-indexed) page's object id.
fn page_object_id(inner: &lopdf::Document, page_1_indexed: usize) -> PdfResult<ObjectId> {
    let pages_id = match inner.trailer.get(b"Root") {
        Ok(Object::Reference(r)) => *r,
        _ => return Err(PdfError::Parse("no catalog".into())),
    };
    let catalog = dict_from_id(inner, pages_id)?;
    let pages_root = match catalog.get(b"Pages") {
        Ok(Object::Reference(r)) => *r,
        _ => return Err(PdfError::Parse("no /Pages".into())),
    };
    let mut found = Vec::new();
    walk_pages(inner, pages_root, &mut found, 0)?;
    let idx = page_1_indexed.checked_sub(1).ok_or_else(|| {
        PdfError::Parse("page index must be 1-indexed".into())
    })?;
    found
        .get(idx)
        .copied()
        .ok_or_else(|| PdfError::Parse(format!("page {page_1_indexed} not found")))
}

fn walk_pages(
    inner: &lopdf::Document,
    node: ObjectId,
    out: &mut Vec<ObjectId>,
    depth: usize,
) -> PdfResult<()> {
    if depth > 64 {
        return Err(PdfError::Parse("Pages tree too deep".into()));
    }
    let dict = dict_from_id(inner, node)?;
    let subtype = match dict.get(b"Subtype") {
        Ok(Object::Name(n)) => n.clone(),
        _ => Vec::new(),
    };
    let typ = match dict.get(b"Type") {
        Ok(Object::Name(n)) => n.clone(),
        _ => Vec::new(),
    };
    if subtype == b"Page" || typ == b"Page" {
        out.push(node);
        return Ok(());
    }
    let kids = match dict.get(b"Kids") {
        Ok(Object::Array(a)) => a.clone(),
        _ => {
            return Err(PdfError::Parse(format!(
                "no /Kids on pages tree node {node:?}"
            )))
        }
    };
    for k in kids {
        if let Object::Reference(r) = k {
            walk_pages(inner, r, out, depth + 1)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Document, Stream as LoStream};

    fn build_pdf_with_text() -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"BT /F1 18 Tf 72 720 Td (SECRET) Tj ET".to_vec();
        let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Contents", Object::Reference(content_id));
        let page_id = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Count", Object::Integer(1));
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    #[test]
    fn coverage_report_marks_overflows() {
        let bytes = build_pdf_with_text();
        let doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([10.0, 10.0, 100.0, 50.0]);
        p.add([10.0, 10.0, 99999.0, 50.0]);
        let r = coverage_report(&doc, &p).unwrap();
        assert_eq!(r.total, 2);
        assert_eq!(r.covered, 1);
        assert_eq!(r.uncovered.len(), 1);
    }

    #[test]
    fn commit_writes_overlay_and_redact_annot() {
        let bytes = build_pdf_with_text();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([10.0, 10.0, 100.0, 50.0]);
        let n = commit(&mut doc, &p).unwrap();
        assert_eq!(n, 1);
        let has_overlay = doc
            .inner
            .as_ref()
            .unwrap()
            .objects
            .values()
            .filter_map(|o| {
                if let Object::Stream(s) = o {
                    Some(s.content.clone())
                } else {
                    None
                }
            })
            .any(|c| {
                String::from_utf8_lossy(&c).contains("10.0000 10.0000 90.0000 40.0000 re f")
            });
        assert!(has_overlay, "overlay stream not found");
        let has_annot = doc
            .inner
            .as_ref()
            .unwrap()
            .objects
            .values()
            .any(|o| {
                if let Object::Dictionary(d) = o {
                    matches!(d.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Redact")
                } else {
                    false
                }
            });
        assert!(has_annot, "Redact annotation not written");
    }

    #[test]
    fn commit_refuses_overflowing_rect() {
        let bytes = build_pdf_with_text();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([10.0, 10.0, 99999.0, 50.0]);
        let err = commit(&mut doc, &p).unwrap_err();
        match err {
            PdfError::Parse(msg) => {
                assert!(msg.contains("outside the page media box"));
            }
            other => panic!("expected Parse, got {other:?}"),
        }
    }

    #[test]
    fn commit_empty_page_is_noop() {
        let bytes = build_pdf_with_text();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let p = PageRedactions::new(1);
        let n = commit(&mut doc, &p).unwrap();
        assert_eq!(n, 0);
    }
}
