//! Document metadata: read and write the standard `/Info` dictionary
//! and XMP packet.
//!
//! The `/Info` dictionary is the canonical place for the human-readable
//! fields (Title / Author / Subject / Keywords / Creator / Producer /
//! CreationDate / ModDate). XMP is the metadata packet (`/Metadata`
//! in the catalog) — a separate, RDF/XML stream that downstream tools
//! (Spotlight, Adobe Bridge) prefer.
//!
//! Read and write are kept separate: [`DocumentInfo::from_document`]
//! returns a typed view; [`set_metadata`] replaces the fields. There's
//! no incremental "patch one field" path because the trait surface
//! would be larger than the use case warrants; callers can read,
//! mutate, and write back via a single call.

use lopdf::{Object, StringFormat};
use std::collections::BTreeMap;

use crate::error::{PdfError, PdfResult};
use crate::PdfDocument;

/// Typed view of the standard document metadata fields. Fields are
/// `Option<String>` because PDF doesn't require any of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentInfo {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub creation_date: Option<String>,
    pub mod_date: Option<String>,
}

impl DocumentInfo {
    /// Read metadata from a PDF document's `/Info` dictionary.
    pub fn from_document(doc: &PdfDocument) -> PdfResult<Self> {
        let inner = doc
            .inner
            .as_ref()
            .ok_or_else(|| PdfError::Parse("no inner document".into()))?;

        let info_id = match inner.trailer.get(b"Info") {
            Ok(Object::Reference(r)) => *r,
            _ => return Ok(Self::default()),
        };
        let info_dict = inner
            .get_object(info_id)
            .map_err(|e| PdfError::Parse(format!("get Info object: {e}")))?;
        let dict = match info_dict {
            Object::Dictionary(d) => d,
            other => {
                return Err(PdfError::Parse(format!(
                    "Info is not a dictionary: {other:?}"
                )))
            }
        };
        Ok(Self {
            title: get_string(dict, "Title"),
            author: get_string(dict, "Author"),
            subject: get_string(dict, "Subject"),
            keywords: get_string(dict, "Keywords"),
            creator: get_string(dict, "Creator"),
            producer: get_string(dict, "Producer"),
            creation_date: get_string(dict, "CreationDate"),
            mod_date: get_string(dict, "ModDate"),
        })
    }

    /// Build a `/Info` dictionary from this view.
    pub fn to_info_dict(&self) -> lopdf::Dictionary {
        let mut d = lopdf::Dictionary::new();
        put_optional(&mut d, "Title", &self.title);
        put_optional(&mut d, "Author", &self.author);
        put_optional(&mut d, "Subject", &self.subject);
        put_optional(&mut d, "Keywords", &self.keywords);
        put_optional(&mut d, "Creator", &self.creator);
        put_optional(&mut d, "Producer", &self.producer);
        put_optional(&mut d, "CreationDate", &self.creation_date);
        put_optional(&mut d, "ModDate", &self.mod_date);
        d
    }
}

fn get_string(dict: &lopdf::Dictionary, key: &str) -> Option<String> {
    match dict.get(key.as_bytes()) {
        Ok(Object::String(bytes, _)) => Some(String::from_utf8_lossy(bytes).into_owned()),
        Ok(Object::Name(n)) => Some(String::from_utf8_lossy(n).into_owned()),
        _ => None,
    }
}

fn put_optional(d: &mut lopdf::Dictionary, key: &str, value: &Option<String>) {
    if let Some(v) = value.as_ref() {
        d.set(
            key.as_bytes().to_vec(),
            Object::String(v.clone().into(), StringFormat::Literal),
        );
    }
}

/// Replace the `/Info` dictionary in `doc` with `info`. If the trailer
/// has no `/Info` reference yet, one is created. Returns `Ok(())` on
/// success.
pub fn set_metadata(doc: &mut PdfDocument, info: &DocumentInfo) -> PdfResult<()> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let dict = info.to_info_dict();
    let info_id = match inner.trailer.get(b"Info") {
        Ok(Object::Reference(r)) => *r,
        _ => inner.add_object(dict.clone()),
    };
    // Overwrite the existing object, in case some fields were removed.
    inner.objects.insert(info_id, Object::Dictionary(dict));
    inner.trailer.set(b"Info", Object::Reference(info_id));
    Ok(())
}

// ----------------------------------------------------------------
// XMP packet (read-only)
// ----------------------------------------------------------------

/// A tiny XMP reader. PDF stores XMP as an XML stream referenced from
/// `/Catalog / Metadata`. We surface the raw packet plus a flat
/// `namespace:field → value` view since those are the fields most
/// callers want; richer RDF parsing is left to the caller.
#[derive(Debug, Clone)]
pub struct XmpPacket {
    pub raw: String,
    pub fields: BTreeMap<String, String>,
}

impl XmpPacket {
    /// Read the XMP packet from the document's catalog `/Metadata`.
    /// Returns `Ok(None)` if no XMP is present.
    pub fn from_document(doc: &PdfDocument) -> PdfResult<Option<Self>> {
        let inner = doc
            .inner
            .as_ref()
            .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
        let catalog_id = match inner.trailer.get(b"Root") {
            Ok(Object::Reference(r)) => *r,
            _ => return Ok(None),
        };
        let catalog = inner
            .get_object(catalog_id)
            .map_err(|e| PdfError::Parse(format!("get catalog: {e}")))?;
        let catalog_dict = match catalog {
            Object::Dictionary(d) => d,
            _ => return Ok(None),
        };
        let metadata_id = match catalog_dict.get(b"Metadata") {
            Ok(Object::Reference(r)) => *r,
            _ => return Ok(None),
        };
        let stream = inner
            .get_object(metadata_id)
            .map_err(|e| PdfError::Parse(format!("get Metadata object: {e}")))?;
        let bytes = match stream {
            Object::Stream(s) => s.content.clone(),
            _ => return Ok(None),
        };
        let raw = String::from_utf8_lossy(&bytes).into_owned();
        let fields = parse_xmp_fields(&raw);
        Ok(Some(Self { raw, fields }))
    }

    /// Look up a field by `<namespace>:<field>` (e.g. `"dc:title"`).
    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }
}

/// Extract a flat `namespace:field → value` view from an XMP packet.
/// Only handles the simple `<ns:field>value</ns:field>` pattern — good
/// enough for `dc:*`, `xmp:*`, `pdf:*`, `pdfaid:*`, `pdfuaid:*`.
fn parse_xmp_fields(packet: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let re = regex_lite();
    for cap in re.captures_iter(packet) {
        let tag = &cap[1];
        let value = &cap[2]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&apos;", "'");
        out.insert(tag.to_string(), value.to_string());
    }
    out
}

/// Tiny regex that captures `<ns:field ...>value</ns:field>`. Cached
/// in a `OnceLock` so the same compiled regex is reused across calls.
fn regex_lite() -> &'static regex::Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r"<([a-zA-Z][\w-]*:[a-zA-Z][\w-]*)[^>]*>([^<]*)</[a-zA-Z][\w-]*:[a-zA-Z][\w-]*>",
        )
        .expect("XMP regex")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PdfDocument;

    fn make_minimal() -> Vec<u8> {
        // A 1-page PDF with no metadata, written via lopdf.
        let mut doc = lopdf::Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let page_id = doc.new_object_id();
        let content_id = doc.new_object_id();

        doc.objects.insert(
            pages_id,
            Object::Dictionary({
                let mut d = lopdf::Dictionary::new();
                d.set("Type", Object::Name(b"Pages".to_vec()));
                d.set("Count", Object::Integer(1));
                d.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
                d
            }),
        );
        doc.objects.insert(
            page_id,
            Object::Dictionary({
                let mut d = lopdf::Dictionary::new();
                d.set("Type", Object::Name(b"Page".to_vec()));
                d.set("Parent", Object::Reference(pages_id));
                d.set(
                    "MediaBox",
                    Object::Array(vec![
                        Object::Integer(0),
                        Object::Integer(0),
                        Object::Integer(612),
                        Object::Integer(792),
                    ]),
                );
                d.set("Contents", Object::Reference(content_id));
                d
            }),
        );
        doc.objects.insert(
            content_id,
            Object::Stream(lopdf::Stream::new(
                lopdf::Dictionary::new(),
                b"BT ET".to_vec(),
            )),
        );
        let catalog_id = doc.new_object_id();
        doc.objects.insert(
            catalog_id,
            Object::Dictionary({
                let mut d = lopdf::Dictionary::new();
                d.set("Type", Object::Name(b"Catalog".to_vec()));
                d.set("Pages", Object::Reference(pages_id));
                d
            }),
        );
        doc.trailer.set("Root", Object::Reference(catalog_id));
        let tmp = tempfile::Builder::new()
            .suffix(".pdf")
            .tempfile()
            .expect("tempfile");
        doc.save(tmp.path()).expect("save");
        std::fs::read(tmp.path()).expect("read")
    }

    #[test]
    fn empty_info_returns_default() {
        let bytes = make_minimal();
        let doc = PdfDocument::load(&bytes).unwrap();
        let info = DocumentInfo::from_document(&doc).unwrap();
        assert_eq!(info, DocumentInfo::default());
    }

    #[test]
    fn set_and_round_trip_metadata() {
        let bytes = make_minimal();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let info = DocumentInfo {
            title: Some("Hello".into()),
            author: Some("Me".into()),
            keywords: Some("k1, k2".into()),
            ..Default::default()
        };
        set_metadata(&mut doc, &info).unwrap();

        let round = DocumentInfo::from_document(&doc).unwrap();
        assert_eq!(round.title.as_deref(), Some("Hello"));
        assert_eq!(round.author.as_deref(), Some("Me"));
        assert_eq!(round.keywords.as_deref(), Some("k1, k2"));
        assert!(round.creator.is_none());
    }

    #[test]
    fn set_metadata_replaces_previous_values() {
        let bytes = make_minimal();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        set_metadata(
            &mut doc,
            &DocumentInfo {
                title: Some("Old".into()),
                author: Some("Old Author".into()),
                ..Default::default()
            },
        )
        .unwrap();
        // Re-set without `author` — should clear it.
        set_metadata(
            &mut doc,
            &DocumentInfo {
                title: Some("New".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let round = DocumentInfo::from_document(&doc).unwrap();
        assert_eq!(round.title.as_deref(), Some("New"));
        assert!(round.author.is_none());
    }

    #[test]
    fn xmp_packet_returns_none_when_absent() {
        let bytes = make_minimal();
        let doc = PdfDocument::load(&bytes).unwrap();
        let xmp = XmpPacket::from_document(&doc).unwrap();
        assert!(xmp.is_none());
    }

    #[test]
    fn parse_xmp_fields_extracts_simple_pairs() {
        let packet = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
        <x:xmpmeta xmlns:x="adobe:ns:meta/">
          <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description rdf:about=""
              xmlns:dc="http://purl.org/dc/elements/1.1/"
              xmlns:xmp="http://ns.adobe.com/xap/1.0/">
              <dc:title>My Document</dc:title>
              <xmp:CreatorTool>rust</xmp:CreatorTool>
            </rdf:Description>
          </rdf:RDF>
        </x:xmpmeta>"#;
        let fields = parse_xmp_fields(packet);
        assert_eq!(
            fields.get("dc:title").map(String::as_str),
            Some("My Document")
        );
        assert_eq!(
            fields.get("xmp:CreatorTool").map(String::as_str),
            Some("rust")
        );
    }
}
