use lopdf::{Dictionary, Object, ObjectId};
use tpt_pdf_core::PdfDocument;

use crate::PdfResult;

#[derive(Debug, Clone)]
pub struct TextWatermark {
    pub text: String,
    pub opacity: f64,
    pub font_size: f64,
    pub rotation_degrees: f64,
    /// 0.0..1.0 horizontal, 0.0..1.0 vertical
    pub position: (f64, f64),
}

impl Default for TextWatermark {
    fn default() -> Self {
        Self {
            text: "DRAFT".to_string(),
            opacity: 0.3,
            font_size: 72.0,
            rotation_degrees: 45.0,
            position: (0.5, 0.5),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImageWatermark {
    pub width_pts: f64,
    pub height_pts: f64,
    pub png_bytes: Vec<u8>,
    pub opacity: f64,
    pub position: (f64, f64),
}

#[derive(Debug, Clone, Copy)]
pub struct BatesConfig {
    pub prefix: &'static str,
    pub start: u64,
    pub digits: usize,
    pub position: BatesPosition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatesPosition {
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
}

fn inner_mut(doc: &mut PdfDocument) -> PdfResult<&mut lopdf::Document> {
    doc.inner
        .as_mut()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))
}

fn pages_root_id(doc: &lopdf::Document) -> PdfResult<ObjectId> {
    let catalog = doc
        .catalog()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("catalog: {e}")))?;
    let pages_ref = catalog
        .get(b"Pages")
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Pages: {e}")))?;
    pages_ref
        .as_reference()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Pages not a ref: {e}")))
}

fn page_ids(doc: &lopdf::Document) -> PdfResult<Vec<ObjectId>> {
    let pages_id = pages_root_id(doc)?;
    let pages_dict = doc
        .get_dictionary(pages_id)
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("pages dict: {e}")))?;
    let kids = pages_dict
        .get(b"Kids")
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Kids: {e}")))?;
    let arr = kids
        .as_array()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Kids not array: {e}")))?;
    Ok(arr.iter().filter_map(|o| o.as_reference().ok()).collect())
}

fn media_box_of_page(doc: &lopdf::Document, page_id: ObjectId) -> PdfResult<(f64, f64, f64, f64)> {
    let dict = doc
        .get_dictionary(page_id)
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("page dict: {e}")))?;
    let mb = match dict.get(b"MediaBox") {
        Ok(o) => o,
        Err(_) => return Err(tpt_pdf_core::PdfError::Parse("page missing /MediaBox".into())),
    };
    let arr = mb
        .as_array()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("MediaBox: {e}")))?;
    if arr.len() != 4 {
        return Err(tpt_pdf_core::PdfError::Parse(
            "MediaBox must have 4 elements".into(),
        ));
    }
    let mut nums = [0.0_f64; 4];
    for (i, v) in arr.iter().enumerate() {
        nums[i] = match v {
            Object::Real(r) => *r as f64,
            Object::Integer(i) => *i as f64,
            _ => return Err(tpt_pdf_core::PdfError::Parse("MediaBox non-numeric".into())),
        };
    }
    Ok((nums[0], nums[1], nums[2], nums[3]))
}

fn append_to_page_content(
    doc: &mut lopdf::Document,
    page_id: ObjectId,
    extra_ops: String,
) -> PdfResult<()> {
    let dict = doc
        .get_dictionary_mut(page_id)
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("page dict: {e}")))?;
    let contents = dict
        .get(b"Contents")
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("Contents: {e}")))?;
    let existing_ids: Vec<ObjectId> = match contents {
        Object::Reference(id) => vec![*id],
        Object::Array(items) => items
            .iter()
            .filter_map(|o| o.as_reference().ok())
            .collect(),
        _ => return Err(tpt_pdf_core::PdfError::Parse("Contents not a ref/array".into())),
    };

    let combined = {
        let mut buf = Vec::new();
        for id in &existing_ids {
            if let Ok(Object::Stream(s)) = doc.get_object(*id) {
                buf.extend_from_slice(&s.content);
            }
        }
        buf.extend_from_slice(extra_ops.as_bytes());
        buf
    };
    let new_id = (doc.max_id, 0);
    doc.max_id += 1;
    let mut d = Dictionary::new();
    d.set(b"Length", Object::Integer(combined.len() as i64));
    doc.objects.insert(
        new_id,
        Object::Stream(lopdf::Stream::new(d, combined)),
    );
    if let Ok(dict) = doc.get_dictionary_mut(page_id) {
        dict.set(b"Contents", Object::Reference(new_id));
    }
    Ok(())
}

pub fn add_text(doc: &mut PdfDocument, wm: &TextWatermark) -> PdfResult<()> {
    let inner = inner_mut(doc)?;
    let page_objs = page_ids(inner)?;
    for page_id in &page_objs {
        let (mx, my, mx2, my2) = media_box_of_page(inner, *page_id)?;
        let page_w = (mx2 - mx).abs();
        let page_h = (my2 - my).abs();
        let cx = mx + wm.position.0 * page_w;
        let cy = my + wm.position.1 * page_h;
        let ops = format!(
            "q /GS1 gs /F1 {fs} Tf {rot} {cx} {cy} 1 0 0 1 Tm ({text}) Tj Q\n",
            gs = 1,
            fs = wm.font_size,
            rot = wm.rotation_degrees,
            cx = cx,
            cy = cy,
            text = pdf_string_escape(&wm.text),
        );
        // GState setup for opacity, added as a new ExtGState if missing.
        ensure_gs_opacity(inner, *page_id, wm.opacity)?;
        let _ = page_w;
        let _ = page_h;
        append_to_page_content(inner, *page_id, ops)?;
    }
    Ok(())
}

pub fn add_image(doc: &mut PdfDocument, wm: &ImageWatermark) -> PdfResult<()> {
    let inner = inner_mut(doc)?;
    let page_objs = page_ids(inner)?;
    let xobject_id = (inner.max_id, 0);
    inner.max_id += 1;
    let mut dict = Dictionary::new();
    dict.set(b"Type", Object::Name(b"XObject".to_vec()));
    dict.set(b"Subtype", Object::Name(b"Image".to_vec()));
    dict.set(b"Width", Object::Integer(1));
    dict.set(b"Height", Object::Integer(1));
    dict.set(b"BitsPerComponent", Object::Integer(8));
    dict.set(b"ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    dict.set(
        b"Filter",
        Object::Name(b"FlateDecode".to_vec()),
    );
    inner.objects.insert(
        xobject_id,
        Object::Stream(lopdf::Stream::new(dict, wm.png_bytes.clone())),
    );
    for page_id in &page_objs {
        let (mx, my, mx2, my2) = media_box_of_page(inner, *page_id)?;
        let page_w = (mx2 - mx).abs();
        let page_h = (my2 - my).abs();
        let x = mx + wm.position.0 * page_w;
        let y = my + wm.position.1 * page_h;
        let ops = format!(
            "q {w} 0 0 {h} {x} {y} cm /Img{obj} Do Q\n",
            w = wm.width_pts,
            h = wm.height_pts,
            x = x,
            y = y,
            obj = xobject_id.0,
        );
        ensure_xobject_ref(inner, *page_id, format!("Img{}", xobject_id.0), xobject_id)?;
        append_to_page_content(inner, *page_id, ops)?;
    }
    Ok(())
}

pub fn add_bates(doc: &mut PdfDocument, cfg: BatesConfig) -> PdfResult<()> {
    let inner = inner_mut(doc)?;
    let page_objs = page_ids(inner)?;
    for (i, page_id) in page_objs.iter().enumerate() {
        let n = cfg.start + i as u64;
        let label = format!("{}{:0width$}", cfg.prefix, n, width = cfg.digits);
        let (mx, my, mx2, my2) = media_box_of_page(inner, *page_id)?;
        let page_w = (mx2 - mx).abs();
        let page_h = (my2 - my).abs();
        let (x, y, align) = match cfg.position {
            BatesPosition::BottomRight => (mx + page_w - 100.0, my + 18.0, 2),
            BatesPosition::BottomLeft => (mx + 18.0, my + 18.0, 0),
            BatesPosition::TopRight => (mx + page_w - 100.0, my + page_h - 24.0, 2),
            BatesPosition::TopLeft => (mx + 18.0, my + page_h - 24.0, 0),
        };
        let ops = format!(
            "q 0.4 g /F1 9 Tf {x} {y} Td ({label}) Tj Q\n",
            x = x,
            y = y,
            label = pdf_string_escape(&label),
        );
        let _ = align;
        append_to_page_content(inner, *page_id, ops)?;
    }
    Ok(())
}

fn ensure_gs_opacity(doc: &mut lopdf::Document, page_id: ObjectId, opacity: f64) -> PdfResult<()> {
    let gs_id = (doc.max_id, 0);
    doc.max_id += 1;
    let mut gs_dict = Dictionary::new();
    gs_dict.set(b"Type", Object::Name(b"ExtGState".to_vec()));
    gs_dict.set(b"ca", Object::Real(opacity as f32));
    gs_dict.set(b"CA", Object::Real(opacity as f32));
    let mut gs_stream_dict = Dictionary::new();
    gs_stream_dict.set(b"Type", Object::Name(b"ExtGState".to_vec()));
    gs_stream_dict.set(b"ca", Object::Real(opacity as f32));
    doc.objects.insert(gs_id, Object::Dictionary(gs_stream_dict));
    let page_dict = doc
        .get_dictionary_mut(page_id)
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("page dict: {e}")))?;
    let resources = ensure_dict_entry(page_dict, b"Resources")?;
    let ext_g_state = ensure_dict_entry(resources, b"ExtGState")?;
    ext_g_state.set(b"GS1", Object::Reference(gs_id));
    let _ = gs_dict;
    Ok(())
}

fn ensure_xobject_ref(
    doc: &mut lopdf::Document,
    page_id: ObjectId,
    name: String,
    xobject_id: ObjectId,
) -> PdfResult<()> {
    let page_dict = doc
        .get_dictionary_mut(page_id)
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("page dict: {e}")))?;
    let resources = ensure_dict_entry(page_dict, b"Resources")?;
    let xobjects = ensure_dict_entry(resources, b"XObject")?;
    xobjects.set(name.as_bytes(), Object::Reference(xobject_id));
    Ok(())
}

fn ensure_dict_entry<'a>(
    dict: &'a mut Dictionary,
    key: &[u8],
) -> PdfResult<&'a mut Dictionary> {
    if let Ok(existing) = dict.get(key) {
        if let Object::Dictionary(d) = existing {
            let mut owned = Dictionary::new();
            for (k, v) in d.iter() {
                owned.set(k.clone(), v.clone());
            }
            dict.set(key, Object::Dictionary(owned));
        }
    } else {
        dict.set(key, Object::Dictionary(Dictionary::new()));
    }
    let obj = dict
        .get_mut(key)
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("ensure_dict_entry: missing".into()))?;
    match obj {
        Object::Dictionary(d) => Ok(d),
        _ => Err(tpt_pdf_core::PdfError::Parse(
            "ensure_dict_entry: not a dict".into(),
        )),
    }
}

fn pdf_string_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}
