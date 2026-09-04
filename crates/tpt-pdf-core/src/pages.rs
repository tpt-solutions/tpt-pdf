//! Page-level operations on a loaded PDF.
//!
//! - [`delete_page`] removes a single page by 0-indexed position.
//! - [`rotate_page`] sets the `/Rotate` value on a page
//!   (0/90/180/270).
//! - [`reorder_pages`] replaces the `/Kids` array with a new ordering.
//! - [`extract_page`] produces a brand-new PDF containing one page.
//! - [`insert_blank_page`] appends a new page of the requested size.
//! - [`merge`] concatenates two PDFs into one.
//!
//! All operations preserve the rest of the document — fonts, resources,
//! and `/Contents` arrays are untouched. None of these will repair
//! structurally invalid PDFs (where pages don't exist in the catalog);
//! they assume the input has a well-formed `/Pages` tree.

use lopdf::{Dictionary, Object};
use std::collections::BTreeMap;

use crate::error::{PdfError, PdfResult};
use crate::PdfDocument;

/// Rotation angle in degrees, must be one of 0 / 90 / 180 / 270.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    None,
    Clockwise90,
    Clockwise180,
    Clockwise270,
}

impl Rotation {
    pub fn as_pdf_int(self) -> i64 {
        match self {
            Rotation::None => 0,
            Rotation::Clockwise90 => 90,
            Rotation::Clockwise180 => 180,
            Rotation::Clockwise270 => 270,
        }
    }

    pub fn from_pdf_int(n: i64) -> Self {
        match n {
            90 => Rotation::Clockwise90,
            180 => Rotation::Clockwise180,
            270 => Rotation::Clockwise270,
            _ => Rotation::None,
        }
    }
}

/// Page dimensions in PDF user-space points (1/72 inch).
#[derive(Debug, Clone, Copy)]
pub enum PageSize {
    A4,
    Letter,
    Legal,
    Custom(f64, f64),
}

impl PageSize {
    pub fn width_height(self) -> (f64, f64) {
        match self {
            PageSize::A4 => (595.0, 842.0),
            PageSize::Letter => (612.0, 792.0),
            PageSize::Legal => (612.0, 1008.0),
            PageSize::Custom(w, h) => (w, h),
        }
    }
}

/// 0-indexed `index` must be in `[0, doc.page_count())`.
pub fn delete_page(doc: &mut PdfDocument, index: usize) -> PdfResult<()> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let pages_id = match inner.trailer.get(b"Root") {
        Ok(Object::Reference(r)) => *r,
        _ => return Err(PdfError::Parse("no catalog".into())),
    };
    let pages_id = match inner.get_object(pages_id) {
        Ok(Object::Dictionary(d)) => match d.get(b"Pages") {
            Ok(Object::Reference(r)) => *r,
            _ => return Err(PdfError::Parse("catalog missing /Pages".into())),
        },
        _ => return Err(PdfError::Parse("catalog not a dict".into())),
    };

    let page_ids = collect_page_ids(inner, pages_id)?;
    if index >= page_ids.len() {
        return Err(PdfError::Parse(format!(
            "page index {} out of range (have {})",
            index,
            page_ids.len()
        )));
    }
    let removed_id = page_ids[index];

    // Remove from the /Kids array of every ancestor that references it.
    let mut current = pages_id;
    loop {
        let dict = match inner.get_object(current) {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => break,
        };
        let kids = match dict.get(b"Kids") {
            Ok(Object::Array(a)) => a.clone(),
            _ => break,
        };
        let filtered: Vec<Object> = kids
            .iter()
            .filter(|o| !matches!(o, Object::Reference(id) if *id == removed_id))
            .cloned()
            .collect();
        let mut updated = dict.clone();
        updated.set(b"Kids", Object::Array(filtered.clone()));
        // /Count is a hint; update it on the root /Pages dict.
        if current == pages_id {
            if let Ok(Object::Integer(c)) = dict.get(b"Count") {
                let new_count = (*c - 1).max(0);
                updated.set(b"Count", Object::Integer(new_count));
            }
            inner.objects.insert(current, Object::Dictionary(updated));
            break;
        }
        inner.objects.insert(current, Object::Dictionary(updated));
        // Descend into the first kid that still exists.
        let next = match inner.get_object(current) {
            Ok(Object::Dictionary(d)) => match d.get(b"Kids") {
                Ok(Object::Array(a)) if !a.is_empty() => match &a[0] {
                    Object::Reference(r) => Some(*r),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        match next {
            Some(id) => current = id,
            None => break,
        }
    }

    // Drop the orphaned page object.
    inner.objects.remove(&removed_id);
    let _ = inner;
    doc.refresh_pages()?;
    Ok(())
}

/// Set the `/Rotate` value on `index`'d page to the given rotation.
pub fn rotate_page(doc: &mut PdfDocument, index: usize, rotation: Rotation) -> PdfResult<()> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let pages_id = pages_root_id(inner)?;
    let page_ids = collect_page_ids(inner, pages_id)?;
    let id = page_ids
        .get(index)
        .copied()
        .ok_or_else(|| PdfError::Parse(format!("page {} out of range", index)))?;
    let page = inner
        .get_object(id)
        .map_err(|e| PdfError::Parse(format!("get page: {e}")))?;
    let mut page_dict = match page {
        Object::Dictionary(d) => d.clone(),
        _ => return Err(PdfError::Parse("page is not a dict".into())),
    };
    let n = rotation.as_pdf_int();
    if n == 0 {
        page_dict.remove(b"Rotate");
    } else {
        page_dict.set(b"Rotate", Object::Integer(n));
    }
    inner.objects.insert(id, Object::Dictionary(page_dict));
    Ok(())
}

/// Reorder pages by giving a permutation of `0..page_count`. Out-of-
/// range indices and wrong-length permutations are rejected.
pub fn reorder_pages(doc: &mut PdfDocument, new_order: &[usize]) -> PdfResult<()> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let pages_id = pages_root_id(inner)?;
    let page_ids = collect_page_ids(inner, pages_id)?;
    if new_order.len() != page_ids.len() {
        return Err(PdfError::Parse(format!(
            "reorder permutation has {} entries but document has {} pages",
            new_order.len(),
            page_ids.len()
        )));
    }
    let mut seen = std::collections::HashSet::new();
    for &i in new_order {
        if i >= page_ids.len() || !seen.insert(i) {
            return Err(PdfError::Parse(format!("invalid index in reorder: {i}")));
        }
    }
    let new_kids: Vec<Object> = new_order
        .iter()
        .map(|&i| Object::Reference(page_ids[i]))
        .collect();
    // Walk down to the first /Pages dict and rewrite its /Kids array.
    let mut current = pages_id;
    loop {
        let dict = match inner.get_object(current) {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => break,
        };
        if let Ok(Object::Array(_)) = dict.get(b"Kids") {
            let mut upd = dict;
            upd.set(b"Kids", Object::Array(new_kids.clone()));
            inner.objects.insert(current, Object::Dictionary(upd));
            break;
        }
        let next = match inner.get_object(current) {
            Ok(Object::Dictionary(d)) => match d.get(b"Kids") {
                Ok(Object::Array(a)) if !a.is_empty() => match &a[0] {
                    Object::Reference(r) => Some(*r),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        match next {
            Some(id) => current = id,
            None => break,
        }
    }
    doc.refresh_pages()?;
    Ok(())
}

/// Produce a new single-page PDF containing only the page at `index`.
pub fn extract_page(doc: &PdfDocument, index: usize) -> PdfResult<PdfDocument> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let pages_id = pages_root_id(inner)?;
    let page_ids = collect_page_ids(inner, pages_id)?;
    let id = page_ids
        .get(index)
        .copied()
        .ok_or_else(|| PdfError::Parse(format!("page {} out of range", index)))?;

    // Copy every object reachable from this page. We do a BFS over
    // /Resources and any nested dictionaries/arrays/streams.
    let mut new_objects: BTreeMap<(u32, u16), Object> = BTreeMap::new();
    let mut to_visit: Vec<(u32, u16)> = vec![id];
    let mut visited: std::collections::HashSet<(u32, u16)> = std::collections::HashSet::new();

    while let Some(target) = to_visit.pop() {
        if !visited.insert(target) {
            continue;
        }
        let obj = inner
            .get_object(target)
            .map_err(|e| PdfError::Parse(format!("get {target:?}: {e}")))?
            .clone();
        collect_refs(&obj, &mut to_visit);
        new_objects.insert(target, obj);
    }

    let mut new_doc = lopdf::Document::with_version("1.7");
    for (k, v) in new_objects.iter() {
        new_doc.objects.insert(*k, v.clone());
    }

    // Set up the minimal catalog + /Pages.
    let new_pages_id = new_doc.new_object_id();
    let mut pages_dict = lopdf::Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set("Count", Object::Integer(1));
    pages_dict.set("Kids", Object::Array(vec![Object::Reference(id)]));
    new_doc
        .objects
        .insert(new_pages_id, Object::Dictionary(pages_dict));

    let catalog_id = new_doc.new_object_id();
    let mut catalog_dict = lopdf::Dictionary::new();
    catalog_dict.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog_dict.set("Pages", Object::Reference(new_pages_id));
    new_doc
        .objects
        .insert(catalog_id, Object::Dictionary(catalog_dict));
    new_doc.trailer.set("Root", Object::Reference(catalog_id));
    let max_obj_id = new_objects.keys().map(|k| k.0).max().unwrap_or(0);
    new_doc.max_id = max_obj_id.max(new_pages_id.0).max(catalog_id.0);

    PdfDocument::from_lopdf(new_doc)
}

/// Append a blank page of `size` at the end of `doc`.
pub fn insert_blank_page(doc: &mut PdfDocument, size: PageSize) -> PdfResult<usize> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let pages_id = pages_root_id(inner)?;

    let (w, h) = size.width_height();
    let new_page_id = inner.new_object_id();
    let mut page = lopdf::Dictionary::new();
    page.set("Type", Object::Name(b"Page".to_vec()));
    page.set("Parent", Object::Reference(pages_id));
    page.set(
        "MediaBox",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(w as f32),
            Object::Real(h as f32),
        ]),
    );
    let empty_content_id = inner.add_object(Object::Stream(lopdf::Stream::new(
        lopdf::Dictionary::new(),
        b"".to_vec(),
    )));
    page.set("Contents", Object::Reference(empty_content_id));
    page.set("Resources", Object::Dictionary(lopdf::Dictionary::new()));
    inner.objects.insert(new_page_id, Object::Dictionary(page));

    // Append to /Kids and bump /Count.
    let pages_dict = match inner.get_object(pages_id) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => return Err(PdfError::Parse("/Pages not a dict".into())),
    };
    let mut new_pages = pages_dict.clone();
    if let Ok(Object::Array(kids)) = pages_dict.get(b"Kids") {
        let mut new_kids = kids.clone();
        new_kids.push(Object::Reference(new_page_id));
        new_pages.set(b"Kids", Object::Array(new_kids));
    } else {
        new_pages.set("Kids", Object::Array(vec![Object::Reference(new_page_id)]));
    }
    if let Ok(Object::Integer(c)) = pages_dict.get(b"Count") {
        new_pages.set(b"Count", Object::Integer(c + 1));
    } else {
        new_pages.set(b"Count", Object::Integer(1));
    }
    inner
        .objects
        .insert(pages_id, Object::Dictionary(new_pages));

    let total = match inner.get_object(pages_id) {
        Ok(Object::Dictionary(d)) => match d.get(b"Count") {
            Ok(Object::Integer(c)) => *c as usize,
            _ => 0,
        },
        _ => 0,
    };
    let _ = inner;
    doc.refresh_pages()?;
    Ok(total - 1) // 0-indexed last page
}

/// Concatenate `other` onto the end of `target`. Objects are copied
/// into `target`'s object table; object-id collisions are resolved by
/// remapping `other`'s ids and rewriting every Reference inside
/// `other`. Returns the new total page count.
pub fn merge(target: &mut PdfDocument, other: &PdfDocument) -> PdfResult<usize> {
    let target_pages = target.page_count();
    let other_inner = other
        .inner
        .as_ref()
        .ok_or_else(|| PdfError::Parse("other has no inner".into()))?;
    let other_pages_root = pages_root_id(other_inner)?;
    let other_page_ids = collect_page_ids(other_inner, other_pages_root)?;

    let target_inner = target
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("target has no inner".into()))?;
    let target_pages_root = pages_root_id(target_inner)?;

    // Map from `other`'s id -> new id in target.
    let mut id_map: BTreeMap<(u32, u16), (u32, u16)> = BTreeMap::new();
    for (k, _) in other_inner.objects.iter() {
        let new_id = (target_inner.max_id + 1, 0);
        target_inner.max_id += 1;
        id_map.insert(*k, new_id);
    }

    // Copy all `other` objects, remapping references.
    for (k, v) in other_inner.objects.iter() {
        let new_id = id_map[k];
        let cloned = remap_refs(v, &id_map);
        target_inner.objects.insert(new_id, cloned);
    }
    // Copy trailer entries that aren't /Root or /Info.
    for (k, v) in other_inner.trailer.iter() {
        if k == b"Root" || k == b"Info" || k == b"Size" {
            continue;
        }
        let remapped = remap_refs(v, &id_map);
        target_inner.trailer.set(k.clone(), remapped);
    }

    // Append each page id (mapped) to target /Kids.
    let pages_dict = match target_inner.get_object(target_pages_root) {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => return Err(PdfError::Parse("/Pages not a dict".into())),
    };
    let mut new_pages = pages_dict.clone();
    let mut new_kids = match pages_dict.get(b"Kids") {
        Ok(Object::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    for pid in &other_page_ids {
        new_kids.push(Object::Reference(id_map[pid]));
    }
    new_pages.set(b"Kids", Object::Array(new_kids));
    if let Ok(Object::Integer(c)) = pages_dict.get(b"Count") {
        new_pages.set(b"Count", Object::Integer(c + other_page_ids.len() as i64));
    }
    target_inner
        .objects
        .insert(target_pages_root, Object::Dictionary(new_pages));

    let _ = target_inner;
    target.refresh_pages()?;
    Ok(target_pages + other_page_ids.len())
}

// ----------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------

fn pages_root_id(inner: &lopdf::Document) -> PdfResult<(u32, u16)> {
    let catalog_id = inner
        .trailer
        .get(b"Root")
        .map_err(|e| PdfError::Parse(format!("no Root: {e}")))?;
    let catalog = match catalog_id {
        Object::Reference(r) => *r,
        _ => return Err(PdfError::Parse("Root not a Reference".into())),
    };
    let cat = inner
        .get_object(catalog)
        .map_err(|e| PdfError::Parse(format!("get catalog: {e}")))?;
    let cat_dict = match cat {
        Object::Dictionary(d) => d,
        _ => return Err(PdfError::Parse("catalog not a dict".into())),
    };
    let pages_id = cat_dict
        .get(b"Pages")
        .map_err(|e| PdfError::Parse(format!("no /Pages: {e}")))?;
    match pages_id {
        Object::Reference(r) => Ok(*r),
        _ => Err(PdfError::Parse("/Pages not a Reference".into())),
    }
}

/// Walk down the `/Pages` tree and return the leaf page IDs in
/// document order. Skips intermediate `PageTree` nodes whose `/Kids`
/// has more than one child — those get walked recursively.
fn collect_page_ids(inner: &lopdf::Document, root_id: (u32, u16)) -> PdfResult<Vec<(u32, u16)>> {
    fn walk(
        inner: &lopdf::Document,
        node_id: (u32, u16),
        out: &mut Vec<(u32, u16)>,
    ) -> PdfResult<()> {
        let obj = inner
            .get_object(node_id)
            .map_err(|e| PdfError::Parse(format!("get {node_id:?}: {e}")))?;
        let dict = match obj {
            Object::Dictionary(d) => d,
            _ => return Ok(()),
        };
        let is_page = matches!(
            dict.get(b"Type"),
            Ok(Object::Name(n)) if n == b"Page"
        ) || matches!(
            dict.get(b"Subtype"),
            Ok(Object::Name(n)) if n == b"Page"
        );
        if is_page {
            out.push(node_id);
            return Ok(());
        }
        if let Ok(Object::Array(kids)) = dict.get(b"Kids") {
            for kid in kids {
                if let Object::Reference(r) = kid {
                    walk(inner, *r, out)?;
                }
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(inner, root_id, &mut out)?;
    Ok(out)
}

/// Recursively collect every indirect object id referenced from
/// `obj`, pushing into `stack` so the caller can BFS them.
fn collect_refs(obj: &Object, stack: &mut Vec<(u32, u16)>) {
    match obj {
        Object::Reference(r) => stack.push(*r),
        Object::Array(items) => {
            for i in items {
                collect_refs(i, stack);
            }
        }
        Object::Dictionary(d) => {
            for (_, v) in d.iter() {
                collect_refs(v, stack);
            }
        }
        Object::Stream(s) => {
            for (_, v) in s.dict.iter() {
                collect_refs(v, stack);
            }
        }
        _ => {}
    }
}

/// Walk an object and rewrite every `Reference` through `id_map`.
fn remap_refs(obj: &Object, id_map: &BTreeMap<(u32, u16), (u32, u16)>) -> Object {
    match obj {
        Object::Reference(r) => match id_map.get(r) {
            Some(new) => Object::Reference(*new),
            None => Object::Reference(*r),
        },
        Object::Array(items) => {
            Object::Array(items.iter().map(|i| remap_refs(i, id_map)).collect())
        }
        Object::Dictionary(d) => {
            let mut new = lopdf::Dictionary::new();
            for (k, v) in d.iter() {
                new.set(k.clone(), remap_refs(v, id_map));
            }
            Object::Dictionary(new)
        }
        Object::Stream(s) => {
            let mut new_dict = lopdf::Dictionary::new();
            for (k, v) in s.dict.iter() {
                new_dict.set(k.clone(), remap_refs(v, id_map));
            }
            Object::Stream(lopdf::Stream::new(new_dict, s.content.clone()))
        }
        o => o.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PdfDocument;

    fn build_pdf(page_count: usize) -> Vec<u8> {
        let mut doc = lopdf::Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        for _ in 0..page_count {
            let page_id = doc.new_object_id();
            let content_id = doc.new_object_id();
            doc.objects.insert(
                content_id,
                Object::Stream(lopdf::Stream::new(
                    lopdf::Dictionary::new(),
                    b"BT ET".to_vec(),
                )),
            );
            let mut p = lopdf::Dictionary::new();
            p.set("Type", Object::Name(b"Page".to_vec()));
            p.set("Parent", Object::Reference(pages_id));
            p.set(
                "MediaBox",
                Object::Array(vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Integer(612),
                    Object::Integer(792),
                ]),
            );
            p.set("Contents", Object::Reference(content_id));
            doc.objects.insert(page_id, Object::Dictionary(p));
            kids.push(Object::Reference(page_id));
        }
        let mut p = lopdf::Dictionary::new();
        p.set("Type", Object::Name(b"Pages".to_vec()));
        p.set("Count", Object::Integer(page_count as i64));
        p.set("Kids", Object::Array(kids));
        doc.objects.insert(pages_id, Object::Dictionary(p));

        let catalog_id = doc.new_object_id();
        let mut c = lopdf::Dictionary::new();
        c.set("Type", Object::Name(b"Catalog".to_vec()));
        c.set("Pages", Object::Reference(pages_id));
        doc.objects.insert(catalog_id, Object::Dictionary(c));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        let tmp = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
        doc.save(tmp.path()).unwrap();
        std::fs::read(tmp.path()).unwrap()
    }

    #[test]
    fn delete_page_removes_one_page() {
        let bytes = build_pdf(3);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        assert_eq!(doc.page_count(), 3);
        delete_page(&mut doc, 1).unwrap();
        assert_eq!(doc.page_count(), 2);
        let mut buf = Vec::new();
        doc.save(&mut buf).unwrap();
        let round = PdfDocument::load(&buf).unwrap();
        assert_eq!(round.page_count(), 2);
    }

    #[test]
    fn delete_page_out_of_range_errors() {
        let bytes = build_pdf(2);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        assert!(delete_page(&mut doc, 99).is_err());
    }

    #[test]
    fn rotate_page_sets_rotate_value() {
        let bytes = build_pdf(2);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        rotate_page(&mut doc, 0, Rotation::Clockwise90).unwrap();
        let mut buf = Vec::new();
        doc.save(&mut buf).unwrap();
        let round = PdfDocument::load(&buf).unwrap();
        let inner = round.inner.as_ref().unwrap();
        let pages_root = inner.trailer.get(b"Root").unwrap();
        let catalog = inner
            .get_object(if let Object::Reference(r) = pages_root {
                *r
            } else {
                unreachable!()
            })
            .unwrap();
        let cat_dict = if let Object::Dictionary(d) = catalog {
            d
        } else {
            unreachable!()
        };
        let pages_id = if let Object::Reference(r) = cat_dict.get(b"Pages").unwrap() {
            *r
        } else {
            unreachable!()
        };
        let pages = inner.get_object(pages_id).unwrap();
        let pages_dict = if let Object::Dictionary(d) = pages {
            d
        } else {
            unreachable!()
        };
        let kids = pages_dict.get(b"Kids").unwrap();
        let kid_id = if let Object::Array(a) = kids {
            if let Object::Reference(r) = &a[0] {
                *r
            } else {
                unreachable!()
            }
        } else {
            unreachable!()
        };
        let page = inner.get_object(kid_id).unwrap();
        let page_dict = if let Object::Dictionary(d) = page {
            d
        } else {
            unreachable!()
        };
        let rotate = page_dict.get(b"Rotate").unwrap();
        assert!(matches!(rotate, Object::Integer(90)));
    }

    #[test]
    fn reorder_pages_swaps_two_pages() {
        let bytes = build_pdf(3);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        // Swap page 0 and page 2.
        reorder_pages(&mut doc, &[2, 1, 0]).unwrap();
        let mut buf = Vec::new();
        doc.save(&mut buf).unwrap();
        let round = PdfDocument::load(&buf).unwrap();
        assert_eq!(round.page_count(), 3);
    }

    #[test]
    fn reorder_pages_rejects_bad_length() {
        let bytes = build_pdf(2);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        assert!(reorder_pages(&mut doc, &[0]).is_err());
    }

    #[test]
    fn extract_page_yields_single_page_pdf() {
        let bytes = build_pdf(3);
        let doc = PdfDocument::load(&bytes).unwrap();
        let extracted = extract_page(&doc, 1).unwrap();
        assert_eq!(extracted.page_count(), 1);
        let mut buf = Vec::new();
        extracted.save(&mut buf).unwrap();
        let again = PdfDocument::load(&buf).unwrap();
        assert_eq!(again.page_count(), 1);
    }

    #[test]
    fn insert_blank_page_appends() {
        let bytes = build_pdf(2);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let new_idx = insert_blank_page(&mut doc, PageSize::A4).unwrap();
        assert_eq!(doc.page_count(), 3);
        assert_eq!(new_idx, 2);
    }

    #[test]
    fn merge_concatenates_two_documents() {
        let a = build_pdf(2);
        let b = build_pdf(3);
        let mut da = PdfDocument::load(&a).unwrap();
        let db = PdfDocument::load(&b).unwrap();
        let total = merge(&mut da, &db).unwrap();
        assert_eq!(total, 5);
        assert_eq!(da.page_count(), 5);
    }
}
