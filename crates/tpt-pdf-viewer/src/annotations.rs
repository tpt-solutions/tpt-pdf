//! Phase 10.3 — read-only annotation extraction.
//!
//! Reads every `/Annot` entry on every page and converts the common
//! types to a typed Rust enum. The model covers what every PDF viewer
//! needs to render sidebar markers, content overlay annotations, and
//! the form fields most PDFs ship with.
//!
//! Persistence (writing new annotations back into the document) is a
//! later phase.

use tpt_pdf_core::PdfDocument;

/// One annotation extracted from the document.
#[derive(Debug, Clone, PartialEq)]
pub enum Annotation {
    /// Highlight, underline, strikeout, or squiggly.
    TextMarkup {
        page_1_indexed: usize,
        rect: [f64; 4],
        kind: TextMarkupKind,
        color_rgb: Option<[f32; 3]>,
        contents: Option<String>,
        author: Option<String>,
    },
    /// Free-text sticky note.
    Text {
        page_1_indexed: usize,
        rect: [f64; 4],
        contents: String,
    },
    /// Clickable link.
    Link {
        page_1_indexed: usize,
        rect: [f64; 4],
        target: String,
    },
    /// A form field of any subtype (text, checkbox, radio, choice, signature).
    Widget {
        page_1_indexed: usize,
        rect: [f64; 4],
        field_name: String,
        field_kind: FormFieldKind,
        value: Option<String>,
    },
    /// A free-form ink / pen stroke.
    Ink {
        page_1_indexed: usize,
        rect: [f64; 4],
    },
    /// A drawing primitive (line, square, circle, polygon, etc.).
    Shape {
        page_1_indexed: usize,
        rect: [f64; 4],
        kind: ShapeKind,
    },
    /// A stamp (Approved / Draft / Confidential / custom image).
    Stamp {
        page_1_indexed: usize,
        rect: [f64; 4],
        name: String,
    },
    /// Popup that holds the long-form contents of a parent annotation.
    Popup {
        page_1_indexed: usize,
        rect: [f64; 4],
        parent_id: Option<String>,
    },
    /// Anything we couldn't classify — the subtype is preserved.
    Other {
        page_1_indexed: usize,
        rect: [f64; 4],
        subtype: String,
    },
}

/// Highlighter / underline / strikeout / squiggly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextMarkupKind {
    Highlight,
    Underline,
    StrikeOut,
    Squiggly,
}

/// Drawing primitive kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Square,
    Circle,
    Line,
    Polygon,
    PolyLine,
    Arrow,
}

/// Form field subtype.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormFieldKind {
    Text,
    Checkbox,
    Radio,
    Choice,
    Signature,
    Button,
    Other,
}

/// All annotations, in document order.
pub fn annotations(doc: &PdfDocument) -> Vec<Annotation> {
    let mut out = Vec::new();
    for i in 0..doc.page_count() {
        out.extend(annotations_on_page(doc, i + 1));
    }
    out
}

/// Annotations on a single page.
pub fn annotations_on_page(doc: &PdfDocument, page_1_indexed: usize) -> Vec<Annotation> {
    let Some(inner) = doc.inner.as_ref() else {
        return Vec::new();
    };
    let page = match doc.get_page(page_1_indexed) {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    let Some(page_dict) = page_dict(inner, &page) else {
        return Vec::new();
    };
    let Ok(annots_obj) = page_dict.get(b"Annots") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for annot_ref in array_iter(inner, annots_obj.clone()) {
        if let Some(a) = parse_annotation(inner, annot_ref, page_1_indexed) {
            out.push(a);
        }
    }
    out
}

fn parse_annotation(
    inner: &lopdf::Document,
    obj: lopdf::Object,
    page_1_indexed: usize,
) -> Option<Annotation> {
    let dict = resolve_dict(inner, obj)?;
    let subtype = match dict.get(b"Subtype").ok()? {
        lopdf::Object::Name(n) => n.clone(),
        _ => return None,
    };
    let rect = dict
        .get(b"Rect")
        .ok()
        .and_then(|o| o.as_array().ok().cloned())
        .and_then(|a| rect_from_array(&a))
        .unwrap_or([0.0, 0.0, 0.0, 0.0]);
    let contents = dict
        .get(b"Contents")
        .ok()
        .and_then(|o| match o {
            lopdf::Object::String(bytes, _) => {
                Some(String::from_utf8_lossy(&bytes).into_owned())
            }
            _ => None,
        });
    let author = dict
        .get(b"T")
        .ok()
        .and_then(|o| match o {
            lopdf::Object::String(bytes, _) => {
                Some(String::from_utf8_lossy(&bytes).into_owned())
            }
            _ => None,
        });
    let color_rgb = dict
        .get(b"C")
        .ok()
        .and_then(|o| o.as_array().ok().cloned())
        .and_then(|a| {
            if a.len() < 3 {
                return None;
            }
            let mut rgb = [1.0f32; 3];
            for (i, v) in a[..3].iter().enumerate() {
                rgb[i] = match v {
                    lopdf::Object::Real(r) => *r,
                    lopdf::Object::Integer(n) => *n as f32,
                    _ => return None,
                };
            }
            Some(rgb)
        });

    let annotation = match subtype.as_slice() {
        b"Highlight" => Annotation::TextMarkup {
            page_1_indexed,
            rect,
            kind: TextMarkupKind::Highlight,
            color_rgb,
            contents,
            author,
        },
        b"Underline" => Annotation::TextMarkup {
            page_1_indexed,
            rect,
            kind: TextMarkupKind::Underline,
            color_rgb,
            contents,
            author,
        },
        b"Squiggly" => Annotation::TextMarkup {
            page_1_indexed,
            rect,
            kind: TextMarkupKind::Squiggly,
            color_rgb,
            contents,
            author,
        },
        b"StrikeOut" => Annotation::TextMarkup {
            page_1_indexed,
            rect,
            kind: TextMarkupKind::StrikeOut,
            color_rgb,
            contents,
            author,
        },
        b"Text" => Annotation::Text {
            page_1_indexed,
            rect,
            contents: contents.unwrap_or_default(),
        },
        b"Link" => Annotation::Link {
            page_1_indexed,
            rect,
            target: contents.unwrap_or_default(),
        },
        b"Ink" => Annotation::Ink {
            page_1_indexed,
            rect,
        },
        b"Square" => Annotation::Shape {
            page_1_indexed,
            rect,
            kind: ShapeKind::Square,
        },
        b"Circle" => Annotation::Shape {
            page_1_indexed,
            rect,
            kind: ShapeKind::Circle,
        },
        b"Line" => Annotation::Shape {
            page_1_indexed,
            rect,
            kind: ShapeKind::Line,
        },
        b"PolyLine" => Annotation::Shape {
            page_1_indexed,
            rect,
            kind: ShapeKind::PolyLine,
        },
        b"Polygon" => Annotation::Shape {
            page_1_indexed,
            rect,
            kind: ShapeKind::Polygon,
        },
        b"Arrow" => Annotation::Shape {
            page_1_indexed,
            rect,
            kind: ShapeKind::Arrow,
        },
        b"Stamp" => Annotation::Stamp {
            page_1_indexed,
            rect,
            name: contents.unwrap_or_default(),
        },
        b"Popup" => Annotation::Popup {
            page_1_indexed,
            rect,
            parent_id: None,
        },
        b"Widget" => {
            let field_name = author.clone().unwrap_or_default();
            let field_kind = parse_widget_kind(&dict);
            let value = dict
                .get(b"V")
                .ok()
                .and_then(|o| match o {
                    lopdf::Object::String(bytes, _) => {
                        Some(String::from_utf8_lossy(&bytes).into_owned())
                    }
                    lopdf::Object::Name(bytes) => {
                        Some(String::from_utf8_lossy(bytes).into_owned())
                    }
                    _ => None,
                });
            Annotation::Widget {
                page_1_indexed,
                rect,
                field_name,
                field_kind,
                value,
            }
        }
        _ => Annotation::Other {
            page_1_indexed,
            rect,
            subtype: String::from_utf8_lossy(&subtype).into_owned(),
        },
    };
    Some(annotation)
}

fn parse_widget_kind(dict: &lopdf::Dictionary) -> FormFieldKind {
    let Ok(ft) = dict.get(b"FT") else {
        return FormFieldKind::Other;
    };
    match ft {
        lopdf::Object::Name(n) => match n.as_slice() {
            b"Tx" => FormFieldKind::Text,
            b"Btn" => FormFieldKind::Button,
            b"Ch" => FormFieldKind::Choice,
            b"Sig" => FormFieldKind::Signature,
            _ => FormFieldKind::Other,
        },
        _ => FormFieldKind::Other,
    }
}

/// Just the form fields, in document order. Useful for filling forms.
pub fn form_fields(doc: &PdfDocument) -> Vec<Annotation> {
    annotations(doc)
        .into_iter()
        .filter(|a| matches!(a, Annotation::Widget { .. }))
        .collect()
}

fn page_dict(inner: &lopdf::Document, page: &tpt_pdf_core::Page) -> Option<lopdf::Dictionary> {
    let page_obj = page.inner_page.as_ref()?;
    match page_obj {
        lopdf::Object::Dictionary(d) => Some(d.clone()),
        lopdf::Object::Reference(id) => match inner.get_object(*id).ok()? {
            lopdf::Object::Dictionary(d) => Some(d.clone()),
            _ => None,
        },
        _ => None,
    }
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

fn array_iter(inner: &lopdf::Document, obj: lopdf::Object) -> Vec<lopdf::Object> {
    match obj {
        lopdf::Object::Array(a) => a,
        lopdf::Object::Reference(id) => match inner.get_object(id).ok() {
            Some(lopdf::Object::Array(a)) => a.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn rect_from_array(arr: &[lopdf::Object]) -> Option<[f64; 4]> {
    if arr.len() != 4 {
        return None;
    }
    let mut out = [0.0f64; 4];
    for (i, o) in arr.iter().enumerate() {
        out[i] = match o {
            lopdf::Object::Real(r) => f64::from(*r),
            lopdf::Object::Integer(n) => *n as f64,
            _ => return None,
        };
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Dictionary, Document, Object, Stream};

    fn build_pdf_with_annot(annot_dict: lopdf::Dictionary) -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content_id = doc.add_object(Stream::new(
            Dictionary::new(),
            b"BT /F1 12 Tf 50 700 Td (x) Tj ET".to_vec(),
        ));
        let annot_id = doc.add_object(Object::Dictionary(annot_dict));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Contents", Object::Reference(content_id));
        page.set("Annots", Object::Array(vec![Object::Reference(annot_id)]));
        let page_id = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        pages.set("Count", Object::Integer(1));
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let cid = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(cid));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    fn highlight_annot() -> lopdf::Dictionary {
        let mut d = Dictionary::new();
        d.set("Subtype", Object::Name(b"Highlight".to_vec()));
        d.set(
            "Rect",
            Object::Array(vec![
                10.into(),
                20.into(),
                100.into(),
                30.into(),
            ]),
        );
        d.set("Contents", Object::string_literal("a highlight"));
        d.set("T", Object::string_literal("reviewer"));
        d
    }

    fn text_annot() -> lopdf::Dictionary {
        let mut d = Dictionary::new();
        d.set("Subtype", Object::Name(b"Text".to_vec()));
        d.set("Rect", Object::Array(vec![1.into(), 2.into(), 3.into(), 4.into()]));
        d.set("Contents", Object::string_literal("a sticky note"));
        d
    }

    fn text_field_annot() -> lopdf::Dictionary {
        let mut d = Dictionary::new();
        d.set("Subtype", Object::Name(b"Widget".to_vec()));
        d.set("Rect", Object::Array(vec![0.into(), 0.into(), 50.into(), 20.into()]));
        d.set("T", Object::string_literal("email"));
        d.set("FT", Object::Name(b"Tx".to_vec()));
        d.set("V", Object::string_literal("hi@example.com"));
        d
    }

    fn stamp_annot() -> lopdf::Dictionary {
        let mut d = Dictionary::new();
        d.set("Subtype", Object::Name(b"Stamp".to_vec()));
        d.set("Rect", Object::Array(vec![0.into(), 0.into(), 50.into(), 50.into()]));
        d.set("Contents", Object::string_literal("Approved"));
        d
    }

    #[test]
    fn parses_highlight() {
        let bytes = build_pdf_with_annot(highlight_annot());
        let doc = PdfDocument::load(&bytes).unwrap();
        let anns = annotations(&doc);
        assert_eq!(anns.len(), 1);
        match &anns[0] {
            Annotation::TextMarkup {
                kind,
                contents,
                author,
                ..
            } => {
                assert_eq!(*kind, TextMarkupKind::Highlight);
                assert_eq!(contents.as_deref(), Some("a highlight"));
                assert_eq!(author.as_deref(), Some("reviewer"));
            }
            other => panic!("expected TextMarkup, got {other:?}"),
        }
    }

    #[test]
    fn parses_text_note() {
        let bytes = build_pdf_with_annot(text_annot());
        let doc = PdfDocument::load(&bytes).unwrap();
        let anns = annotations(&doc);
        assert_eq!(anns.len(), 1);
        matches!(anns[0], Annotation::Text { ref contents, .. } if contents == "a sticky note");
    }

    #[test]
    fn parses_text_form_field() {
        let bytes = build_pdf_with_annot(text_field_annot());
        let doc = PdfDocument::load(&bytes).unwrap();
        let fields = form_fields(&doc);
        assert_eq!(fields.len(), 1);
        match &fields[0] {
            Annotation::Widget {
                field_name,
                field_kind,
                value,
                ..
            } => {
                assert_eq!(field_name, "email");
                assert_eq!(*field_kind, FormFieldKind::Text);
                assert_eq!(value.as_deref(), Some("hi@example.com"));
            }
            other => panic!("expected Widget, got {other:?}"),
        }
    }

    #[test]
    fn parses_stamp() {
        let bytes = build_pdf_with_annot(stamp_annot());
        let doc = PdfDocument::load(&bytes).unwrap();
        let anns = annotations(&doc);
        assert_eq!(anns.len(), 1);
        matches!(anns[0], Annotation::Stamp { ref name, .. } if name == "Approved");
    }

    #[test]
    fn unknown_subtype_is_other() {
        let mut d = Dictionary::new();
        d.set("Subtype", Object::Name(b"FileAttachment".to_vec()));
        d.set("Rect", Object::Array(vec![0.into(), 0.into(), 1.into(), 1.into()]));
        let bytes = build_pdf_with_annot(d);
        let doc = PdfDocument::load(&bytes).unwrap();
        let anns = annotations(&doc);
        assert_eq!(anns.len(), 1);
        match &anns[0] {
            Annotation::Other { subtype, .. } => assert_eq!(subtype, "FileAttachment"),
            other => panic!("expected Other, got {other:?}"),
        }
    }
}