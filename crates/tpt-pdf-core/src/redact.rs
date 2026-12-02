//! Redaction: remove text under each redaction rectangle, overdraw the
//! region with an opaque black box, and mark it with `/Redact`
//! annotations.
//!
//! [`commit`] does three things for one page:
//!
//! 1. **Removes text geometrically.** The page content stream is decoded
//!    and interpreted for the text state (`cm`, `q`/`Q`, `BT`, `Tm`,
//!    `Td`, `TD`, `T*`, `Tf`, `Tc`, `Tw`, `Tz`, `TL`, `Ts`). Each glyph's
//!    approximate box in user space is tested against the redaction
//!    rectangles. Glyphs whose box touches a rectangle are dropped from
//!    their string; the displacement they occupied is preserved with a
//!    `TJ` kerning number, so glyphs outside the rectangles stay where
//!    they were. Glyph widths come from `/Widths` (simple fonts) or
//!    `/W` / `/DW` (Type0 fonts); fonts without width data fall back to
//!    500/1000 em.
//!
//!    The same removal is applied to the content of:
//!    * **Form XObjects** invoked with `Do` whose transformed `/BBox`
//!      touches a rectangle. The form is cloned into a new object that
//!      only the redacted page (or the redacted form or appearance
//!      stream that invoked it) refers to; the original form is left as
//!      it was for any other user of it, and blanked only if nothing
//!      reachable from the trailer refers to it any more.
//!    * **Annotation appearance streams** (`/AP /N`, a stream or a
//!      dictionary of state streams) of annotations whose `/Rect`
//!      touches a rectangle. The annotation is cloned and its `/AP` dict
//!      is replaced with a copy whose `/N` points at the cloned streams.
//!    * **Image XObjects** invoked with `Do` (on the page, or inside a
//!      rewritten form or appearance stream) whose placed area touches a
//!      rectangle. Each pixel's corners are mapped through the CTM, so
//!      rotated and skewed images are tested per pixel (conservatively:
//!      a pixel is hit if its page-space bounding box touches a
//!      rectangle). The image is replaced by a new object; the original
//!      is left alone for any other user and blanked only if unreachable.
//!
//!      *Supported images* are 8 bits per component, unfiltered or
//!      `FlateDecode` with a PNG (10 to 15) or 8-bit TIFF (2) predictor, in
//!      `DeviceGray`, `DeviceRGB` or `DeviceCMYK`, with no `/Decode` other
//!      than the default and not an `/ImageMask`. Their samples under each
//!      rectangle are set to black (zero for gray and RGB, `K = 255` for
//!      CMYK) and the image is re-encoded with Flate, without a predictor.
//!      Pixels outside the rectangles are unchanged.
//!
//!      *Masks* of supported images are handled per object, and the
//!      original mask objects are never edited. A `/SMask` soft mask is
//!      cloned with its samples under the rectangle set to 0 (fully
//!      transparent). A stencil `/Mask` (a 1-bit `/ImageMask` stream) is
//!      cloned with its bits under the rectangle set to the masked value
//!      (1 with the default `/Decode`). A colour-key `/Mask` array is kept
//!      and only the colour is blacked out.
//!
//!      *Unsupported images* (for example `DCTDecode`, `JPXDecode`,
//!      `JBIG2Decode`, `CCITTFaxDecode`, other bit depths, masks, or
//!      ICC/Indexed colour spaces) are not decoded, because their pixels
//!      cannot be edited safely. Instead the whole image is replaced by a
//!      solid black image of the same width and height, in the same
//!      device colour space (`DeviceGray` where the original space is not
//!      a device space). This is a stronger redaction than the rectangle
//!      requires: every pixel of the image is removed, not only those
//!      under the rectangle.
//! 2. **Overlays** an opaque black rectangle on top of the page content
//!    so a viewer that only rasterises the page does not show the region.
//! 3. **Marks** the page with one `/Redact` annotation per rectangle.
//!
//! [`coverage_report`] checks that each rectangle lies inside the page
//! media box before [`commit`] writes anything.
//!
//! # Limitations
//!
//! * Inline images (`BI` ... `EI`) whose page-space box touches a
//!   rectangle are replaced as a whole by a 1-bit DeviceGray black image of
//!   the same size. An inline image is located by a token scan; one with a
//!   filter ends at the first white-space-delimited `EI`, which can misparse
//!   data that contains that pattern. Vector paths are not removed either.
//!   Images whose masks have another form (an `/SMask` or stencil `/Mask`
//!   that this module cannot edit, or a `/Mask` that is neither a stream nor
//!   an array) are replaced by opaque black. The stencil convention that
//!   sample `1` masks out under the default `/Decode` is assumed, not
//!   checked against a reader.
//! * Clipping paths are ignored: text inside a form or appearance stream
//!   that is clipped away is still removed if its glyph box touches a
//!   rectangle, which only over-redacts.
//! * Form XObjects without a `/BBox` are treated as covering everything
//!   and are rewritten whenever they are invoked. Only `/AP /N` is
//!   rewritten for annotations; `/D` and `/R` appearances are left alone.
//! * Nesting of forms and appearance streams is limited to 16 levels;
//!   deeper nesting makes [`commit`] return an error.
//! * Glyph boxes are approximate: ascent and descent are fixed fractions
//!   of the font size. Any box that touches a rectangle is removed, so the
//!   method over-redacts rather than under-redacts at the edges.
//! * Vertical writing mode (`Identity-V`) is not interpreted; Type0
//!   fonts are assumed to use 2-byte codes.
//! * When a font has no `/Widths`, glyph advances are estimated, so text
//!   after a removed glyph may shift slightly relative to the original.
//! * If a content stream cannot be decoded by lopdf (for example a
//!   malformed inline image), [`commit`] returns an error rather than leaving
//!   text in place.
//! * Content streams, forms and appearance streams that the redaction
//!   replaced and that are no longer reachable from the trailer are
//!   blanked, so their original bytes are not left in the file. Streams
//!   still used by other pages or annotations are kept as they were.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Object, ObjectId, Stream, StringFormat};
use serde::{Deserialize, Serialize};

use crate::error::{PdfError, PdfResult};
use crate::PdfDocument;

/// One redaction rectangle, in PDF user space (origin bottom-left).
/// Layout is `[x0, y0, x1, y1]`.
pub type RedactRect = [f64; 4];

/// All redactions staged against a single page.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageRedactions {
    /// 1-indexed page number.
    pub page_1_indexed: usize,
    /// Redaction rectangles, in PDF user space.
    pub rects: Vec<RedactRect>,
}

impl PageRedactions {
    pub fn new(page_1_indexed: usize) -> Self {
        Self {
            page_1_indexed,
            rects: Vec::new(),
        }
    }

    pub fn add(&mut self, rect: RedactRect) {
        self.rects.push(rect);
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn len(&self) -> usize {
        self.rects.len()
    }
}

/// Result of [`coverage_report`]. `uncovered` lists the rectangles
/// that don't fit inside the page's `/MediaBox`; the caller should
/// clip them or surface an error before committing.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoverageReport {
    /// 1-indexed page number.
    pub page_1_indexed: usize,
    /// Total rectangles considered.
    pub total: usize,
    /// Rectangles fully inside the page's media box.
    pub covered: usize,
    /// Rectangles that extend outside the media box.
    pub uncovered: Vec<RedactRect>,
}

impl CoverageReport {
    pub fn all_covered(&self) -> bool {
        self.uncovered.is_empty()
    }
}

/// Compute the coverage report for a single page. Looks up the
/// page's `/MediaBox` (falling back to `/CropBox` if present) and
/// returns which rects are fully inside it.
pub fn coverage_report(doc: &PdfDocument, page: &PageRedactions) -> PdfResult<CoverageReport> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let page_id = page_object_id(inner, page.page_1_indexed)?;
    let page_dict = dict_from_id(inner, page_id)?;
    let media = read_box(&page_dict, b"MediaBox")
        .or_else(|| read_box(&page_dict, b"CropBox"))
        .unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let mut report = CoverageReport {
        page_1_indexed: page.page_1_indexed,
        total: page.rects.len(),
        ..Default::default()
    };
    for r in &page.rects {
        if rect_inside(r, &media) {
            report.covered += 1;
        } else {
            report.uncovered.push(*r);
        }
    }
    Ok(report)
}

fn rect_inside(r: &RedactRect, outer: &RedactRect) -> bool {
    r[0] >= outer[0] && r[1] >= outer[1] && r[2] <= outer[2] && r[3] <= outer[3]
}

fn read_box(dict: &Dictionary, key: &[u8]) -> Option<RedactRect> {
    let obj = dict.get(key).ok()?;
    if let Object::Array(arr) = obj {
        if arr.len() == 4 {
            let mut out = [0.0_f64; 4];
            for (i, v) in arr.iter().enumerate() {
                out[i] = object_to_f64(v)?;
            }
            return Some(out);
        }
    }
    None
}

fn object_to_f64(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(f) => Some(f64::from(*f)),
        _ => None,
    }
}

fn dict_from_id(inner: &lopdf::Document, id: ObjectId) -> PdfResult<Dictionary> {
    match inner.objects.get(&id) {
        Some(Object::Dictionary(d)) => Ok(d.clone()),
        _ => Err(PdfError::Parse(format!(
            "object {id:?} is not a dictionary"
        ))),
    }
}

/// What [`commit_report`] did for one page.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitReport {
    /// Rectangles written (what [`commit`] returns).
    pub rects: usize,
    /// Image XObjects replaced by a new object because a rectangle covered
    /// some of their pixels (see the module docs for the two kinds of
    /// replacement).
    pub images_altered: usize,
}

/// Commit redactions for a single page: removes text whose glyph boxes
/// touch a rectangle (in the page content, in Form XObjects invoked from
/// it, and in annotation appearance streams), blanks image pixels under a
/// rectangle, appends an opaque-black overlay, and adds `/Redact`
/// annotations. Returns the number of rectangles written; use
/// [`commit_report`] to also learn how many images were altered.
///
/// Fails (without modifying the document) if a rectangle is outside the
/// media box or a content stream cannot be decoded.
pub fn commit(doc: &mut PdfDocument, page: &PageRedactions) -> PdfResult<usize> {
    commit_report(doc, page).map(|r| r.rects)
}

/// Same as [`commit`], returning a [`CommitReport`] that also counts the
/// image XObjects that were replaced.
pub fn commit_report(doc: &mut PdfDocument, page: &PageRedactions) -> PdfResult<CommitReport> {
    if page.is_empty() {
        return Ok(CommitReport::default());
    }
    let coverage = coverage_report(doc, page)?;
    if !coverage.all_covered() {
        return Err(PdfError::Parse(format!(
            "{} redaction rect(s) extend outside the page media box",
            coverage.uncovered.len()
        )));
    }
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    let page_id = page_object_id(inner, page.page_1_indexed)?;
    let mut page_dict = dict_from_id(inner, page_id)?;
    let original_streams = inner.get_page_contents(page_id);
    let operations = read_page_operations(inner, page_id)?;
    let resources = inherited_resources(inner, page_id).unwrap_or_default();
    let own_resources_ref = match page_dict.get(b"Resources") {
        Ok(Object::Reference(r)) => Some(*r),
        _ => None,
    };

    // Phase 1: every fallible step runs here. New objects get reserved
    // ids and wait in `pending`; nothing is linked into the document yet.
    let mut rw = Rewriter {
        rects: &page.rects,
        pending: Vec::new(),
        retired: Vec::new(),
        images_altered: 0,
    };
    let outcome = rw.strip_ops(inner, operations, &resources, &[IDENTITY], 0)?;
    if outcome.removed > 0 {
        let bytes = encode_operations(&outcome.ops)?;
        let new_id = inner.new_object_id();
        rw.pending.push((
            new_id,
            Object::Stream(Stream::new(Dictionary::new(), bytes)),
        ));
        page_dict.set("Contents", Object::Reference(new_id));
        rw.retired.extend(original_streams);
    }
    if !outcome.xobjects.is_empty() {
        let new_resources = with_xobjects(inner, &resources, &outcome.xobjects);
        page_dict.set("Resources", Object::Dictionary(new_resources));
        rw.retired.extend(own_resources_ref);
    }

    let annots_obj = page_dict.get(b"Annots").ok().cloned();
    let annots_list: Vec<Object> = match &annots_obj {
        Some(o) => array_at(inner, o).map(|a| a.to_vec()).unwrap_or_default(),
        None => Vec::new(),
    };
    if let Some(Object::Reference(r)) = annots_obj {
        rw.retired.push(r);
    }
    let mut new_annots = Vec::with_capacity(annots_list.len() + page.rects.len());
    for entry in annots_list {
        let annot = match &entry {
            Object::Reference(id) => match inner.get_object(*id) {
                Ok(Object::Dictionary(d)) => Some((Some(*id), d.clone())),
                _ => None,
            },
            Object::Dictionary(d) => Some((None, d.clone())),
            _ => None,
        };
        let Some((old_id, dict)) = annot else {
            new_annots.push(entry);
            continue;
        };
        match rw.redact_annotation(inner, &dict, 0)? {
            None => new_annots.push(entry),
            Some(changed) => match old_id {
                Some(id) => {
                    rw.retired.push(id);
                    let new_id = inner.new_object_id();
                    rw.pending.push((new_id, Object::Dictionary(changed)));
                    new_annots.push(Object::Reference(new_id));
                }
                None => new_annots.push(Object::Dictionary(changed)),
            },
        }
    }

    // Phase 2: nothing below can fail. Link the new objects in, then
    // blank whatever the redaction replaced and nothing reaches any more.
    for (id, obj) in rw.pending.drain(..) {
        inner.objects.insert(id, obj);
    }
    let overlay_id = inner.add_object(Stream::new(
        Dictionary::new(),
        build_overlay_stream(&page.rects),
    ));
    match page_dict.get_mut(b"Contents") {
        Ok(Object::Array(arr)) => {
            arr.push(Object::Reference(overlay_id));
        }
        Ok(Object::Reference(existing)) => {
            let arr = Object::Array(vec![
                Object::Reference(*existing),
                Object::Reference(overlay_id),
            ]);
            page_dict.set("Contents", arr);
        }
        _ => {
            page_dict.set("Contents", Object::Reference(overlay_id));
        }
    }
    for rect in page.rects.iter() {
        // Use add_object so the new id is in the xref stream's
        // coverage; manually picking a high id leaks outside the
        // /Size boundary.
        let id = inner.add_object(Object::Dictionary(build_redact_annot(
            *rect,
            page.page_1_indexed,
        )));
        new_annots.push(Object::Reference(id));
    }
    page_dict.set("Annots", Object::Array(new_annots));
    inner.objects.insert(page_id, Object::Dictionary(page_dict));

    let live = reachable_objects(inner);
    let images_altered = rw.images_altered;
    for old in rw.retired {
        if !live.contains(&old) {
            blank_object(inner, old);
        }
    }
    Ok(CommitReport {
        rects: page.rects.len(),
        images_altered,
    })
}

/// Upper bound on nested Form XObjects and appearance streams.
const MAX_FORM_DEPTH: usize = 16;

/// Rewrites page content, forms and annotation appearances for one
/// [`commit`] call. New objects are kept in `pending` and replaced
/// objects in `retired`; the caller links the former and blanks the
/// latter once nothing can fail any more.
struct Rewriter<'a> {
    rects: &'a [RedactRect],
    pending: Vec<(ObjectId, Object)>,
    retired: Vec<ObjectId>,
    /// Image XObjects replaced so far (one per new image object).
    images_altered: usize,
}

/// Result of stripping one content stream.
struct StripOutcome {
    ops: Vec<Operation>,
    removed: usize,
    /// Resource name -> id of the rewritten form it now refers to.
    xobjects: BTreeMap<Vec<u8>, ObjectId>,
}

impl Rewriter<'_> {
    /// Strip text from `ops`. The content is interpreted once per base
    /// CTM in `bases`, so a stream placed several times loses every
    /// glyph that touches a rectangle in any placement.
    fn strip_ops(
        &mut self,
        doc: &mut lopdf::Document,
        ops: Vec<Operation>,
        resources: &Dictionary,
        bases: &[Matrix],
        depth: usize,
    ) -> PdfResult<StripOutcome> {
        let (fonts, font_index) = fonts_from_resources(doc, resources);
        let rects = self.rects;
        let mut ops = ops;
        let mut removed = 0;
        let mut calls: Vec<(Vec<u8>, Matrix)> = Vec::new();
        for base in bases {
            let mut stripper = Stripper::new(rects, &fonts, &font_index, *base);
            ops = stripper.run(ops);
            removed += stripper.removed;
            for call in stripper.do_calls {
                if !calls.contains(&call) {
                    calls.push(call);
                }
            }
        }

        let mut by_name: BTreeMap<Vec<u8>, Vec<Matrix>> = BTreeMap::new();
        for (name, ctm) in calls {
            by_name.entry(name).or_default().push(ctm);
        }
        let mut xobjects = BTreeMap::new();
        for (name, placements) in by_name {
            match xobject_kind(doc, resources, &name) {
                Some((form_id, XObjectKind::Form)) => {
                    let hits: Vec<Matrix> = placements
                        .into_iter()
                        .filter(|ctm| self.touches(&*doc, form_id, *ctm))
                        .collect();
                    if hits.is_empty() {
                        continue;
                    }
                    if let Some(new_id) =
                        self.rewrite_form(doc, form_id, &hits, resources, depth)?
                    {
                        xobjects.insert(name, new_id);
                    }
                }
                Some((image_id, XObjectKind::Image)) => {
                    if let Some(new_id) = self.rewrite_image(doc, image_id, &placements)? {
                        xobjects.insert(name, new_id);
                    }
                }
                None => {}
            }
        }
        Ok(StripOutcome {
            ops,
            removed,
            xobjects,
        })
    }

    /// Whether the form's transformed `/BBox` (placed by `ctm`) touches a
    /// rectangle. A form without `/BBox` is treated as covering the page.
    fn touches(&self, doc: &lopdf::Document, form_id: ObjectId, ctm: Matrix) -> bool {
        let Ok(Object::Stream(s)) = doc.get_object(form_id) else {
            return false;
        };
        let Some(bbox) = read_box(&s.dict, b"BBox") else {
            return true;
        };
        let placed = transform_box(bbox, mat_mul(read_matrix(&s.dict), ctm));
        self.rects.iter().any(|r| overlaps(r, &placed))
    }

    /// Build a rewritten copy of form `form_id`, placed at each CTM in
    /// `placements` (the CTM in force where it is invoked, before the
    /// form's own `/Matrix`). The original is retired, not modified, so
    /// other users of the same form keep their text. Returns `None` if
    /// nothing inside the form changed.
    fn rewrite_form(
        &mut self,
        doc: &mut lopdf::Document,
        form_id: ObjectId,
        placements: &[Matrix],
        parent_resources: &Dictionary,
        depth: usize,
    ) -> PdfResult<Option<ObjectId>> {
        if depth >= MAX_FORM_DEPTH {
            return Err(PdfError::Parse(format!(
                "Form XObjects nested deeper than {MAX_FORM_DEPTH} levels"
            )));
        }
        let stream = match doc.get_object(form_id) {
            Ok(Object::Stream(s)) => s.clone(),
            _ => return Ok(None),
        };
        let bytes = stream_bytes(&stream, form_id)?;
        let ops = decode_operations(&bytes)?;
        // A form without its own /Resources uses the invoking resources
        // for lookups; the copy is only written back if it is needed.
        let own_resources = stream
            .dict
            .get(b"Resources")
            .ok()
            .and_then(|o| dict_at(doc, o))
            .cloned();
        let resources = own_resources
            .clone()
            .unwrap_or_else(|| parent_resources.clone());
        let form_matrix = read_matrix(&stream.dict);
        let bases: Vec<Matrix> = placements
            .iter()
            .map(|ctm| mat_mul(form_matrix, *ctm))
            .collect();
        let outcome = self.strip_ops(doc, ops, &resources, &bases, depth + 1)?;
        if outcome.removed == 0 && outcome.xobjects.is_empty() {
            return Ok(None);
        }
        let encoded = encode_operations(&outcome.ops)?;
        let mut dict = stream.dict.clone();
        dict.remove(b"Filter");
        dict.remove(b"DecodeParms");
        dict.remove(b"Length");
        // Writing a copy of the invoking resources into a form that had none
        // would keep every object they reference alive, including this
        // form's original, so it is only done when a nested form changed.
        if own_resources.is_some() || !outcome.xobjects.is_empty() {
            dict.set(
                "Resources",
                Object::Dictionary(with_xobjects(doc, &resources, &outcome.xobjects)),
            );
        }
        let new_id = doc.new_object_id();
        self.pending
            .push((new_id, Object::Stream(Stream::new(dict, encoded))));
        self.retired.push(form_id);
        Ok(Some(new_id))
    }

    /// Blanks the pixels of image `id` that lie under a rectangle when it
    /// is placed at one of `placements`. Returns the replacement image
    /// object, or `None` if no pixel is under a rectangle. See the module
    /// docs for the supported and unsupported cases.
    fn rewrite_image(
        &mut self,
        doc: &mut lopdf::Document,
        id: ObjectId,
        placements: &[Matrix],
    ) -> PdfResult<Option<ObjectId>> {
        let stream = match doc.get_object(id) {
            Ok(Object::Stream(s)) => s.clone(),
            _ => return Ok(None),
        };
        let Some((width, height)) = image_dims(doc, &stream.dict) else {
            return Ok(None);
        };
        if !self
            .hit_pixels(width, height, placements)
            .iter()
            .any(|h| *h)
        {
            return Ok(None);
        }
        let (mut dict, bytes) = match self.edit_image(doc, &stream, placements)? {
            Some(edit) => {
                let mut dict = edit.dict;
                for (key, original, copy) in edit.aux {
                    let new_id = doc.new_object_id();
                    self.pending.push((new_id, Object::Stream(copy)));
                    dict.set(key, Object::Reference(new_id));
                    self.retired.push(original);
                }
                (dict, edit.samples)
            }
            None => {
                // Not editable here: replace the whole image with black and
                // stop using its masks.
                self.retired.extend(mask_refs(&stream.dict));
                let (space, components) =
                    device_space(doc, &stream.dict).unwrap_or(("DeviceGray", 1));
                let mut dict = Dictionary::new();
                dict.set("Type", Object::Name(b"XObject".to_vec()));
                dict.set("Subtype", Object::Name(b"Image".to_vec()));
                dict.set("Width", Object::Integer(width as i64));
                dict.set("Height", Object::Integer(height as i64));
                dict.set("BitsPerComponent", Object::Integer(8));
                dict.set("ColorSpace", Object::Name(space.as_bytes().to_vec()));
                (dict, black_pixel(space, components).repeat(width * height))
            }
        };
        let encoded = flate_encode(&bytes)?;
        dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        let new_id = doc.new_object_id();
        self.pending
            .push((new_id, Object::Stream(Stream::new(dict, encoded))));
        self.retired.push(id);
        self.images_altered += 1;
        Ok(Some(new_id))
    }

    /// The samples of `stream` with the pixels under the rectangles blacked
    /// out, and copies of its `/SMask` or stencil `/Mask` with the matching
    /// samples cleared. `None` when the image cannot be edited here. Nothing
    /// is linked into the document; the caller does that.
    fn edit_image(
        &self,
        doc: &lopdf::Document,
        stream: &Stream,
        placements: &[Matrix],
    ) -> PdfResult<Option<EditedImage>> {
        let Some((width, height)) = image_dims(doc, &stream.dict) else {
            return Ok(None);
        };
        let (space, components) = device_space(doc, &stream.dict).unwrap_or(("DeviceGray", 1));
        if !plain_image_dict(doc, &stream.dict, components) {
            return Ok(None);
        }
        let Some(mut samples) = image_samples(doc, stream, width, height, components, 8) else {
            return Ok(None);
        };
        let hit = self.hit_pixels(width, height, placements);
        paint_pixels(
            &mut samples,
            components,
            &hit,
            &black_pixel(space, components),
        );
        let mut dict = stream.dict.clone();
        dict.remove(b"Filter");
        dict.remove(b"DecodeParms");
        dict.remove(b"Length");

        let mut aux = Vec::new();
        if let Ok(obj) = stream.dict.get(b"SMask") {
            // The soft mask is cleared under the rectangles: fully transparent.
            let Object::Reference(sid) = obj else {
                return Ok(None);
            };
            let Some(plane) = plane_stream(doc, *sid) else {
                return Ok(None);
            };
            if !plane_dict_ok(doc, &plane.dict, 8) {
                return Ok(None);
            }
            let Some((sw, sh)) = image_dims(doc, &plane.dict) else {
                return Ok(None);
            };
            let Some(mut alpha) = image_samples(doc, &plane, sw, sh, 1, 8) else {
                return Ok(None);
            };
            let alpha_hit = self.hit_pixels(sw, sh, placements);
            paint_pixels(&mut alpha, 1, &alpha_hit, &[0]);
            aux.push((&b"SMask"[..], *sid, encoded_stream(plane.dict, alpha)?));
        }
        if let Ok(obj) = stream.dict.get(b"Mask") {
            match resolve(doc, obj) {
                // Colour-key mask: the key stays, the colour is blacked out.
                Object::Array(_) => {}
                Object::Stream(mask) => {
                    let Object::Reference(mid) = obj else {
                        return Ok(None);
                    };
                    if !stencil_dict_ok(doc, &mask.dict) {
                        return Ok(None);
                    }
                    let Some(masked) = stencil_masked_bit(&mask.dict) else {
                        return Ok(None);
                    };
                    let Some((mw, mh)) = image_dims(doc, &mask.dict) else {
                        return Ok(None);
                    };
                    let Some(mut bits) = image_samples(doc, mask, mw, mh, 1, 1) else {
                        return Ok(None);
                    };
                    let mask_hit = self.hit_pixels(mw, mh, placements);
                    set_stencil_bits(&mut bits, mw, &mask_hit, masked);
                    aux.push((&b"Mask"[..], *mid, encoded_stream(mask.dict.clone(), bits)?));
                }
                _ => return Ok(None),
            }
        }
        Ok(Some(EditedImage { dict, samples, aux }))
    }

    /// Row-major flags: pixel `(row, col)` of a `width` x `height` image
    /// placed at each CTM is hit if its page-space bounding box touches a
    /// rectangle. Image space maps the unit square with row 0 at the top
    /// (`v = 1`).
    fn hit_pixels(&self, width: usize, height: usize, placements: &[Matrix]) -> Vec<bool> {
        let mut hit = vec![false; width * height];
        for ctm in placements {
            let whole = transform_box([0.0, 0.0, 1.0, 1.0], *ctm);
            if !self.rects.iter().any(|r| overlaps(r, &whole)) {
                continue;
            }
            for row in 0..height {
                let v0 = 1.0 - (row + 1) as f64 / height as f64;
                let v1 = 1.0 - row as f64 / height as f64;
                for col in 0..width {
                    let idx = row * width + col;
                    if hit[idx] {
                        continue;
                    }
                    let u0 = col as f64 / width as f64;
                    let u1 = (col + 1) as f64 / width as f64;
                    let pixel = transform_box([u0, v0, u1, v1], *ctm);
                    if self.rects.iter().any(|r| overlaps(r, &pixel)) {
                        hit[idx] = true;
                    }
                }
            }
        }
        hit
    }

    /// Redacted copy of an annotation whose `/Rect` touches a rectangle
    /// and whose `/AP /N` appearance contains text there. `None` when the
    /// annotation is left alone.
    fn redact_annotation(
        &mut self,
        doc: &mut lopdf::Document,
        annot: &Dictionary,
        depth: usize,
    ) -> PdfResult<Option<Dictionary>> {
        let Some(rect) = read_box(annot, b"Rect") else {
            return Ok(None);
        };
        if !self.rects.iter().any(|r| overlaps(r, &rect)) {
            return Ok(None);
        }
        let (ap, ap_ref) = match annot.get(b"AP") {
            Ok(Object::Reference(id)) => match doc.get_object(*id) {
                Ok(Object::Dictionary(d)) => (d.clone(), Some(*id)),
                _ => return Ok(None),
            },
            Ok(Object::Dictionary(d)) => (d.clone(), None),
            _ => return Ok(None),
        };
        let Ok(normal) = ap.get(b"N").cloned() else {
            return Ok(None);
        };
        let Some(new_normal) = self.rewrite_appearance(doc, &normal, &rect, depth)? else {
            return Ok(None);
        };
        if let Some(id) = ap_ref {
            self.retired.push(id);
        }
        let mut new_ap = ap;
        new_ap.set("N", new_normal);
        let mut out = annot.clone();
        out.set("AP", Object::Dictionary(new_ap));
        Ok(Some(out))
    }

    /// `/N` is either one stream or a dictionary of state streams.
    fn rewrite_appearance(
        &mut self,
        doc: &mut lopdf::Document,
        normal: &Object,
        rect: &RedactRect,
        depth: usize,
    ) -> PdfResult<Option<Object>> {
        match normal {
            Object::Reference(id) => match doc.get_object(*id).cloned() {
                Ok(Object::Stream(_)) => Ok(self
                    .rewrite_ap_stream(doc, *id, rect, depth)?
                    .map(Object::Reference)),
                Ok(Object::Dictionary(states)) => Ok(self
                    .rewrite_states(doc, &states, rect, depth)?
                    .map(Object::Dictionary)),
                _ => Ok(None),
            },
            Object::Dictionary(states) => Ok(self
                .rewrite_states(doc, states, rect, depth)?
                .map(Object::Dictionary)),
            _ => Ok(None),
        }
    }

    fn rewrite_states(
        &mut self,
        doc: &mut lopdf::Document,
        states: &Dictionary,
        rect: &RedactRect,
        depth: usize,
    ) -> PdfResult<Option<Dictionary>> {
        let mut out = states.clone();
        let mut changed = false;
        for (key, value) in states.iter() {
            let Object::Reference(id) = value else {
                continue;
            };
            if let Some(new_id) = self.rewrite_ap_stream(doc, *id, rect, depth)? {
                out.set(key.clone(), Object::Reference(new_id));
                changed = true;
            }
        }
        Ok(changed.then_some(out))
    }

    /// Appearance streams are placed so that their transformed `/BBox`
    /// fills the annotation's `/Rect`, as the PDF spec describes.
    fn rewrite_ap_stream(
        &mut self,
        doc: &mut lopdf::Document,
        id: ObjectId,
        rect: &RedactRect,
        depth: usize,
    ) -> PdfResult<Option<ObjectId>> {
        let (bbox, matrix) = match doc.get_object(id) {
            Ok(Object::Stream(s)) => (read_box(&s.dict, b"BBox"), read_matrix(&s.dict)),
            _ => return Ok(None),
        };
        let Some(bbox) = bbox else {
            return Ok(None);
        };
        let placed = transform_box(bbox, matrix);
        let ctm = fit_matrix(placed, *rect);
        self.rewrite_form(doc, id, &[ctm], &Dictionary::new(), depth)
    }
}

/// Copy of `resources` whose `/XObject` entries in `updates` point at the
/// given objects. The `/XObject` dictionary is copied inline, so the
/// original (possibly shared) dictionary is not modified.
fn with_xobjects(
    doc: &lopdf::Document,
    resources: &Dictionary,
    updates: &BTreeMap<Vec<u8>, ObjectId>,
) -> Dictionary {
    let mut out = resources.clone();
    if updates.is_empty() {
        return out;
    }
    let mut xobjects = resources
        .get(b"XObject")
        .ok()
        .and_then(|o| dict_at(doc, o))
        .cloned()
        .unwrap_or_default();
    for (name, id) in updates {
        xobjects.set(name.clone(), Object::Reference(*id));
    }
    out.set("XObject", Object::Dictionary(xobjects));
    out
}

#[derive(Clone, Copy)]
enum XObjectKind {
    Form,
    Image,
}

/// The id and kind of `name` in `/XObject` if it is a Form or Image
/// XObject stream.
fn xobject_kind(
    doc: &lopdf::Document,
    resources: &Dictionary,
    name: &[u8],
) -> Option<(ObjectId, XObjectKind)> {
    let xobjects = resources
        .get(b"XObject")
        .ok()
        .and_then(|o| dict_at(doc, o))?;
    let Ok(Object::Reference(id)) = xobjects.get(name) else {
        return None;
    };
    let Ok(Object::Stream(s)) = doc.get_object(*id) else {
        return None;
    };
    match s.dict.get(b"Subtype") {
        Ok(Object::Name(n)) if n == b"Form" => Some((*id, XObjectKind::Form)),
        Ok(Object::Name(n)) if n == b"Image" => Some((*id, XObjectKind::Image)),
        _ => None,
    }
}

/// Every object reachable from the trailer. Objects outside this set
/// (orphans) do not keep another object alive.
fn reachable_objects(doc: &lopdf::Document) -> HashSet<ObjectId> {
    let mut seen = HashSet::new();
    let mut stack = Vec::new();
    for (_, v) in doc.trailer.iter() {
        collect_refs(v, &mut stack);
    }
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(obj) = doc.objects.get(&id) {
            collect_refs(obj, &mut stack);
        }
    }
    seen
}

fn collect_refs(obj: &Object, out: &mut Vec<ObjectId>) {
    match obj {
        Object::Reference(id) => out.push(*id),
        Object::Array(items) => {
            for item in items {
                collect_refs(item, out);
            }
        }
        Object::Dictionary(d) => {
            for (_, v) in d.iter() {
                collect_refs(v, out);
            }
        }
        Object::Stream(s) => {
            for (_, v) in s.dict.iter() {
                collect_refs(v, out);
            }
        }
        _ => {}
    }
}

/// Replace a replaced-and-unreachable stream or dictionary with an empty
/// one of the same kind, so its old bytes do not survive in the file.
fn blank_object(doc: &mut lopdf::Document, id: ObjectId) {
    let kind = match doc.objects.get(&id) {
        Some(Object::Stream(_)) => 1,
        Some(Object::Dictionary(_)) => 2,
        _ => 0,
    };
    match kind {
        1 => {
            doc.objects.insert(
                id,
                Object::Stream(Stream::new(Dictionary::new(), Vec::new())),
            );
        }
        2 => {
            doc.objects
                .insert(id, Object::Dictionary(Dictionary::new()));
        }
        _ => {}
    }
}

fn normalize(r: &RedactRect) -> RedactRect {
    [
        r[0].min(r[2]),
        r[1].min(r[3]),
        r[0].max(r[2]),
        r[1].max(r[3]),
    ]
}

/// Whether two rectangles (in any corner order) share any area or edge.
fn overlaps(a: &RedactRect, b: &RedactRect) -> bool {
    let a = normalize(a);
    let b = normalize(b);
    a[0] <= b[2] && a[2] >= b[0] && a[1] <= b[3] && a[3] >= b[1]
}

/// Axis-aligned bounding box of `b` after transformation by `m`.
fn transform_box(b: RedactRect, m: Matrix) -> RedactRect {
    let corners = [
        apply(m, b[0], b[1]),
        apply(m, b[2], b[1]),
        apply(m, b[0], b[3]),
        apply(m, b[2], b[3]),
    ];
    let mut out = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for (x, y) in corners {
        out[0] = out[0].min(x);
        out[1] = out[1].min(y);
        out[2] = out[2].max(x);
        out[3] = out[3].max(y);
    }
    out
}

/// Scale-and-translate matrix mapping the box `from` onto the box `to`.
fn fit_matrix(from: RedactRect, to: RedactRect) -> Matrix {
    let to = normalize(&to);
    let sx = if (from[2] - from[0]).abs() > 1e-9 {
        (to[2] - to[0]) / (from[2] - from[0])
    } else {
        1.0
    };
    let sy = if (from[3] - from[1]).abs() > 1e-9 {
        (to[3] - to[1]) / (from[3] - from[1])
    } else {
        1.0
    };
    [sx, 0.0, 0.0, sy, to[0] - from[0] * sx, to[1] - from[1] * sy]
}

/// The `/Matrix` of a form or appearance stream (identity if absent).
fn read_matrix(dict: &Dictionary) -> Matrix {
    let nums: Vec<f64> = match dict.get(b"Matrix") {
        Ok(Object::Array(a)) => a.iter().filter_map(operand_num).collect(),
        _ => Vec::new(),
    };
    if let [a, b, c, d, e, f] = nums[..] {
        [a, b, c, d, e, f]
    } else {
        IDENTITY
    }
}

/// Decoded bytes of a stream (filters applied).
fn stream_bytes(s: &Stream, id: ObjectId) -> PdfResult<Vec<u8>> {
    if s.dict.has(b"Filter") {
        s.decompressed_content()
            .map_err(|e| PdfError::Parse(format!("cannot decode content stream {id:?}: {e}")))
    } else {
        Ok(s.content.clone())
    }
}

fn build_overlay_stream(rects: &[RedactRect]) -> Vec<u8> {
    let mut out = String::new();
    out.push_str("q\n");
    out.push_str("0 g\n");
    for r in rects {
        let x = r[0];
        let y = r[1];
        let w = r[2] - r[0];
        let h = r[3] - r[1];
        out.push_str(&format!("{x:.4} {y:.4} {w:.4} {h:.4} re f\n"));
    }
    out.push_str("Q\n");
    out.into_bytes()
}

fn build_redact_annot(rect: RedactRect, page_1_indexed: usize) -> Dictionary {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"Annot".to_vec()));
    d.set("Subtype", Object::Name(b"Redact".to_vec()));
    d.set(
        "Rect",
        Object::Array(rect.iter().map(|v| Object::Real(*v as f32)).collect()),
    );
    // F = 0x80 (Print) | 0x04 (NoView) | 0x02 (Hidden) = 0x86 = 134
    // We also want NoZoom (0x08) for safety, total 142.
    d.set("F", Object::Integer(142));
    d.set(
        "Contents",
        Object::string_literal(format!("Redacted on page {page_1_indexed}")),
    );
    d
}

/// Walk the /Pages tree to find the (1-indexed) page's object id.
/// Name and component count of a device colour space in `/ColorSpace`.
fn device_space(doc: &lopdf::Document, dict: &Dictionary) -> Option<(&'static str, usize)> {
    let Object::Name(name) = resolve(doc, dict.get(b"ColorSpace").ok()?) else {
        return None;
    };
    match name.as_slice() {
        b"DeviceGray" | b"G" => Some(("DeviceGray", 1)),
        b"DeviceRGB" | b"RGB" => Some(("DeviceRGB", 3)),
        b"DeviceCMYK" | b"CMYK" => Some(("DeviceCMYK", 4)),
        _ => None,
    }
}

/// One pixel of opaque black in the given device space. CMYK black is
/// `K = 1` (all zeros would be white there).
fn black_pixel(space: &str, components: usize) -> Vec<u8> {
    if space == "DeviceCMYK" {
        vec![0, 0, 0, 255]
    } else {
        vec![0; components]
    }
}

/// `Some(true)` for `FlateDecode`, `Some(false)` for no filter, and `None`
/// for any other filter (or a filter chain).
fn plain_filter(dict: &Dictionary) -> Option<bool> {
    match dict.get(b"Filter") {
        Err(_) => Some(false),
        Ok(Object::Name(n)) if n == b"FlateDecode" => Some(true),
        Ok(Object::Array(a))
            if a.len() == 1 && matches!(&a[0], Object::Name(n) if n == b"FlateDecode") =>
        {
            Some(true)
        }
        _ => None,
    }
}

/// An image whose samples were edited in place of the original.
struct EditedImage {
    dict: Dictionary,
    samples: Vec<u8>,
    /// `(key, original, copy)`: the entry `key` of the image should refer to
    /// `copy`, which replaces the object `original`.
    aux: Vec<(&'static [u8], ObjectId, Stream)>,
}

/// Width and height from `/Width` and `/Height`.
fn image_dims(doc: &lopdf::Document, dict: &Dictionary) -> Option<(usize, usize)> {
    let dim = |key: &[u8]| {
        dict.get(key)
            .ok()
            .and_then(|o| num_at(doc, o))
            .filter(|v| v.is_finite() && *v >= 1.0)
            .map(|v| v as usize)
    };
    Some((dim(b"Width")?, dim(b"Height")?))
}

/// Integer value of `key`, or `default` when absent. `None` when present
/// but not a number.
fn int_entry(doc: &lopdf::Document, dict: &Dictionary, key: &[u8], default: i64) -> Option<i64> {
    match dict.get(key) {
        Err(_) => Some(default),
        Ok(o) => num_at(doc, o).filter(|v| v.is_finite()).map(|v| v as i64),
    }
}

/// The `/DecodeParms` dictionary of a stream (its first entry when it is an
/// array). Empty when absent. `None` when it is not a dictionary.
fn decode_parms(doc: &lopdf::Document, dict: &Dictionary) -> Option<Dictionary> {
    let Ok(obj) = dict.get(b"DecodeParms") else {
        return Some(Dictionary::new());
    };
    match resolve(doc, obj) {
        Object::Dictionary(d) => Some(d.clone()),
        Object::Null => Some(Dictionary::new()),
        Object::Array(items) => match items.first().map(|i| resolve(doc, i)) {
            None | Some(Object::Null) => Some(Dictionary::new()),
            Some(Object::Dictionary(d)) => Some(d.clone()),
            Some(_) => None,
        },
        _ => None,
    }
}

fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .read_to_end(&mut out)
        .ok()
        .map(|_| out)
}

/// Packed samples of an image-like stream: `width` x `height` pixels of
/// `components` samples, `bpc` bits each, rows padded to whole bytes. The
/// stream's `FlateDecode` layer and its PNG (10-15) or, for 8-bit samples,
/// TIFF (2) predictor are undone. `None` for any other filter or predictor,
/// or when the decoded size does not match.
fn image_samples(
    doc: &lopdf::Document,
    stream: &Stream,
    width: usize,
    height: usize,
    components: usize,
    bpc: usize,
) -> Option<Vec<u8>> {
    let flate = plain_filter(&stream.dict)?;
    let parms = decode_parms(doc, &stream.dict)?;
    let predictor = int_entry(doc, &parms, b"Predictor", 1)?;
    let row_bytes = (width * components * bpc).div_ceil(8);
    let raw = if flate {
        inflate(&stream.content)?
    } else {
        stream.content.clone()
    };
    if predictor == 1 {
        return (raw.len() == row_bytes * height).then_some(raw);
    }
    if !flate {
        return None;
    }
    let colors = int_entry(doc, &parms, b"Colors", 1)?;
    let parm_bpc = int_entry(doc, &parms, b"BitsPerComponent", 8)?;
    let columns = int_entry(doc, &parms, b"Columns", 1)?;
    if colors != components as i64 || parm_bpc != bpc as i64 || columns != width as i64 {
        return None;
    }
    match predictor {
        2 if bpc == 8 => {
            if raw.len() != row_bytes * height {
                return None;
            }
            Some(tiff_undo(raw, row_bytes, components))
        }
        10..=15 => {
            // PNG: each row starts with its filter type byte.
            let stride = row_bytes + 1;
            if raw.len() < stride * height {
                return None;
            }
            png_undo(
                &raw[..stride * height],
                row_bytes,
                (components * bpc / 8).max(1),
            )
        }
        _ => None,
    }
}

/// Reverses the PNG row filters (types 0 to 4). `data` is whole rows of
/// one filter byte followed by `row_bytes` filtered bytes.
fn png_undo(data: &[u8], row_bytes: usize, bpp: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() / (row_bytes + 1) * row_bytes);
    let mut prev = vec![0u8; row_bytes];
    for line in data.chunks_exact(row_bytes + 1) {
        let filter = line[0];
        let mut row = line[1..].to_vec();
        for i in 0..row_bytes {
            let left = if i >= bpp { row[i - bpp] } else { 0 };
            let up = prev[i];
            let upper_left = if i >= bpp { prev[i - bpp] } else { 0 };
            let predicted = match filter {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => paeth(left, up, upper_left),
                _ => return None,
            };
            row[i] = row[i].wrapping_add(predicted);
        }
        out.extend_from_slice(&row);
        prev = row;
    }
    Some(out)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let pa = (p - i16::from(a)).abs();
    let pb = (p - i16::from(b)).abs();
    let pc = (p - i16::from(c)).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Reverses the TIFF predictor 2 for 8-bit samples: each sample is the
/// difference from the same component of the previous pixel in its row.
fn tiff_undo(mut data: Vec<u8>, row_bytes: usize, components: usize) -> Vec<u8> {
    for row in data.chunks_mut(row_bytes) {
        for i in components..row.len() {
            row[i] = row[i].wrapping_add(row[i - components]);
        }
    }
    data
}

/// Whether an image dictionary is one whose samples this module can edit:
/// 8 bits per component, a device space with `components` components, a
/// default `/Decode` (if any), and not an image mask. Masks and decode
/// parameters are handled by the caller.
fn plain_image_dict(doc: &lopdf::Document, dict: &Dictionary, components: usize) -> bool {
    device_space(doc, dict).map(|(_, n)| n) == Some(components)
        && int_entry(doc, dict, b"BitsPerComponent", 0) == Some(8)
        && !is_image_mask(dict)
        && default_decode(dict, components)
}

fn is_image_mask(dict: &Dictionary) -> bool {
    matches!(dict.get(b"ImageMask"), Ok(Object::Boolean(true)))
}

/// Whether `/Decode` is absent or the default `[0 1 ...]`.
fn default_decode(dict: &Dictionary, components: usize) -> bool {
    match dict.get(b"Decode") {
        Err(_) => true,
        Ok(Object::Array(a)) => {
            let nums: Vec<f64> = a.iter().filter_map(operand_num).collect();
            nums.len() == 2 * components && nums.chunks(2).all(|p| p[0] == 0.0 && p[1] == 1.0)
        }
        Ok(_) => false,
    }
}

/// Whether `dict` is a DeviceGray soft mask with `bpc` bits per sample that
/// this module can edit (it carries no masks of its own).
fn plane_dict_ok(doc: &lopdf::Document, dict: &Dictionary, bpc: i64) -> bool {
    let gray =
        dict.get(b"ColorSpace").is_err() || device_space(doc, dict).map(|(_, n)| n) == Some(1);
    gray && int_entry(doc, dict, b"BitsPerComponent", 0) == Some(bpc)
        && !is_image_mask(dict)
        && !dict.has(b"SMask")
        && !dict.has(b"Mask")
        && default_decode(dict, 1)
}

/// Whether `dict` is a stencil image mask (`/ImageMask true`, 1 bit) that
/// this module can edit.
fn stencil_dict_ok(doc: &lopdf::Document, dict: &Dictionary) -> bool {
    is_image_mask(dict)
        && int_entry(doc, dict, b"BitsPerComponent", 1) == Some(1)
        && !dict.has(b"SMask")
        && !dict.has(b"Mask")
}

/// The sample value of a stencil mask that masks a pixel out (leaves the
/// page unchanged): 1 with the default `/Decode [0 1]`, 0 with `[1 0]`.
fn stencil_masked_bit(dict: &Dictionary) -> Option<u8> {
    match dict.get(b"Decode") {
        Err(_) => Some(1),
        Ok(Object::Array(a)) => {
            let nums: Vec<f64> = a.iter().filter_map(operand_num).collect();
            if nums == [0.0, 1.0] {
                Some(1)
            } else if nums == [1.0, 0.0] {
                Some(0)
            } else {
                None
            }
        }
        Ok(_) => None,
    }
}

/// The stream object `id`, cloned.
fn plane_stream(doc: &lopdf::Document, id: ObjectId) -> Option<Stream> {
    match doc.get_object(id) {
        Ok(Object::Stream(s)) => Some(s.clone()),
        _ => None,
    }
}

/// Sets the samples of the hit pixels to `value` (`components` bytes per pixel).
fn paint_pixels(samples: &mut [u8], components: usize, hit: &[bool], value: &[u8]) {
    for (i, h) in hit.iter().enumerate() {
        if *h {
            let at = i * components;
            samples[at..at + components].copy_from_slice(value);
        }
    }
}

/// Sets the bits of the hit pixels of a 1-bit, `width`-wide image to `bit`.
fn set_stencil_bits(bits: &mut [u8], width: usize, hit: &[bool], bit: u8) {
    let row_bytes = width.div_ceil(8);
    for (i, h) in hit.iter().enumerate() {
        if !*h {
            continue;
        }
        let (row, col) = (i / width, i % width);
        let mask = 0x80u8 >> (col % 8);
        let byte = &mut bits[row * row_bytes + col / 8];
        if bit == 1 {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }
}

/// A new Flate-encoded stream with `samples`, keeping `dict` but without
/// any filter or decode parameters.
fn encoded_stream(mut dict: Dictionary, samples: Vec<u8>) -> PdfResult<Stream> {
    dict.remove(b"Filter");
    dict.remove(b"DecodeParms");
    dict.remove(b"Length");
    dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
    Ok(Stream::new(dict, flate_encode(&samples)?))
}

/// Objects that `/SMask` and `/Mask` of an image refer to.
fn mask_refs(dict: &Dictionary) -> Vec<ObjectId> {
    [&b"SMask"[..], &b"Mask"[..]]
        .into_iter()
        .filter_map(|key| match dict.get(key) {
            Ok(Object::Reference(id)) => Some(*id),
            _ => None,
        })
        .collect()
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0C | 0x00)
}

fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// Span `[start, end)` of the next token at or after `from`, skipping white
/// space and comments. Strings, hex strings, names and dictionary and array
/// brackets are one token each, so keywords inside them are not seen.
fn next_token(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut i = from;
    loop {
        while i < data.len() && is_ws(data[i]) {
            i += 1;
        }
        if i < data.len() && data[i] == b'%' {
            while i < data.len() && data[i] != b'\n' && data[i] != b'\r' {
                i += 1;
            }
        } else {
            break;
        }
    }
    if i >= data.len() {
        return None;
    }
    let start = i;
    let at = |k: usize| data.get(k).copied();
    match data[i] {
        b'(' => {
            let mut depth = 0i32;
            while i < data.len() {
                match data[i] {
                    b'\\' => i += 1,
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some((start, i + 1));
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        b'<' if at(i + 1) == Some(b'<') => Some((start, start + 2)),
        b'<' => {
            let close = data[i..].iter().position(|&c| c == b'>')?;
            Some((start, i + close + 1))
        }
        b'>' if at(i + 1) == Some(b'>') => Some((start, start + 2)),
        b'>' | b'[' | b']' | b'{' | b'}' | b')' => Some((start, start + 1)),
        b'/' => {
            let mut j = i + 1;
            while j < data.len() && !is_ws(data[j]) && !is_delim(data[j]) {
                j += 1;
            }
            Some((start, j))
        }
        _ => {
            let mut j = i;
            while j < data.len() && !is_ws(data[j]) && !is_delim(data[j]) {
                j += 1;
            }
            Some((start, j))
        }
    }
}

/// The first `EI` keyword at or after `from` that is delimited by white
/// space. Returns the end of the image data and the end of `EI`.
fn find_ei(data: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut i = from;
    while i + 1 < data.len() {
        if &data[i..i + 2] == b"EI"
            && (i == from || is_ws(data[i - 1]))
            && (i + 2 == data.len() || is_ws(data[i + 2]) || is_delim(data[i + 2]))
        {
            let data_end = if i > from { i - 1 } else { i };
            return Some((data_end, i + 2));
        }
        i += 1;
    }
    None
}

/// Samples per pixel of an inline image's colour space.
fn inline_components(params: &[Object]) -> Option<usize> {
    match inline_param(params, b"ColorSpace", b"CS")? {
        Object::Name(n) => match n.as_slice() {
            b"G" | b"DeviceGray" => Some(1),
            b"RGB" | b"DeviceRGB" => Some(3),
            b"CMYK" | b"DeviceCMYK" => Some(4),
            _ => None,
        },
        _ => None,
    }
}

/// Value of an inline image parameter, under its full or abbreviated key.
/// `params` is the flat list of alternating keys and values.
fn inline_param<'a>(params: &'a [Object], long: &[u8], short: &[u8]) -> Option<&'a Object> {
    params.chunks(2).find_map(|pair| match pair {
        [Object::Name(k), v] if k.as_slice() == long || k.as_slice() == short => Some(v),
        _ => None,
    })
}

/// Width and height of an inline image.
fn inline_dims(params: &[Object]) -> Option<(usize, usize)> {
    let dim = |long: &[u8], short: &[u8]| {
        inline_param(params, long, short)
            .and_then(operand_num)
            .filter(|v| v.is_finite() && *v >= 1.0)
            .map(|v| v as usize)
    };
    Some((dim(b"Width", b"W")?, dim(b"Height", b"H")?))
}

/// Exact length of the data of an unfiltered inline image, when it can be
/// worked out from its parameters.
fn inline_data_len(params: &[Object]) -> Option<usize> {
    if inline_param(params, b"Filter", b"F").is_some() {
        return None;
    }
    let (w, h) = inline_dims(params)?;
    let (bpc, components) = if matches!(
        inline_param(params, b"ImageMask", b"IM"),
        Some(Object::Boolean(true))
    ) {
        (1, 1)
    } else {
        let bpc = inline_param(params, b"BitsPerComponent", b"BPC")
            .and_then(operand_num)
            .map(|v| v as usize)?;
        if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
            return None;
        }
        (bpc, inline_components(params)?)
    };
    Some((w * components * bpc).div_ceil(8) * h)
}

/// An inline image found in a content stream.
struct InlineImage {
    operation: Operation,
    /// Offset just past its `EI` keyword.
    end: usize,
}

/// Parses the inline image whose `BI` operator ends at `after_bi`. The
/// operation has the image's parameters as flat key/value operands,
/// followed by its data as a final string operand.
fn scan_inline_image(data: &[u8], after_bi: usize) -> Option<InlineImage> {
    let mut cur = after_bi;
    let (id_start, id_end) = loop {
        let (s, e) = next_token(data, cur)?;
        match &data[s..e] {
            b"ID" => break (s, e),
            b"EI" | b"BI" => return None,
            _ => cur = e,
        }
    };
    let mut text = data[after_bi..id_start].to_vec();
    text.extend_from_slice(b" ID");
    let params = Content::decode(&text)
        .ok()?
        .operations
        .into_iter()
        .find(|op| op.operator == "ID")?
        .operands;
    // The data starts after the single white-space byte that follows ID.
    let data_start = if id_end < data.len() && is_ws(data[id_end]) {
        id_end + 1
    } else {
        id_end
    };
    let (data_end, end) = match inline_data_len(&params) {
        Some(n) if data_start + n <= data.len() => match next_token(data, data_start + n) {
            Some((s, e)) if &data[s..e] == b"EI" => (data_start + n, e),
            _ => find_ei(data, data_start)?,
        },
        _ => find_ei(data, data_start)?,
    };
    let mut operands = params;
    operands.push(Object::String(
        data[data_start..data_end].to_vec(),
        StringFormat::Literal,
    ));
    Some(InlineImage {
        operation: Operation::new("BI", operands),
        end,
    })
}

fn decode_text(text: &[u8], ops: &mut Vec<Operation>) -> PdfResult<()> {
    if text.iter().all(|b| is_ws(*b)) {
        return Ok(());
    }
    let decoded =
        Content::decode(text).map_err(|e| PdfError::Parse(format!("cannot parse content: {e}")))?;
    ops.extend(decoded.operations);
    Ok(())
}

/// Operations of a content stream. Inline images are split out first:
/// lopdf's parser stops silently at their binary data, which would drop
/// every operator after one.
fn decode_operations(data: &[u8]) -> PdfResult<Vec<Operation>> {
    let mut ops = Vec::new();
    let mut text_from = 0;
    let mut scan = 0;
    while let Some((s, e)) = next_token(data, scan) {
        scan = e;
        if &data[s..e] != b"BI" {
            continue;
        }
        let Some(inline) = scan_inline_image(data, e) else {
            continue;
        };
        decode_text(&data[text_from..s], &mut ops)?;
        ops.push(inline.operation);
        text_from = inline.end;
        scan = inline.end;
    }
    decode_text(&data[text_from..], &mut ops)?;
    Ok(ops)
}

/// Bytes of a content stream. Inline images are written back byte for
/// byte, with their data between `ID` and `EI`.
fn encode_operations(ops: &[Operation]) -> PdfResult<Vec<u8>> {
    let mut out = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        if i > 0 {
            out.push(b'\n');
        }
        match (op.operator.as_str(), op.operands.split_last()) {
            ("BI", Some((Object::String(data, _), params))) => {
                let head = Content {
                    operations: vec![Operation::new("ID", params.to_vec())],
                }
                .encode()
                .map_err(|e| PdfError::Parse(format!("cannot encode inline image: {e}")))?;
                out.extend_from_slice(b"BI ");
                out.extend_from_slice(&head[..head.len() - 2]);
                out.extend_from_slice(b"ID ");
                out.extend_from_slice(data);
                out.extend_from_slice(b"\nEI");
            }
            _ => {
                let bytes = Content {
                    operations: std::slice::from_ref(op),
                }
                .encode()
                .map_err(|e| PdfError::Parse(format!("cannot encode content: {e}")))?;
                out.extend_from_slice(&bytes);
            }
        }
    }
    Ok(out)
}

/// A replacement for an inline image: DeviceGray, 1 bit, solid black, with
/// the same width and height. Its data is exactly `ceil(w / 8) * h` bytes.
fn black_inline_image(params: &[Object]) -> Operation {
    let (w, h) = inline_dims(params).unwrap_or((1, 1));
    let mut operands = vec![
        Object::Name(b"BPC".to_vec()),
        Object::Integer(1),
        Object::Name(b"CS".to_vec()),
        Object::Name(b"G".to_vec()),
        Object::Name(b"H".to_vec()),
        Object::Integer(h as i64),
        Object::Name(b"W".to_vec()),
        Object::Integer(w as i64),
    ];
    operands.push(Object::String(
        vec![0; w.div_ceil(8) * h],
        StringFormat::Literal,
    ));
    Operation::new("BI", operands)
}

fn flate_encode(data: &[u8]) -> PdfResult<Vec<u8>> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(data)
        .map_err(|e| PdfError::Parse(format!("cannot compress image data: {e}")))?;
    encoder
        .finish()
        .map_err(|e| PdfError::Parse(format!("cannot compress image data: {e}")))
}

fn page_object_id(inner: &lopdf::Document, page_1_indexed: usize) -> PdfResult<ObjectId> {
    let pages_id = match inner.trailer.get(b"Root") {
        Ok(Object::Reference(r)) => *r,
        _ => return Err(PdfError::Parse("no catalog".into())),
    };
    let catalog = dict_from_id(inner, pages_id)?;
    let pages_root = match catalog.get(b"Pages") {
        Ok(Object::Reference(r)) => *r,
        _ => return Err(PdfError::Parse("no /Pages".into())),
    };
    let mut found = Vec::new();
    walk_pages(inner, pages_root, &mut found, 0)?;
    let idx = page_1_indexed
        .checked_sub(1)
        .ok_or_else(|| PdfError::Parse("page index must be 1-indexed".into()))?;
    found
        .get(idx)
        .copied()
        .ok_or_else(|| PdfError::Parse(format!("page {page_1_indexed} not found")))
}

fn walk_pages(
    inner: &lopdf::Document,
    node: ObjectId,
    out: &mut Vec<ObjectId>,
    depth: usize,
) -> PdfResult<()> {
    if depth > 64 {
        return Err(PdfError::Parse("Pages tree too deep".into()));
    }
    let dict = dict_from_id(inner, node)?;
    let subtype = match dict.get(b"Subtype") {
        Ok(Object::Name(n)) => n.clone(),
        _ => Vec::new(),
    };
    let typ = match dict.get(b"Type") {
        Ok(Object::Name(n)) => n.clone(),
        _ => Vec::new(),
    };
    if subtype == b"Page" || typ == b"Page" {
        out.push(node);
        return Ok(());
    }
    let kids = match dict.get(b"Kids") {
        Ok(Object::Array(a)) => a.clone(),
        _ => {
            return Err(PdfError::Parse(format!(
                "no /Kids on pages tree node {node:?}"
            )))
        }
    };
    for k in kids {
        if let Object::Reference(r) = k {
            walk_pages(inner, r, out, depth + 1)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------
// Content stream text removal
// ---------------------------------------------------------------------

/// Row-vector affine matrix `[a b c d e f]`, as used by PDF.
type Matrix = [f64; 6];

const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Glyph box extent below and above the baseline, in font-size units.
const GLYPH_DESCENT: f64 = 0.3;
const GLYPH_ASCENT: f64 = 0.9;
/// Minimum glyph width (em) used for the box, so narrow glyphs still
/// get a usable hit area.
const MIN_GLYPH_EM: f64 = 0.5;
/// Width (thousandths of text space) assumed when a font has no width data.
const FALLBACK_WIDTH: f64 = 500.0;

/// `a × b` in row-vector convention (apply `a` first, then `b`).
fn mat_mul(a: Matrix, b: Matrix) -> Matrix {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn translate(tx: f64, ty: f64) -> Matrix {
    [1.0, 0.0, 0.0, 1.0, tx, ty]
}

fn apply(m: Matrix, x: f64, y: f64) -> (f64, f64) {
    (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
}

fn operand_num(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(f) => Some(f64::from(*f)),
        _ => None,
    }
}

/// Width data for one font resource.
#[derive(Debug, Clone)]
enum Widths {
    /// Simple fonts: `/FirstChar` and `/Widths`, with `/MissingWidth`
    /// used for codes outside that range.
    Simple {
        first: i64,
        widths: Vec<f64>,
        missing: f64,
    },
    /// Type0 fonts: `/W` map with `/DW` default.
    Cid { dw: f64, map: HashMap<u32, f64> },
}

#[derive(Debug, Clone)]
struct FontInfo {
    /// Bytes per character code (1 for simple fonts, 2 for Type0).
    code_len: usize,
    widths: Widths,
}

impl FontInfo {
    /// Used for text shown with no (or an unknown) font resource.
    fn fallback() -> Self {
        Self {
            code_len: 1,
            widths: Widths::Simple {
                first: 0,
                widths: Vec::new(),
                missing: FALLBACK_WIDTH,
            },
        }
    }

    /// Glyph width in thousandths of text space.
    fn width(&self, code: u32) -> f64 {
        match &self.widths {
            Widths::Simple {
                first,
                widths,
                missing,
            } => {
                let idx = i64::from(code) - first;
                if idx >= 0 && (idx as usize) < widths.len() {
                    widths[idx as usize]
                } else {
                    *missing
                }
            }
            Widths::Cid { dw, map } => map.get(&code).copied().unwrap_or(*dw),
        }
    }

    fn from_dict(doc: &lopdf::Document, fd: &Dictionary) -> Self {
        let is_type0 = matches!(fd.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Type0");
        if is_type0 {
            let descendant = fd
                .get(b"DescendantFonts")
                .ok()
                .and_then(|o| array_at(doc, o))
                .and_then(|a| a.first())
                .and_then(|o| dict_at(doc, o));
            let (dw, map) = match descendant {
                Some(cd) => {
                    let dw = cd
                        .get(b"DW")
                        .ok()
                        .and_then(|o| num_at(doc, o))
                        .unwrap_or(1000.0);
                    let mut map = HashMap::new();
                    if let Some(w) = cd.get(b"W").ok().and_then(|o| array_at(doc, o)) {
                        parse_cid_widths(doc, w, &mut map);
                    }
                    (dw, map)
                }
                None => (1000.0, HashMap::new()),
            };
            return Self {
                code_len: 2,
                widths: Widths::Cid { dw, map },
            };
        }

        let first = fd
            .get(b"FirstChar")
            .ok()
            .and_then(|o| num_at(doc, o))
            .unwrap_or(0.0) as i64;
        let widths_arr = fd.get(b"Widths").ok().and_then(|o| array_at(doc, o));
        let (widths, missing) = match widths_arr {
            Some(a) => {
                let missing = fd
                    .get(b"FontDescriptor")
                    .ok()
                    .and_then(|o| dict_at(doc, o))
                    .and_then(|d| d.get(b"MissingWidth").ok())
                    .and_then(|o| num_at(doc, o))
                    .unwrap_or(0.0);
                let widths = a.iter().map(|o| num_at(doc, o).unwrap_or(0.0)).collect();
                (widths, missing)
            }
            None => (Vec::new(), FALLBACK_WIDTH),
        };
        Self {
            code_len: 1,
            widths: Widths::Simple {
                first,
                widths,
                missing,
            },
        }
    }
}

/// Follow an indirect reference, if any.
fn resolve<'a>(doc: &'a lopdf::Document, obj: &'a Object) -> &'a Object {
    match obj {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(obj),
        _ => obj,
    }
}

fn num_at(doc: &lopdf::Document, obj: &Object) -> Option<f64> {
    operand_num(resolve(doc, obj))
}

fn dict_at<'a>(doc: &'a lopdf::Document, obj: &'a Object) -> Option<&'a Dictionary> {
    match resolve(doc, obj) {
        Object::Dictionary(d) => Some(d),
        Object::Stream(s) => Some(&s.dict),
        _ => None,
    }
}

fn array_at<'a>(doc: &'a lopdf::Document, obj: &'a Object) -> Option<&'a [Object]> {
    match resolve(doc, obj) {
        Object::Array(a) => Some(a.as_slice()),
        _ => None,
    }
}

/// Parse a `/W` array: `c [w1 w2 ...]` or `cfirst clast w` runs.
fn parse_cid_widths(doc: &lopdf::Document, items: &[Object], map: &mut HashMap<u32, f64>) {
    let mut i = 0;
    while i < items.len() {
        let Some(first) = num_at(doc, &items[i]) else {
            i += 1;
            continue;
        };
        let first = first.max(0.0) as u32;
        match items.get(i + 1).map(|o| resolve(doc, o)) {
            Some(Object::Array(ws)) => {
                for (k, w) in ws.iter().enumerate() {
                    if let Some(v) = num_at(doc, w) {
                        map.insert(first.saturating_add(k as u32), v);
                    }
                }
                i += 2;
            }
            Some(_) => {
                let last = items.get(i + 1).and_then(|o| num_at(doc, o));
                let w = items.get(i + 2).and_then(|o| num_at(doc, o));
                match (last, w) {
                    (Some(last), Some(w)) => {
                        let last = last.max(0.0) as u32;
                        let end = last.min(first.saturating_add(0xFFFF));
                        for c in first..=end {
                            map.insert(c, w);
                        }
                        i += 3;
                    }
                    _ => break,
                }
            }
            None => break,
        }
    }
}

/// Resources for a page, following `/Parent` for inherited entries.
fn inherited_resources(doc: &lopdf::Document, page_id: ObjectId) -> Option<Dictionary> {
    let mut cur = page_id;
    for _ in 0..64 {
        let d = doc.get_dictionary(cur).ok()?;
        if let Ok(r) = d.get(b"Resources") {
            return dict_at(doc, r).cloned();
        }
        match d.get(b"Parent") {
            Ok(Object::Reference(p)) => cur = *p,
            _ => return None,
        }
    }
    None
}

/// Fonts available to a content stream with `resources`. Index 0 is the
/// fallback font; the map gives the index of each `/Font` resource name.
fn fonts_from_resources(
    doc: &lopdf::Document,
    resources: &Dictionary,
) -> (Vec<FontInfo>, HashMap<Vec<u8>, usize>) {
    let mut fonts = vec![FontInfo::fallback()];
    let mut index = HashMap::new();
    let Some(font_dict) = resources.get(b"Font").ok().and_then(|o| dict_at(doc, o)) else {
        return (fonts, index);
    };
    for (name, obj) in font_dict.iter() {
        if let Some(fd) = dict_at(doc, obj) {
            index.insert(name.clone(), fonts.len());
            fonts.push(FontInfo::from_dict(doc, fd));
        }
    }
    (fonts, index)
}

/// Decode the page's content streams (concatenated) into operations.
fn read_page_operations(doc: &lopdf::Document, page_id: ObjectId) -> PdfResult<Vec<Operation>> {
    let mut bytes = Vec::new();
    for id in doc.get_page_contents(page_id) {
        if let Ok(Object::Stream(s)) = doc.get_object(id) {
            bytes.extend_from_slice(&stream_bytes(s, id)?);
            bytes.push(b'\n');
        }
    }
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    decode_operations(&bytes)
}

#[derive(Debug, Clone)]
struct GState {
    ctm: Matrix,
    tc: f64,
    tw: f64,
    /// Horizontal scale as a fraction (`Tz` / 100).
    th: f64,
    tl: f64,
    tfs: f64,
    trise: f64,
    /// Index into the font table.
    font: usize,
}

impl Default for GState {
    fn default() -> Self {
        Self {
            ctm: IDENTITY,
            tc: 0.0,
            tw: 0.0,
            th: 1.0,
            tl: 0.0,
            tfs: 0.0,
            trise: 0.0,
            font: 0,
        }
    }
}

/// Output of one shown string or TJ array being rebuilt.
#[derive(Default)]
struct ShowBuilder {
    out: Vec<Object>,
    cur: Vec<u8>,
    /// Pending TJ displacement (thousandths of text space), emitted
    /// after `cur` when the next kept glyph or the end is reached.
    pending: f64,
}

impl ShowBuilder {
    fn flush_text(&mut self) {
        if !self.cur.is_empty() {
            self.out.push(Object::String(
                std::mem::take(&mut self.cur),
                StringFormat::Literal,
            ));
        }
    }

    fn keep(&mut self, bytes: &[u8]) {
        if self.pending != 0.0 {
            self.flush_text();
            self.out.push(Object::Real(self.pending as f32));
            self.pending = 0.0;
        }
        self.cur.extend_from_slice(bytes);
    }

    fn remove(&mut self, kern: f64) {
        self.flush_text();
        self.pending += kern;
    }

    fn kern(&mut self, kern: f64) {
        self.pending += kern;
    }

    fn finish(mut self) -> Vec<Object> {
        self.flush_text();
        if self.pending != 0.0 {
            self.out.push(Object::Real(self.pending as f32));
        }
        self.out
    }
}

/// Interprets text state and drops glyphs inside redaction rectangles.
struct Stripper<'a> {
    rects: &'a [RedactRect],
    fonts: &'a [FontInfo],
    font_index: &'a HashMap<Vec<u8>, usize>,
    g: GState,
    stack: Vec<GState>,
    tm: Matrix,
    tlm: Matrix,
    /// Number of glyphs removed so far.
    removed: usize,
    /// `Do` operators seen: the XObject name and the CTM at the call.
    do_calls: Vec<(Vec<u8>, Matrix)>,
}

impl<'a> Stripper<'a> {
    /// `ctm` is the base CTM of the stream: identity for a page, or the
    /// form's `/Matrix` times the placement for a form.
    fn new(
        rects: &'a [RedactRect],
        fonts: &'a [FontInfo],
        font_index: &'a HashMap<Vec<u8>, usize>,
        ctm: Matrix,
    ) -> Self {
        Self {
            rects,
            fonts,
            font_index,
            g: GState {
                ctm,
                ..GState::default()
            },
            stack: Vec::new(),
            tm: IDENTITY,
            tlm: IDENTITY,
            removed: 0,
            do_calls: Vec::new(),
        }
    }

    fn run(&mut self, ops: Vec<Operation>) -> Vec<Operation> {
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            let nums: Vec<f64> = op.operands.iter().filter_map(operand_num).collect();
            match op.operator.as_str() {
                "q" => self.stack.push(self.g.clone()),
                "Q" => {
                    if let Some(g) = self.stack.pop() {
                        self.g = g;
                    }
                }
                "cm" => {
                    if let [a, b, c, d, e, f] = nums[..] {
                        self.g.ctm = mat_mul([a, b, c, d, e, f], self.g.ctm);
                    }
                }
                "BT" => {
                    self.tm = IDENTITY;
                    self.tlm = IDENTITY;
                }
                "Tc" => {
                    if let [v] = nums[..] {
                        self.g.tc = v;
                    }
                }
                "Tw" => {
                    if let [v] = nums[..] {
                        self.g.tw = v;
                    }
                }
                "Tz" => {
                    if let [v] = nums[..] {
                        self.g.th = v / 100.0;
                    }
                }
                "TL" => {
                    if let [v] = nums[..] {
                        self.g.tl = v;
                    }
                }
                "Ts" => {
                    if let [v] = nums[..] {
                        self.g.trise = v;
                    }
                }
                "Tf" => {
                    if let Some(Object::Name(name)) = op.operands.first() {
                        self.g.font = self.font_index.get(name).copied().unwrap_or(0);
                    }
                    if let Some(size) = nums.first() {
                        self.g.tfs = *size;
                    }
                }
                "Td" => {
                    if let [tx, ty] = nums[..] {
                        self.move_line(tx, ty);
                    }
                }
                "TD" => {
                    if let [tx, ty] = nums[..] {
                        self.g.tl = -ty;
                        self.move_line(tx, ty);
                    }
                }
                "Tm" => {
                    if let [a, b, c, d, e, f] = nums[..] {
                        self.tlm = [a, b, c, d, e, f];
                        self.tm = self.tlm;
                    }
                }
                "T*" => self.next_line(),
                "Do" => {
                    if let Some(Object::Name(name)) = op.operands.first() {
                        self.do_calls.push((name.clone(), self.g.ctm));
                    }
                }
                "BI" => {
                    if self.inline_touches() {
                        out.push(black_inline_image(&op.operands));
                        self.removed += 1;
                    } else {
                        out.push(op);
                    }
                    continue;
                }
                "Tj" => {
                    let (new, changed) = self.show(&op.operands);
                    if changed {
                        out.push(Operation::new("TJ", vec![Object::Array(new)]));
                    } else {
                        out.push(op);
                    }
                    continue;
                }
                "TJ" => {
                    let (new, changed) = match op.operands.first() {
                        Some(Object::Array(arr)) => self.show(arr),
                        _ => (Vec::new(), false),
                    };
                    if changed {
                        out.push(Operation::new("TJ", vec![Object::Array(new)]));
                    } else {
                        out.push(op);
                    }
                    continue;
                }
                "'" => {
                    self.next_line();
                    let (new, changed) = self.show(&op.operands);
                    if changed {
                        out.push(Operation::new("T*", vec![]));
                        out.push(Operation::new("TJ", vec![Object::Array(new)]));
                    } else {
                        out.push(op);
                    }
                    continue;
                }
                "\"" => {
                    if let [aw, ac] = nums[..] {
                        self.g.tw = aw;
                        self.g.tc = ac;
                    }
                    self.next_line();
                    let (new, changed) = self.show(op.operands.get(2..).unwrap_or(&[]));
                    if changed && op.operands.len() >= 3 {
                        out.push(Operation::new("Tw", vec![op.operands[0].clone()]));
                        out.push(Operation::new("Tc", vec![op.operands[1].clone()]));
                        out.push(Operation::new("T*", vec![]));
                        out.push(Operation::new("TJ", vec![Object::Array(new)]));
                    } else {
                        out.push(op);
                    }
                    continue;
                }
                _ => {}
            }
            out.push(op);
        }
        out
    }

    /// Whether the inline image placed by the current CTM touches a rectangle.
    fn inline_touches(&self) -> bool {
        let whole = transform_box([0.0, 0.0, 1.0, 1.0], self.g.ctm);
        self.rects.iter().any(|r| overlaps(r, &whole))
    }

    fn move_line(&mut self, tx: f64, ty: f64) {
        self.tlm = mat_mul(translate(tx, ty), self.tlm);
        self.tm = self.tlm;
    }

    fn next_line(&mut self) {
        let tl = self.g.tl;
        self.move_line(0.0, -tl);
    }

    /// Process the operands of a text-showing operator (a string, or a TJ
    /// array). Returns the rebuilt operand list and whether any glyph was
    /// removed. When nothing was removed the caller keeps the original op.
    fn show(&mut self, operands: &[Object]) -> (Vec<Object>, bool) {
        let before = self.removed;
        let mut b = ShowBuilder::default();
        for obj in operands {
            match obj {
                Object::String(bytes, _) => self.show_bytes(bytes, &mut b),
                other => {
                    if let Some(n) = operand_num(other) {
                        self.adjust(n);
                        b.kern(n);
                    }
                }
            }
        }
        let changed = self.removed > before;
        (b.finish(), changed)
    }

    /// TJ number `n` moves the text position by `-n/1000 * Tfs * Th`.
    fn adjust(&mut self, n: f64) {
        let tx = -n / 1000.0 * self.g.tfs * self.g.th;
        self.tm = mat_mul(translate(tx, 0.0), self.tm);
    }

    fn show_bytes(&mut self, bytes: &[u8], b: &mut ShowBuilder) {
        let fonts = self.fonts;
        let font = &fonts[self.g.font.min(fonts.len() - 1)];
        let g = self.g.clone();
        let code_len = font.code_len.max(1);
        let removable = g.tfs.abs() > 1e-9 && g.th.abs() > 1e-9;
        let mut i = 0;
        while i < bytes.len() {
            let end = (i + code_len).min(bytes.len());
            let chunk = &bytes[i..end];
            let code = chunk.iter().fold(0u32, |acc, &c| (acc << 8) | u32::from(c));
            let w0 = font.width(code) / 1000.0;
            let word_space = if chunk.len() == 1 && code == 32 {
                g.tw
            } else {
                0.0
            };
            // Advance in unscaled text space (before Th).
            let adv = w0 * g.tfs + g.tc + word_space;

            if removable && self.glyph_hits(&g, w0) {
                // Displacement in TJ units: -n/1000 * Tfs * Th == adv * Th.
                b.remove(-(adv * 1000.0 / g.tfs));
                self.removed += 1;
            } else {
                b.keep(chunk);
            }
            self.tm = mat_mul(translate(adv * g.th, 0.0), self.tm);
            i = end;
        }
    }

    /// Whether the glyph box (approximate, in user space) touches any
    /// redaction rectangle.
    fn glyph_hits(&self, g: &GState, w0: f64) -> bool {
        let m = mat_mul(self.tm, g.ctm);
        let x1 = w0.max(MIN_GLYPH_EM) * g.tfs * g.th;
        let y0 = g.trise - GLYPH_DESCENT * g.tfs;
        let y1 = g.trise + GLYPH_ASCENT * g.tfs;
        let corners = [
            apply(m, 0.0, y0),
            apply(m, x1, y0),
            apply(m, 0.0, y1),
            apply(m, x1, y1),
        ];
        let minx = corners.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
        let maxx = corners
            .iter()
            .map(|p| p.0)
            .fold(f64::NEG_INFINITY, f64::max);
        let miny = corners.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let maxy = corners
            .iter()
            .map(|p| p.1)
            .fold(f64::NEG_INFINITY, f64::max);
        self.rects.iter().any(|r| {
            let (rx0, rx1) = (r[0].min(r[2]), r[0].max(r[2]));
            let (ry0, ry1) = (r[1].min(r[3]), r[1].max(r[3]));
            minx <= rx1 && maxx >= rx0 && miny <= ry1 && maxy >= ry0
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Document, Stream as LoStream};

    /// Build a one-page PDF whose content stream is `content`, with an
    /// optional page `/Resources` dictionary.
    fn build_page_pdf(content: &[u8], resources: Option<Dictionary>) -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content_id = doc.add_object(LoStream::new(Dictionary::new(), content.to_vec()));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Contents", Object::Reference(content_id));
        if let Some(r) = resources {
            page.set("Resources", Object::Dictionary(r));
        }
        let page_id = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Count", Object::Integer(1));
        pages.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    fn build_pdf_with_text() -> Vec<u8> {
        build_page_pdf(b"BT /F1 18 Tf 72 720 Td (SECRET) Tj ET", None)
    }

    /// Text extraction at the lopdf level: concatenates the bytes of every
    /// string operand of Tj, TJ, ' and " in the page's content.
    fn extract_text(doc: &lopdf::Document) -> Vec<u8> {
        let page_id = page_object_id(doc, 1).unwrap();
        let ops = read_page_operations(doc, page_id).unwrap();
        let mut out = Vec::new();
        for op in &ops {
            if !matches!(op.operator.as_str(), "Tj" | "TJ" | "'" | "\"") {
                continue;
            }
            for operand in &op.operands {
                match operand {
                    Object::String(b, _) => out.extend_from_slice(b),
                    Object::Array(items) => {
                        for item in items {
                            if let Object::String(b, _) = item {
                                out.extend_from_slice(b);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        out
    }

    fn redact_doc(bytes: &[u8], rects: &[RedactRect]) -> PdfDocument {
        let mut doc = PdfDocument::load(bytes).unwrap();
        let mut p = PageRedactions::new(1);
        for r in rects {
            p.add(*r);
        }
        commit(&mut doc, &p).unwrap();
        doc
    }

    fn text_of(doc: &PdfDocument) -> String {
        String::from_utf8_lossy(&extract_text(doc.inner.as_ref().unwrap())).into_owned()
    }

    #[test]
    fn coverage_report_marks_overflows() {
        let bytes = build_pdf_with_text();
        let doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([10.0, 10.0, 100.0, 50.0]);
        p.add([10.0, 10.0, 99999.0, 50.0]);
        let r = coverage_report(&doc, &p).unwrap();
        assert_eq!(r.total, 2);
        assert_eq!(r.covered, 1);
        assert_eq!(r.uncovered.len(), 1);
    }

    #[test]
    fn commit_writes_overlay_and_redact_annot() {
        let bytes = build_pdf_with_text();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([10.0, 10.0, 100.0, 50.0]);
        let n = commit(&mut doc, &p).unwrap();
        assert_eq!(n, 1);
        let has_overlay = doc
            .inner
            .as_ref()
            .unwrap()
            .objects
            .values()
            .filter_map(|o| {
                if let Object::Stream(s) = o {
                    Some(s.content.clone())
                } else {
                    None
                }
            })
            .any(|c| String::from_utf8_lossy(&c).contains("10.0000 10.0000 90.0000 40.0000 re f"));
        assert!(has_overlay, "overlay stream not found");
        let has_annot = doc.inner.as_ref().unwrap().objects.values().any(|o| {
            if let Object::Dictionary(d) = o {
                matches!(d.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Redact")
            } else {
                false
            }
        });
        assert!(has_annot, "Redact annotation not written");
    }

    #[test]
    fn commit_refuses_overflowing_rect() {
        let bytes = build_pdf_with_text();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([10.0, 10.0, 99999.0, 50.0]);
        let err = commit(&mut doc, &p).unwrap_err();
        match err {
            PdfError::Parse(msg) => {
                assert!(msg.contains("outside the page media box"));
            }
            other => panic!("expected Parse, got {other:?}"),
        }
    }

    #[test]
    fn commit_empty_page_is_noop() {
        let bytes = build_pdf_with_text();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let p = PageRedactions::new(1);
        let n = commit(&mut doc, &p).unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn text_inside_rect_is_removed_and_outside_kept() {
        let content = b"BT /F1 18 Tf 72 720 Td (SECRET) Tj ET \
                        BT /F1 18 Tf 72 500 Td (PUBLIC) Tj ET";
        let bytes = build_page_pdf(content, None);
        let doc = redact_doc(&bytes, &[[60.0, 700.0, 300.0, 740.0]]);
        let text = text_of(&doc);
        assert!(
            !text.contains("SECRET"),
            "redacted text still extractable: {text}"
        );
        assert!(text.contains("PUBLIC"), "unredacted text lost: {text}");
    }

    #[test]
    fn partial_line_removal_keeps_neighbouring_glyphs_in_place() {
        // Glyphs are 5 units wide at 10pt with the fallback width, so
        // A=[50,55] B=[55,60] C=[60,65] D=[65,70] E=[70,75] F=[75,80].
        let content = b"BT /F1 10 Tf 1 0 0 1 50 700 Tm (ABCDEF) Tj ET \
                        BT /F1 10 Tf 1 0 0 1 50 500 Tm (PUBLIC) Tj ET";
        let bytes = build_page_pdf(content, None);
        let doc = redact_doc(&bytes, &[[61.0, 690.0, 69.0, 720.0]]);
        let text = text_of(&doc);
        assert_eq!(text, "ABEFPUBLIC");

        // The kerning that replaces C and D must keep E at x=70: a second
        // redaction on E alone has to hit it.
        let mut doc = doc;
        let mut p = PageRedactions::new(1);
        p.add([71.0, 690.0, 72.0, 720.0]);
        commit(&mut doc, &p).unwrap();
        assert_eq!(text_of(&doc), "ABFPUBLIC");
    }

    #[test]
    fn graphics_state_cm_is_applied_before_hit_test() {
        // cm shifts the text by +100, so SECRET sits at x=50 in user space.
        let content = b"q 1 0 0 1 100 0 cm BT /F1 10 Tf 1 0 0 1 -50 700 Tm (SECRET) Tj ET Q \
                        BT /F1 10 Tf 1 0 0 1 50 500 Tm (PUBLIC) Tj ET";
        let bytes = build_page_pdf(content, None);
        let doc = redact_doc(&bytes, &[[40.0, 690.0, 100.0, 720.0]]);
        let text = text_of(&doc);
        assert!(!text.contains("SECRET"), "text: {text}");
        assert!(text.contains("PUBLIC"), "text: {text}");
    }

    #[test]
    fn td_t_star_and_quote_operators_are_handled() {
        // T* moves down by TL=12 to y=688; the ' operator shows SECRET there.
        let content = b"BT /F1 10 Tf 12 TL 1 0 0 1 50 700 Tm (LINE1) Tj T* (SECRET) ' ET";
        let bytes = build_page_pdf(content, None);
        let doc = redact_doc(&bytes, &[[40.0, 680.0, 100.0, 695.0]]);
        let text = text_of(&doc);
        assert!(text.contains("LINE1"), "text: {text}");
        assert!(!text.contains("SECRET"), "text: {text}");
    }

    #[test]
    fn font_widths_are_used_for_glyph_geometry() {
        // A is 10 units wide (1000/1000 em at 10pt), B is 2 units.
        // A=[50,60], B=[60,62]. The rect touches only A.
        let mut font = Dictionary::new();
        font.set("Type", Object::Name(b"Font".to_vec()));
        font.set("Subtype", Object::Name(b"Type1".to_vec()));
        font.set("FirstChar", Object::Integer(65));
        font.set(
            "Widths",
            Object::Array(vec![Object::Integer(1000), Object::Integer(200)]),
        );
        let mut fonts = Dictionary::new();
        fonts.set("F1", Object::Dictionary(font));
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(fonts));
        let bytes = build_page_pdf(
            b"BT /F1 10 Tf 1 0 0 1 50 700 Tm (AB) Tj ET",
            Some(resources),
        );
        let doc = redact_doc(&bytes, &[[55.0, 690.0, 58.0, 720.0]]);
        assert_eq!(text_of(&doc), "B");
    }

    #[test]
    fn type0_two_byte_codes_are_split_correctly() {
        // Two 2-byte codes, each 500 units wide (DW) at 10pt: [50,55] and [55,60].
        let mut cid = Dictionary::new();
        cid.set("Type", Object::Name(b"Font".to_vec()));
        cid.set("Subtype", Object::Name(b"CIDFontType2".to_vec()));
        cid.set("DW", Object::Integer(500));
        let mut font = Dictionary::new();
        font.set("Type", Object::Name(b"Font".to_vec()));
        font.set("Subtype", Object::Name(b"Type0".to_vec()));
        font.set("Encoding", Object::Name(b"Identity-H".to_vec()));
        font.set(
            "DescendantFonts",
            Object::Array(vec![Object::Dictionary(cid)]),
        );
        let mut fonts = Dictionary::new();
        fonts.set("F2", Object::Dictionary(font));
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(fonts));
        let bytes = build_page_pdf(
            b"BT /F2 10 Tf 1 0 0 1 50 700 Tm <00010002> Tj ET",
            Some(resources),
        );
        let doc = redact_doc(&bytes, &[[56.0, 690.0, 59.0, 720.0]]);
        assert_eq!(extract_text(doc.inner.as_ref().unwrap()), vec![0x00, 0x01]);
    }

    #[test]
    fn tj_array_kerning_is_respected() {
        // [(AB) -1000 (CD)] TJ: -1000 moves 10 units right, so C starts at
        // x = 50 + 10 + 10 = 70. Rect covers C only.
        let bytes = build_page_pdf(
            b"BT /F1 10 Tf 1 0 0 1 50 700 Tm [(AB) -1000 (CD)] TJ ET",
            None,
        );
        let doc = redact_doc(&bytes, &[[71.0, 690.0, 72.0, 720.0]]);
        assert_eq!(text_of(&doc), "ABD");
    }

    #[test]
    fn original_content_bytes_are_not_left_in_file() {
        let bytes = build_pdf_with_text();
        let doc = redact_doc(&bytes, &[[60.0, 700.0, 300.0, 740.0]]);
        let mut out = Vec::new();
        doc.save(&mut out).unwrap();
        let needle = b"(SECRET)";
        assert!(
            !out.windows(needle.len()).any(|w| w == needle),
            "removed text still present in saved bytes"
        );
    }

    /// Multi-page PDF builder for the form and annotation tests.
    struct TestPdf {
        doc: Document,
        pages_id: ObjectId,
        pages: Vec<ObjectId>,
    }

    impl TestPdf {
        fn new() -> Self {
            let mut doc = Document::with_version("1.4");
            let pages_id = doc.new_object_id();
            Self {
                doc,
                pages_id,
                pages: Vec::new(),
            }
        }

        fn stream(&mut self, dict: Dictionary, content: &[u8]) -> ObjectId {
            self.doc.add_object(LoStream::new(dict, content.to_vec()))
        }

        fn add_page(
            &mut self,
            content: &[u8],
            resources: Dictionary,
            annots: Vec<ObjectId>,
        ) -> ObjectId {
            let content_id = self.stream(Dictionary::new(), content);
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(self.pages_id));
            page.set(
                "MediaBox",
                Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
            );
            page.set("Contents", Object::Reference(content_id));
            page.set("Resources", Object::Dictionary(resources));
            if !annots.is_empty() {
                page.set(
                    "Annots",
                    Object::Array(annots.into_iter().map(Object::Reference).collect()),
                );
            }
            let id = self.doc.add_object(Object::Dictionary(page));
            self.pages.push(id);
            id
        }

        fn finish(mut self) -> Vec<u8> {
            let mut pages = Dictionary::new();
            pages.set("Type", Object::Name(b"Pages".to_vec()));
            pages.set("Count", Object::Integer(self.pages.len() as i64));
            pages.set(
                "Kids",
                Object::Array(self.pages.iter().map(|p| Object::Reference(*p)).collect()),
            );
            self.doc
                .objects
                .insert(self.pages_id, Object::Dictionary(pages));
            let mut catalog = Dictionary::new();
            catalog.set("Type", Object::Name(b"Catalog".to_vec()));
            catalog.set("Pages", Object::Reference(self.pages_id));
            let catalog_id = self.doc.add_object(Object::Dictionary(catalog));
            self.doc.trailer.set("Root", Object::Reference(catalog_id));
            let mut buf = Vec::new();
            self.doc.save_to(&mut buf).unwrap();
            buf
        }
    }

    fn form_dict(bbox: [i64; 4]) -> Dictionary {
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"XObject".to_vec()));
        d.set("Subtype", Object::Name(b"Form".to_vec()));
        d.set(
            "BBox",
            Object::Array(bbox.iter().map(|v| Object::Integer(*v)).collect()),
        );
        d
    }

    fn xobject_resources(entries: &[(&str, ObjectId)]) -> Dictionary {
        let mut xobjects = Dictionary::new();
        for (name, id) in entries {
            xobjects.set(*name, Object::Reference(*id));
        }
        let mut res = Dictionary::new();
        res.set("XObject", Object::Dictionary(xobjects));
        res
    }

    fn annot_object(rect: [i64; 4], ap_stream: ObjectId) -> Object {
        let mut ap = Dictionary::new();
        ap.set("N", Object::Reference(ap_stream));
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"Annot".to_vec()));
        d.set("Subtype", Object::Name(b"Square".to_vec()));
        d.set(
            "Rect",
            Object::Array(rect.iter().map(|v| Object::Integer(*v)).collect()),
        );
        d.set("AP", Object::Dictionary(ap));
        Object::Dictionary(d)
    }

    /// Text shown by a list of operations (Tj, TJ, ', ").
    fn ops_text(ops: &[Operation]) -> String {
        let mut out = Vec::new();
        for op in ops {
            if !matches!(op.operator.as_str(), "Tj" | "TJ" | "'" | "\"") {
                continue;
            }
            for operand in &op.operands {
                match operand {
                    Object::String(b, _) => out.extend_from_slice(b),
                    Object::Array(items) => {
                        for item in items {
                            if let Object::String(b, _) = item {
                                out.extend_from_slice(b);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn stream_text(doc: &lopdf::Document, id: ObjectId) -> String {
        match doc.get_object(id) {
            Ok(Object::Stream(s)) => {
                let bytes = stream_bytes(s, id).unwrap();
                ops_text(&Content::decode(&bytes).unwrap().operations)
            }
            other => panic!("object {id:?} is not a stream: {other:?}"),
        }
    }

    /// The object id that page `page` (1-indexed) binds to XObject `name`.
    fn page_xobject_id(doc: &PdfDocument, page: usize, name: &[u8]) -> Option<ObjectId> {
        let inner = doc.inner.as_ref().unwrap();
        let page_id = page_object_id(inner, page).unwrap();
        let res = inherited_resources(inner, page_id)?;
        let xobjects = res.get(b"XObject").ok().and_then(|o| dict_at(inner, o))?;
        match xobjects.get(name).ok()? {
            Object::Reference(id) => Some(*id),
            _ => None,
        }
    }

    fn page_form_text(doc: &PdfDocument, page: usize, name: &[u8]) -> String {
        let id = page_xobject_id(doc, page, name).expect("XObject present");
        stream_text(doc.inner.as_ref().unwrap(), id)
    }

    /// Appearance text of every non-/Redact annotation on page `page`.
    fn annot_appearance_texts(doc: &PdfDocument, page: usize) -> Vec<String> {
        let inner = doc.inner.as_ref().unwrap();
        let page_id = page_object_id(inner, page).unwrap();
        let page_dict = dict_from_id(inner, page_id).unwrap();
        let annots = match page_dict.get(b"Annots") {
            Ok(Object::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        let mut texts = Vec::new();
        for entry in annots {
            let Object::Reference(id) = entry else {
                panic!("annotation is not indirect");
            };
            let Ok(Object::Dictionary(annot)) = inner.get_object(id) else {
                panic!("annotation {id:?} is not a dictionary");
            };
            if matches!(annot.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Redact") {
                continue;
            }
            let Ok(Object::Dictionary(ap)) = annot.get(b"AP") else {
                panic!("annotation has no /AP");
            };
            let Ok(Object::Reference(n)) = ap.get(b"N") else {
                panic!("appearance has no /N reference");
            };
            texts.push(stream_text(inner, *n));
        }
        texts
    }

    fn saved_bytes_contain(doc: &PdfDocument, needle: &[u8]) -> bool {
        let mut out = Vec::new();
        doc.save(&mut out).unwrap();
        out.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn form_xobject_text_under_rect_is_removed() {
        let mut t = TestPdf::new();
        let form = t.stream(
            form_dict([0, 0, 612, 792]),
            b"BT /F1 10 Tf 1 0 0 1 50 700 Tm (SECRET) Tj ET \
              BT /F1 10 Tf 1 0 0 1 50 500 Tm (PUBLIC) Tj ET",
        );
        t.add_page(b"q /Fm1 Do Q", xobject_resources(&[("Fm1", form)]), vec![]);
        let mut doc = PdfDocument::load(&t.finish()).unwrap();
        let mut p = PageRedactions::new(1);
        // Covers SECRET (x 50..80) at y 697..709; PUBLIC is at y 500.
        p.add([45.0, 690.0, 300.0, 740.0]);
        assert_eq!(commit(&mut doc, &p).unwrap(), 1);

        let text = page_form_text(&doc, 1, b"Fm1");
        assert!(
            !text.contains("SECRET"),
            "form text still extractable: {text}"
        );
        assert!(
            text.contains("PUBLIC"),
            "form text outside rect lost: {text}"
        );
        assert!(
            !saved_bytes_contain(&doc, b"(SECRET)"),
            "removed form text still present in saved bytes"
        );
    }

    #[test]
    fn shared_form_keeps_text_on_unredacted_page() {
        let mut t = TestPdf::new();
        let form = t.stream(
            form_dict([0, 0, 612, 792]),
            b"BT /F1 10 Tf 1 0 0 1 50 700 Tm (SECRET) Tj ET",
        );
        t.add_page(b"q /Fm1 Do Q", xobject_resources(&[("Fm1", form)]), vec![]);
        t.add_page(b"q /Fm1 Do Q", xobject_resources(&[("Fm1", form)]), vec![]);
        let mut doc = PdfDocument::load(&t.finish()).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([45.0, 690.0, 300.0, 740.0]);
        commit(&mut doc, &p).unwrap();

        assert!(!page_form_text(&doc, 1, b"Fm1").contains("SECRET"));
        assert_ne!(page_xobject_id(&doc, 1, b"Fm1"), Some(form));
        assert_eq!(page_xobject_id(&doc, 2, b"Fm1"), Some(form));
        assert!(
            page_form_text(&doc, 2, b"Fm1").contains("SECRET"),
            "unredacted page lost text from the shared form"
        );
    }

    #[test]
    fn form_away_from_rects_is_left_alone() {
        let mut t = TestPdf::new();
        let form = t.stream(
            form_dict([0, 0, 50, 20]),
            b"BT /F1 10 Tf 1 0 0 1 2 2 Tm (SECRET) Tj ET",
        );
        t.add_page(
            b"q 1 0 0 1 400 100 cm /Fm1 Do Q",
            xobject_resources(&[("Fm1", form)]),
            vec![],
        );
        let mut doc = PdfDocument::load(&t.finish()).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([45.0, 690.0, 300.0, 740.0]);
        commit(&mut doc, &p).unwrap();

        assert_eq!(page_xobject_id(&doc, 1, b"Fm1"), Some(form));
        assert!(page_form_text(&doc, 1, b"Fm1").contains("SECRET"));
    }

    #[test]
    fn annotation_appearance_text_under_rect_is_removed() {
        let mut t = TestPdf::new();
        // The appearance BBox maps onto the annotation Rect, so local (2,2)
        // lands at (52,692) on the page, inside the redaction rect.
        let ap1 = t.stream(
            form_dict([0, 0, 100, 20]),
            b"BT /F1 10 Tf 1 0 0 1 2 2 Tm (SECRET) Tj ET \
              BT /F1 10 Tf 1 0 0 1 60 2 Tm (PUBLIC) Tj ET",
        );
        let ap2 = t.stream(
            form_dict([0, 0, 100, 20]),
            b"BT /F1 10 Tf 1 0 0 1 2 2 Tm (KEEP) Tj ET",
        );
        let annot1 = t.doc.add_object(annot_object([50, 690, 150, 710], ap1));
        let annot2 = t.doc.add_object(annot_object([300, 300, 400, 320], ap2));
        t.add_page(b"q Q", Dictionary::new(), vec![annot1, annot2]);
        let mut doc = PdfDocument::load(&t.finish()).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([40.0, 690.0, 100.0, 720.0]);
        commit(&mut doc, &p).unwrap();

        assert_eq!(
            annot_appearance_texts(&doc, 1),
            vec!["PUBLIC".to_string(), "KEEP".to_string()]
        );
        assert!(
            !saved_bytes_contain(&doc, b"(SECRET)"),
            "removed appearance text still present in saved bytes"
        );
    }

    /// Page content that draws `/Im1` as a 40x40 square at (100, 100).
    /// Its top-left pixel (row 0, column 0) covers x 100..110, y 130..140.
    const DRAW_IMAGE: &[u8] = b"q 40 0 0 40 100 100 cm /Im1 Do Q";

    /// Rectangle that covers only the top-left pixel of the image above.
    const TOP_LEFT_PIXEL: RedactRect = [101.0, 131.0, 109.0, 139.0];

    /// One page per entry in `contents`; every page's `/Im1` XObject is the
    /// same `image` object.
    fn build_image_pdf(contents: &[&[u8]], image: LoStream) -> Vec<u8> {
        build_image_pdf_with(contents, |doc| doc.add_object(image))
    }

    /// Like `build_image_pdf`, with the image object added by `add_image`.
    fn build_image_pdf_with(
        contents: &[&[u8]],
        add_image: impl FnOnce(&mut Document) -> ObjectId,
    ) -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let image_id = add_image(&mut doc);
        let mut kids = Vec::new();
        for content in contents {
            let content_id = doc.add_object(LoStream::new(Dictionary::new(), content.to_vec()));
            let mut xobjects = Dictionary::new();
            xobjects.set("Im1", Object::Reference(image_id));
            let mut resources = Dictionary::new();
            resources.set("XObject", Object::Dictionary(xobjects));
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(pages_id));
            page.set(
                "MediaBox",
                Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
            );
            page.set("Contents", Object::Reference(content_id));
            page.set("Resources", Object::Dictionary(resources));
            kids.push(Object::Reference(doc.add_object(Object::Dictionary(page))));
        }
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Count", Object::Integer(contents.len() as i64));
        pages.set("Kids", Object::Array(kids));
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    fn image_dict(width: i64, height: i64, space: &[u8]) -> Dictionary {
        let mut dict = Dictionary::new();
        dict.set("Type", Object::Name(b"XObject".to_vec()));
        dict.set("Subtype", Object::Name(b"Image".to_vec()));
        dict.set("Width", Object::Integer(width));
        dict.set("Height", Object::Integer(height));
        dict.set("BitsPerComponent", Object::Integer(8));
        dict.set("ColorSpace", Object::Name(space.to_vec()));
        dict
    }

    /// Raw 4x4 RGB samples: pixel (row, col) is `[10 * row + col, 20 * col, 200]`.
    fn rgb_pattern() -> Vec<u8> {
        let mut out = Vec::new();
        for row in 0..4u8 {
            for col in 0..4u8 {
                out.extend_from_slice(&[10 * row + col, 20 * col, 200]);
            }
        }
        out
    }

    fn rgb_4x4_flate() -> LoStream {
        let encoded = flate_encode(&rgb_pattern()).unwrap();
        let mut dict = image_dict(4, 4, b"DeviceRGB");
        dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        LoStream::new(dict, encoded)
    }

    /// Samples of an image stream: Flate-decoded when it has that filter.
    fn decoded(img: &LoStream) -> Vec<u8> {
        if matches!(img.dict.get(b"Filter"), Ok(Object::Name(n)) if n == b"FlateDecode") {
            let mut out = Vec::new();
            flate2::read::ZlibDecoder::new(&img.content[..])
                .read_to_end(&mut out)
                .unwrap();
            out
        } else {
            img.content.clone()
        }
    }

    /// The `/Im1` XObject of `page` (1-indexed), as its id and stream.
    fn page_image(doc: &PdfDocument, page: usize) -> (ObjectId, LoStream) {
        let inner = doc.inner.as_ref().unwrap();
        let page_id = page_object_id(inner, page).unwrap();
        let page_dict = dict_from_id(inner, page_id).unwrap();
        let resources = dict_at(inner, page_dict.get(b"Resources").unwrap()).unwrap();
        let xobjects = dict_at(inner, resources.get(b"XObject").unwrap()).unwrap();
        let Ok(Object::Reference(id)) = xobjects.get(b"Im1") else {
            panic!("/Im1 is not a reference");
        };
        match inner.get_object(*id).unwrap() {
            Object::Stream(s) => (*id, s.clone()),
            other => panic!("/Im1 is not a stream: {other:?}"),
        }
    }

    #[test]
    fn commit_blanks_flate_rgb_pixels_under_rect() {
        let bytes = build_image_pdf(&[DRAW_IMAGE], rgb_4x4_flate());
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add(TOP_LEFT_PIXEL);
        let report = commit_report(&mut doc, &p).unwrap();
        assert_eq!(report.rects, 1);
        assert_eq!(report.images_altered, 1);

        let (_, img) = page_image(&doc, 1);
        assert_eq!(img.dict.get(b"Width").unwrap().as_i64().unwrap(), 4);
        assert_eq!(img.dict.get(b"Height").unwrap().as_i64().unwrap(), 4);
        assert!(matches!(img.dict.get(b"Filter"), Ok(Object::Name(n)) if n == b"FlateDecode"));
        let samples = decoded(&img);
        let original = rgb_pattern();
        assert_eq!(samples.len(), original.len());
        for row in 0..4 {
            for col in 0..4 {
                let at = (row * 4 + col) * 3;
                let expected: [u8; 3] = if (row, col) == (0, 0) {
                    [0, 0, 0]
                } else {
                    [original[at], original[at + 1], original[at + 2]]
                };
                assert_eq!(&samples[at..at + 3], &expected[..], "pixel ({row}, {col})");
            }
        }
    }

    #[test]
    fn commit_keeps_shared_image_on_unredacted_page() {
        let bytes = build_image_pdf(&[DRAW_IMAGE, DRAW_IMAGE], rgb_4x4_flate());
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let (original_id, _) = page_image(&doc, 2);
        let mut p = PageRedactions::new(1);
        p.add(TOP_LEFT_PIXEL);
        assert_eq!(commit_report(&mut doc, &p).unwrap().images_altered, 1);

        let (page1_id, page1_img) = page_image(&doc, 1);
        assert_ne!(page1_id, original_id, "redacted page must get a new image");
        assert_eq!(&decoded(&page1_img)[0..3], &[0, 0, 0]);

        let (page2_id, page2_img) = page_image(&doc, 2);
        assert_eq!(
            page2_id, original_id,
            "unredacted page must keep the original"
        );
        assert_eq!(decoded(&page2_img), rgb_pattern());
    }

    #[test]
    fn commit_replaces_unsupported_image_with_black() {
        // Not a real JPEG: the bytes are never decoded.
        let mut dict = image_dict(4, 4, b"DeviceRGB");
        dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
        let image = LoStream::new(dict, vec![0xFF, 0xD8, 0x12, 0x34, 0x56]);
        let bytes = build_image_pdf(&[DRAW_IMAGE], image);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add(TOP_LEFT_PIXEL);
        assert_eq!(commit_report(&mut doc, &p).unwrap().images_altered, 1);

        let (_, img) = page_image(&doc, 1);
        assert!(matches!(img.dict.get(b"Filter"), Ok(Object::Name(n)) if n == b"FlateDecode"));
        assert_eq!(img.dict.get(b"Width").unwrap().as_i64().unwrap(), 4);
        assert_eq!(img.dict.get(b"Height").unwrap().as_i64().unwrap(), 4);
        assert!(matches!(img.dict.get(b"ColorSpace"), Ok(Object::Name(n)) if n == b"DeviceRGB"));
        assert_eq!(decoded(&img), vec![0u8; 4 * 4 * 3]);
    }

    #[test]
    fn commit_leaves_image_alone_when_rect_misses_it() {
        let bytes = build_image_pdf(&[DRAW_IMAGE], rgb_4x4_flate());
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let (before, _) = page_image(&doc, 1);
        let mut p = PageRedactions::new(1);
        p.add([400.0, 400.0, 450.0, 450.0]);
        let report = commit_report(&mut doc, &p).unwrap();
        assert_eq!(report.images_altered, 0);
        let (after, img) = page_image(&doc, 1);
        assert_eq!(before, after);
        assert_eq!(decoded(&img), rgb_pattern());
    }

    /// Asserts that pixel (0, 0) of `samples` is zero and every other pixel
    /// equals the same pixel of `original`.
    fn assert_only_top_left_blank(samples: &[u8], original: &[u8], components: usize) {
        assert_eq!(samples.len(), original.len());
        for (i, px) in samples.chunks(components).enumerate() {
            if i == 0 {
                assert!(px.iter().all(|b| *b == 0), "pixel (0, 0) is {px:?}");
            } else {
                let at = i * components;
                assert_eq!(px, &original[at..at + components], "pixel {i}");
            }
        }
    }

    /// Forward PNG filtering of whole rows of `row_bytes`; row `r` uses
    /// filter type `filters[r % filters.len()]`.
    fn png_encode(samples: &[u8], row_bytes: usize, bpp: usize, filters: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut prev = vec![0u8; row_bytes];
        for (r, row) in samples.chunks(row_bytes).enumerate() {
            let filter = filters[r % filters.len()];
            out.push(filter);
            for (i, byte) in row.iter().enumerate() {
                let left = if i >= bpp { row[i - bpp] } else { 0 };
                let up = prev[i];
                let upper_left = if i >= bpp { prev[i - bpp] } else { 0 };
                let predicted = match filter {
                    0 => 0,
                    1 => left,
                    2 => up,
                    3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                    _ => paeth(left, up, upper_left),
                };
                out.push(byte.wrapping_sub(predicted));
            }
            prev = row.to_vec();
        }
        out
    }

    /// Dictionary of a FlateDecode image with the given DecodeParms entries.
    fn predicted_image_dict(
        width: i64,
        height: i64,
        space: &[u8],
        predictor: i64,
        colors: i64,
    ) -> Dictionary {
        let mut parms = Dictionary::new();
        parms.set("Predictor", Object::Integer(predictor));
        parms.set("Colors", Object::Integer(colors));
        parms.set("BitsPerComponent", Object::Integer(8));
        parms.set("Columns", Object::Integer(width));
        let mut dict = image_dict(width, height, space);
        dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        dict.set("DecodeParms", Object::Dictionary(parms));
        dict
    }

    #[test]
    fn png_up_predicted_rgb_image_is_blanked_under_rect() {
        let encoded = png_encode(&rgb_pattern(), 12, 3, &[2]);
        let dict = predicted_image_dict(4, 4, b"DeviceRGB", 12, 3);
        let image = LoStream::new(dict, flate_encode(&encoded).unwrap());
        let bytes = build_image_pdf(&[DRAW_IMAGE], image);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add(TOP_LEFT_PIXEL);
        assert_eq!(commit_report(&mut doc, &p).unwrap().images_altered, 1);

        let (_, img) = page_image(&doc, 1);
        assert!(
            img.dict.get(b"DecodeParms").is_err(),
            "the re-encoded image must not keep its predictor"
        );
        assert!(matches!(img.dict.get(b"Filter"), Ok(Object::Name(n)) if n == b"FlateDecode"));
        assert_only_top_left_blank(&decoded(&img), &rgb_pattern(), 3);
    }

    #[test]
    fn png_predictors_of_every_filter_type_are_undone() {
        let samples: Vec<u8> = (0..6 * 5 * 3).map(|i| ((i * 37) % 251) as u8).collect();
        let encoded = png_encode(&samples, 18, 3, &[0, 1, 2, 3, 4]);
        let dict = predicted_image_dict(6, 5, b"DeviceRGB", 15, 3);
        let stream = LoStream::new(dict, flate_encode(&encoded).unwrap());
        let doc = Document::with_version("1.4");
        assert_eq!(image_samples(&doc, &stream, 6, 5, 3, 8), Some(samples));
    }

    #[test]
    fn tiff_predictor_two_is_undone() {
        let samples = rgb_pattern();
        // Each component is stored as its difference from the same
        // component of the previous pixel in the row.
        let mut encoded = Vec::new();
        for row in samples.chunks(12) {
            for (i, byte) in row.iter().enumerate() {
                encoded.push(if i < 3 {
                    *byte
                } else {
                    byte.wrapping_sub(row[i - 3])
                });
            }
        }
        let dict = predicted_image_dict(4, 4, b"DeviceRGB", 2, 3);
        let stream = LoStream::new(dict, flate_encode(&encoded).unwrap());
        let doc = Document::with_version("1.4");
        assert_eq!(image_samples(&doc, &stream, 4, 4, 3, 8), Some(samples));
    }

    #[test]
    fn smask_image_is_blanked_in_colour_and_alpha_under_rect() {
        let alpha: Vec<u8> = (0..16).map(|i| 200 + i as u8).collect();
        let bytes = build_image_pdf_with(&[DRAW_IMAGE], |doc| {
            let mut smask_dict = image_dict(4, 4, b"DeviceGray");
            smask_dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
            let smask_id = doc.add_object(LoStream::new(smask_dict, flate_encode(&alpha).unwrap()));
            let mut dict = image_dict(4, 4, b"DeviceRGB");
            dict.set("Filter", Object::Name(b"FlateDecode".to_vec()));
            dict.set("SMask", Object::Reference(smask_id));
            doc.add_object(LoStream::new(dict, flate_encode(&rgb_pattern()).unwrap()))
        });
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add(TOP_LEFT_PIXEL);
        assert_eq!(commit_report(&mut doc, &p).unwrap().images_altered, 1);

        let (_, img) = page_image(&doc, 1);
        assert_only_top_left_blank(&decoded(&img), &rgb_pattern(), 3);

        let inner = doc.inner.as_ref().unwrap();
        let Ok(Object::Reference(smask_id)) = img.dict.get(b"SMask") else {
            panic!("the image lost its SMask reference");
        };
        let Ok(Object::Stream(smask)) = inner.get_object(*smask_id) else {
            panic!("SMask is not a stream");
        };
        let mut expected = alpha.clone();
        expected[0] = 0;
        assert_eq!(
            decoded(smask),
            expected,
            "alpha must be zero under the rect"
        );
    }

    #[test]
    fn stencil_mask_bits_are_masked_under_rect() {
        let bytes = build_image_pdf_with(&[DRAW_IMAGE], |doc| {
            // 1-bit stencil, all samples 0 (painted); the top-left bit is cleared by redaction.
            let mut mask_dict = Dictionary::new();
            mask_dict.set("Type", Object::Name(b"XObject".to_vec()));
            mask_dict.set("Subtype", Object::Name(b"Image".to_vec()));
            mask_dict.set("Width", Object::Integer(4));
            mask_dict.set("Height", Object::Integer(4));
            mask_dict.set("BitsPerComponent", Object::Integer(1));
            mask_dict.set("ImageMask", Object::Boolean(true));
            let mask_id = doc.add_object(LoStream::new(mask_dict, vec![0u8; 4]));
            let mut dict = image_dict(4, 4, b"DeviceRGB");
            dict.set("Mask", Object::Reference(mask_id));
            doc.add_object(LoStream::new(dict, rgb_pattern()))
        });
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add(TOP_LEFT_PIXEL);
        assert_eq!(commit_report(&mut doc, &p).unwrap().images_altered, 1);

        let (_, img) = page_image(&doc, 1);
        assert_only_top_left_blank(&decoded(&img), &rgb_pattern(), 3);
        let inner = doc.inner.as_ref().unwrap();
        let Ok(Object::Reference(mask_id)) = img.dict.get(b"Mask") else {
            panic!("the image lost its Mask reference");
        };
        let Ok(Object::Stream(mask)) = inner.get_object(*mask_id) else {
            panic!("Mask is not a stream");
        };
        assert_eq!(decoded(mask), vec![0x80, 0, 0, 0]);
    }

    #[test]
    fn colour_key_mask_is_kept_and_colour_is_blanked() {
        let key = Object::Array(vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(250),
            Object::Integer(255),
        ]);
        let mut dict = image_dict(4, 4, b"DeviceRGB");
        dict.set("Mask", key);
        let bytes = build_image_pdf(&[DRAW_IMAGE], LoStream::new(dict, rgb_pattern()));
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add(TOP_LEFT_PIXEL);
        assert_eq!(commit_report(&mut doc, &p).unwrap().images_altered, 1);

        let (_, img) = page_image(&doc, 1);
        assert!(matches!(img.dict.get(b"Mask"), Ok(Object::Array(a)) if a.len() == 6));
        assert_only_top_left_blank(&decoded(&img), &rgb_pattern(), 3);
    }

    /// Raw page content bytes after decoding their filters.
    fn page_content_bytes(doc: &PdfDocument) -> Vec<u8> {
        let inner = doc.inner.as_ref().unwrap();
        let page_id = page_object_id(inner, 1).unwrap();
        let mut out = Vec::new();
        for id in inner.get_page_contents(page_id) {
            if let Ok(Object::Stream(s)) = inner.get_object(id) {
                out.extend(stream_bytes(s, id).unwrap());
                out.push(b'\n');
            }
        }
        out
    }

    /// 48 bytes of 4x4 RGB inline image data, none of them white space.
    fn inline_rgb_data() -> Vec<u8> {
        (0..48u8).map(|i| 0x90 + i).collect()
    }

    #[test]
    fn inline_image_under_rect_is_replaced_and_its_bytes_are_gone() {
        let data = inline_rgb_data();
        let mut content = b"q 100 0 0 100 50 50 cm BI /W 4 /H 4 /BPC 8 /CS /RGB ID ".to_vec();
        content.extend_from_slice(&data);
        content.extend_from_slice(b"\nEI Q BT /F1 12 Tf 300 300 Td (KEEP) Tj ET");
        let bytes = build_page_pdf(&content, None);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([60.0, 60.0, 70.0, 70.0]);
        commit(&mut doc, &p).unwrap();

        assert!(
            !saved_bytes_contain(&doc, &data),
            "original inline image data survived the save"
        );
        let ops = decode_operations(&page_content_bytes(&doc)).unwrap();
        let bi = ops
            .iter()
            .find(|op| op.operator == "BI")
            .expect("the inline image is replaced by another inline image");
        assert_eq!(inline_dims(&bi.operands), Some((4, 4)));
        let Some(Object::String(px, _)) = bi.operands.last() else {
            panic!("replacement has no data");
        };
        assert_eq!(px, &vec![0u8; 4], "1-bit black: four bytes, one per row");
        assert!(text_of(&doc).contains("KEEP"), "text after EI must survive");
    }

    #[test]
    fn inline_image_away_from_rect_is_copied_byte_for_byte() {
        let data = inline_rgb_data();
        let mut content = b"q 10 0 0 10 500 500 cm BI /W 4 /H 4 /BPC 8 /CS /RGB ID ".to_vec();
        content.extend_from_slice(&data);
        content.extend_from_slice(b"\nEI Q BT /F1 18 Tf 72 720 Td (SECRET) Tj ET");
        let bytes = build_page_pdf(&content, None);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([70.0, 715.0, 130.0, 745.0]);
        commit(&mut doc, &p).unwrap();

        let mut expected = b"BI /W 4 /H 4 /BPC 8 /CS /RGB ID ".to_vec();
        expected.extend_from_slice(&data);
        expected.extend_from_slice(b"\nEI");
        let saved = page_content_bytes(&doc);
        assert!(
            saved
                .windows(expected.len())
                .any(|w| w == expected.as_slice()),
            "untouched inline image was not copied byte for byte"
        );
        assert!(!text_of(&doc).contains("SECRET"));
    }

    #[test]
    fn filtered_inline_image_under_rect_is_replaced() {
        let encoded = flate_encode(&rgb_pattern()).unwrap();
        let mut content =
            b"q 100 0 0 100 50 50 cm BI /W 4 /H 4 /BPC 8 /CS /RGB /F /Fl ID ".to_vec();
        content.extend_from_slice(&encoded);
        content.extend_from_slice(b"\nEI Q BT /F1 12 Tf 300 300 Td (KEEP) Tj ET");
        let bytes = build_page_pdf(&content, None);
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut p = PageRedactions::new(1);
        p.add([60.0, 60.0, 70.0, 70.0]);
        commit(&mut doc, &p).unwrap();

        assert!(!saved_bytes_contain(&doc, &encoded));
        assert!(text_of(&doc).contains("KEEP"));
    }

    #[test]
    fn operators_after_an_inline_image_are_kept() {
        let ops =
            decode_operations(b"BT (A) Tj ET BI /W 1 /H 1 /BPC 8 /CS /G ID \x07 EI BT (B) Tj ET")
                .unwrap();
        let names: Vec<&str> = ops.iter().map(|op| op.operator.as_str()).collect();
        assert_eq!(names, ["BT", "Tj", "ET", "BI", "BT", "Tj", "ET"]);
        let again = decode_operations(&encode_operations(&ops).unwrap()).unwrap();
        let again: Vec<&str> = again.iter().map(|op| op.operator.as_str()).collect();
        assert_eq!(again, names);
    }
}
