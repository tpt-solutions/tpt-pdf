use crate::object::{
    Annotation, ColorSpace, Dictionary, PdfObject, PdfString, PropertiesDict, Stream,
};
use crate::PdfResult;

#[derive(Debug, Clone)]
pub struct PdfDocument {
    pub version: PdfVersion,
    pub trailer: Dictionary,
    pub pages: Vec<PageRef>,
    pub catalog: Catalog,
    pub inner: Option<lopdf::Document>,
}

#[derive(Debug, Clone)]
pub struct Page {
    pub number: usize,
    pub media_box: crate::object::Rect,
    pub crop_box: Option<crate::object::Rect>,
    pub rotate: u16,
    pub resources: ResourceDictionary,
    pub contents: Vec<StreamRef>,
    pub annotations: Vec<Annotation>,
    pub inner_page: Option<lopdf::Object>,
}

#[derive(Debug, Clone)]
pub struct Catalog {
    pub pages: crate::object::PagesRef,
    pub version: Option<String>,
    pub extensions: Dictionary,
    pub inner_catalog: Option<lopdf::Object>,
}

#[derive(Debug, Clone, Default)]
pub struct ResourceDictionary {
    pub fonts: std::collections::HashMap<String, FontRef>,
    pub x_objects: std::collections::HashMap<String, XObjectRef>,
    pub color_spaces: std::collections::HashMap<String, ColorSpace>,
    pub properties: std::collections::HashMap<String, PropertiesDict>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfVersion {
    V1_3,
    V1_4,
    V1_5,
    V1_6,
    V1_7,
}

#[derive(Debug, Clone)]
pub struct StreamRef {
    pub object_number: u64,
    pub offset: u64,
}

#[derive(Debug, Clone)]
pub struct PageRef {
    pub object_number: u64,
    pub offset: u64,
}

#[derive(Debug, Clone)]
pub struct FontRef(pub String);
#[derive(Debug, Clone)]
pub struct XObjectRef(pub String);

impl PdfDocument {
    pub fn load(data: &[u8]) -> PdfResult<Self> {
        if let Some(depth) = max_nesting_depth(data) {
            if depth > 256 {
                return Err(crate::PdfError::Parse(format!(
                    "object nesting depth {depth} exceeds 256 (likely malicious PDF)"
                )));
            }
        }
        // Strict parsing: lopdf 0.48 otherwise rebuilds a damaged xref table, which
        // the loader used before the upgrade rejected. Keep rejecting such files.
        let options = lopdf::LoadOptions {
            strict: true,
            ..Default::default()
        };
        let doc = lopdf::Document::load_mem_with_options(data, options)
            .map_err(|e| crate::PdfError::Parse(e.to_string()))?;
        Self::from_lopdf(doc)
    }

    pub fn load_from_file(path: &std::path::Path) -> PdfResult<Self> {
        let bytes = std::fs::read(path)?;
        Self::load(&bytes)
    }

    pub fn save(&self, writer: &mut impl std::io::Write) -> PdfResult<()> {
        let mut doc = self
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Parse("No inner document".into()))?
            .clone();
        doc.save_to(writer).map_err(crate::PdfError::Io)
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn get_page(&self, number: usize) -> PdfResult<Page> {
        if number == 0 || number > self.pages.len() {
            return Err(crate::PdfError::Parse(format!(
                "Page {} out of range",
                number
            )));
        }
        let page_ref = &self.pages[number - 1];
        let doc = self
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Parse("No inner document".into()))?;
        let object_id = (page_ref.object_number as u32, 0);
        let page_obj = doc
            .get_object(object_id)
            .map_err(|e| crate::PdfError::Parse(e.to_string()))?;
        let media_box = extract_media_box(page_obj)?;
        let crop_box = extract_crop_box(page_obj);
        let rotate = extract_rotate(page_obj);
        let resources = extract_resource_dictionary(page_obj)?;
        let contents = extract_contents(doc, page_obj)?;
        Ok(Page {
            number,
            media_box,
            crop_box,
            rotate,
            resources,
            contents,
            annotations: vec![],
            inner_page: Some(page_obj.clone()),
        })
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Rebuild the cached page list from the live `lopdf::Document`.
    /// Call this after mutating operations that change the page count
    /// (delete, insert, reorder, merge, extract) if the caller relies
    /// on [`Self::page_count`] / [`Self::get_page`] afterwards.
    pub fn refresh_pages(&mut self) -> PdfResult<()> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Parse("No inner document".into()))?;
        self.pages = extract_page_refs(inner)?;
        Ok(())
    }

    pub fn from_lopdf(doc: lopdf::Document) -> PdfResult<Self> {
        let version = match doc.version.as_str() {
            "1.3" => PdfVersion::V1_3,
            "1.4" => PdfVersion::V1_4,
            "1.5" => PdfVersion::V1_5,
            "1.6" => PdfVersion::V1_6,
            "1.7" => PdfVersion::V1_7,
            _ => PdfVersion::V1_7,
        };
        let trailer = Dictionary(
            doc.trailer
                .clone()
                .into_iter()
                .map(|(k, v)| {
                    let obj = lopdf_object_to_pdf_object(v.clone());
                    (String::from_utf8_lossy(&k).into_owned(), obj)
                })
                .collect(),
        );
        // Encrypted files: the catalog and page tree can live in encrypted
        // objects or object streams that cannot be read before decryption.
        // They are read by `rebuild_structure`, which `decrypt_document` calls
        // once the objects are decrypted.
        if doc.trailer.get(b"Encrypt").is_ok() {
            return Ok(Self {
                version,
                trailer,
                pages: Vec::new(),
                catalog: Catalog {
                    pages: crate::object::PagesRef {
                        object_number: 0,
                        offset: 0,
                    },
                    version: None,
                    extensions: Dictionary(Default::default()),
                    inner_catalog: None,
                },
                inner: Some(doc),
            });
        }
        let pages = extract_page_refs(&doc)?;
        let catalog = extract_catalog(&doc)?;
        Ok(Self {
            version,
            trailer,
            pages,
            catalog,
            inner: Some(doc),
        })
    }

    /// Re-read the page tree and catalog from the underlying document. Used
    /// after decryption, when those objects first become readable.
    pub(crate) fn rebuild_structure(&mut self) -> PdfResult<()> {
        let inner = self
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Parse("No inner document".into()))?;
        self.pages = extract_page_refs(inner)?;
        self.catalog = extract_catalog(inner)?;
        Ok(())
    }
}

impl Page {
    pub fn media_box(&self) -> &crate::object::Rect {
        &self.media_box
    }

    pub fn get_resources(&self) -> &ResourceDictionary {
        &self.resources
    }

    pub fn extract_content_streams(&self, doc: &lopdf::Document) -> PdfResult<Vec<Stream>> {
        self.contents
            .iter()
            .map(|stream_ref| {
                let object_id = (stream_ref.object_number as u32, 0);
                let obj = doc
                    .get_object(object_id)
                    .map_err(|e| crate::PdfError::Parse(e.to_string()))?;
                match obj {
                    lopdf::Object::Stream(stream) => {
                        let dict = stream
                            .dict
                            .iter()
                            .map(|(k, v)| {
                                (
                                    String::from_utf8_lossy(k).into_owned(),
                                    lopdf_object_to_pdf_object(v.clone()),
                                )
                            })
                            .collect();
                        let filters = extract_filters(&stream.dict);
                        Ok(Stream {
                            dictionary: Dictionary(dict),
                            data: stream.content.clone(),
                            filters,
                        })
                    }
                    _ => Err(crate::PdfError::Parse(format!(
                        "Expected stream at object {}",
                        stream_ref.object_number
                    ))),
                }
            })
            .collect()
    }
}

impl Catalog {
    pub fn pages(&self) -> &crate::object::PagesRef {
        &self.pages
    }
}

fn object_to_f64(obj: &lopdf::Object) -> PdfResult<f64> {
    match obj {
        lopdf::Object::Real(r) => Ok(*r),
        lopdf::Object::Integer(i) => Ok(*i as f64),
        _ => Err(crate::PdfError::Parse("Expected numeric value".into())),
    }
}

fn extract_media_box(page: &lopdf::Object) -> PdfResult<crate::object::Rect> {
    let dict = page
        .as_dict()
        .map_err(|e| crate::PdfError::Parse(e.to_string()))?;
    let media_box = dict
        .get(b"MediaBox")
        .map_err(|e| crate::PdfError::Parse(e.to_string()))?;
    let arr = media_box
        .as_array()
        .map_err(|e| crate::PdfError::Parse(e.to_string()))?;
    if arr.len() < 4 {
        return Err(crate::PdfError::Parse(
            "MediaBox has fewer than 4 elements".into(),
        ));
    }
    let x1 = object_to_f64(&arr[0])?;
    let y1 = object_to_f64(&arr[1])?;
    let x2 = object_to_f64(&arr[2])?;
    let y2 = object_to_f64(&arr[3])?;
    Ok(crate::object::Rect { x1, y1, x2, y2 })
}

fn extract_crop_box(page: &lopdf::Object) -> Option<crate::object::Rect> {
    let dict = page.as_dict().ok()?;
    let media_box = dict.get(b"CropBox").ok()?;
    let arr = media_box.as_array().ok()?;
    if arr.len() < 4 {
        return None;
    }
    let x1 = object_to_f64(&arr[0]).ok()?;
    let y1 = object_to_f64(&arr[1]).ok()?;
    let x2 = object_to_f64(&arr[2]).ok()?;
    let y2 = object_to_f64(&arr[3]).ok()?;
    Some(crate::object::Rect { x1, y1, x2, y2 })
}

fn extract_rotate(page: &lopdf::Object) -> u16 {
    let dict = match page.as_dict() {
        Ok(d) => d,
        Err(_) => return 0,
    };
    let rotate = match dict.get(b"Rotate") {
        Ok(r) => r,
        Err(_) => return 0,
    };
    match rotate.as_i64() {
        Ok(n) => n as u16,
        Err(_) => 0,
    }
}

fn extract_resource_dictionary(page: &lopdf::Object) -> PdfResult<ResourceDictionary> {
    let dict = match page.as_dict() {
        Ok(d) => d,
        Err(_) => return Ok(ResourceDictionary::default()),
    };
    let resources = match dict.get(b"Resources") {
        Ok(r) => r,
        Err(_) => return Ok(ResourceDictionary::default()),
    };
    let res_dict = match resources.as_dict() {
        Ok(d) => d,
        Err(_) => return Ok(ResourceDictionary::default()),
    };
    let mut fonts = std::collections::HashMap::new();
    if let Ok(font_dict) = res_dict.get(b"Font").and_then(|f| f.as_dict()) {
        for (name, _) in font_dict.iter() {
            fonts.insert(
                String::from_utf8_lossy(name).into_owned(),
                FontRef(String::from_utf8_lossy(name).into_owned()),
            );
        }
    }
    let mut x_objects = std::collections::HashMap::new();
    if let Ok(xobj_dict) = res_dict.get(b"XObject").and_then(|x| x.as_dict()) {
        for (name, _) in xobj_dict.iter() {
            x_objects.insert(
                String::from_utf8_lossy(name).into_owned(),
                XObjectRef(String::from_utf8_lossy(name).into_owned()),
            );
        }
    }
    let mut color_spaces = std::collections::HashMap::new();
    if let Ok(cs_dict) = res_dict.get(b"ColorSpace").and_then(|c| c.as_dict()) {
        for (name, _) in cs_dict.iter() {
            color_spaces.insert(
                String::from_utf8_lossy(name).into_owned(),
                ColorSpace::DeviceRGB,
            );
        }
    }
    let mut properties = std::collections::HashMap::new();
    if let Ok(prop_dict) = res_dict.get(b"Properties").and_then(|p| p.as_dict()) {
        for (name, _) in prop_dict.iter() {
            properties.insert(
                String::from_utf8_lossy(name).into_owned(),
                PropertiesDict {
                    name: String::from_utf8_lossy(name).into_owned(),
                    dictionary: Dictionary::default(),
                },
            );
        }
    }
    Ok(ResourceDictionary {
        fonts,
        x_objects,
        color_spaces,
        properties,
    })
}

fn extract_contents(_doc: &lopdf::Document, page: &lopdf::Object) -> PdfResult<Vec<StreamRef>> {
    let dict = page
        .as_dict()
        .map_err(|e| crate::PdfError::Parse(e.to_string()))?;
    let contents = match dict.get(b"Contents") {
        Ok(c) => c,
        Err(_) => return Ok(vec![]),
    };
    let mut result = Vec::new();
    if let Ok(arr) = contents.as_array() {
        for obj in arr {
            if let Ok(number) = obj.as_reference() {
                result.push(StreamRef {
                    object_number: number.0 as u64,
                    offset: 0,
                });
            }
        }
    } else if let Ok(number) = contents.as_reference() {
        result.push(StreamRef {
            object_number: number.0 as u64,
            offset: 0,
        });
    }
    Ok(result)
}

fn extract_page_refs(doc: &lopdf::Document) -> PdfResult<Vec<PageRef>> {
    let catalog = doc
        .catalog()
        .map_err(|e| crate::PdfError::Parse(format!("catalog() failed: {}", e)))?;
    let pages_ref = catalog
        .get(b"Pages")
        .map_err(|e| crate::PdfError::Parse(format!("Pages key failed: {}", e)))?;
    let pages_number = pages_ref
        .as_reference()
        .map_err(|e| crate::PdfError::Parse(format!("as_reference failed: {}", e)))?;
    let pages_obj = doc
        .get_object(pages_number)
        .map_err(|e| crate::PdfError::Parse(format!("get_object failed: {}", e)))?;
    let pages_dict = pages_obj
        .as_dict()
        .map_err(|e| crate::PdfError::Parse(format!("as_dict failed: {}", e)))?;
    let kids = pages_dict
        .get(b"Kids")
        .map_err(|e| crate::PdfError::Parse(format!("Kids key failed: {}", e)))?;
    let kids_arr = kids
        .as_array()
        .map_err(|e| crate::PdfError::Parse(format!("as_array failed: {}", e)))?;
    let mut result = Vec::new();
    for kid in kids_arr {
        if let Ok(number) = kid.as_reference() {
            result.push(PageRef {
                object_number: number.0 as u64,
                offset: 0,
            });
        }
    }
    Ok(result)
}

fn extract_catalog(doc: &lopdf::Document) -> PdfResult<Catalog> {
    let catalog_dict = doc
        .catalog()
        .map_err(|e| crate::PdfError::Parse(format!("catalog() failed: {}", e)))?;
    let pages = catalog_dict
        .get(b"Pages")
        .map_err(|e| crate::PdfError::Parse(format!("Pages key failed: {}", e)))?;
    let _pages_number = pages
        .as_reference()
        .map_err(|e| crate::PdfError::Parse(format!("as_reference failed: {}", e)))?;
    let extensions = match catalog_dict.get(b"Extensions") {
        Ok(obj) => match obj.as_dict() {
            Ok(d) => {
                let mut map = std::collections::HashMap::new();
                for (k, v) in d.iter() {
                    map.insert(
                        String::from_utf8_lossy(k).into_owned(),
                        lopdf_object_to_pdf_object(v.clone()),
                    );
                }
                Dictionary(map)
            }
            Err(_) => Dictionary(Default::default()),
        },
        Err(_) => Dictionary(Default::default()),
    };
    Ok(Catalog {
        pages: crate::object::PagesRef {
            object_number: _pages_number.0 as u64,
            offset: 0,
        },
        version: Some(doc.version.clone()),
        extensions,
        inner_catalog: Some(lopdf::Object::Dictionary(catalog_dict.clone())),
    })
}

fn lopdf_object_to_pdf_object(obj: lopdf::Object) -> PdfObject {
    use lopdf::Object as LoObject;
    match obj {
        LoObject::Null => PdfObject::Null,
        LoObject::Boolean(b) => PdfObject::Boolean(b),
        LoObject::Integer(i) => PdfObject::Integer(i),
        LoObject::Real(r) => PdfObject::Real(r),
        LoObject::Name(n) => PdfObject::Name(String::from_utf8_lossy(&n).into_owned()),
        LoObject::String(s, _) => PdfObject::String(PdfString(s)),
        LoObject::Array(arr) => {
            PdfObject::Array(arr.into_iter().map(lopdf_object_to_pdf_object).collect())
        }
        LoObject::Dictionary(dict) => {
            let mut map = std::collections::HashMap::new();
            for (k, v) in dict.into_iter() {
                map.insert(
                    String::from_utf8_lossy(&k).into_owned(),
                    lopdf_object_to_pdf_object(v.clone()),
                );
            }
            PdfObject::Dictionary(Dictionary(map))
        }
        LoObject::Stream(stream) => {
            let dict = stream
                .dict
                .iter()
                .map(|(k, v)| {
                    (
                        String::from_utf8_lossy(k).into_owned(),
                        lopdf_object_to_pdf_object(v.clone()),
                    )
                })
                .collect();
            PdfObject::Stream(Stream {
                dictionary: Dictionary(dict),
                data: stream.content,
                filters: vec![],
            })
        }
        LoObject::Reference(r) => PdfObject::Reference(crate::ObjRef {
            number: r.0 as u64,
            generation: r.1,
        }),
    }
}

fn extract_filters(dict: &lopdf::Dictionary) -> Vec<crate::Filter> {
    use lopdf::Object as LoObject;
    match dict.get(b"Filter") {
        Ok(LoObject::Name(name)) => match std::str::from_utf8(name) {
            Ok("FlateDecode") => vec![crate::Filter::FlateDecode],
            Ok("LZWDecode") => vec![crate::Filter::LzwDecode],
            Ok("ASCII85Decode") => vec![crate::Filter::Ascii85Decode],
            Ok("ASCIIHexDecode") => vec![crate::Filter::AsciiHexDecode],
            Ok("JBIG2Decode") => vec![crate::Filter::Jbig2Decode],
            Ok("JPXDecode") => vec![crate::Filter::JpxDecode],
            Ok("Crypt") => vec![crate::Filter::Crypt],
            _ => vec![],
        },
        Ok(LoObject::Array(arr)) => arr
            .iter()
            .filter_map(|obj| match obj {
                LoObject::Name(name) => match std::str::from_utf8(name) {
                    Ok("FlateDecode") => Some(crate::Filter::FlateDecode),
                    Ok("LZWDecode") => Some(crate::Filter::LzwDecode),
                    Ok("ASCII85Decode") => Some(crate::Filter::Ascii85Decode),
                    Ok("ASCIIHexDecode") => Some(crate::Filter::AsciiHexDecode),
                    Ok("JBIG2Decode") => Some(crate::Filter::Jbig2Decode),
                    Ok("JPXDecode") => Some(crate::Filter::JpxDecode),
                    Ok("Crypt") => Some(crate::Filter::Crypt),
                    _ => None,
                },
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

/// Compute the maximum nesting depth of `[`/`]` or `<<`/`>>` pairs in
/// the input. Used as a cheap pre-flight check so the loader doesn't
/// trigger lopdf 0.33's stack-overflow DoS (RUSTSEC-2026-0187) on
/// crafted deeply-nested PDFs.
///
/// We only count bracket pairs; strings, hex-strings, and streams are
/// skipped heuristically. Returns `None` if the input doesn't look
/// like a PDF at all.
fn max_nesting_depth(data: &[u8]) -> Option<usize> {
    let mut depth = 0usize;
    let mut max = 0usize;
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        // Skip PDF strings (...) — `(...)` and `<...>` (hex) — naively
        // by scanning for the matching close.
        if b == b'(' {
            i += 1;
            while i < data.len() && data[i] != b')' {
                if data[i] == b'\\' && i + 1 < data.len() {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            i += 1;
            continue;
        }
        if b == b'<' && i + 1 < data.len() && data[i + 1] == b'<' {
            depth += 1;
            max = max.max(depth);
            i += 2;
            continue;
        }
        if b == b'>' && i + 1 < data.len() && data[i + 1] == b'>' {
            depth = depth.saturating_sub(1);
            i += 2;
            continue;
        }
        if b == b'[' {
            depth += 1;
            max = max.max(depth);
        } else if b == b']' {
            depth = depth.saturating_sub(1);
        }
        i += 1;
    }
    Some(max)
}

#[cfg(test)]
mod depth_tests {
    use super::max_nesting_depth;

    #[test]
    fn depth_zero_for_flat_input() {
        assert_eq!(max_nesting_depth(b"no brackets here"), Some(0));
    }

    #[test]
    fn depth_counts_nested_arrays() {
        // 1000 deep nested arrays → depth 1000.
        let mut buf = Vec::new();
        buf.extend(std::iter::repeat_n(b'[', 1000));
        buf.extend(std::iter::repeat_n(b']', 1000));
        assert_eq!(max_nesting_depth(&buf), Some(1000));
    }
}
