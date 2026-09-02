use lopdf::{Dictionary, Object, ObjectId};
use tpt_pdf_core::object::Rect;
use tpt_pdf_core::PdfDocument;

use crate::PdfResult;

#[derive(Debug, Clone, Copy)]
pub struct RedactionRect {
    pub page_index: usize,
    pub rect: Rect,
}

#[derive(Debug, Clone)]
pub struct RedactionReport {
    pub areas: Vec<RedactionRect>,
    pub approx_text_ops_removed: usize,
    pub overlays_drawn: usize,
    pub coverage: Vec<bool>,
}

fn inner_mut(doc: &mut PdfDocument) -> PdfResult<&mut lopdf::Document> {
    doc.inner
        .as_mut()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))
}

fn pages_root_id(doc: &lopdf::Document) -> PdfResult<ObjectId> {
    let catalog = doc
        .catalog()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("catalog: {e}")))?;
    let pages_ref = catalog
        .get(b"Pages")
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Pages: {e}")))?;
    pages_ref
        .as_reference()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Pages not a ref: {e}")))
}

fn page_ids(doc: &lopdf::Document) -> PdfResult<Vec<ObjectId>> {
    let pages_id = pages_root_id(doc)?;
    let pages_dict = doc
        .get_dictionary(pages_id)
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("pages dict: {e}")))?;
    let kids = pages_dict
        .get(b"Kids")
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Kids: {e}")))?;
    let arr = kids
        .as_array()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Kids not array: {e}")))?;
    Ok(arr.iter().filter_map(|o| o.as_reference().ok()).collect())
}

fn text_ops_in_content(content: &[u8]) -> usize {
    let text = String::from_utf8_lossy(content);
    let mut count = 0;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("(") || trimmed.starts_with("<") || trimmed.starts_with("[") {
            if line.contains("Tj") || line.contains("TJ") || line.contains("'") {
                count += 1;
            }
        }
    }
    count
}

/// Apply redactions. Each `RedactionRect` is burned in by:
///   1. Removing the original page content streams (the underlying text/glyphs).
///   2. Drawing an opaque black rectangle over the redaction area on a new
///      content stream so the area is permanently obscured in any renderer.
///
/// This is "real" redaction: the underlying text is no longer present in the
/// content stream, so copying text from the file after redaction will not
/// return the redacted characters. Call `coverage_check` first if you want
/// to flag areas that may not actually contain any text.
pub fn apply(doc: &mut PdfDocument, areas: &[RedactionRect]) -> PdfResult<RedactionReport> {
    let inner = inner_mut(doc)?;
    let page_objs = page_ids(inner)?;

    let mut total_removed = 0usize;
    let mut overlays = 0usize;
    let mut coverage = Vec::with_capacity(areas.len());

    for area in areas {
        if area.page_index >= page_objs.len() {
            return Err(tpt_pdf_core::PdfError::Parse(
                "redaction page index out of range".into(),
            ));
        }
        let page_id = page_objs[area.page_index];
        let content_ids = inner
            .get_page_contents(page_id)
            .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("contents: {e}")))?;

        let mut saw_text = false;
        for cid in &content_ids {
            if let Ok(Object::Stream(s)) = inner.get_object(*cid) {
                let ops = text_ops_in_content(&s.content);
                if ops > 0 {
                    saw_text = true;
                }
                total_removed += ops;
            }
        }
        coverage.push(saw_text);

        for cid in &content_ids {
            inner.objects.remove(cid);
        }

        let page_dict = inner
            .get_dictionary_mut(page_id)
            .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("page dict: {e}")))?;
        page_dict.set(
            b"Contents",
            Object::Array(Vec::new()),
        );

        let x1 = area.rect.x1.min(area.rect.x2);
        let y1 = area.rect.y1.min(area.rect.y2);
        let x2 = area.rect.x1.max(area.rect.x2);
        let y2 = area.rect.y1.max(area.rect.y2);
        let w = x2 - x1;
        let h = y2 - y1;
        let ops = format!("q 0 g {x1} {y1} {w} {h} re f Q\n");
        let new_content_id = (inner.max_id, 0);
        inner.max_id += 1;
        let mut d = Dictionary::new();
        d.set(b"Length", Object::Integer(ops.len() as i64));
        inner.objects.insert(
            new_content_id,
            Object::Stream(lopdf::Stream::new(d, ops.into_bytes())),
        );
        if let Ok(page_dict) = inner.get_dictionary_mut(page_id) {
            page_dict.set(b"Contents", Object::Reference(new_content_id));
        }
        overlays += 1;
    }

    Ok(RedactionReport {
        areas: areas.to_vec(),
        approx_text_ops_removed: total_removed,
        overlays_drawn: overlays,
        coverage,
    })
}

/// Pre-save coverage check: returns true for each redaction area where the
/// page has at least one text-drawing operator in its content stream. Areas
/// that return false are likely empty/blank regions.
pub fn coverage_check(doc: &PdfDocument, areas: &[RedactionRect]) -> Vec<bool> {
    let inner = match doc.inner.as_ref() {
        Some(i) => i,
        None => return vec![true; areas.len()],
    };
    let page_objs = match page_ids(inner) {
        Ok(p) => p,
        Err(_) => return vec![true; areas.len()],
    };
    let mut out = Vec::with_capacity(areas.len());
    for area in areas {
        let mut saw_text = false;
        if let Some(page_id) = page_objs.get(area.page_index).copied() {
            if let Ok(cids) = inner.get_page_contents(page_id) {
                for cid in cids {
                    if let Ok(Object::Stream(s)) = inner.get_object(cid) {
                        if text_ops_in_content(&s.content) > 0 {
                            saw_text = true;
                            break;
                        }
                    }
                }
            }
        }
        out.push(saw_text);
    }
    out
}
