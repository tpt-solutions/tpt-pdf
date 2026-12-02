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
//! 2. **Overlays** an opaque black rectangle on top of the page content
//!    so a viewer that only rasterises the page does not show the region.
//! 3. **Marks** the page with one `/Redact` annotation per rectangle.
//!
//! [`coverage_report`] checks that each rectangle lies inside the page
//! media box before [`commit`] writes anything.
//!
//! # Limitations
//!
//! * Image XObjects (`Do`) are not modified, so pixels inside a
//!   redaction rectangle are only covered, not erased. Vector paths and
//!   images inside forms or appearance streams are not removed either.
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
//! * If a content stream cannot be decoded by lopdf (for example some
//!   inline image data), [`commit`] returns an error rather than leaving
//!   text in place.
//! * Content streams, forms and appearance streams that the redaction
//!   replaced and that are no longer reachable from the trailer are
//!   blanked, so their original bytes are not left in the file. Streams
//!   still used by other pages or annotations are kept as they were.

use std::collections::{BTreeMap, HashMap, HashSet};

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

/// Commit redactions for a single page: removes text whose glyph boxes
/// touch a rectangle (in the page content, in Form XObjects invoked from
/// it, and in annotation appearance streams), appends an opaque-black
/// overlay, and adds `/Redact` annotations. Returns the number of
/// rectangles written.
///
/// Fails (without modifying the document) if a rectangle is outside the
/// media box or a content stream cannot be decoded.
pub fn commit(doc: &mut PdfDocument, page: &PageRedactions) -> PdfResult<usize> {
    if page.is_empty() {
        return Ok(0);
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
    };
    let outcome = rw.strip_ops(inner, operations, &resources, &[IDENTITY], 0)?;
    if outcome.removed > 0 {
        let bytes = Content {
            operations: outcome.ops,
        }
        .encode()
        .map_err(|e| PdfError::Parse(format!("cannot encode stripped content: {e}")))?;
        let new_id = inner.new_object_id();
        rw.pending
            .push((new_id, Object::Stream(Stream::new(Dictionary::new(), bytes))));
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
    for old in rw.retired {
        if !live.contains(&old) {
            blank_object(inner, old);
        }
    }
    Ok(page.rects.len())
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
            let Some(form_id) = xobject_form_id(doc, resources, &name) else {
                continue;
            };
            let hits: Vec<Matrix> = placements
                .into_iter()
                .filter(|ctm| self.touches(&*doc, form_id, *ctm))
                .collect();
            if hits.is_empty() {
                continue;
            }
            if let Some(new_id) = self.rewrite_form(doc, form_id, &hits, resources, depth)? {
                xobjects.insert(name, new_id);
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
        let ops = Content::decode(&bytes)
            .map(|c| c.operations)
            .map_err(|e| PdfError::Parse(format!("cannot parse form content {form_id:?}: {e}")))?;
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
        let encoded = Content {
            operations: outcome.ops,
        }
        .encode()
        .map_err(|e| PdfError::Parse(format!("cannot encode form content {form_id:?}: {e}")))?;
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

/// The id of `name` in `/XObject` if it is a Form XObject stream.
fn xobject_form_id(doc: &lopdf::Document, resources: &Dictionary, name: &[u8]) -> Option<ObjectId> {
    let xobjects = resources.get(b"XObject").ok().and_then(|o| dict_at(doc, o))?;
    let Ok(Object::Reference(id)) = xobjects.get(name) else {
        return None;
    };
    match doc.get_object(*id) {
        Ok(Object::Stream(s))
            if matches!(s.dict.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Form") =>
        {
            Some(*id)
        }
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
            doc.objects.insert(id, Object::Dictionary(Dictionary::new()));
        }
        _ => {}
    }
}

fn normalize(r: &RedactRect) -> RedactRect {
    [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])]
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
    let mut out = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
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
    Content::decode(&bytes)
        .map(|c| c.operations)
        .map_err(|e| PdfError::Parse(format!("cannot parse page content: {e}")))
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
        let maxx = corners.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
        let miny = corners.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let maxy = corners.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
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
        assert!(!text.contains("SECRET"), "redacted text still extractable: {text}");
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
        assert!(!text.contains("SECRET"), "form text still extractable: {text}");
        assert!(text.contains("PUBLIC"), "form text outside rect lost: {text}");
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
}
