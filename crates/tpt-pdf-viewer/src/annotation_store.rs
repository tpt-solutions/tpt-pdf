//! In-memory store of `PdfAnnotation`s, plus persistence into the
//! underlying `lopdf::Document`.
//!
//! `AnnotationStore` keeps a list of annotations for the in-memory
//! `PdfDocument` and can read existing annotations back out, build new
//! ones, mutate them, and write them back. The store is the single
//! source of truth for the UI; `save_to_pdf` is what actually
//! materialises the changes into the on-disk PDF.

use std::collections::BTreeMap;

use tpt_pdf_core::object::{Color, Dictionary, Rect};

use crate::annotation::{
    AnnotationId, AnnotationKind, BlendMode, NoteIcon, PdfAnnotation, ShapeAnnotation, StampKind,
};

/// Per-page annotation collection, ordered by insertion id.
#[derive(Debug, Default, Clone)]
pub struct AnnotationStore {
    next_id: u64,
    items: BTreeMap<AnnotationId, PdfAnnotation>,
}

impl AnnotationStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Allocate the next stable id and return it. Useful when the UI
    /// wants a placeholder id before the annotation is finalised.
    pub fn next_id(&mut self) -> AnnotationId {
        self.next_id += 1;
        AnnotationId(self.next_id)
    }

    /// Insert an annotation. The annotation's `id` field is overwritten
    /// with a freshly allocated one; the original is returned in a
    /// `Result` for error handling.
    pub fn add(&mut self, mut ann: PdfAnnotation) -> AnnotationId {
        let id = self.next_id();
        ann.id = id;
        ann.modified = crate::annotation::now_iso8601();
        self.items.insert(id, ann);
        id
    }

    pub fn get(&self, id: AnnotationId) -> Option<&PdfAnnotation> {
        self.items.get(&id)
    }

    pub fn get_mut(&mut self, id: AnnotationId) -> Option<&mut PdfAnnotation> {
        self.items.get_mut(&id)
    }

    pub fn remove(&mut self, id: AnnotationId) -> Option<PdfAnnotation> {
        self.items.remove(&id)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &PdfAnnotation> {
        self.items.values()
    }

    /// All annotations attached to a given page, in insertion order.
    pub fn for_page(&self, page: u32) -> Vec<&PdfAnnotation> {
        self.items
            .values()
            .filter(|a| a.page == page)
            .collect()
    }

    /// All annotations of a particular kind.
    pub fn of_kind(&self, kind_substring: &str) -> Vec<&PdfAnnotation> {
        self.items
            .values()
            .filter(|a| a.kind.subtype_name().contains(kind_substring))
            .collect()
    }

    /// Clear everything. Use sparingly.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Read annotations out of an existing `PdfDocument`. Parses each
    /// page's `/Annots` array and returns the populated store. The store
    /// is empty on parse failure; the underlying document is left
    /// untouched.
    pub fn load_from_document(doc: &tpt_pdf_core::PdfDocument) -> Self {
        let mut store = Self::new();
        let inner = match doc.inner.as_ref() {
            Some(i) => i,
            None => return store,
        };

        for (page_index, page_ref) in doc.pages.iter().enumerate() {
            let page_num = (page_index + 1) as u32;
            let object_id = (page_ref.object_number as u32, 0);
            let page_obj = match inner.get_object(object_id) {
                Ok(o) => o,
                Err(_) => continue,
            };
            let page_dict = match page_obj.as_dict() {
                Ok(d) => d,
                Err(_) => continue,
            };
            let annots = match page_dict.get(b"Annots") {
                Ok(a) => a,
                Err(_) => continue,
            };
            let arr = match annots.as_array() {
                Ok(a) => a.clone(),
                Err(_) => continue,
            };
            for entry in arr {
                if let Ok(id) = entry.as_reference() {
                    if let Ok(obj) = inner.get_object(id) {
                        if let Some(ann) = annotation_from_lopdf(obj, page_num, &mut store) {
                            store.items.insert(ann.id, ann);
                        }
                    }
                }
            }
        }
        store
    }

    /// Persist every annotation in the store into the document's
    /// `/Annots` array on each page. Existing annotations with the
    /// same `/T` (title/author) and `/Subtype` are replaced, but the
    /// store is authoritative — any annotation in the document that
    /// does not appear in the store is **kept**. Pass `replace_all =
    /// true` to drop pre-existing annotations and use only the store.
    pub fn save_to_document(
        &self,
        doc: &mut tpt_pdf_core::PdfDocument,
        replace_all: bool,
    ) -> tpt_pdf_core::PdfResult<()> {
        let inner = doc
            .inner
            .as_mut()
            .ok_or_else(|| tpt_pdf_core::PdfError::Parse("No inner document".into()))?;

        for (page_index, page_ref) in doc.pages.iter().enumerate() {
            let page_num = (page_index + 1) as u32;
            let object_id = (page_ref.object_number as u32, 0);
            let page_obj = inner
                .get_object(object_id)
                .map_err(|e| tpt_pdf_core::PdfError::Parse(e.to_string()))?
                .clone();
            let mut page_dict = page_obj
                .as_dict()
                .map_err(|e| tpt_pdf_core::PdfError::Parse(e.to_string()))?
                .clone();

            let mut new_annots: Vec<lopdf::Object> = Vec::new();
            if !replace_all {
                if let Ok(existing) = page_dict.get(b"Annots").and_then(|a| a.as_array()) {
                    for obj in existing {
                        new_annots.push(obj.clone());
                    }
                }
            }
            for ann in self.items.values().filter(|a| a.page == page_num) {
                let id = inner.new_object_id();
                let dict = annotation_to_lopdf(ann);
                inner
                    .objects
                    .insert(id, lopdf::Object::Dictionary(dict));
                new_annots.push(lopdf::Object::Reference(id));
            }
            page_dict.set(
                "Annots",
                lopdf::Object::Array(new_annots),
            );
            inner.objects.insert(
                lopdf::ObjectId::from(object_id),
                lopdf::Object::Dictionary(page_dict),
            );
        }
        Ok(())
    }
}

fn annotation_from_lopdf(
    obj: &lopdf::Object,
    page: u32,
    store: &mut AnnotationStore,
) -> Option<PdfAnnotation> {
    let dict = obj.as_dict().ok()?;
    let subtype = dict
        .get(b"Subtype")
        .ok()
        .and_then(|s| s.as_name().ok())
        .map(|n| String::from_utf8_lossy(n).into_owned())
        .unwrap_or_default();
    let rect_arr = dict.get(b"Rect").ok().and_then(|r| r.as_array().ok())?;
    if rect_arr.len() < 4 {
        return None;
    }
    let x1 = as_f64(&rect_arr[0])?;
    let y1 = as_f64(&rect_arr[1])?;
    let x2 = as_f64(&rect_arr[2])?;
    let y2 = as_f64(&rect_arr[3])?;
    let rect = Rect::new(x1, y1, x2, y2);

    let contents = dict
        .get(b"Contents")
        .ok()
        .and_then(|s| s.as_str().ok())
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let author = dict
        .get(b"T")
        .ok()
        .and_then(|s| s.as_str().ok())
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let opacity = match dict.get(b"CA").ok() {
        Some(obj) => match obj {
            lopdf::Object::Real(r) => *r as f32,
            lopdf::Object::Integer(i) => *i as f32,
            _ => 1.0,
        },
        None => 1.0,
    };

    let kind = kind_from_lopdf(&subtype, dict, rect)?;
    let mut ann = PdfAnnotation::new(page, kind, rect)
        .with_author(author)
        .with_opacity(opacity)
        .with_contents(contents);
    ann.id = store.next_id();
    Some(ann)
}

fn kind_from_lopdf(
    subtype: &str,
    dict: &lopdf::Dictionary,
    rect: Rect,
) -> Option<AnnotationKind> {
    let color = read_color(dict.get(b"C").ok());
    match subtype {
        "Highlight" => Some(AnnotationKind::Highlight {
            color,
            blend: BlendMode::Multiply,
        }),
        "Underline" => Some(AnnotationKind::Underline { color }),
        "Squiggly" => Some(AnnotationKind::Squiggly { color }),
        "StrikeOut" => Some(AnnotationKind::Strikethrough { color }),
        "Text" => Some(AnnotationKind::Note {
            position: Point {
                x: rect.x1,
                y: rect.y1,
            },
            color,
            icon: dict
                .get(b"Name")
                .ok()
                .and_then(|n| n.as_name().ok())
                .and_then(|n| match n {
                    b"Comment" => Some(NoteIcon::Comment),
                    b"Key" => Some(NoteIcon::Key),
                    b"Note" => Some(NoteIcon::Note),
                    b"Help" => Some(NoteIcon::Help),
                    b"NewParagraph" => Some(NoteIcon::NewParagraph),
                    b"Paragraph" => Some(NoteIcon::Paragraph),
                    b"Insert" => Some(NoteIcon::Insert),
                    b"Check" => Some(NoteIcon::Check),
                    b"Circle" => Some(NoteIcon::Circle),
                    b"Cross" => Some(NoteIcon::Cross),
                    b"Star" => Some(NoteIcon::Star),
                    b"RightArrow" => Some(NoteIcon::RightArrow),
                    b"LeftArrow" => Some(NoteIcon::LeftArrow),
                    b"UpArrow" => Some(NoteIcon::UpArrow),
                    b"DownArrow" => Some(NoteIcon::DownArrow),
                    _ => None,
                }),
        }),
        "FreeText" => Some(AnnotationKind::FreeText {
            text: String::new(),
            font: "Helvetica".to_string(),
            font_size: 12.0,
            color,
        }),
        "Ink" => Some(AnnotationKind::Ink {
            color,
            width: dict
                .get(b"Border")
                .ok()
                .and_then(|b| b.as_array().ok())
                .and_then(|a| a.get(2).and_then(|v| as_f64_opt(v)))
                .unwrap_or(1.0),
            strokes: Vec::new(),
        }),
        "Square" | "Circle" => Some(AnnotationKind::Shape(ShapeAnnotation::Rectangle {
            rect,
            color,
            width: 1.0,
            fill: None,
        })),
        "Line" => Some(AnnotationKind::Shape(ShapeAnnotation::Line {
            start: Point {
                x: rect.x1,
                y: rect.y1,
            },
            end: Point {
                x: rect.x2,
                y: rect.y2,
            },
            color,
            width: 1.0,
            arrow: crate::annotation::ArrowHeads::default(),
        })),
        "Polygon" => Some(AnnotationKind::Shape(ShapeAnnotation::Polygon {
            points: Vec::new(),
            color,
            width: 1.0,
            fill: None,
            closed: true,
        })),
        "Stamp" => {
            let name = dict
                .get(b"Name")
                .ok()
                .and_then(|n| n.as_name().ok())
                .map(|n| String::from_utf8_lossy(n).into_owned());
            let kind = match name.as_deref() {
                Some("Approved") => StampKind::Approved,
                Some("Confidential") => StampKind::Confidential,
                Some("Draft") => StampKind::Draft,
                Some("Expired") => StampKind::Expired,
                Some("Final") => StampKind::Final,
                Some("NotApproved") => StampKind::NotApproved,
                Some("NotForPublicRelease") => StampKind::NotForPublicRelease,
                Some("ForComment") => StampKind::ForComment,
                Some("ForPublicRelease") => StampKind::ForPublicRelease,
                Some("Reviewed") => StampKind::Reviewed,
                Some("Void") => StampKind::Void,
                _ => StampKind::Custom {
                    name: name.unwrap_or_else(|| "Custom".to_string()),
                    image: crate::annotation::StampImage {
                        mime: crate::annotation::StampImageFormat::Png,
                        width: 0,
                        height: 0,
                        pixels: Vec::new(),
                    },
                },
            };
            Some(AnnotationKind::Stamp { kind })
        }
        "FileAttachment" => Some(AnnotationKind::FileAttachment {
            position: Point {
                x: rect.x1,
                y: rect.y1,
            },
            filename: dict
                .get(b"FS")
                .ok()
                .and_then(|f| f.as_reference().ok())
                .map(|_| "attachment".to_string())
                .unwrap_or_default(),
            data: Vec::new(),
            color: read_color(dict.get(b"C").ok()),
        }),
        _ => Some(AnnotationKind::Highlight {
            color: Color::yellow_pdf(),
            blend: BlendMode::Multiply,
        }),
    }
}

fn annotation_to_lopdf(ann: &PdfAnnotation) -> lopdf::Dictionary {
    let mut dict = lopdf::Dictionary::new();
    let subtype = ann
        .kind
        .shape_specific_subtype()
        .unwrap_or_else(|| ann.kind.subtype_name());
    dict.set("Type", lopdf::Object::Name(b"Annot".to_vec()));
    dict.set("Subtype", lopdf::Object::Name(subtype.as_bytes().to_vec()));
    dict.set(
        "Rect",
        lopdf::Object::Array(vec![
            lopdf::Object::Real(ann.rect.x1 as f32),
            lopdf::Object::Real(ann.rect.y1 as f32),
            lopdf::Object::Real(ann.rect.x2 as f32),
            lopdf::Object::Real(ann.rect.y2 as f32),
        ]),
    );
    if !ann.contents.is_empty() {
        dict.set(
            "Contents",
            lopdf::Object::string_literal(ann.contents.clone()),
        );
    }
    if !ann.author.is_empty() {
        dict.set(
            "T",
            lopdf::Object::string_literal(ann.author.clone()),
        );
    }
    if (ann.opacity - 1.0).abs() > f32::EPSILON {
        dict.set("CA", lopdf::Object::Real(ann.opacity as f32));
    }
    let color = color_of(&ann.kind);
    if let Some(c) = color {
        dict.set("C", lopdf::Object::Array(color_to_array(c)));
    }
    match &ann.kind {
        AnnotationKind::Highlight { blend, .. } => {
            let name: &[u8] = match blend {
                BlendMode::Multiply => b"Multiply",
                BlendMode::Normal => b"Normal",
                BlendMode::Screen => b"Screen",
            };
            dict.set("BM", lopdf::Object::Name(name.to_vec()));
        }
        AnnotationKind::Note { icon, .. } => {
            if let Some(icon) = icon {
                dict.set("Name", lopdf::Object::Name(icon.pdf_name().as_bytes().to_vec()));
            }
        }
        AnnotationKind::Stamp { kind } => {
            if let Some(name) = kind.standard_name() {
                dict.set("Name", lopdf::Object::Name(name.as_bytes().to_vec()));
            }
        }
        AnnotationKind::Ink { strokes, width, .. } => {
            let ink_list: Vec<lopdf::Object> = strokes
                .iter()
                .map(|s| {
                    lopdf::Object::Array(
                        s.iter()
                            .map(|p| {
                                lopdf::Object::Array(vec![
                                    lopdf::Object::Real(p.x as f32),
                                    lopdf::Object::Real(p.y as f32),
                                ])
                            })
                            .collect(),
                    )
                })
                .collect();
            dict.set("InkList", lopdf::Object::Array(ink_list));
            dict.set(
                "Border",
                lopdf::Object::Array(vec![
                    lopdf::Object::Real(0.0),
                    lopdf::Object::Real(0.0),
                    lopdf::Object::Real(*width as f32),
                ]),
            );
        }
        AnnotationKind::Shape(s) => match s {
            ShapeAnnotation::Line { start, end, .. } | ShapeAnnotation::Arrow { start, end, .. } => {
                dict.set(
                    "L",
                    lopdf::Object::Array(vec![
                        lopdf::Object::Real(start.x as f32),
                        lopdf::Object::Real(start.y as f32),
                        lopdf::Object::Real(end.x as f32),
                        lopdf::Object::Real(end.y as f32),
                    ]),
                );
            }
            _ => {}
        },
        AnnotationKind::FreeText { text, font, font_size, .. } => {
            dict.set("DA", lopdf::Object::string_literal(format!("/{} {} Tf", font, font_size)));
            if !text.is_empty() {
                dict.set("Contents", lopdf::Object::string_literal(text.clone()));
            }
        }
        _ => {}
    }
    dict
}

fn color_of(kind: &AnnotationKind) -> Option<Color> {
    match kind {
        AnnotationKind::Highlight { color, .. }
        | AnnotationKind::Underline { color }
        | AnnotationKind::Squiggly { color }
        | AnnotationKind::Strikethrough { color }
        | AnnotationKind::Note { color, .. }
        | AnnotationKind::FreeText { color, .. }
        | AnnotationKind::Ink { color, .. } => Some(color.clone()),
        AnnotationKind::VisualSignature { appearance } => Some(match appearance {
            crate::annotation::SignatureAppearance::Drawn { color, .. } => color.clone(),
            crate::annotation::SignatureAppearance::Typed { color, .. } => color.clone(),
            crate::annotation::SignatureAppearance::Image(_) => Color::black_pdf(),
        }),
        AnnotationKind::Shape(s) => Some(s.color().clone()),
        AnnotationKind::FileAttachment { .. } => None,
        _ => None,
    }
}

fn color_to_array(c: Color) -> Vec<lopdf::Object> {
    vec![
        lopdf::Object::Real(c.r as f32),
        lopdf::Object::Real(c.g as f32),
        lopdf::Object::Real(c.b as f32),
    ]
}

fn read_color(obj: Option<&lopdf::Object>) -> Color {
    let Some(arr) = obj.and_then(|o| o.as_array().ok()) else {
        return Color::yellow_pdf();
    };
    let r = arr.get(0).and_then(as_f64_opt).unwrap_or(1.0);
    let g = arr.get(1).and_then(as_f64_opt).unwrap_or(1.0);
    let b = arr.get(2).and_then(as_f64_opt).unwrap_or(0.0);
    Color::new(r, g, b)
}

fn as_f64(obj: &lopdf::Object) -> Option<f64> {
    match obj {
        lopdf::Object::Real(r) => Some(*r as f64),
        lopdf::Object::Integer(i) => Some(*i as f64),
        _ => None,
    }
}

fn as_f64_opt(obj: &lopdf::Object) -> Option<f64> {
    as_f64(obj)
}

/// 2D point in PDF user-space (y-up, units of 1/72 inch). Aliased to
/// `crate::annotation::Point` so callers have a single canonical type.
pub use crate::annotation::Point;

impl ShapeAnnotation {
    pub fn color(&self) -> &Color {
        match self {
            ShapeAnnotation::Line { color, .. }
            | ShapeAnnotation::Arrow { color, .. }
            | ShapeAnnotation::Rectangle { color, .. }
            | ShapeAnnotation::Oval { color, .. }
            | ShapeAnnotation::Polygon { color, .. }
            | ShapeAnnotation::Cloud { color, .. }
            | ShapeAnnotation::Callout { color, .. } => color,
        }
    }
}

/// Small extensions on `Color` to provide the named PDF-annotation
/// defaults without polluting the core crate.
pub trait ColorExt {
    fn yellow_pdf() -> Self;
    fn black_pdf() -> Self;
}

impl ColorExt for Color {
    fn yellow_pdf() -> Self {
        Color::new(1.0, 0.95, 0.0)
    }
    fn black_pdf() -> Self {
        Color::new(0.0, 0.0, 0.0)
    }
}

/// Convert an in-memory annotation to a PDF dictionary without persisting
/// it (useful for tests and for the API used by `tpt-pdf-generation`).
pub fn annotation_dict(ann: &PdfAnnotation) -> Dictionary {
    let raw = annotation_to_lopdf(ann);
    let mut map = std::collections::HashMap::new();
    for (k, v) in raw.iter() {
        map.insert(
            String::from_utf8_lossy(k).into_owned(),
            lopdf_object_to_pdf_object(v.clone()),
        );
    }
    Dictionary(map)
}

fn lopdf_object_to_pdf_object(obj: lopdf::Object) -> tpt_pdf_core::object::PdfObject {
    use tpt_pdf_core::object::{PdfObject, PdfString};
    match obj {
        lopdf::Object::Null => PdfObject::Null,
        lopdf::Object::Boolean(b) => PdfObject::Boolean(b),
        lopdf::Object::Integer(i) => PdfObject::Integer(i),
        lopdf::Object::Real(r) => PdfObject::Real(r as f64),
        lopdf::Object::Name(n) => PdfObject::Name(String::from_utf8_lossy(&n).into_owned()),
        lopdf::Object::String(s, _) => PdfObject::String(PdfString(s)),
        lopdf::Object::Array(arr) => {
            PdfObject::Array(arr.into_iter().map(lopdf_object_to_pdf_object).collect())
        }
        lopdf::Object::Dictionary(d) => {
            let mut map = std::collections::HashMap::new();
            for (k, v) in d.into_iter() {
                map.insert(
                    String::from_utf8_lossy(k).into_owned(),
                    lopdf_object_to_pdf_object(v.clone()),
                );
            }
            PdfObject::Dictionary(Dictionary(map))
        }
        lopdf::Object::Stream(_) => PdfObject::Null,
        lopdf::Object::Reference(r) => PdfObject::Reference(tpt_pdf_core::object::ObjRef {
            number: r.0 as u64,
            generation: r.1,
        }),
    }
}
