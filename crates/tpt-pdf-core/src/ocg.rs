//! OCG (Optional Content Groups) — read and toggle layer visibility.
//!
//! PDF supports a `/OC` (Optional Content) entry on a page or on
//! individual drawing operators that references an `/OCG` (Optional
//! Content Group) dictionary by name. The viewer reads the list of
//! layers from the catalog's `/OCProperties /OCGs` array and lets the
//! user toggle them on / off. The result is a synthetic set of
//! visibility flags the embedder can apply by mutating the
//! `/OCG /OC /visible` flag (and the per-page `/OC` mask).
//!
//! Toggling at this level is non-destructive: the layer's content is
//! still in the file. To commit, save the resulting `LayerState` back
//! to the document.

use serde::{Deserialize, Serialize};

use lopdf::{Dictionary, Object, ObjectId};

use crate::error::{PdfError, PdfResult};
use crate::PdfDocument;

/// One OCG layer entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    /// Stable id assigned to this layer in document order (0-based).
    pub id: u32,
    /// Best-effort human name, pulled from `/OCG /Name` or
    /// `/OCG /OC /Name`. Empty if neither is present.
    pub name: String,
    /// Whether the layer is currently visible. Initial value comes
    /// from `/OCG /Usage /View /Print /Export` plus the
    /// `/OCProperties /OFF` array.
    pub visible: bool,
}

/// Complete layer set extracted from a document.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerState {
    pub layers: Vec<Layer>,
}

impl LayerState {
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    pub fn len(&self) -> usize {
        self.layers.len()
    }

    pub fn set_visible(&mut self, id: u32, visible: bool) -> bool {
        if let Some(l) = self.layers.iter_mut().find(|l| l.id == id) {
            l.visible = visible;
            true
        } else {
            false
        }
    }

    pub fn visible(&self, id: u32) -> Option<bool> {
        self.layers.iter().find(|l| l.id == id).map(|l| l.visible)
    }
}

/// Extract the layer set from the catalog. Returns an empty
/// `LayerState` for documents without `/OCProperties` (i.e. most
/// PDFs).
pub fn extract(doc: &PdfDocument) -> PdfResult<LayerState> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let root = match inner.trailer.get(b"Root") {
        Ok(Object::Reference(r)) => *r,
        _ => return Ok(LayerState::default()),
    };
    let catalog = dict_from_id(inner, root)?;
    let oc_props = match catalog.get(b"OCProperties") {
        Ok(Object::Reference(r)) => *r,
        Ok(Object::Dictionary(_)) => {
            // Inline dict — unusual, but possible. Return empty for
            // now; the inline case is rare enough we don't bother
            // parsing it.
            return Ok(LayerState::default());
        }
        _ => return Ok(LayerState::default()),
    };
    let props = dict_from_id(inner, oc_props)?;
    let ocgs = match props.get(b"OCGs") {
        Ok(Object::Array(a)) => a.clone(),
        _ => return Ok(LayerState::default()),
    };
    let off: Vec<ObjectId> = match props.get(b"OFF") {
        Ok(Object::Array(a)) => a
            .iter()
            .filter_map(|o| {
                if let Object::Reference(r) = o {
                    Some(*r)
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut state = LayerState::default();
    for (i, ocg) in ocgs.iter().enumerate() {
        let id = match ocg {
            Object::Reference(r) => *r,
            _ => continue,
        };
        let name = match inner.objects.get(&id) {
            Some(Object::Dictionary(d)) => layer_name(d),
            _ => String::new(),
        };
        let visible = !off.contains(&id);
        state.layers.push(Layer {
            id: i as u32,
            name,
            visible,
        });
    }
    Ok(state)
}

/// Mutate the document so that the layer visibility recorded in
/// `state` is reflected in `/OCProperties /OFF`. Layers flagged
/// `visible: false` are added to the `/OFF` array; layers flagged
/// `visible: true` are removed. The structural `/OCG` entries are not
/// touched.
pub fn apply(doc: &mut PdfDocument, state: &LayerState) -> PdfResult<usize> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let root = match inner.trailer.get(b"Root") {
        Ok(Object::Reference(r)) => *r,
        _ => return Ok(0),
    };
    let mut catalog = dict_from_id(inner, root)?;
    let oc_props_ref = match catalog.get(b"OCProperties") {
        Ok(Object::Reference(r)) => *r,
        _ => return Ok(0),
    };
    let mut props = dict_from_id(inner, oc_props_ref)?;
    let ocgs = match props.get(b"OCGs") {
        Ok(Object::Array(a)) => a.clone(),
        _ => return Ok(0),
    };
    let mut off: Vec<Object> = Vec::new();
    let mut changed = 0;
    for (i, ocg) in ocgs.iter().enumerate() {
        let id = match ocg {
            Object::Reference(r) => *r,
            _ => continue,
        };
        let layer_id = i as u32;
        let visible = state.visible(layer_id).unwrap_or(true);
        if !visible {
            off.push(Object::Reference(id));
            changed += 1;
        }
    }
    props.set("OFF", Object::Array(off));
    catalog.set("OCProperties", Object::Reference(oc_props_ref));
    inner
        .objects
        .insert(oc_props_ref, Object::Dictionary(props));
    inner.objects.insert(root, Object::Dictionary(catalog));
    Ok(changed)
}

fn layer_name(d: &Dictionary) -> String {
    if let Ok(Object::String(bytes, _)) = d.get(b"Name") {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    if let Ok(Object::Dictionary(oc)) = d.get(b"OC") {
        if let Ok(Object::String(bytes, _)) = oc.get(b"Name") {
            return String::from_utf8_lossy(bytes).into_owned();
        }
    }
    String::new()
}

fn dict_from_id(inner: &lopdf::Document, id: ObjectId) -> PdfResult<Dictionary> {
    match inner.objects.get(&id) {
        Some(Object::Dictionary(d)) => Ok(d.clone()),
        _ => Err(PdfError::Parse(format!("object {id:?} not a dict"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Document, Stream as LoStream};

    fn build_pdf_with_ocg() -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"BT /F1 18 Tf 72 720 Td (L1) Tj ET".to_vec();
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

        // Two OCG layers.
        let mut ocg1 = Dictionary::new();
        ocg1.set("Type", Object::Name(b"OCG".to_vec()));
        ocg1.set("Name", Object::string_literal("Background"));
        let ocg1_id = doc.add_object(Object::Dictionary(ocg1));

        let mut ocg2 = Dictionary::new();
        ocg2.set("Type", Object::Name(b"OCG".to_vec()));
        ocg2.set("Name", Object::string_literal("Foreground"));
        let ocg2_id = doc.add_object(Object::Dictionary(ocg2));

        let mut oc_props = Dictionary::new();
        oc_props.set(
            "OCGs",
            Object::Array(vec![Object::Reference(ocg1_id), Object::Reference(ocg2_id)]),
        );
        let oc_props_id = doc.add_object(Object::Dictionary(oc_props));

        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Count", Object::Integer(1));
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        catalog.set("OCProperties", Object::Reference(oc_props_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    #[test]
    fn extract_reads_named_layers() {
        let bytes = build_pdf_with_ocg();
        let doc = PdfDocument::load(&bytes).unwrap();
        let state = extract(&doc).unwrap();
        assert_eq!(state.len(), 2);
        assert_eq!(state.layers[0].name, "Background");
        assert_eq!(state.layers[1].name, "Foreground");
        assert!(state.layers[0].visible);
    }

    #[test]
    fn apply_toggles_visibility() {
        let bytes = build_pdf_with_ocg();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut state = extract(&doc).unwrap();
        state.set_visible(0, false);
        let n = apply(&mut doc, &state).unwrap();
        assert_eq!(n, 1);
        // OFF array should now contain ocg1.
        let inner = doc.inner.as_ref().unwrap();
        let root = inner.trailer.get(b"Root").unwrap().clone();
        let Object::Reference(root_id) = root else {
            panic!()
        };
        let cat = inner.objects.get(&root_id).unwrap().clone();
        let Object::Dictionary(cat) = cat else {
            panic!()
        };
        let Object::Reference(ocp_id) = cat.get(b"OCProperties").unwrap().clone() else {
            panic!()
        };
        let Object::Dictionary(props) = inner.objects.get(&ocp_id).unwrap().clone() else {
            panic!()
        };
        let Object::Array(off) = props.get(b"OFF").unwrap().clone() else {
            panic!()
        };
        assert_eq!(off.len(), 1);
    }

    #[test]
    fn extract_handles_doc_without_ocg() {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"BT /F1 18 Tf 72 720 Td (X) Tj ET".to_vec();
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
        let pdfdoc = PdfDocument::load(&buf).unwrap();
        let state = extract(&pdfdoc).unwrap();
        assert!(state.is_empty());
    }
}
