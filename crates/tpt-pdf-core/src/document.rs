use crate::object::Dictionary;

pub struct PdfDocument {
    pub version: PdfVersion,
    pub trailer: Dictionary,
    pub pages: Vec<PageRef>,
    pub catalog: Catalog,
}

pub struct Page {
    pub number: usize,
    pub media_box: Rect,
    pub crop_box: Option<Rect>,
    pub rotate: u16,
    pub resources: ResourceDictionary,
    pub contents: Vec<StreamRef>,
    pub annotations: Vec<Annotation>,
}

pub struct Catalog {
    pub pages: PagesRef,
    pub version: Option<String>,
    pub extensions: Dictionary,
}

pub struct ResourceDictionary {
    pub fonts: std::collections::HashMap<String, FontRef>,
    pub x_objects: std::collections::HashMap<String, XObjectRef>,
    pub color_spaces: std::collections::HashMap<String, ColorSpace>,
    pub properties: std::collections::HashMap<String, PropertiesDict>,
}

pub enum PdfVersion {
    V1_3,
    V1_4,
    V1_5,
    V1_6,
    V1_7,
}

pub struct Rect {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

pub struct StreamRef {
    pub object_number: u64,
    pub offset: u64,
}

pub struct PageRef {
    pub object_number: u64,
    pub offset: u64,
}

pub struct Annotation;
pub struct FontRef(pub String);
pub struct XObjectRef(pub String);
pub struct ColorSpace;
pub struct PropertiesDict;
pub struct PagesRef;
