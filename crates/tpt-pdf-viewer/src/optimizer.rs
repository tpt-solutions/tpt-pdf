use std::io::Write;

use lopdf::{Object, ObjectId};
use tpt_pdf_core::PdfDocument;

use crate::PdfResult;

#[derive(Debug, Clone, Default)]
pub struct OptimizeStats {
    pub streams_recompressed: usize,
    pub bytes_before: usize,
    pub bytes_after: usize,
}

impl OptimizeStats {
    pub fn savings_pct(&self) -> f64 {
        if self.bytes_before == 0 {
            0.0
        } else {
            let saved = self.bytes_before as f64 - self.bytes_after as f64;
            (saved / self.bytes_before as f64) * 100.0
        }
    }
}

fn inner_mut(doc: &mut PdfDocument) -> PdfResult<&mut lopdf::Document> {
    doc.inner
        .as_mut()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))
}

pub fn optimize(doc: &mut PdfDocument) -> PdfResult<OptimizeStats> {
    let inner = inner_mut(doc)?;
    let mut stats = OptimizeStats::default();

    let object_ids: Vec<ObjectId> = inner.objects.keys().copied().collect();
    for id in object_ids {
        let (already_filtered, content_len) = match inner.objects.get(&id) {
            Some(Object::Stream(s)) => {
                let len = s.content.len();
                let filtered = s.dict.get(b"Filter").is_ok();
                (filtered, len)
            }
            _ => continue,
        };
        if already_filtered {
            continue;
        }
        let content = match inner.objects.get(&id) {
            Some(Object::Stream(s)) => s.content.clone(),
            _ => continue,
        };
        if content.is_empty() {
            continue;
        }
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder
            .write_all(&content)
            .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("deflate: {e}")))?;
        let compressed = encoder
            .finish()
            .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("deflate finish: {e}")))?;

        if compressed.len() < content.len() {
            stats.bytes_before += content_len;
            stats.bytes_after += compressed.len();
            stats.streams_recompressed += 1;
            if let Some(Object::Stream(stream)) = inner.objects.get_mut(&id) {
                stream.dict.set(b"Filter", Object::Name(b"FlateDecode".to_vec()));
                stream.dict.set(b"Length", Object::Integer(compressed.len() as i64));
                stream.content = compressed;
            }
        }
    }

    Ok(stats)
}

pub fn object_count(doc: &PdfDocument) -> usize {
    doc.inner.as_ref().map(|d| d.objects.len()).unwrap_or(0)
}

pub fn unused_objects(doc: &PdfDocument) -> Vec<ObjectId> {
    let inner = match doc.inner.as_ref() {
        Some(i) => i,
        None => return Vec::new(),
    };
    let mut referenced = std::collections::HashSet::new();
    for (_, obj) in inner.objects.iter() {
        match obj {
            Object::Reference(r) => {
                referenced.insert(*r);
            }
            Object::Array(items) => {
                for it in items {
                    if let Object::Reference(r) = it {
                        referenced.insert(*r);
                    }
                }
            }
            Object::Dictionary(d) => {
                for (_, v) in d.iter() {
                    if let Object::Reference(r) = v {
                        referenced.insert(*r);
                    }
                }
            }
            Object::Stream(s) => {
                for (_, v) in s.dict.iter() {
                    if let Object::Reference(r) = v {
                        referenced.insert(*r);
                    }
                }
            }
            _ => {}
        }
    }
    if let Ok(catalog) = inner.catalog() {
        walk_refs(catalog, &mut referenced);
    }
    inner
        .objects
        .keys()
        .copied()
        .filter(|id| !referenced.contains(id))
        .collect()
}

fn walk_refs(dict: &lopdf::Dictionary, out: &mut std::collections::HashSet<ObjectId>) {
    for (_, v) in dict.iter() {
        match v {
            Object::Reference(r) => {
                out.insert(*r);
            }
            Object::Array(items) => {
                for it in items {
                    if let Object::Reference(r) = it {
                        out.insert(*r);
                    }
                }
            }
            Object::Dictionary(d) => walk_refs(d, out),
            _ => {}
        }
    }
}
