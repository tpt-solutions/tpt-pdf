use lopdf::{Dictionary, Object, ObjectId};
use tpt_pdf_core::PdfDocument;

use crate::PdfResult;

#[derive(Debug, Clone)]
pub struct OcgInfo {
    pub name: String,
    pub locked: bool,
    pub intent: Option<String>,
}

fn inner(doc: &PdfDocument) -> PdfResult<&lopdf::Document> {
    doc.inner
        .as_ref()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))
}

fn inner_mut(doc: &mut PdfDocument) -> PdfResult<&mut lopdf::Document> {
    doc.inner
        .as_mut()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))
}

pub fn list(doc: &PdfDocument) -> PdfResult<Vec<OcgInfo>> {
    let inner = inner(doc)?;
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => return Ok(Vec::new()),
    };
    let ocgs_ref = match catalog.get(b"OCGs") {
        Ok(o) => o,
        Err(_) => return Ok(Vec::new()),
    };
    let ocgs = match ocgs_ref.as_array() {
        Ok(a) => a,
        Err(_) => return Ok(Vec::new()),
    };
    let mut out = Vec::with_capacity(ocgs.len());
    for item in ocgs {
        let id = match item.as_reference() {
            Ok(i) => i,
            Err(_) => continue,
        };
        if let Some(Object::Dictionary(d)) = inner.objects.get(&id) {
            let name = d
                .get(b"Name")
                .ok()
                .and_then(|o| match o {
                    Object::String(b, _) => Some(String::from_utf8_lossy(b).into_owned()),
                    Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
                    _ => None,
                })
                .unwrap_or_else(|| format!("OCG {}", id.0));
            let intent = d
                .get(b"Intent")
                .ok()
                .and_then(|o| match o {
                    Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
                    _ => None,
                });
            out.push(OcgInfo {
                name,
                locked: false,
                intent,
            });
        }
    }
    Ok(out)
}

/// Returns the list of OCG ids declared in the catalog.
fn ocg_ids(inner: &lopdf::Document) -> Vec<ObjectId> {
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let ocgs = match catalog.get(b"OCGs") {
        Ok(o) => o,
        Err(_) => return Vec::new(),
    };
    match ocgs.as_array() {
        Ok(a) => a.iter().filter_map(|o| o.as_reference().ok()).collect(),
        Err(_) => Vec::new(),
    }
}

/// Hide the given OCG ids by setting their `/ON` to false. Because the
/// existing visibility dictionaries are document-specific and not always
/// present, we install a default `/OFF [<ids...>]` on the document's
/// `/OCProperties` `/D` dictionary that supersedes any per-content
/// visibility directives.
pub fn set_visibility(doc: &mut PdfDocument, visible: &[ObjectId]) -> PdfResult<()> {
    let inner = inner_mut(doc)?;
    let catalog = inner
        .catalog_mut()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("catalog: {e}")))?;

    if !catalog.has(b"OCProperties") {
        let mut ocp = Dictionary::new();
        ocp.set(b"OCGs", Object::Array(Vec::new()));
        catalog.set(b"OCProperties", Object::Dictionary(ocp));
    }
    let ocp = catalog
        .get_mut(b"OCProperties")
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("OCProperties missing".into()))?;
    let ocp_dict = match ocp {
        Object::Dictionary(d) => d,
        _ => return Err(tpt_pdf_core::PdfError::Parse("OCProperties not dict".into())),
    };

    let ocgs = ocg_ids(inner);
    if !ocgs.is_empty() && !ocp_dict.has(b"OCGs") {
        ocp_dict.set(
            b"OCGs",
            Object::Array(ocgs.iter().map(|id| Object::Reference(*id)).collect()),
        );
    }
    let mut default_dict = Dictionary::new();
    default_dict.set(b"BaseState", Object::Name(b"OFF".to_vec()));
    default_dict.set(
        b"ON",
        Object::Array(visible.iter().map(|id| Object::Reference(*id)).collect()),
    );
    ocp_dict.set(b"D", Object::Dictionary(default_dict));
    Ok(())
}
