//! Phase 10.2 — Bookmarks (PDF `/Outlines` tree).
//!
//! Reads the bookmark tree stored in the catalog's `/Outlines` entry.
//! Each outline item is a flat tuple `(title, page_number_1_indexed,
//! depth)`. Children are flattened in DFS order so callers can render a
//! typical sidebar without building a recursive data structure.

use tpt_pdf_core::PdfDocument;

/// One entry in the flattened outline tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineEntry {
    pub title: String,
    pub page_1_indexed: usize,
    pub depth: usize,
}

/// Read the document's `/Outlines` tree as a flat DFS list.
pub fn outlines(doc: &PdfDocument) -> Vec<OutlineEntry> {
    let Some(inner) = doc.inner.as_ref() else {
        return Vec::new();
    };
    let catalog = match catalog_dict(inner) {
        Some(c) => c,
        None => return Vec::new(),
    };
    let Ok(outlines_ref) = catalog.get(b"Outlines") else {
        return Vec::new();
    };
    let resolved = resolve_dict(inner, outlines_ref.clone());
    let Some(outlines_dict) = resolved else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let Ok(first_ref) = outlines_dict.get(b"First") else {
        return out;
    };
    if let Some(first_dict) = resolve_dict(inner, first_ref.clone()) {
        walk_node(inner, &first_dict, 0, &mut out);
    }
    out
}

fn catalog_dict(inner: &lopdf::Document) -> Option<lopdf::Dictionary> {
    let trailer = inner.trailer.clone();
    let trailer_dict: lopdf::Dictionary = trailer.into();
    let root_ref = match trailer_dict.get(b"Root") {
        Ok(r) => r.clone(),
        Err(_) => return None,
    };
    resolve_dict(inner, root_ref)
}

fn resolve_dict(inner: &lopdf::Document, obj: lopdf::Object) -> Option<lopdf::Dictionary> {
    match obj {
        lopdf::Object::Dictionary(d) => Some(d),
        lopdf::Object::Reference(id) => match inner.get_object(id).ok()? {
            lopdf::Object::Dictionary(d) => Some(d.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn walk_node(
    inner: &lopdf::Document,
    node: &lopdf::Dictionary,
    depth: usize,
    out: &mut Vec<OutlineEntry>,
) {
    let mut current: Option<lopdf::Dictionary> = Some(node.clone());
    while let Some(n) = current.take() {
        let title = n
            .get(b"Title")
            .ok()
            .and_then(|o| match o {
                lopdf::Object::String(bytes, _) => {
                    Some(String::from_utf8_lossy(&bytes).into_owned())
                }
                lopdf::Object::Name(bytes) => {
                    Some(String::from_utf8_lossy(bytes).into_owned())
                }
                _ => None,
            })
            .unwrap_or_default();
        let page = page_target(inner, n.get(b"Dest").ok().cloned())
            .or_else(|| page_target(inner, n.get(b"A").ok().cloned()))
            .unwrap_or(0);
        out.push(OutlineEntry {
            title,
            page_1_indexed: page,
            depth,
        });

        // Recurse into children.
        if let Ok(child_ref) = n.get(b"First") {
            if let Some(child_dict) = resolve_dict(inner, child_ref.clone()) {
                if child_dict != n {
                    walk_node(inner, &child_dict, depth + 1, out);
                }
            }
        }

        // Advance to the next sibling.
        current = n
            .get(b"Next")
            .ok()
            .and_then(|o| resolve_dict(inner, o.clone()));
    }
}

fn page_target(inner: &lopdf::Document, target: Option<lopdf::Object>) -> Option<usize> {
    let obj = target?;
    let arr: Vec<lopdf::Object> = match obj {
        lopdf::Object::Array(a) => a,
        lopdf::Object::Reference(id) => match inner.get_object(id).ok()? {
            lopdf::Object::Array(a) => a.clone(),
            _ => return None,
        },
        _ => return None,
    };
    let first = arr.first()?;
    let page_id: (u32, u16) = match first {
        lopdf::Object::Reference(id) => *id,
        _ => return None,
    };
    // Try the explicit page-number hint first.
    if let Some(pn) = inner
        .get_object(page_id)
        .ok()
        .and_then(|o| o.as_dict().ok().cloned())
        .and_then(|d| d.get(b"PageNumber").ok().cloned())
        .and_then(|o| o.as_i64().ok())
    {
        return Some((pn as usize) + 1);
    }
    // Fall back to scanning the pages tree.
    for (i, id) in inner.page_iter().enumerate() {
        if id == page_id {
            return Some(i + 1);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Dictionary, Document, Object, Stream};
    use tpt_pdf_core::PdfDocument;

    fn build_pdf_with_outlines() -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();

        let content = b"BT /F1 12 Tf 50 700 Td (page) Tj ET".to_vec();
        let content_id = doc.add_object(Stream::new(Dictionary::new(), content));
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
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        pages.set("Count", Object::Integer(1));
        doc.objects.insert(pages_id, Object::Dictionary(pages));

        let mut item = Dictionary::new();
        item.set("Title", Object::string_literal("Chapter 1"));
        item.set("Parent", Object::Reference((99, 0)));
        item.set("Dest", Object::Array(vec![Object::Reference(page_id)]));
        let item_id = doc.add_object(Object::Dictionary(item));

        let mut outlines_root = Dictionary::new();
        outlines_root.set("Type", Object::Name(b"Outlines".to_vec()));
        outlines_root.set("First", Object::Reference(item_id));
        outlines_root.set("Last", Object::Reference(item_id));
        outlines_root.set("Count", Object::Integer(1));
        let outlines_id = doc.add_object(Object::Dictionary(outlines_root));

        if let Some(item_obj) = doc.objects.get_mut(&item_id) {
            if let Ok(d) = item_obj.as_dict_mut() {
                d.set("Parent", Object::Reference(outlines_id));
            }
        }

        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        catalog.set("Outlines", Object::Reference(outlines_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    #[test]
    fn reads_simple_outline() {
        let bytes = build_pdf_with_outlines();
        let doc = PdfDocument::load(&bytes).expect("load");
        let entries = outlines(&doc);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "Chapter 1");
        assert_eq!(entries[0].page_1_indexed, 1);
        assert_eq!(entries[0].depth, 0);
    }

    #[test]
    fn no_outlines_returns_empty() {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![]));
        pages.set("Count", Object::Integer(0));
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let cid = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(cid));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        let doc = PdfDocument::load(&buf).unwrap();
        assert!(outlines(&doc).is_empty());
    }
}