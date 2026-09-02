use tpt_pdf_core::PdfDocument;

use crate::PdfResult;

#[derive(Debug, Clone)]
pub struct FontMatch {
    pub name: String,
    pub subtype: Option<String>,
    pub encoding: Option<String>,
    pub embedded: bool,
    pub is_standard_14: bool,
}

const STANDARD_14: &[&str] = &[
    "Times-Roman", "Times-Bold", "Times-Italic", "Times-BoldItalic",
    "Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Helvetica-BoldOblique",
    "Courier", "Courier-Bold", "Courier-Oblique", "Courier-BoldOblique",
    "Symbol", "ZapfDingbats",
];

pub fn identify(doc: &PdfDocument) -> PdfResult<Vec<FontMatch>> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))?;
    let mut out = Vec::new();
    let page_objs: Vec<_> = inner
        .page_iter()
        .collect();
    for page_id in page_objs {
        let fonts = inner.get_page_fonts(page_id);
        for (name_bytes, dict) in fonts {
            let name = String::from_utf8_lossy(&name_bytes).into_owned();
            let subtype = dict
                .get(b"Subtype")
                .ok()
                .and_then(|o| match o {
                    lopdf::Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
                    _ => None,
                });
            let encoding = dict
                .get(b"Encoding")
                .ok()
                .and_then(|o| match o {
                    lopdf::Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
                    _ => None,
                });
            let embedded = dict.has(b"FontDescriptor")
                || dict.has(b"FontFile")
                || dict.has(b"FontFile2")
                || dict.has(b"FontFile3");
            let base_font = dict
                .get(b"BaseFont")
                .ok()
                .and_then(|o| match o {
                    lopdf::Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
                    _ => None,
                })
                .unwrap_or_else(|| name.clone());
            let is_standard_14 = STANDARD_14.contains(&base_font.trim_start_matches('/').trim());
            out.push(FontMatch {
                name,
                subtype,
                encoding,
                embedded,
                is_standard_14,
            });
        }
    }
    Ok(out)
}
