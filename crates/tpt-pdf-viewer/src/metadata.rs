use lopdf::{Dictionary, Object, StringFormat};
use serde::{Deserialize, Serialize};
use tpt_pdf_core::PdfDocument;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::PdfResult;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocumentMetadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub creation_date: Option<String>,
    pub modification_date: Option<String>,
}

impl DocumentMetadata {
    pub fn read(doc: &PdfDocument) -> Self {
        let inner = match doc.inner.as_ref() {
            Some(i) => i,
            None => return Self::default(),
        };
        let info = match inner.trailer.get(b"Info") {
            Ok(o) => o,
            Err(_) => return Self::default(),
        };
        let info_id = match info.as_reference() {
            Ok(id) => id,
            Err(_) => return Self::default(),
        };
        let info_obj = match inner.objects.get(&info_id) {
            Some(o) => o,
            None => return Self::default(),
        };
        let dict = match info_obj {
            Object::Dictionary(d) => d,
            _ => return Self::default(),
        };
        Self {
            title: read_text_string(dict, b"Title"),
            author: read_text_string(dict, b"Author"),
            subject: read_text_string(dict, b"Subject"),
            keywords: read_text_string(dict, b"Keywords"),
            creator: read_text_string(dict, b"Creator"),
            producer: read_text_string(dict, b"Producer"),
            creation_date: read_text_string(dict, b"CreationDate"),
            modification_date: read_text_string(dict, b"ModDate"),
        }
    }

    pub fn write(&self, doc: &mut PdfDocument) -> PdfResult<()> {
        let inner = doc
            .inner
            .as_mut()
            .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))?;
        let info_id = match inner.trailer.get(b"Info") {
            Ok(o) => o.as_reference().ok(),
            Err(_) => None,
        };
        let info_id = info_id.unwrap_or_else(|| {
            let id = (inner.max_id, 0);
            inner.max_id += 1;
            inner.objects.insert(id, Object::Dictionary(Dictionary::new()));
            inner.trailer.set(b"Info", Object::Reference(id));
            id
        });

        let obj = inner
            .objects
            .get_mut(&info_id)
            .ok_or_else(|| tpt_pdf_core::PdfError::Parse("Info object missing".into()))?;
        let dict = match obj {
            Object::Dictionary(d) => d,
            _ => return Err(tpt_pdf_core::PdfError::Parse("Info not a dict".into())),
        };
        set_optional(dict, b"Title", self.title.as_deref());
        set_optional(dict, b"Author", self.author.as_deref());
        set_optional(dict, b"Subject", self.subject.as_deref());
        set_optional(dict, b"Keywords", self.keywords.as_deref());
        set_optional(dict, b"Creator", self.creator.as_deref());
        set_optional(dict, b"Producer", self.producer.as_deref());
        set_optional(
            dict,
            b"CreationDate",
            self.creation_date.as_deref().map(format_pdf_date),
        );
        set_optional(
            dict,
            b"ModDate",
            self.modification_date.as_deref().map(format_pdf_date),
        );
        Ok(())
    }

    pub fn touch_modification_date(&mut self) {
        self.modification_date = Some(now_pdf_date());
    }
}

fn read_text_string(dict: &Dictionary, key: &[u8]) -> Option<String> {
    let v = dict.get(key).ok()?;
    match v {
        Object::String(bytes, _) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

fn set_optional(dict: &mut Dictionary, key: &[u8], value: Option<&str>) {
    match value {
        Some(s) => {
            dict.set(key, Object::String(s.as_bytes().to_vec(), StringFormat::Literal));
        }
        None => {
            dict.remove(key);
        }
    }
}

pub fn now_pdf_date() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

fn format_pdf_date(input: &str) -> String {
    if let Ok(dt) = OffsetDateTime::parse(input, &Rfc3339) {
        dt.format(&Rfc3339).unwrap_or_else(|_| input.to_string())
    } else {
        input.to_string()
    }
}

pub fn set_xmp_packet(doc: &mut PdfDocument, packet: &str) -> PdfResult<()> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))?;
    let catalog = inner
        .catalog_mut()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("catalog: {e}")))?;
    let id = (inner.max_id, 0);
    inner.max_id += 1;
    let mut dict = Dictionary::new();
    dict.set(b"Type", Object::Name(b"Metadata".to_vec()));
    dict.set(b"Subtype", Object::Name(b"XML".to_vec()));
    let bytes = packet.as_bytes().to_vec();
    dict.set(b"Length", Object::Integer(bytes.len() as i64));
    inner
        .objects
        .insert(id, Object::Stream(lopdf::Stream::new(dict, bytes)));
    catalog.set(b"Metadata", Object::Reference(id));
    Ok(())
}
