//! PDF object model used throughout `tpt-pdf-core`.
//!
//! Provides the in-memory representation of PDF objects, including
//! primitives (`PdfObject`), the core `Stream` type with its `Filter`
//! enum, structured values like `Annotation`, `ColorSpace`, and helper
//! geometry types `Rect` and `Color`.

use serde::{Deserialize, Serialize};

/// A PDF object. Mirrors the eight base types defined in ISO 32000-1 §7.3.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum PdfObject {
    /// PDF `null`.
    Null,
    /// PDF boolean.
    Boolean(bool),
    /// PDF integer.
    Integer(i64),
    /// PDF real (floating point).
    Real(f64),
    /// PDF name (`/Foo`).
    Name(String),
    /// PDF string (either literal or hex-encoded).
    String(PdfString),
    /// PDF array.
    Array(Vec<PdfObject>),
    /// PDF dictionary.
    Dictionary(Dictionary),
    /// PDF stream (dictionary + data + filter chain).
    Stream(Stream),
    /// Indirect reference (`N 0 R`).
    Reference(ObjRef),
}

/// PDF string literal. Stored as raw bytes; encoding (PDFDocEncoding,
/// UTF-16BE, etc.) is the consumer's responsibility.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PdfString(pub Vec<u8>);

/// PDF dictionary mapping names to objects.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Dictionary(pub std::collections::HashMap<String, PdfObject>);

impl Dictionary {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key: impl Into<String>, value: PdfObject) -> Option<PdfObject> {
        self.0.insert(key.into(), value)
    }

    pub fn get(&self, key: &str) -> Option<&PdfObject> {
        self.0.get(key)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &PdfObject)> {
        self.0.iter()
    }
}

/// Indirect object reference (`N G R`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ObjRef {
    pub number: u64,
    pub generation: u16,
}

impl ObjRef {
    pub fn new(number: u64, generation: u16) -> Self {
        Self { number, generation }
    }
}

/// PDF stream: dictionary + raw bytes + ordered list of filters
/// that produced (or need to be reversed to read) the bytes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Stream {
    pub dictionary: Dictionary,
    pub data: Vec<u8>,
    pub filters: Vec<Filter>,
}

impl Stream {
    pub fn new(data: Vec<u8>) -> Self {
        Self {
            dictionary: Dictionary::default(),
            data,
            filters: Vec::new(),
        }
    }

    pub fn with_filter(mut self, filter: Filter) -> Self {
        self.filters.push(filter);
        self
    }
}

/// PDF stream filter as listed in ISO 32000-1 §7.4.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Filter {
    /// `FlateDecode` — zlib/DEFLATE compression.
    FlateDecode,
    /// `LZWDecode` — LZW compression.
    LzwDecode,
    /// `ASCII85Decode` — base-85 ASCII encoding.
    Ascii85Decode,
    /// `ASCIIHexDecode` — hex ASCII encoding.
    AsciiHexDecode,
    /// `JBIG2Decode` — JBIG2 (currently decoded via external decoders).
    Jbig2Decode,
    /// `JPXDecode` — JPEG 2000 (currently decoded via external decoders).
    JpxDecode,
    /// `Crypt` — security handler filter; not implemented in-core.
    Crypt,
}

/// PDF annotation, attached to a page via the `/Annots` array.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Annotation {
    pub subtype: String,
    pub rect: Rect,
    pub contents: Option<String>,
    pub border: Option<(f64, f64, f64)>,
    pub color: Option<Color>,
    pub appearance: Option<Dictionary>,
}

impl Annotation {
    pub fn new(subtype: impl Into<String>, rect: Rect) -> Self {
        Self {
            subtype: subtype.into(),
            rect,
            contents: None,
            border: None,
            color: None,
            appearance: None,
        }
    }
}

/// PDF color space family. ICCBased/Separation/DeviceN carry their
/// underlying PDF dictionary for round-tripping.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ColorSpace {
    DeviceGray,
    DeviceRGB,
    DeviceCMYK,
    Pattern,
    Indexed(Box<ColorSpace>, u8, Vec<u8>),
    CalGray,
    CalRGB,
    Lab,
    ICCBased(Dictionary),
    Separation(String, Dictionary),
    DeviceN(Vec<String>, Dictionary),
}

/// Optional content group properties dictionary (`/OCG`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PropertiesDict {
    pub name: String,
    pub dictionary: Dictionary,
}

/// Reference to a `/Pages` tree node from the document catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PagesRef {
    pub object_number: u64,
    pub offset: u64,
}

/// Axis-aligned rectangle in PDF user-space units (1/72 inch).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Copy)]
pub struct Rect {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

impl Rect {
    pub fn new(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        Self { x1, y1, x2, y2 }
    }

    pub fn width(&self) -> f64 {
        (self.x2 - self.x1).abs()
    }

    pub fn height(&self) -> f64 {
        (self.y2 - self.y1).abs()
    }
}

/// RGB color in device space, components in [0.0, 1.0].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

impl Color {
    pub fn new(r: f64, g: f64, b: f64) -> Self {
        Self { r, g, b }
    }

    pub fn black() -> Self {
        Self::new(0.0, 0.0, 0.0)
    }

    pub fn white() -> Self {
        Self::new(1.0, 1.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_width_and_height_use_absolute_difference() {
        let r = Rect::new(10.0, 5.0, 0.0, 0.0);
        assert_eq!(r.width(), 10.0);
        assert_eq!(r.height(), 5.0);
    }

    #[test]
    fn dictionary_supports_insert_get_iter() {
        let mut d = Dictionary::new();
        d.insert("Foo", PdfObject::Integer(42));
        assert!(d.contains_key("Foo"));
        assert_eq!(d.len(), 1);
        assert_eq!(d.get("Foo"), Some(&PdfObject::Integer(42)));
        let keys: Vec<&String> = d.iter().map(|(k, _)| k).collect();
        assert_eq!(keys, vec!["Foo"]);
    }

    #[test]
    fn obj_ref_construction_sets_components() {
        let r = ObjRef::new(7, 0);
        assert_eq!(r.number, 7);
        assert_eq!(r.generation, 0);
    }

    #[test]
    fn stream_builder_adds_filters_in_order() {
        let s = Stream::new(vec![0xDE, 0xAD])
            .with_filter(Filter::FlateDecode)
            .with_filter(Filter::Ascii85Decode);
        assert_eq!(s.filters.len(), 2);
        assert!(matches!(s.filters[0], Filter::FlateDecode));
        assert!(matches!(s.filters[1], Filter::Ascii85Decode));
    }

    #[test]
    fn color_default_constants() {
        assert_eq!(Color::black(), Color::new(0.0, 0.0, 0.0));
        assert_eq!(Color::white(), Color::new(1.0, 1.0, 1.0));
    }

    #[test]
    fn annotation_default_fields_are_none() {
        let a = Annotation::new("Text", Rect::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(a.subtype, "Text");
        assert!(a.contents.is_none());
        assert!(a.border.is_none());
        assert!(a.color.is_none());
        assert!(a.appearance.is_none());
    }

    #[test]
    fn color_space_indexed_round_trips_components() {
        let cs = ColorSpace::Indexed(Box::new(ColorSpace::DeviceRGB), 7, vec![0, 1, 2, 3]);
        if let ColorSpace::Indexed(base, hival, lookup) = cs {
            assert_eq!(hival, 7);
            assert_eq!(lookup, vec![0, 1, 2, 3]);
            assert_eq!(*base, ColorSpace::DeviceRGB);
        } else {
            panic!("expected Indexed color space");
        }
    }
}
