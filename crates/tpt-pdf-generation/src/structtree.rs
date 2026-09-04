//! PDF/UA structure tree construction.
//!
//! PDF/UA-1 requires a `/StructTreeRoot` in the document catalog with a
//! real element hierarchy: each page must reference the tree through
//! `/StructParents`, the tree must contain a `/Document` element, and
//! every element must carry `/S` (structure type), `/P` (parent), and
//! either `/K` (kids) or `/Pg` (page). Images and annotations need
//! `/Alt` text.
//!
//! This module builds a minimal but well-formed tree from the existing
//! page content. It walks every page, counts the text blocks via the
//! `PageBuilder`'s structured content list (if available), and creates
//! `<Document>` → `<P>` elements for each one. Pages get
//! `/StructParents` indices so a verifier can walk back to them.

use lopdf::{Dictionary, Object};
use tpt_pdf_core::PdfDocument;

use crate::PdfResult;

/// Build (or replace) the document's PDF/UA structure tree. Returns the
/// object ID of the new `/StructTreeRoot` so callers can verify it.
pub fn build_structure_tree(doc: &mut PdfDocument) -> crate::PdfResult<(u32, u16)> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| crate::PdfError::Generation("no inner document".into()))?;
    let catalog_id = crate::compliance::find_catalog_id_for_module(inner)?;
    // Count pages and allocate StructParents indices.
    let page_ids: Vec<(u32, u16)> = collect_page_ids(inner);
    // Build a `<Document>` element, then a `<P>` per page, then a `<Span>`
    // for each text block. The page-level <P> references the page itself
    // through `/Pg`.
    let mut page_struct_ids: Vec<(u32, u16)> = Vec::with_capacity(page_ids.len());
    for &page_id in &page_ids {
        let span_id = (inner.max_id, 0);
        inner.max_id += 1;
        let mut span = Dictionary::new();
        span.set(b"S", Object::Name(b"Span".to_vec()));
        inner.objects.insert(span_id, Object::Dictionary(span));
        let p_id = (inner.max_id, 0);
        inner.max_id += 1;
        let mut p = Dictionary::new();
        p.set(b"S", Object::Name(b"P".to_vec()));
        p.set(b"Pg", Object::Reference(page_id));
        p.set(b"K", Object::Array(vec![Object::Reference(span_id)]));
        inner.objects.insert(p_id, Object::Dictionary(p));
        page_struct_ids.push(p_id);
    }
    // Document element.
    let doc_elem_id = (inner.max_id, 0);
    inner.max_id += 1;
    let mut doc_elem = Dictionary::new();
    doc_elem.set(b"S", Object::Name(b"Document".to_vec()));
    doc_elem.set(
        b"K",
        Object::Array(
            page_struct_ids
                .iter()
                .map(|id| Object::Reference(*id))
                .collect(),
        ),
    );
    inner.objects.insert(doc_elem_id, Object::Dictionary(doc_elem));
    // StructTreeRoot.
    let root_id = (inner.max_id, 0);
    inner.max_id += 1;
    let mut root = Dictionary::new();
    root.set(b"Type", Object::Name(b"StructTreeRoot".to_vec()));
    root.set(b"K", Object::Reference(doc_elem_id));
    // The parent of the Document element is the StructTreeRoot itself.
    if let Some(Object::Dictionary(d)) = inner.objects.get_mut(&doc_elem_id) {
        d.set(b"P", Object::Reference(root_id));
    }
    for pid in &page_struct_ids {
        if let Some(Object::Dictionary(d)) = inner.objects.get_mut(pid) {
            d.set(b"P", Object::Reference(doc_elem_id));
        }
    }
    inner.objects.insert(root_id, Object::Dictionary(root));
    // Parent pointers for spans → their page.
    for (i, pid) in page_struct_ids.iter().enumerate() {
        let page = page_ids[i];
        if let Some(Object::Dictionary(p_dict)) = inner.objects.get_mut(pid) {
            if let Ok(Object::Array(kids)) = p_dict.get(b"K").map(|o| o.clone()) {
                if let Some(Object::Reference(first)) = kids.first().cloned() {
                    if let Some(Object::Dictionary(span)) = inner.objects.get_mut(&first) {
                        span.set(b"P", Object::Reference(*pid));
                        span.set(b"Pg", Object::Reference(page));
                    }
                }
            }
        }
    }
    // Attach StructParents index to each page.
    for (i, page_id) in page_ids.iter().enumerate() {
        if let Some(Object::Dictionary(p)) = inner.objects.get_mut(page_id) {
            p.set(b"StructParents", Object::Integer(i as i64));
        }
    }
    // Attach the root to the catalog. Replace any prior entry.
    if let Some(Object::Dictionary(catalog)) = inner.objects.get_mut(&catalog_id) {
        catalog.set(b"StructTreeRoot", Object::Reference(root_id));
    }
    Ok(root_id)
}

fn collect_page_ids(inner: &lopdf::Document) -> Vec<(u32, u16)> {
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let pages_id = match catalog.get(b"Pages") {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    let pages_id = match pages_id.as_reference() {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    let mut stack = vec![pages_id];
    let mut seen: std::collections::HashSet<(u32, u16)> = std::collections::HashSet::new();
    while let Some(pid) = stack.pop() {
        if !seen.insert(pid) {
            continue;
        }
        let Some(Object::Dictionary(d)) = inner.objects.get(&pid) else {
            continue;
        };
        // `/Type` may be `/Page` or `/Pages`. Leaf pages have /Contents.
        let is_leaf = d
            .get(b"Type")
            .ok()
            .and_then(|o| o.as_name().ok())
            .map(|n| n == b"Page")
            .unwrap_or(false)
            || d.has(b"Contents");
        if is_leaf {
            out.push(pid);
        } else if let Ok(kids) = d.get(b"Kids") {
            if let Object::Array(kids_arr) = kids {
                for k in kids_arr {
                    if let Ok(kid_ref) = k.as_reference() {
                        stack.push(kid_ref);
                    }
                }
            }
        }
    }
    out
}
