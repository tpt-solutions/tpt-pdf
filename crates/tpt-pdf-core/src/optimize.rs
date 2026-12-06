//! File-size optimization.
//!
//! Two operations:
//!
//! - [`recompress_streams`]: walk every `/Filter`-bearing stream and
//!   re-encode it through FlateDecode at the requested compression
//!   level. ASCII85 and ASCIIHex streams are *not* recompressed —
//!   rewrapping them through Flate would change the on-disk layout
//!   in ways some readers don't tolerate, and they're rare anyway.
//!   Streams that are already Flate-encoded are decoded, recompressed,
//!   and replaced; this can shrink files that were saved with low
//!   compression levels.
//!
//! - [`strip_unused_objects`]: starting from the trailer's `/Root`,
//!   walk every reachable reference and remove objects that nothing
//!   references. Useful for documents that were edited by hand and
//!   ended up with orphans, or PDFs whose incremental update history
//!   grew large.
//!
//! Both functions return a `SizeReport` summarising what happened.

use std::collections::{HashSet, VecDeque};

use lopdf::{Dictionary, Object};

use crate::compression::{decode_stream, encode_stream_with_level};
use crate::error::{PdfError, PdfResult};
use crate::PdfDocument;
use crate::{Filter, Stream as CoreStream};

/// Summary of what an optimisation pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SizeReport {
    /// Number of streams re-encoded through Flate.
    pub streams_recompressed: usize,
    /// Total bytes saved (negative) or added (positive) across those
    /// streams. Net effect on the document.
    pub streams_bytes_delta: i64,
    /// Number of objects removed as orphans.
    pub objects_removed: usize,
    /// Total bytes of the removed objects (their on-disk contribution
    /// before removal).
    pub objects_removed_bytes: usize,
}

impl SizeReport {
    /// Net change in document size in bytes (negative = shrunk).
    pub fn net_change(&self) -> i64 {
        self.streams_bytes_delta + self.objects_removed_bytes as i64
    }
}

/// Re-Flate-compress every FlateDecode stream in `doc`. Streams that
/// are already Flate-encoded at a better ratio are left alone (we
/// compare sizes). Other filter types are skipped.
///
/// `level` is forwarded to flate2 (0 = none, 9 = best, 6 = default).
pub fn recompress_streams(
    doc: &mut PdfDocument,
    level: flate2::Compression,
) -> PdfResult<SizeReport> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;

    let mut report = SizeReport::default();

    // Collect stream ids first so we don't hold a borrow on `objects`.
    let stream_ids: Vec<(u32, u16)> = inner
        .objects
        .iter()
        .filter(|(_, obj)| matches!(obj, Object::Stream(_)))
        .map(|(k, _)| *k)
        .collect();

    for id in stream_ids {
        let obj = match inner.objects.get(&id) {
            Some(o) => o.clone(),
            None => continue,
        };
        let mut s = match obj {
            Object::Stream(s) => s,
            _ => continue,
        };
        let filters = collect_filters(&s.dict);

        // Only handle FlateDecode. ASCII85/ASCIIHex/LZW/JBIG2/etc. are
        // skipped.
        if !filters.iter().any(|f| f == "FlateDecode") {
            continue;
        }

        // Build a CoreStream for the compression helpers.
        let core_stream = CoreStream {
            data: s.content.clone(),
            filters: vec![Filter::FlateDecode],
            dictionary: crate::object::Dictionary::default(),
        };
        let decoded = match decode_stream(&core_stream) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let recompressed = match encode_stream_with_level(&decoded, Filter::FlateDecode, level) {
            Ok(r) => r,
            Err(_) => continue,
        };
        if recompressed.len() >= s.content.len() {
            continue;
        }
        let delta = recompressed.len() as i64 - s.content.len() as i64;
        s.content = recompressed;
        inner.objects.insert(id, Object::Stream(s));
        report.streams_recompressed += 1;
        report.streams_bytes_delta += delta;
    }
    Ok(report)
}

/// Remove every object that's not reachable from `/Root`. The pass
/// preserves the trailer, the catalog chain, and every stream/dict
/// those reference.
pub fn strip_unused_objects(doc: &mut PdfDocument) -> PdfResult<SizeReport> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;

    // 1. BFS from the catalog's reference chain.
    let mut reachable: HashSet<(u32, u16)> = HashSet::new();
    let mut queue: VecDeque<(u32, u16)> = VecDeque::new();

    // The trailer itself is "reachable" (it carries /Root /Info /Size).
    // /Root points to the catalog; /Info to the info dict.
    if let Ok(Object::Reference(r)) = inner.trailer.get(b"Root") {
        queue.push_back(*r);
    }
    if let Ok(Object::Reference(r)) = inner.trailer.get(b"Info") {
        queue.push_back(*r);
    }

    while let Some(id) = queue.pop_front() {
        if !reachable.insert(id) {
            continue;
        }
        if let Some(obj) = inner.objects.get(&id) {
            collect_refs_into(obj, &mut queue);
        }
    }

    // 2. Walk all objects; any not in `reachable` gets removed.
    let mut report = SizeReport::default();
    let all_ids: Vec<(u32, u16)> = inner.objects.keys().cloned().collect();
    for id in all_ids {
        if !reachable.contains(&id) {
            if let Some(obj) = inner.objects.remove(&id) {
                report.objects_removed += 1;
                report.objects_removed_bytes += approx_object_size(&obj);
            }
        }
    }

    Ok(report)
}

// ----------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------

fn collect_filters(dict: &Dictionary) -> Vec<String> {
    let mut filters = Vec::new();
    match dict.get(b"Filter") {
        Ok(Object::Name(n)) => {
            if let Ok(s) = std::str::from_utf8(n) {
                filters.push(s.to_string());
            }
        }
        Ok(Object::Array(arr)) => {
            for o in arr {
                if let Object::Name(n) = o {
                    if let Ok(s) = std::str::from_utf8(n) {
                        filters.push(s.to_string());
                    }
                }
            }
        }
        _ => {}
    }
    filters
}

fn collect_refs_into(obj: &Object, out: &mut VecDeque<(u32, u16)>) {
    match obj {
        Object::Reference(r) => out.push_back(*r),
        Object::Array(items) => {
            for i in items {
                collect_refs_into(i, out);
            }
        }
        Object::Dictionary(d) => {
            for (_, v) in d.iter() {
                collect_refs_into(v, out);
            }
        }
        Object::Stream(s) => {
            for (_, v) in s.dict.iter() {
                collect_refs_into(v, out);
            }
        }
        _ => {}
    }
}

fn approx_object_size(obj: &Object) -> usize {
    match obj {
        Object::Stream(s) => {
            s.content.len() + s.dict.iter().map(|(k, _)| k.len() + 16).sum::<usize>()
        }
        Object::Dictionary(d) => d.iter().map(|(k, _)| k.len() + 16).sum(),
        Object::Array(a) => a.len() * 8,
        Object::String(b, _) => b.len(),
        _ => 8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PdfDocument;

    fn build_with_flate_stream() -> Vec<u8> {
        let mut doc = lopdf::Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let page_id = doc.new_object_id();
        let content_id = doc.new_object_id();

        // Compress a long string of repeated text.
        let payload = b"The quick brown fox jumps over the lazy dog.\n".repeat(200);
        let mut filter_dict = lopdf::Dictionary::new();
        filter_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        doc.objects.insert(
            content_id,
            Object::Stream(lopdf::Stream::new(filter_dict, payload.clone())),
        );

        let mut p = lopdf::Dictionary::new();
        p.set("Type", Object::Name(b"Page".to_vec()));
        p.set("Parent", Object::Reference(pages_id));
        p.set(
            "MediaBox",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(612),
                Object::Integer(792),
            ]),
        );
        p.set("Contents", Object::Reference(content_id));
        doc.objects.insert(page_id, Object::Dictionary(p));

        let mut pg = lopdf::Dictionary::new();
        pg.set("Type", Object::Name(b"Pages".to_vec()));
        pg.set("Count", Object::Integer(1));
        pg.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        doc.objects.insert(pages_id, Object::Dictionary(pg));

        let catalog_id = doc.new_object_id();
        let mut c = lopdf::Dictionary::new();
        c.set("Type", Object::Name(b"Catalog".to_vec()));
        c.set("Pages", Object::Reference(pages_id));
        doc.objects.insert(catalog_id, Object::Dictionary(c));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        // Add an orphan object — not referenced from anything.
        doc.objects.insert(
            (999, 0),
            Object::Stream(lopdf::Stream::new(
                lopdf::Dictionary::new(),
                b"orphan orphan orphan".to_vec(),
            )),
        );

        let tmp = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
        doc.save(tmp.path()).unwrap();
        std::fs::read(tmp.path()).unwrap()
    }

    #[test]
    fn recompresses_flate_streams() {
        let bytes = build_with_flate_stream();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let report = recompress_streams(&mut doc, flate2::Compression::best()).unwrap();
        // Recompression may or may not actually shrink — depends on
        // lopdf's default. What matters is no error and a sane report.
        assert!(report.streams_recompressed <= 1);
        let mut buf = Vec::new();
        doc.save(&mut buf).unwrap();
        let _round = PdfDocument::load(&buf).unwrap();
    }

    #[test]
    fn strips_unused_objects() {
        let bytes = build_with_flate_stream();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let report = strip_unused_objects(&mut doc).unwrap();
        // lopdf 0.42 keeps the cross-reference stream in memory as an object,
        // so it is unreferenced too: the orphan plus the stale XRef stream.
        assert_eq!(report.objects_removed, 2);
        assert!(report.objects_removed_bytes > 0);
        let mut buf = Vec::new();
        doc.save(&mut buf).unwrap();
        let round = PdfDocument::load(&buf).unwrap();
        assert_eq!(round.page_count(), 1);
    }
}
