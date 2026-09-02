use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum PdfObject {
    Null,
    Boolean(bool),
    Integer(i64),
    Real(f64),
    Name(String),
    String(PdfString),
    Array(Vec<PdfObject>),
    Dictionary(Dictionary),
    Stream(Stream),
    Reference(ObjRef),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PdfString(pub Vec<u8>);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Dictionary(pub std::collections::HashMap<String, PdfObject>);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ObjRef {
    pub number: u64,
    pub generation: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Stream {
    pub dictionary: Dictionary,
    pub data: Vec<u8>,
    pub filters: Vec<Filter>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Filter {
    FlateDecode,
    LzwDecode,
    Ascii85Decode,
    AsciiHexDecode,
    Jbig2Decode,
    JpxDecode,
    Crypt,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Annotation {
    pub subtype: String,
    pub rect: Rect,
    pub contents: Option<String>,
    pub border: Option<(f64, f64, f64)>,
    pub color: Option<Color>,
    pub appearance: Option<Dictionary>,
}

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PropertiesDict {
    pub name: String,
    pub dictionary: Dictionary,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PagesRef {
    pub object_number: u64,
    pub offset: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Copy)]
pub struct Rect {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}
