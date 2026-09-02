pub mod compression;
pub mod document;
pub mod encryption;
pub mod error;
pub mod object;

pub use compression::decode_stream;
pub use document::{Catalog, Page, PdfDocument, ResourceDictionary};
pub use encryption::{decrypt_document, encrypt_document, Encryption, EncryptionVersion};
pub use error::{PdfError, PdfResult};
pub use object::{
    Annotation, Color, ColorSpace, Dictionary, Filter, ObjRef, PagesRef, PdfObject, PdfString,
    PropertiesDict, Rect, Stream,
};
