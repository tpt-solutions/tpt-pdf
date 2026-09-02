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
