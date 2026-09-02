use std::path::Path;

use lopdf::{Dictionary, Object, ObjectId};
use tpt_pdf_core::PdfDocument;

use crate::PdfResult;

fn lopdf_version_str(doc: &PdfDocument) -> String {
    let v = match doc.version {
        tpt_pdf_core::document::PdfVersion::V1_3 => "1.3",
        tpt_pdf_core::document::PdfVersion::V1_4 => "1.4",
        tpt_pdf_core::document::PdfVersion::V1_5 => "1.5",
        tpt_pdf_core::document::PdfVersion::V1_6 => "1.6",
        tpt_pdf_core::document::PdfVersion::V1_7 => "1.7",
    };
    v.to_string()
}

fn inner_mut(doc: &mut PdfDocument) -> PdfResult<&mut lopdf::Document> {
    doc.inner
        .as_mut()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner lopdf document".into()))
}

fn pages_root_id(doc: &lopdf::Document) -> PdfResult<ObjectId> {
    let catalog = doc
        .catalog()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("catalog: {e}")))?;
    let pages_ref = catalog
        .get(b"Pages")
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Pages key: {e}")))?;
    pages_ref
        .as_reference()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Pages not a ref: {e}")))
}

fn set_kids_from_ids(doc: &mut lopdf::Document, pages_id: ObjectId, kids: &[ObjectId]) -> PdfResult<()> {
    let pages_dict = doc
        .get_dictionary_mut(pages_id)
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("pages dict: {e}")))?;
    let new_kids: Vec<Object> = kids.iter().map(|id| Object::Reference(*id)).collect();
    pages_dict.set(b"Kids", Object::Array(new_kids));
    pages_dict.set(b"Count", Object::Integer(kids.len() as i64));
    Ok(())
}

fn collect_page_ids(doc: &lopdf::Document) -> PdfResult<Vec<ObjectId>> {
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
    Ok(arr
        .iter()
        .filter_map(|o| o.as_reference().ok())
        .collect())
}

pub fn rotate_page(doc: &mut PdfDocument, page_index: usize, degrees: i32) -> PdfResult<()> {
    let deg = ((degrees % 360) + 360) % 360;
    let inner = inner_mut(doc)?;
    let page_ids = collect_page_ids(inner)?;
    let id = *page_ids
        .get(page_index)
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("page index out of range".into()))?;
    let page_dict = inner
        .get_dictionary_mut(id)
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("page dict: {e}")))?;
    page_dict.set(b"Rotate", Object::Integer(deg as i64));
    Ok(())
}

pub fn delete_pages(doc: &mut PdfDocument, indices: &[usize]) -> PdfResult<()> {
    let mut sorted: Vec<usize> = indices.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let inner = inner_mut(doc)?;
    let mut page_ids = collect_page_ids(inner)?;
    let pages_id = pages_root_id(inner)?;

    for &idx in sorted.iter().rev() {
        if idx >= page_ids.len() {
            return Err(tpt_pdf_core::PdfError::Parse("page index out of range".into()));
        }
        let removed = page_ids.remove(idx);
        // Note: we don't garbage-collect the removed object; the document remains valid
        // because nothing references it. A more aggressive cleanup could call
        // `inner.objects.remove(&removed)`.
        let _ = removed;
    }
    set_kids_from_ids(inner, pages_id, &page_ids)?;
    Ok(())
}

pub fn reorder(doc: &mut PdfDocument, new_order: &[usize]) -> PdfResult<()> {
    let inner = inner_mut(doc)?;
    let page_ids = collect_page_ids(inner)?;
    let pages_id = pages_root_id(inner)?;
    if new_order.len() != page_ids.len() {
        return Err(tpt_pdf_core::PdfError::Parse(
            "reorder length mismatch".into(),
        ));
    }
    let mut seen = vec![false; page_ids.len()];
    let mut re = Vec::with_capacity(new_order.len());
    for &i in new_order {
        if i >= page_ids.len() || seen[i] {
            return Err(tpt_pdf_core::PdfError::Parse("invalid reorder".into()));
        }
        seen[i] = true;
        re.push(page_ids[i]);
    }
    set_kids_from_ids(inner, pages_id, &re)?;
    Ok(())
}

pub fn extract_pages(
    src: &PdfDocument,
    indices: &[usize],
    out_path: impl AsRef<Path>,
) -> PdfResult<PdfDocument> {
    let mut new_doc = lopdf::Document::new();
    new_doc.version = lopdf_version_str(src);

    let src_inner = src
        .inner
        .as_ref()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))?;
    let src_page_ids = collect_page_ids(src_inner)?;
    let mut selected: Vec<ObjectId> = Vec::with_capacity(indices.len());
    {
        let mut seen = vec![false; src_page_ids.len()];
        for &i in indices {
            if i >= src_page_ids.len() || seen[i] {
                return Err(tpt_pdf_core::PdfError::Parse("invalid index".into()));
            }
            seen[i] = true;
            selected.push(src_page_ids[i]);
        }
    }

    let mut id_map: std::collections::HashMap<ObjectId, ObjectId> = Default::default();
    for &old_id in &selected {
        let new_id = (new_doc.max_id, 0);
        new_doc.max_id += 1;
        id_map.insert(old_id, new_id);
    }

    for &old_id in &selected {
        let new_id = id_map[&old_id];
        let obj = src_inner
            .get_object(old_id)
            .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("get page: {e}")))?;
        let mut cloned = obj.clone();
        remap_references(&mut cloned, &id_map);
        new_doc.objects.insert(new_id, cloned);
    }

    let pages_id = (new_doc.max_id, 0);
    new_doc.max_id += 1;
    let mut pages_dict = Dictionary::new();
    pages_dict.set(b"Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(b"Kids", Object::Array(selected.iter().map(|id| Object::Reference(id_map[id])).collect()));
    pages_dict.set(b"Count", Object::Integer(selected.len() as i64));
    new_doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

    let catalog_id = (new_doc.max_id, 0);
    new_doc.max_id += 1;
    let mut catalog_dict = Dictionary::new();
    catalog_dict.set(b"Type", Object::Name(b"Catalog".to_vec()));
    catalog_dict.set(b"Pages", Object::Reference(pages_id));
    new_doc.objects.insert(catalog_id, Object::Dictionary(catalog_dict));

    new_doc.trailer.set(b"Root", Object::Reference(catalog_id));
    new_doc.trailer.set(b"Size", Object::Integer(new_doc.max_id as i64));

    let mut out_buf = Vec::new();
    new_doc
        .save_to(&mut out_buf)
        .map_err(tpt_pdf_core::PdfError::Io)?;
    if let Some(parent) = out_path.as_ref().parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(out_path, &out_buf)?;
    PdfDocument::load(&out_buf)
}

pub fn merge(docs: &[&PdfDocument], out_path: impl AsRef<Path>) -> PdfResult<PdfDocument> {
    let mut new_doc = lopdf::Document::new();
    new_doc.version = "1.7".to_string();
    let mut id_map: std::collections::HashMap<(usize, ObjectId), ObjectId> = Default::default();
    let mut all_page_ids: Vec<ObjectId> = Vec::new();

    for (doc_idx, d) in docs.iter().enumerate() {
        let inner = d
            .inner
            .as_ref()
            .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))?;
        let page_ids = collect_page_ids(inner)?;
        for &old_id in &page_ids {
            let new_id = (new_doc.max_id, 0);
            new_doc.max_id += 1;
            id_map.insert((doc_idx, old_id), new_id);
            all_page_ids.push(new_id);
        }
        for &old_id in &page_ids {
            let new_id = id_map[&(doc_idx, old_id)];
            let obj = inner
                .get_object(old_id)
                .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("get page: {e}")))?;
            let mut cloned = obj.clone();
            remap_references_from_doc(&mut cloned, inner, doc_idx, &id_map)?;
            new_doc.objects.insert(new_id, cloned);
        }
    }

    let pages_id = (new_doc.max_id, 0);
    new_doc.max_id += 1;
    let mut pages_dict = Dictionary::new();
    pages_dict.set(b"Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(b"Kids", Object::Array(all_page_ids.iter().copied().map(Object::Reference).collect()));
    pages_dict.set(b"Count", Object::Integer(all_page_ids.len() as i64));
    new_doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

    let catalog_id = (new_doc.max_id, 0);
    new_doc.max_id += 1;
    let mut catalog_dict = Dictionary::new();
    catalog_dict.set(b"Type", Object::Name(b"Catalog".to_vec()));
    catalog_dict.set(b"Pages", Object::Reference(pages_id));
    new_doc.objects.insert(catalog_id, Object::Dictionary(catalog_dict));

    new_doc.trailer.set(b"Root", Object::Reference(catalog_id));
    new_doc.trailer.set(b"Size", Object::Integer(new_doc.max_id as i64));

    let mut buf = Vec::new();
    new_doc.save_to(&mut buf).map_err(tpt_pdf_core::PdfError::Io)?;
    std::fs::write(out_path, &buf)?;
    PdfDocument::load(&buf)
}

pub fn split(src: &PdfDocument, out_dir: impl AsRef<Path>) -> PdfResult<Vec<PdfDocument>> {
    let page_count = src.page_count();
    let mut out = Vec::with_capacity(page_count);
    let dir = out_dir.as_ref();
    std::fs::create_dir_all(dir)?;
    for i in 0..page_count {
        let path = dir.join(format!("page_{:04}.pdf", i + 1));
        let doc = extract_pages(src, &[i], &path)?;
        out.push(doc);
    }
    Ok(out)
}

pub fn insert_blank_page(
    doc: &mut PdfDocument,
    after_index: usize,
    width: f64,
    height: f64,
) -> PdfResult<()> {
    let inner = inner_mut(doc)?;
    let mut page_ids = collect_page_ids(inner)?;
    let pages_id = pages_root_id(inner)?;
    let catalog = inner
        .catalog()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("catalog: {e}")))?;
    let _ = catalog;

    let new_page_id = (inner.max_id, 0);
    inner.max_id += 1;
    let mut page_dict = Dictionary::new();
    page_dict.set(b"Type", Object::Name(b"Page".to_vec()));
    page_dict.set(
        b"MediaBox",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(width),
            Object::Real(height),
        ]),
    );
    let resources_dict = Dictionary::new();
    page_dict.set(b"Resources", Object::Dictionary(resources_dict));
    inner.objects.insert(new_page_id, Object::Dictionary(page_dict));

    let insert_at = (after_index + 1).min(page_ids.len());
    page_ids.insert(insert_at, new_page_id);
    set_kids_from_ids(inner, pages_id, &page_ids)?;
    Ok(())
}

fn remap_references(obj: &mut Object, id_map: &std::collections::HashMap<ObjectId, ObjectId>) {
    match obj {
        Object::Reference(id) => {
            if let Some(new_id) = id_map.get(id) {
                *id = *new_id;
            }
        }
        Object::Array(items) => {
            for item in items.iter_mut() {
                remap_references(item, id_map);
            }
        }
        Object::Dictionary(dict) => {
            for (_, v) in dict.iter_mut() {
                remap_references(v, id_map);
            }
        }
        Object::Stream(s) => {
            for (_, v) in s.dict.iter_mut() {
                remap_references(v, id_map);
            }
        }
        _ => {}
    }
}

fn remap_references_from_doc(
    obj: &mut Object,
    source: &lopdf::Document,
    doc_idx: usize,
    id_map: &std::collections::HashMap<(usize, ObjectId), ObjectId>,
) -> PdfResult<()> {
    let local = |id: &ObjectId| -> Option<ObjectId> {
        id_map.get(&(doc_idx, *id)).copied()
    };
    match obj {
        Object::Reference(id) => {
            if let Some(nid) = local(id) {
                *id = nid;
            } else {
                // External object reference — we drop it.
                return Err(tpt_pdf_core::PdfError::Parse(format!(
                    "cannot resolve cross-document reference {:?}",
                    id
                )));
            }
        }
        Object::Array(items) => {
            for item in items.iter_mut() {
                if let Object::Reference(r) = item {
                    if local(r).is_none() {
                        // Allow references that happen to be defined in the source
                        // (e.g. shared resources) by recursively importing them.
                        if let Some(src_obj) = source.objects.get(r).cloned() {
                            let mut new_obj = src_obj;
                            remap_references_recursive(&mut new_obj, source, doc_idx, id_map)?;
                            *item = new_obj;
                            continue;
                        }
                    }
                }
                remap_references_from_doc(item, source, doc_idx, id_map)?;
            }
        }
        Object::Dictionary(dict) => {
            for (_, v) in dict.iter_mut() {
                remap_references_from_doc(v, source, doc_idx, id_map)?;
            }
        }
        Object::Stream(s) => {
            for (_, v) in s.dict.iter_mut() {
                remap_references_from_doc(v, source, doc_idx, id_map)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn remap_references_recursive(
    obj: &mut Object,
    source: &lopdf::Document,
    doc_idx: usize,
    id_map: &std::collections::HashMap<(usize, ObjectId), ObjectId>,
) -> PdfResult<()> {
    remap_references_from_doc(obj, source, doc_idx, id_map)
}
