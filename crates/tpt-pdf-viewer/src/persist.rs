//! Persist `EditingOverlay` annotations into a `lopdf::Document` so
//! they survive a save / load round trip.
//!
//! The viewer's `EditingOverlay` is in-memory: it lives in
//! `PdfViewer::overlay()` and is gone as soon as the viewer is
//! dropped. Persistence writes each overlay annotation as a
//! corresponding `/Annot` entry on the page's `/Annots` array and
//! returns the resulting bytes; a follow-up `PdfDocument::load`
//! round-trips the annotations back through the existing
//! read-only annotation extractor.

use lopdf::{Dictionary, Object, ObjectId};
use serde::{Deserialize, Serialize};

use tpt_pdf_core::error::{PdfError, PdfResult};
use tpt_pdf_core::PdfDocument;

use crate::editing::{EditingOverlay, OverlayAnnotation};

/// Summary of the write-back.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationWriteReport {
    /// Total overlay annotations that were considered.
    pub considered: usize,
    /// Annotations successfully written to the document.
    pub written: usize,
    /// Annotations skipped (e.g. unknown page index).
    pub skipped: usize,
}

/// Persist every annotation in `overlay` into `doc` by writing the
/// corresponding `/Annot` entries. The document is mutated in place;
/// call `doc.save_to_vec()` to get the bytes.
pub fn persist_overlay(
    doc: &mut PdfDocument,
    overlay: &EditingOverlay,
) -> PdfResult<AnnotationWriteReport> {
    let mut report = AnnotationWriteReport {
        considered: overlay.annotations().len(),
        ..Default::default()
    };
    let annotations: Vec<OverlayAnnotation> = overlay.annotations().to_vec();
    if annotations.is_empty() {
        return Ok(report);
    }
    for a in &annotations {
        if a.page_1_indexed() == 0 || a.page_1_indexed() > doc.page_count() {
            report.skipped += 1;
            continue;
        }
        if let Err(e) = write_one(doc, a) {
            eprintln!("annotation write failed: {e}");
            report.skipped += 1;
            continue;
        }
        report.written += 1;
    }
    Ok(report)
}

fn write_one(doc: &mut PdfDocument, a: &OverlayAnnotation) -> PdfResult<()> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let page_id = page_object_id(inner, a.page_1_indexed())?;
    // Build the annotation first and add it to the document at a
    // low object id (lopdf's add_object picks a sequential id, which
    // is what the xref stream actually indexes).
    let mut annot = build_annot(a);
    if let OverlayAnnotation::Highlight {
        rect,
        color_rgb,
        opacity,
        ..
    } = a
    {
        // Blend mode lives in the appearance stream's ExtGState, so the
        // highlight needs an /AP /N form XObject to multiply over the page.
        let ap_id = inner.add_object(Object::Stream(highlight_appearance(
            *rect,
            *color_rgb,
            *opacity,
        )));
        let mut ap = Dictionary::new();
        ap.set("N", Object::Reference(ap_id));
        annot.set("AP", Object::Dictionary(ap));
    }
    let annot_id = inner.add_object(Object::Dictionary(annot));
    // Then update the page dict with the new /Annots entry.
    let mut page_dict = match inner.objects.get(&page_id) {
        Some(Object::Dictionary(d)) => d.clone(),
        _ => return Err(PdfError::Parse(format!("page {page_id:?} not a dict"))),
    };
    let mut annots = match page_dict.get(b"Annots") {
        Ok(Object::Array(a)) => a.clone(),
        _ => Vec::<Object>::new(),
    };
    annots.push(Object::Reference(annot_id));
    page_dict.set("Annots", Object::Array(annots));
    inner.objects.insert(page_id, Object::Dictionary(page_dict));
    Ok(())
}

fn build_annot(a: &OverlayAnnotation) -> Dictionary {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"Annot".to_vec()));
    let (subtype, rect) = match a {
        OverlayAnnotation::Highlight { rect, .. } => (b"Highlight".to_vec(), *rect),
        OverlayAnnotation::Underline { rect, .. } => (b"Underline".to_vec(), *rect),
        OverlayAnnotation::StrikeOut { rect, .. } => (b"StrikeOut".to_vec(), *rect),
        OverlayAnnotation::Squiggly { rect, .. } => (b"Squiggly".to_vec(), *rect),
        OverlayAnnotation::FreeText { rect, .. } => (b"FreeText".to_vec(), *rect),
        OverlayAnnotation::Ink { rect, .. } => (b"Ink".to_vec(), *rect),
        OverlayAnnotation::Shape { rect, .. } => (b"Square".to_vec(), *rect),
        OverlayAnnotation::Stamp { rect, .. } => (b"Stamp".to_vec(), *rect),
        OverlayAnnotation::Typewriter { rect, .. } => (b"FreeText".to_vec(), *rect),
        OverlayAnnotation::Signature { rect, .. } => (b"Sig".to_vec(), *rect),
        OverlayAnnotation::Callout { anchor, .. } => (b"FreeText".to_vec(), *anchor),
        OverlayAnnotation::Comment { anchor, .. } => {
            (b"Text".to_vec(), anchor.unwrap_or([0.0, 0.0, 0.0, 0.0]))
        }
    };
    d.set("Subtype", Object::Name(subtype));
    d.set(
        "Rect",
        Object::Array(rect.iter().map(|v| Object::Real(*v as f32)).collect()),
    );
    match a {
        OverlayAnnotation::Highlight {
            color_rgb,
            opacity,
            contents,
            ..
        } => {
            let c = color_to_array(*color_rgb);
            d.set("C", c);
            d.set("CA", Object::Real(*opacity));
            if let Some(s) = contents {
                d.set("Contents", Object::string_literal(s.clone()));
            }
        }
        OverlayAnnotation::Underline {
            color_rgb,
            contents,
            ..
        }
        | OverlayAnnotation::StrikeOut {
            color_rgb,
            contents,
            ..
        }
        | OverlayAnnotation::Squiggly {
            color_rgb,
            contents,
            ..
        } => {
            d.set("C", color_to_array(*color_rgb));
            if let Some(s) = contents {
                d.set("Contents", Object::string_literal(s.clone()));
            }
        }
        OverlayAnnotation::FreeText {
            text,
            color_rgb,
            font_size,
            ..
        } => {
            d.set("Contents", Object::string_literal(text.clone()));
            d.set("C", color_to_array(*color_rgb));
            d.set(
                "DS",
                Object::string_literal(format!("font-size: {font_size}")),
            );
        }
        OverlayAnnotation::Ink {
            color_rgb,
            width_pt,
            ..
        } => {
            d.set("C", color_to_array(*color_rgb));
            d.set("L", Object::Real(*width_pt));
        }
        OverlayAnnotation::Shape {
            stroke_rgb,
            stroke_width_pt,
            ..
        } => {
            d.set("C", color_to_array(*stroke_rgb));
            d.set("L", Object::Real(*stroke_width_pt));
        }
        OverlayAnnotation::Stamp { name, .. } => {
            d.set("Contents", Object::string_literal(name.clone()));
        }
        OverlayAnnotation::Typewriter {
            text,
            color_rgb,
            font_size,
            ..
        } => {
            d.set("Contents", Object::string_literal(text.clone()));
            d.set("C", color_to_array(*color_rgb));
            d.set(
                "DS",
                Object::string_literal(format!("font-size: {font_size}")),
            );
        }
        OverlayAnnotation::Signature { .. } => {}
        OverlayAnnotation::Callout {
            text, color_rgb, ..
        } => {
            d.set("Contents", Object::string_literal(text.clone()));
            d.set("C", color_to_array(*color_rgb));
        }
        OverlayAnnotation::Comment { body, author, .. } => {
            d.set("Contents", Object::string_literal(body.clone()));
            d.set("T", Object::string_literal(author.clone()));
        }
    }
    d
}

/// Appearance stream for a highlight: the rect filled in `color` with
/// `/BM /Multiply` and the given constant alpha (`/CA` stroke, `/ca` fill).
fn highlight_appearance(rect: [f64; 4], color: [f32; 3], opacity: f32) -> lopdf::Stream {
    let (x1, x2) = (rect[0].min(rect[2]), rect[0].max(rect[2]));
    let (y1, y2) = (rect[1].min(rect[3]), rect[1].max(rect[3]));
    let (w, h) = (x2 - x1, y2 - y1);
    let alpha = f64::from(opacity.clamp(0.0, 1.0));

    let mut gs = Dictionary::new();
    gs.set("Type", Object::Name(b"ExtGState".to_vec()));
    gs.set("BM", Object::Name(b"Multiply".to_vec()));
    gs.set("CA", Object::Real(alpha as f32));
    gs.set("ca", Object::Real(alpha as f32));
    let mut ext = Dictionary::new();
    ext.set("GS", Object::Dictionary(gs));
    let mut resources = Dictionary::new();
    resources.set("ExtGState", Object::Dictionary(ext));

    let mut dict = Dictionary::new();
    dict.set("Type", Object::Name(b"XObject".to_vec()));
    dict.set("Subtype", Object::Name(b"Form".to_vec()));
    dict.set(
        "BBox",
        Object::Array(vec![
            Object::Real(x1 as f32),
            Object::Real(y1 as f32),
            Object::Real(x2 as f32),
            Object::Real(y2 as f32),
        ]),
    );
    dict.set("Resources", Object::Dictionary(resources));

    let [r, g, b] = color;
    let content = format!(
        "q /GS gs {r:.4} {g:.4} {b:.4} rg {x1:.4} {y1:.4} {w:.4} {h:.4} re f Q"
    );
    lopdf::Stream::new(dict, content.into_bytes())
}

fn color_to_array(c: [f32; 3]) -> Object {
    Object::Array(c.iter().map(|v| Object::Real(*v)).collect())
}

fn page_object_id(inner: &lopdf::Document, page_1_indexed: usize) -> PdfResult<ObjectId> {
    let root = match inner.trailer.get(b"Root") {
        Ok(Object::Reference(r)) => *r,
        _ => return Err(PdfError::Parse("no catalog".into())),
    };
    let catalog = match inner.objects.get(&root) {
        Some(Object::Dictionary(d)) => d.clone(),
        _ => return Err(PdfError::Parse("catalog not a dict".into())),
    };
    let pages_root = match catalog.get(b"Pages") {
        Ok(Object::Reference(r)) => *r,
        _ => return Err(PdfError::Parse("no /Pages".into())),
    };
    let mut found = Vec::new();
    walk_pages(inner, pages_root, &mut found, 0)?;
    let idx = page_1_indexed
        .checked_sub(1)
        .ok_or_else(|| PdfError::Parse("page index must be 1-indexed".into()))?;
    found
        .get(idx)
        .copied()
        .ok_or_else(|| PdfError::Parse(format!("page {page_1_indexed} not found")))
}

fn walk_pages(
    inner: &lopdf::Document,
    node: ObjectId,
    out: &mut Vec<(u32, u16)>,
    depth: usize,
) -> PdfResult<()> {
    if depth > 64 {
        return Err(PdfError::Parse("Pages tree too deep".into()));
    }
    let dict = match inner.objects.get(&node) {
        Some(Object::Dictionary(d)) => d.clone(),
        _ => return Err(PdfError::Parse(format!("{node:?} not a dict"))),
    };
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
        _ => return Err(PdfError::Parse("no /Kids".into())),
    };
    for k in kids {
        if let Object::Reference(r) = k {
            walk_pages(inner, r, out, depth + 1)?;
        }
    }
    Ok(())
}

/// Convenience: persist the overlay into a fresh copy of `doc`,
/// returning the new bytes. The original `doc` is left untouched.
pub fn persist_overlay_to_bytes(doc: &PdfDocument, overlay: &EditingOverlay) -> PdfResult<Vec<u8>> {
    let mut copy = doc.clone();
    persist_overlay(&mut copy, overlay)?;
    let mut buf = Vec::new();
    copy.save(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editing::{EditingOverlay, OverlayAnnotation};

    fn build_pdf() -> Vec<u8> {
        let mut doc = lopdf::Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"BT /F1 18 Tf 72 720 Td (X) Tj ET".to_vec();
        let content_id = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), content));
        let mut page = lopdf::Dictionary::new();
        page.set("Type", lopdf::Object::Name(b"Page".to_vec()));
        page.set("Parent", lopdf::Object::Reference(pages_id));
        page.set(
            "MediaBox",
            lopdf::Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Contents", lopdf::Object::Reference(content_id));
        let page_id = doc.add_object(lopdf::Object::Dictionary(page));
        let mut pages = lopdf::Dictionary::new();
        pages.set("Type", lopdf::Object::Name(b"Pages".to_vec()));
        pages.set("Count", lopdf::Object::Integer(1));
        pages.set(
            "Kids",
            lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
        );
        doc.objects
            .insert(pages_id, lopdf::Object::Dictionary(pages));
        let mut catalog = lopdf::Dictionary::new();
        catalog.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", lopdf::Object::Reference(pages_id));
        let catalog_id = doc.add_object(lopdf::Object::Dictionary(catalog));
        doc.trailer
            .set("Root", lopdf::Object::Reference(catalog_id));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    #[test]
    fn persist_writes_highlight_annot() {
        let bytes = build_pdf();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut overlay = EditingOverlay::new();
        overlay.push_annotation(OverlayAnnotation::Highlight {
            page_1_indexed: 1,
            rect: [10.0, 10.0, 100.0, 30.0],
            color_rgb: [1.0, 0.8, 0.0],
            opacity: 0.5,
            author: Some("me".into()),
            contents: Some("important".into()),
        });
        let r = persist_overlay(&mut doc, &overlay).unwrap();
        assert_eq!(r.considered, 1);
        assert_eq!(r.written, 1);
        assert_eq!(r.skipped, 0);

        let inner = doc.inner.as_ref().unwrap();
        let has_annot = inner.objects.values().any(|o| {
            if let lopdf::Object::Dictionary(d) = o {
                matches!(d.get(b"Subtype"), Ok(lopdf::Object::Name(n)) if n == b"Highlight")
            } else {
                false
            }
        });
        assert!(has_annot, "Highlight annotation not written");

        // The highlight's appearance stream must multiply over the page.
        let ap_stream = inner.objects.values().find_map(|o| match o {
            lopdf::Object::Dictionary(d)
                if matches!(d.get(b"Subtype"), Ok(lopdf::Object::Name(n)) if n == b"Highlight") =>
            {
                let ap = d.get(b"AP").ok()?.as_dict().ok()?;
                let n_ref = ap.get(b"N").ok()?.as_reference().ok()?;
                match inner.get_object(n_ref).ok()? {
                    lopdf::Object::Stream(s) => Some(s.clone()),
                    _ => None,
                }
            }
            _ => None,
        });
        let ap_stream = ap_stream.expect("highlight has an /AP /N stream");
        let gs = ap_stream
            .dict
            .get(b"Resources")
            .and_then(|r| r.as_dict())
            .and_then(|r| r.get(b"ExtGState"))
            .and_then(|e| e.as_dict())
            .and_then(|e| e.get(b"GS"))
            .and_then(|g| g.as_dict())
            .expect("ExtGState GS");
        assert_eq!(gs.get(b"BM").unwrap().as_name().unwrap(), b"Multiply");
        assert_eq!(gs.get(b"CA").unwrap().as_float().unwrap(), 0.5);
        assert!(String::from_utf8_lossy(&ap_stream.content).contains("/GS gs"));
    }

    #[test]
    fn persist_skips_out_of_range_page() {
        let bytes = build_pdf();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut overlay = EditingOverlay::new();
        overlay.push_annotation(OverlayAnnotation::Highlight {
            page_1_indexed: 99,
            rect: [0.0, 0.0, 1.0, 1.0],
            color_rgb: [0.0; 3],
            opacity: 0.5,
            author: None,
            contents: None,
        });
        let r = persist_overlay(&mut doc, &overlay).unwrap();
        assert_eq!(r.skipped, 1);
        assert_eq!(r.written, 0);
    }

    #[test]
    fn persist_to_bytes_round_trip() {
        let bytes = build_pdf();
        let doc = PdfDocument::load(&bytes).unwrap();
        let mut overlay = EditingOverlay::new();
        overlay.push_annotation(OverlayAnnotation::Underline {
            page_1_indexed: 1,
            rect: [5.0, 5.0, 50.0, 15.0],
            color_rgb: [0.0, 0.0, 1.0],
            author: None,
            contents: Some("underline".into()),
        });
        let saved = persist_overlay_to_bytes(&doc, &overlay).unwrap();
        assert!(!saved.is_empty());
        // Re-load the saved bytes — the Underline annotation should
        // round-trip through PdfDocument::load (the read-only
        // extractor can find it).
        let reloaded = PdfDocument::load(&saved).unwrap();
        let ann = crate::annotations::annotations_on_page(&reloaded, 1);
        assert!(!ann.is_empty(), "no annotations after round-trip");
    }
}
