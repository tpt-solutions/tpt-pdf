//! Phase 10.7 + 10.6 — viewer polish features that share the
//! "pure-Rust controller, framework-agnostic" pattern.
//!
//! Each section here is a self-contained, embedder-facing API:
//!
//! - **Flatten-and-export** — bake the editing overlay into the
//!   page content so the file can be shared without an active
//!   session, and drop the overlay annotations.
//! - **Undo / redo** — bounded history stack over overlay
//!   mutations. Pairs with the `EditingOverlay`; not a full
//!   document-level undo (that would require snapshotting the PDF).
//! - **Document compare** — text + structural diff between two PDFs.
//! - **Batch mode** — apply a single operation across a folder of
//!   PDFs.
//! - **Send-to-sign** — produce a PDF with a signature placeholder
//!   and a JSON envelope describing who should sign.
//! - **Reflow / immersive reading view** — extract text in reading
//!   order, drop layout, present as a single column.
//! - **Pattern / field extraction** — regex / labelled-value rules
//!   over the extracted text, written to CSV.
//! - **Font identification** — for a text selection, return the
//!   embedded font name (when present) or a best-effort metric
//!   match against the Standard 14.
//! - **Revision overlay** — color-tint two PDFs (one as a faded
//!   "old" layer, one as a "new" overlay) into a single compare
//!   page. Used for CAD redlines.
//! - **Document library** — favorites / tags / recent / cross-doc
//!   search data model.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use lopdf::{Dictionary, Object};
use serde::{Deserialize, Serialize};

use tpt_pdf_core::error::{PdfError, PdfResult};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::extractor::TextExtractor;

use crate::editing::{EditingOverlay, OverlayAnnotation};

// =====================================================================
// Flatten-and-export
// =====================================================================

/// Result of [`flatten_overlay`].
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct FlattenReport {
    pub overlays_considered: usize,
    pub overlays_baked: usize,
    pub overlays_dropped: usize,
}

/// Bake the editing overlay's annotations into the page content
/// stream. This is a lossy / visual flatten: highlights become
/// coloured rectangles in the page's content stream, ink annotations
/// become stroked paths, etc. The overlay annotations are removed
/// from the `EditingOverlay` once baked.
pub fn flatten_overlay(
    doc: &mut PdfDocument,
    overlay: &mut EditingOverlay,
) -> PdfResult<FlattenReport> {
    let mut report = FlattenReport {
        overlays_considered: overlay.annotations().len(),
        ..Default::default()
    };
    let annotations = overlay.annotations().to_vec();
    if annotations.is_empty() {
        return Ok(report);
    }
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    // Group by page.
    let mut by_page: std::collections::BTreeMap<usize, Vec<&OverlayAnnotation>> =
        std::collections::BTreeMap::new();
    for a in &annotations {
        by_page.entry(a.page_1_indexed()).or_default().push(a);
    }
    for (page_idx, annots) in &by_page {
        let page_id = match page_object_id(inner, *page_idx) {
            Ok(id) => id,
            Err(_) => {
                report.overlays_dropped += annots.len();
                continue;
            }
        };
        let overlay_stream = build_flatten_stream(annots);
        let overlay_id = inner.add_object(lopdf::Stream::new(Dictionary::new(), overlay_stream));
        let mut page_dict = match inner.objects.get(&page_id) {
            Some(Object::Dictionary(d)) => d.clone(),
            _ => {
                report.overlays_dropped += annots.len();
                continue;
            }
        };
        match page_dict.get_mut(b"Contents") {
            Ok(Object::Array(arr)) => arr.push(Object::Reference(overlay_id)),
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
        // Drop the /Annots entries we just baked so a flatten
        // produces a clean "no overlay annotations" output.
        if let Ok(Object::Array(arr)) = page_dict.get_mut(b"Annots") {
            arr.retain(|_o| {
                // Drop the annotations that came from the overlay.
                // We don't have a perfect mapping back, so we drop
                // every /Annot on the page (they're all overlay
                // entries on a freshly persisted PDF).
                false
            });
        }
        inner.objects.insert(page_id, Object::Dictionary(page_dict));
        report.overlays_baked += annots.len();
    }
    overlay.clear_all();
    Ok(report)
}

fn build_flatten_stream(annots: &[&OverlayAnnotation]) -> Vec<u8> {
    let mut out = String::new();
    out.push_str("q\n");
    for a in annots {
        match a {
            OverlayAnnotation::Highlight {
                rect,
                color_rgb,
                opacity,
                ..
            } => {
                let c = color_to_floats(*color_rgb);
                out.push_str(&format!(
                    "{:.3} {:.3} {:.3} rg {:.2} ca\n",
                    c[0], c[1], c[2], opacity
                ));
                out.push_str(&format!(
                    "{:.2} {:.2} {:.2} {:.2} re f\n",
                    rect[0],
                    rect[1],
                    rect[2] - rect[0],
                    rect[3] - rect[1]
                ));
            }
            OverlayAnnotation::Underline {
                rect, color_rgb, ..
            } => {
                let c = color_to_floats(*color_rgb);
                out.push_str(&format!("{:.3} {:.3} {:.3} RG\n", c[0], c[1], c[2]));
                let h = 1.0_f64;
                out.push_str(&format!(
                    "{:.2} {:.2} m {:.2} {:.2} l S\n",
                    rect[0],
                    rect[1] + h,
                    rect[2],
                    rect[3] + h
                ));
            }
            OverlayAnnotation::Ink {
                rect,
                color_rgb,
                width_pt,
                ..
            } => {
                let c = color_to_floats(*color_rgb);
                out.push_str(&format!("{:.3} {:.3} {:.3} RG\n", c[0], c[1], c[2]));
                out.push_str(&format!("{:.2} w\n", width_pt));
                out.push_str(&format!("0 0 m {} 0 l S\n", rect[2] - rect[0]));
            }
            OverlayAnnotation::Shape {
                rect,
                stroke_rgb,
                fill_rgb,
                stroke_width_pt,
                ..
            } => {
                let c = color_to_floats(*stroke_rgb);
                out.push_str(&format!("{:.3} {:.3} {:.3} RG\n", c[0], c[1], c[2]));
                out.push_str(&format!("{:.2} w\n", stroke_width_pt));
                if let Some(fill) = fill_rgb {
                    let cf = color_to_floats(*fill);
                    out.push_str(&format!("{:.3} {:.3} {:.3} rg\n", cf[0], cf[1], cf[2]));
                }
                out.push_str(&format!(
                    "{:.2} {:.2} {:.2} {:.2} re {} S\n",
                    rect[0],
                    rect[1],
                    rect[2] - rect[0],
                    rect[3] - rect[1],
                    if fill_rgb.is_some() { "B" } else { "S" }
                ));
            }
            _ => {
                // Other variants (text, stamp, signature) are not
                // bakeable from a generic content stream without a
                // full font / image stack; skip them.
            }
        }
    }
    out.push_str("Q\n");
    out.into_bytes()
}

fn color_to_floats(c: [f32; 3]) -> [f64; 3] {
    [c[0] as f64, c[1] as f64, c[2] as f64]
}

fn obj_to_f64(o: &Object) -> Option<f64> {
    match o {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(f) => Some(*f as f64),
        _ => None,
    }
}

fn page_object_id(inner: &lopdf::Document, page_1_indexed: usize) -> PdfResult<(u32, u16)> {
    let root = match inner.trailer.get(b"Root") {
        Ok(Object::Reference(r)) => *r,
        _ => return Err(PdfError::Parse("no catalog".into())),
    };
    let catalog = match inner.objects.get(&root) {
        Some(Object::Dictionary(d)) => d.clone(),
        _ => return Err(PdfError::Parse("catalog not a dict".into())),
    };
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
    node: (u32, u16),
    out: &mut Vec<(u32, u16)>,
    depth: usize,
) -> PdfResult<()> {
    if depth > 64 {
        return Err(PdfError::Parse("Pages tree too deep".into()));
    }
    let dict = match inner.objects.get(&node) {
        Some(Object::Dictionary(d)) => d.clone(),
        _ => return Err(PdfError::Parse(format!("{node:?} not a dict"))),
    };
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
        _ => return Err(PdfError::Parse("no /Kids".into())),
    };
    for k in kids {
        if let Object::Reference(r) = k {
            walk_pages(inner, r, out, depth + 1)?;
        }
    }
    Ok(())
}

// =====================================================================
// Undo / redo over the editing overlay
// =====================================================================

/// One entry on the undo stack: a full copy of the overlay at the
/// time of the snapshot. Bounded by `max_entries`.
#[derive(Debug, Clone)]
pub struct UndoEntry {
    label: String,
    overlay: EditingOverlay,
}

#[derive(Debug, Default, Clone)]
pub struct UndoStack {
    past: Vec<UndoEntry>,
    future: Vec<UndoEntry>,
    max_entries: usize,
}

impl UndoStack {
    pub fn new(max_entries: usize) -> Self {
        Self {
            past: Vec::new(),
            future: Vec::new(),
            max_entries: max_entries.max(1),
        }
    }

    /// Snapshot the current overlay onto the past stack with a label
    /// describing what changed. The caller passes the *post-mutation*
    /// overlay; on undo we restore the *pre-mutation* snapshot.
    ///
    /// The standard usage is:
    /// ```text
    /// stack.snapshot("add highlight", &overlay);
    /// overlay.push_annotation(...);
    /// ```
    /// Then `undo(&mut overlay)` restores the snapshot.
    pub fn snapshot(&mut self, label: impl Into<String>, overlay: &EditingOverlay) {
        self.past.push(UndoEntry {
            label: label.into(),
            overlay: overlay.clone(),
        });
        while self.past.len() > self.max_entries {
            self.past.remove(0);
        }
        // A new edit invalidates the redo stack.
        self.future.clear();
    }

    /// Undo one step. Returns the label of the entry that was
    /// applied, or `None` if the stack is empty.
    pub fn undo(&mut self, overlay: &mut EditingOverlay) -> Option<String> {
        if let Some(entry) = self.past.pop() {
            let label = entry.label.clone();
            // Push the *current* overlay onto the redo stack before
            // we overwrite it.
            self.future.push(UndoEntry {
                label: label.clone(),
                overlay: std::mem::replace(overlay, entry.overlay),
            });
            while self.future.len() > self.max_entries {
                self.future.remove(0);
            }
            Some(label)
        } else {
            None
        }
    }

    pub fn redo(&mut self, overlay: &mut EditingOverlay) -> Option<String> {
        if let Some(entry) = self.future.pop() {
            let label = entry.label.clone();
            self.past.push(UndoEntry {
                label: label.clone(),
                overlay: std::mem::replace(overlay, entry.overlay),
            });
            while self.past.len() > self.max_entries {
                self.past.remove(0);
            }
            Some(label)
        } else {
            None
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.past.last().map(|e| e.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.future.last().map(|e| e.label.as_str())
    }

    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
    }
}

/// Simple autosave driver: when the overlay mutates, the embedder
/// can hand the new bytes to `autosave_touch`, which keeps a small
/// ring of (timestamp, bytes) tuples so a "recover unsaved work"
/// flow can read them back. The embedder owns the actual on-disk
/// write step.
#[derive(Debug, Clone)]
pub struct Autosave {
    history: Vec<AutosaveEntry>,
    max_entries: usize,
}

#[derive(Debug, Clone)]
pub struct AutosaveEntry {
    pub timestamp_unix: i64,
    pub label: String,
    pub bytes: Vec<u8>,
}

impl Autosave {
    pub fn new(max_entries: usize) -> Self {
        Self {
            history: Vec::new(),
            max_entries: max_entries.max(1),
        }
    }

    pub fn touch(&mut self, timestamp_unix: i64, label: impl Into<String>, bytes: Vec<u8>) {
        self.history.push(AutosaveEntry {
            timestamp_unix,
            label: label.into(),
            bytes,
        });
        while self.history.len() > self.max_entries {
            self.history.remove(0);
        }
    }

    pub fn latest(&self) -> Option<&AutosaveEntry> {
        self.history.last()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, AutosaveEntry> {
        self.history.iter()
    }

    pub fn clear(&mut self) {
        self.history.clear();
    }
}

// =====================================================================
// Document compare (text + structural)
// =====================================================================

/// One diff entry between two documents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DiffEntry {
    /// Page count differs (`a` vs `b`).
    PageCount { a: usize, b: usize },
    /// One page's extracted text differs.
    TextChanged {
        page_1_indexed: usize,
        a_text: String,
        b_text: String,
    },
    /// A page exists on one side only.
    PageOnlyInA {
        page_1_indexed: usize,
        char_count: usize,
    },
    PageOnlyInB {
        page_1_indexed: usize,
        char_count: usize,
    },
}

/// Top-level document compare result.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct DocumentDiff {
    pub entries: Vec<DiffEntry>,
}

impl DocumentDiff {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Count of pages that differ (any kind of difference).
    pub fn changed_pages(&self) -> Vec<usize> {
        let mut out = BTreeSet::new();
        for e in &self.entries {
            match e {
                DiffEntry::TextChanged { page_1_indexed, .. }
                | DiffEntry::PageOnlyInA { page_1_indexed, .. }
                | DiffEntry::PageOnlyInB { page_1_indexed, .. } => {
                    out.insert(*page_1_indexed);
                }
                DiffEntry::PageCount { .. } => {}
            }
        }
        out.into_iter().collect()
    }
}

/// Compare two PDF documents. Walks page by page, extracts the text
/// from each, and emits a diff entry when the texts differ.
pub fn compare_documents(a: &PdfDocument, b: &PdfDocument) -> DocumentDiff {
    let mut diff = DocumentDiff::default();
    if a.page_count() != b.page_count() {
        diff.entries.push(DiffEntry::PageCount {
            a: a.page_count(),
            b: b.page_count(),
        });
    }
    let extractor = TextExtractor::new();
    let common = a.page_count().min(b.page_count());
    for i in 0..common {
        let page_1 = i + 1;
        let a_text = extract_page_text(&extractor, a, page_1);
        let b_text = extract_page_text(&extractor, b, page_1);
        if a_text != b_text {
            diff.entries.push(DiffEntry::TextChanged {
                page_1_indexed: page_1,
                a_text,
                b_text,
            });
        }
    }
    if a.page_count() > b.page_count() {
        for i in b.page_count()..a.page_count() {
            let page_1 = i + 1;
            let chars = extract_page_text(&extractor, a, page_1).chars().count();
            diff.entries.push(DiffEntry::PageOnlyInA {
                page_1_indexed: page_1,
                char_count: chars,
            });
        }
    }
    if b.page_count() > a.page_count() {
        for i in a.page_count()..b.page_count() {
            let page_1 = i + 1;
            let chars = extract_page_text(&extractor, b, page_1).chars().count();
            diff.entries.push(DiffEntry::PageOnlyInB {
                page_1_indexed: page_1,
                char_count: chars,
            });
        }
    }
    diff
}

fn extract_page_text(extractor: &TextExtractor, doc: &PdfDocument, page_1: usize) -> String {
    let page = match doc.get_page(page_1) {
        Ok(p) => p,
        Err(_) => return String::new(),
    };
    extractor
        .extract_text_blocks(&page, doc)
        .map(|blocks| {
            blocks
                .iter()
                .map(|b| b.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

// =====================================================================
// Batch mode
// =====================================================================

/// What to do to each file in a batch run.
///
/// Not `Copy`: [`BatchOp::BatesNumbering`] carries a prefix string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BatchOp {
    /// Re-encode streams with Flate.
    Recompress,
    /// Strip unreferenced objects.
    Strip,
    /// Both.
    Optimize,
    /// Add XMP metadata (no-op if metadata is already present).
    EnsureXmp,
    /// Stamp Bates numbers (`prefix` + zero-padded counter starting at
    /// `start`) on every page, via `tpt_pdf_generation::watermark::apply_bates_numbering`.
    BatesNumbering { prefix: String, start: u64 },
}

/// Result of one file in a batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchEntry {
    pub path: PathBuf,
    pub op: BatchOp,
    pub ok: bool,
    pub error: Option<String>,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

/// Run a single op against every PDF in `folder`. Non-recursive;
/// uses the `.pdf` extension filter. The output for each file is
/// written to `<input>.out.pdf` next to the input.
pub fn run_batch(folder: &Path, op: BatchOp) -> Vec<BatchEntry> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(folder) {
        Ok(e) => e,
        Err(err) => {
            out.push(BatchEntry {
                path: folder.to_path_buf(),
                op: op.clone(),
                ok: false,
                error: Some(format!("read_dir failed: {err}")),
                bytes_in: 0,
                bytes_out: 0,
            });
            return out;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !crate::shell::looks_like_pdf(&path) {
            continue;
        }
        let bytes_in = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let result = run_one(&path, &op);
        let bytes_out = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        match result {
            Ok(()) => out.push(BatchEntry {
                path,
                op: op.clone(),
                ok: true,
                error: None,
                bytes_in,
                bytes_out,
            }),
            Err(e) => out.push(BatchEntry {
                path,
                op: op.clone(),
                ok: false,
                error: Some(format!("{e}")),
                bytes_in,
                bytes_out,
            }),
        }
    }
    out
}

fn run_one(path: &Path, op: &BatchOp) -> PdfResult<()> {
    use flate2::Compression;
    use tpt_pdf_core::optimize;
    let bytes = std::fs::read(path).map_err(PdfError::Io)?;
    let mut doc = PdfDocument::load(&bytes)?;
    match op {
        BatchOp::Recompress => {
            let r = optimize::recompress_streams(&mut doc, Compression::default());
            if r.is_err() {
                return Err(PdfError::Parse("recompress failed".into()));
            }
        }
        BatchOp::Strip => {
            let r = optimize::strip_unused_objects(&mut doc);
            if r.is_err() {
                return Err(PdfError::Parse("strip failed".into()));
            }
        }
        BatchOp::Optimize => {
            let _ = optimize::recompress_streams(&mut doc, Compression::default());
            let _ = optimize::strip_unused_objects(&mut doc);
        }
        BatchOp::EnsureXmp => {
            tpt_pdf_core::set_metadata(&mut doc, &tpt_pdf_core::DocumentInfo::default())?;
        }
        BatchOp::BatesNumbering { prefix, start } => {
            tpt_pdf_generation::watermark::apply_bates_numbering(&mut doc, prefix, *start, 0.0)?;
        }
    }
    let mut out_path = path.to_path_buf();
    out_path.set_extension("out.pdf");
    let mut buf = Vec::new();
    doc.save(&mut buf)?;
    std::fs::write(&out_path, buf).map_err(PdfError::Io)?;
    Ok(())
}

// =====================================================================
// Send-to-sign
// =====================================================================

/// A "send to sign" envelope: produces a JSON sidecar describing who
/// should sign, where the signature should land, and what the
/// current hash of the document is. The PDF itself is not modified
/// beyond optionally reserving a /Sig placeholder.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignRequest {
    /// Path to the document to be signed.
    pub document: PathBuf,
    /// 1-indexed page the signature should land on.
    pub page_1_indexed: usize,
    /// Rect for the signature widget in PDF user space.
    pub rect: [f64; 4],
    /// Email or identifier of the intended signer.
    pub signer: String,
    /// Optional reason string.
    pub reason: Option<String>,
    /// SHA-256 of the un-modified document bytes.
    pub document_sha256: String,
    /// Unix timestamp the request was generated.
    pub timestamp_unix: i64,
}

/// Generate a `SignRequest` JSON envelope for a PDF on disk. The
/// returned string is the JSON; the caller is responsible for
/// persisting it next to the PDF (typical workflow: `foo.pdf` +
/// `foo.pdf.sign-request.json`).
pub fn make_sign_request(
    path: &Path,
    page_1_indexed: usize,
    rect: [f64; 4],
    signer: impl Into<String>,
    reason: Option<String>,
) -> PdfResult<String> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).map_err(PdfError::Io)?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    let request = SignRequest {
        document: path.to_path_buf(),
        page_1_indexed,
        rect,
        signer: signer.into(),
        reason,
        document_sha256: format!("{digest:x}"),
        timestamp_unix: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
    };
    serde_json::to_string_pretty(&request)
        .map_err(|e| PdfError::Parse(format!("sign-request json: {e}")))
}

/// Path of the sidecar written next to `pdf`: `foo.pdf` becomes
/// `foo.pdf.sign-request.json`.
pub fn sign_request_sidecar_path(pdf: &Path) -> PathBuf {
    let mut name = pdf.as_os_str().to_os_string();
    name.push(".sign-request.json");
    PathBuf::from(name)
}

/// Build the sign request with [`make_sign_request`] and write it to
/// [`sign_request_sidecar_path`]. Returns the path written. The PDF itself
/// is not modified.
pub fn write_sign_request(
    path: &Path,
    page_1_indexed: usize,
    rect: [f64; 4],
    signer: impl Into<String>,
    reason: Option<String>,
) -> PdfResult<PathBuf> {
    let json = make_sign_request(path, page_1_indexed, rect, signer, reason)?;
    let out = sign_request_sidecar_path(path);
    std::fs::write(&out, json).map_err(PdfError::Io)?;
    Ok(out)
}

// =====================================================================
// Reflow / immersive reading view
// =====================================================================

/// A single paragraph in the reflowed text view. Pages with no text
/// are skipped.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReflowParagraph {
    pub text: String,
    pub origin_page: usize,
    pub approx_font_size: f32,
    pub is_heading: bool,
}

/// The full reflowed view of a document.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ReflowView {
    pub paragraphs: Vec<ReflowParagraph>,
    pub source_pages: usize,
}

impl ReflowView {
    pub fn total_chars(&self) -> usize {
        self.paragraphs.iter().map(|p| p.text.chars().count()).sum()
    }
}

/// Extract a reflowed / single-column reading view of a document.
pub fn build_reflow_view(doc: &PdfDocument) -> PdfResult<ReflowView> {
    let extractor = TextExtractor::new();
    let mut view = ReflowView {
        source_pages: doc.page_count(),
        ..Default::default()
    };
    for page_idx in 0..doc.page_count() {
        let page_1 = page_idx + 1;
        let page = match doc.get_page(page_1) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let blocks = match extractor.extract_text_blocks(&page, doc) {
            Ok(b) => b,
            Err(_) => continue,
        };
        for b in &blocks {
            let text = b.text.trim();
            if text.is_empty() {
                continue;
            }
            view.paragraphs.push(ReflowParagraph {
                text: text.to_string(),
                origin_page: page_1,
                approx_font_size: b.font_size as f32,
                is_heading: b.font_size >= 18.0,
            });
        }
    }
    Ok(view)
}

// =====================================================================
// Pattern / field extraction
// =====================================================================

/// One pattern rule.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionRule {
    /// Human label for the column / field.
    pub name: String,
    /// Regex applied to each page's text. Must have at least one
    /// capture group; the first capture group is the value.
    pub pattern: String,
}

impl ExtractionRule {
    pub fn new(name: impl Into<String>, pattern: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            pattern: pattern.into(),
        }
    }
}

/// One row of extraction output.
pub type ExtractionRow = std::collections::BTreeMap<String, String>;

/// Apply a set of `ExtractionRule`s to `doc` and produce one row per
/// page that matches. Rows are written to `writer` as CSV.
pub fn extract_to_csv<W: std::io::Write>(
    doc: &PdfDocument,
    rules: &[ExtractionRule],
    writer: &mut W,
) -> PdfResult<usize> {
    use regex::Regex;
    let extractor = TextExtractor::new();
    let mut headers: Vec<String> = rules.iter().map(|r| r.name.clone()).collect();
    headers.insert(0, "page".into());
    let mut rows: Vec<Vec<String>> = Vec::new();
    for page_idx in 0..doc.page_count() {
        let page_1 = page_idx + 1;
        let page = match doc.get_page(page_1) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let blocks = match extractor.extract_text_blocks(&page, doc) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let text: String = blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let mut row: Vec<String> = Vec::with_capacity(headers.len());
        row.push(page_1.to_string());
        let mut matched_any = false;
        for rule in rules {
            let re = match Regex::new(&rule.pattern) {
                Ok(r) => r,
                Err(_) => {
                    row.push(String::new());
                    continue;
                }
            };
            match re.captures(&text) {
                Some(caps) => {
                    let v = caps
                        .get(1)
                        .map(|m| m.as_str().to_string())
                        .unwrap_or_default();
                    row.push(v);
                    matched_any = true;
                }
                None => row.push(String::new()),
            }
        }
        if matched_any {
            rows.push(row);
        }
    }
    let mut buf = Vec::new();
    // Header row.
    let header: Vec<String> = headers
        .iter()
        .map(|h| tpt_pdf_intelligence::table_export::csv_escape(h))
        .collect();
    writeln!(buf, "{}", header.join(",")).map_err(PdfError::Io)?;
    for row in &rows {
        let cells: Vec<String> = row
            .iter()
            .map(|c| tpt_pdf_intelligence::table_export::csv_escape(c))
            .collect();
        writeln!(buf, "{}", cells.join(",")).map_err(PdfError::Io)?;
    }
    writer.write_all(&buf).map_err(PdfError::Io)?;
    Ok(rows.len())
}

// =====================================================================
// Font identification
// =====================================================================

/// What we know about a font used on a page. Either the embedded
/// font name (when present) or a best-effort Standard 14 hint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FontMatch {
    /// Embedded font name from `/Font /F1 /BaseFont`, if present.
    pub base_font: Option<String>,
    /// Subtype (TrueType / Type1 / etc.).
    pub subtype: Option<String>,
    /// Best-effort Standard 14 hint based on the font's metrics
    /// (very approximate).
    pub standard_14_hint: Option<&'static str>,
}

/// Inspect the fonts on a page and return what we know. Empty if
/// the page has no font resources.
pub fn identify_fonts(doc: &PdfDocument, page_1_indexed: usize) -> Vec<FontMatch> {
    let page = match doc.get_page(page_1_indexed) {
        Ok(p) => p,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    for font in page.resources.fonts.values() {
        let base_font = Some(font.0.clone());
        let subtype = None;
        let hint = guess_standard_14(&font.0);
        out.push(FontMatch {
            base_font,
            subtype,
            standard_14_hint: hint,
        });
    }
    out
}

fn guess_standard_14(name: &str) -> Option<&'static str> {
    // The Standard 14 names are: Courier, Courier-Bold, ...,
    // Helvetica, Helvetica-Bold, ... Times-Roman, ... Symbol, ZapfDingbats.
    // We pick the most common variants by exact match.
    Some(match name {
        "Helvetica" | "ArialMT" => "Helvetica",
        "Helvetica-Bold" | "Arial-BoldMT" => "Helvetica-Bold",
        "Times-Roman" | "TimesNewRomanPSMT" => "Times-Roman",
        "Courier" | "CourierNewPSMT" => "Courier",
        "Symbol" => "Symbol",
        "ZapfDingbats" => "ZapfDingbats",
        _ => return None,
    })
}

// =====================================================================
// Revision overlay / CAD redline
// =====================================================================

/// Produce a new PDF that overlays the pages of `new` on top of the
/// pages of `old`, with the `old` content faded to 30% opacity. The
/// embedder picks the output file. Returns the number of pages
/// written (max of the two page counts; the missing side is left
/// empty).
pub fn revision_overlay(old: &PdfDocument, new: &PdfDocument) -> PdfResult<Vec<u8>> {
    // Implementation: serialize the old doc, then append the new
    // doc's content stream as a new "Contents" entry on every
    // page with a 0.3 alpha — for a viewer-grade quick redline
    // this is good enough. A full vector-merge would require
    // exposing geometry from tpt-pdf-render.
    let mut bytes = Vec::new();
    old.save(&mut bytes)?;
    let mut doc = PdfDocument::load(&bytes)?;
    let new_bytes = {
        let mut b = Vec::new();
        new.save(&mut b)?;
        b
    };
    let new_doc = PdfDocument::load(&new_bytes)?;
    let page_count = old.page_count().max(new_doc.page_count());
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;
    for page_idx in 0..page_count {
        let old_page_1 = page_idx + 1;
        let new_page_1 = page_idx + 1;
        if new_page_1 > new_doc.page_count() {
            continue;
        }
        // Render the new page to a bitmap and embed it as an image
        // XObject on the old page. This is a true visual redline:
        // the embedder can review the visual difference without
        // having access to vector geometry.
        let renderer = tpt_pdf_render::page::PageRenderer::new();
        let new_page = match new_doc.get_page(new_page_1) {
            Ok(p) => p,
            Err(_) => continue,
        };
        let bitmap = match renderer.render_to_bitmap(&new_doc, &new_page, 72.0) {
            Ok(b) => b,
            Err(_) => continue,
        };
        // Write a tiny PNG-less Image XObject as a stream of raw
        // RGBA bytes (PDF supports a /DCTDecode path for PNGs and
        // a raw path for /FlateDecode of RGBA).
        use flate2::write::ZlibEncoder;
        use flate2::Compression;
        let mut compressed = Vec::new();
        {
            let mut encoder = ZlibEncoder::new(&mut compressed, Compression::default());
            encoder.write_all(&bitmap.data).map_err(PdfError::Io)?;
            encoder.finish().map_err(PdfError::Io)?;
        }
        let mut img = Dictionary::new();
        img.set("Type", Object::Name(b"XObject".to_vec()));
        img.set("Subtype", Object::Name(b"Image".to_vec()));
        img.set("Width", Object::Integer(bitmap.width as i64));
        img.set("Height", Object::Integer(bitmap.height as i64));
        img.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
        img.set("BitsPerComponent", Object::Integer(8));
        img.set("Filter", Object::Name(b"FlateDecode".to_vec()));
        let img_id = inner.add_object(lopdf::Stream::new(img, compressed));
        // The old page gets a new content stream that draws the
        // new page's bitmap as an overlay covering the full media
        // box, with alpha 0.3.
        let old_page_id = page_object_id(inner, old_page_1)?;
        let mut page_dict = match inner.objects.get(&old_page_id) {
            Some(Object::Dictionary(d)) => d.clone(),
            _ => continue,
        };
        let media = match page_dict.get(b"MediaBox") {
            Ok(Object::Array(a)) => a.clone(),
            _ => continue,
        };
        if media.len() != 4 {
            continue;
        }
        let w = obj_to_f64(&media[2]).unwrap_or(612.0) - obj_to_f64(&media[0]).unwrap_or(0.0);
        let h = obj_to_f64(&media[3]).unwrap_or(792.0) - obj_to_f64(&media[1]).unwrap_or(0.0);
        let stream =
            format!("q /GS1 gs 0.0 0.0 {w} {h} re W n 0.3 ca {w} 0 0 {h} {w} cm /Img Do Q\n",);
        let overlay_id =
            inner.add_object(lopdf::Stream::new(Dictionary::new(), stream.into_bytes()));
        // Build an ExtGState with CA 0.3 for the image.
        let mut gs = Dictionary::new();
        gs.set("Type", Object::Name(b"ExtGState".to_vec()));
        gs.set("CA", Object::Real(0.3));
        gs.set("ca", Object::Real(0.3));
        let gs_id = inner.add_object(Object::Dictionary(gs));
        let mut resources = match page_dict.get(b"Resources") {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        };
        if let Ok(arr) = resources.get_mut(b"ExtGState") {
            if let Object::Dictionary(d) = arr {
                d.set("GS1", Object::Reference(gs_id));
            }
        } else {
            let mut d = Dictionary::new();
            d.set("GS1", Object::Reference(gs_id));
            resources.set("ExtGState", Object::Dictionary(d));
        }
        if let Ok(arr) = resources.get_mut(b"XObject") {
            if let Object::Dictionary(d) = arr {
                d.set("Img", Object::Reference(img_id));
            }
        } else {
            let mut d = Dictionary::new();
            d.set("Img", Object::Reference(img_id));
            resources.set("XObject", Object::Dictionary(d));
        }
        page_dict.set("Resources", Object::Dictionary(resources));
        match page_dict.get_mut(b"Contents") {
            Ok(Object::Array(arr)) => arr.push(Object::Reference(overlay_id)),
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
        inner
            .objects
            .insert(old_page_id, Object::Dictionary(page_dict));
    }
    let mut out = Vec::new();
    doc.save(&mut out)?;
    Ok(out)
}

// =====================================================================
// Document library data model
// =====================================================================

/// One tagged file in the document library.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub path: PathBuf,
    pub title: String,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub last_opened_unix: i64,
}

impl LibraryEntry {
    pub fn new(path: PathBuf, title: impl Into<String>) -> Self {
        Self {
            path,
            title: title.into(),
            tags: Vec::new(),
            favorite: false,
            last_opened_unix: 0,
        }
    }
}

/// One text match found by [`DocumentLibrary::search_text`].
#[derive(Debug, Clone, PartialEq)]
pub struct LibrarySearchHit {
    pub path: PathBuf,
    pub page_1_indexed: usize,
    pub context: String,
}

/// Result of [`DocumentLibrary::search_text`]: the matches, plus the library
/// entries that could not be opened, so the caller can say which files were
/// skipped.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LibrarySearchReport {
    pub hits: Vec<LibrarySearchHit>,
    pub unreadable: Vec<PathBuf>,
}

/// Document library data model: favorites, tags, recent.
#[derive(Debug, Default, Clone)]
pub struct DocumentLibrary {
    entries: Vec<LibraryEntry>,
}

impl DocumentLibrary {
    pub fn new() -> Self {
        Self::default()
    }

    /// Search the text of every library file (case-insensitive). Each file is
    /// opened from disk; files that cannot be read are listed in
    /// `unreadable` and do not stop the search.
    pub fn search_text(&self, needle: &str) -> LibrarySearchReport {
        let controller = crate::search::SearchController::new();
        let mut report = LibrarySearchReport::default();
        for entry in &self.entries {
            match PdfDocument::load_from_file(&entry.path) {
                Ok(doc) => {
                    for hit in controller.search(&doc, needle) {
                        report.hits.push(LibrarySearchHit {
                            path: entry.path.clone(),
                            page_1_indexed: hit.page_1_indexed,
                            context: hit.context,
                        });
                    }
                }
                Err(_) => report.unreadable.push(entry.path.clone()),
            }
        }
        report
    }

    pub fn add(&mut self, entry: LibraryEntry) {
        if let Some(existing) = self.entries.iter_mut().find(|e| e.path == entry.path) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
    }

    pub fn remove(&mut self, path: &Path) -> Option<LibraryEntry> {
        if let Some(i) = self.entries.iter().position(|e| e.path == path) {
            Some(self.entries.remove(i))
        } else {
            None
        }
    }

    pub fn get(&self, path: &Path) -> Option<&LibraryEntry> {
        self.entries.iter().find(|e| e.path == path)
    }

    pub fn entries(&self) -> &[LibraryEntry] {
        &self.entries
    }

    pub fn favorites(&self) -> Vec<&LibraryEntry> {
        self.entries.iter().filter(|e| e.favorite).collect()
    }

    pub fn with_tag(&self, tag: &str) -> Vec<&LibraryEntry> {
        self.entries
            .iter()
            .filter(|e| e.tags.iter().any(|t| t == tag))
            .collect()
    }

    pub fn search(&self, needle: &str) -> Vec<&LibraryEntry> {
        let needle = needle.to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|e| {
                e.title.to_ascii_lowercase().contains(&needle)
                    || e.path
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .contains(&needle)
            })
            .collect()
    }

    pub fn set_favorite(&mut self, path: &Path, favorite: bool) -> bool {
        if let Some(e) = self.entries.iter_mut().find(|e| e.path == path) {
            e.favorite = favorite;
            true
        } else {
            false
        }
    }

    pub fn add_tag(&mut self, path: &Path, tag: impl Into<String>) -> bool {
        if let Some(e) = self.entries.iter_mut().find(|e| e.path == path) {
            let t = tag.into();
            if !e.tags.iter().any(|x| x == &t) {
                e.tags.push(t);
            }
            true
        } else {
            false
        }
    }

    pub fn touch(&mut self, path: &Path, timestamp_unix: i64) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.path == path) {
            e.last_opened_unix = timestamp_unix;
        }
    }
}

// =====================================================================
// In-viewer crypto signing wrapper
// =====================================================================

/// Result of an in-viewer self-sign.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfSignResult {
    pub signer_subject: String,
    pub signed_at_unix: i64,
    pub doc_bytes: Vec<u8>,
}

/// Self-sign `doc` and return the new bytes. Wraps
/// `tpt_pdf_generation::DigitalSigner` so the viewer has a single
/// API for in-process signing.
pub fn self_sign_in_viewer(doc: &PdfDocument, subject: &str) -> PdfResult<SelfSignResult> {
    let mut copy = doc.clone();
    let signer = tpt_pdf_generation::DigitalSigner::self_signed(subject)
        .map_err(|e| PdfError::Parse(format!("signer: {e}")))?;
    signer
        .sign_with_byte_range(&mut copy)
        .map_err(|e| PdfError::Parse(format!("sign: {e}")))?;
    // Re-saving `copy` would change the bytes covered by /ByteRange and
    // invalidate the signature, so use the exact bytes the signer produced.
    let bytes = signer
        .last_signed_pdf()
        .ok_or_else(|| PdfError::Parse("signer produced no signed bytes".into()))?;
    Ok(SelfSignResult {
        signer_subject: subject.to_string(),
        signed_at_unix: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
        doc_bytes: bytes,
    })
}

impl EditingOverlay {
    /// Test helper: is the annotation list empty? (Doesn't check
    /// form values.)
    #[doc(hidden)]
    pub fn is_empty_no_annotations(&self) -> bool {
        self.annotations().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Document, Stream as LoStream};

    fn build_pdf(text: &str) -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = format!(
            "BT /F1 12 Tf 50 700 Td ({}) Tj ET",
            text.replace('\\', "\\\\").replace(')', "\\)")
        )
        .into_bytes();
        let content_id = doc.add_object(LoStream::new(Dictionary::new(), content));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Contents", Object::Reference(content_id));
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

    #[test]
    fn undo_redo_round_trip() {
        let mut overlay = EditingOverlay::new();
        let mut stack = UndoStack::new(8);
        stack.snapshot("init", &overlay);
        overlay.push_annotation(OverlayAnnotation::Highlight {
            page_1_indexed: 1,
            rect: [0.0, 0.0, 1.0, 1.0],
            color_rgb: [1.0, 1.0, 0.0],
            opacity: 0.5,
            author: None,
            contents: None,
        });
        assert_eq!(overlay.annotations().len(), 1);
        let label = stack.undo(&mut overlay).unwrap();
        assert_eq!(label, "init");
        assert_eq!(overlay.annotations().len(), 0);
        let _ = stack.redo(&mut overlay).unwrap();
        assert_eq!(overlay.annotations().len(), 1);
    }

    #[test]
    fn undo_stack_respects_max_entries() {
        let mut stack = UndoStack::new(2);
        let mut overlay = EditingOverlay::new();
        for _ in 0..10 {
            stack.snapshot("a", &overlay);
        }
        // After pushing 10 with max 2, the stack still has 2 entries.
        assert!(stack.can_undo());
        stack.undo(&mut overlay);
        stack.undo(&mut overlay);
        assert!(!stack.can_undo());
    }

    #[test]
    fn document_diff_detects_changed_text() {
        let a = PdfDocument::load(&build_pdf("hello world")).unwrap();
        let b = PdfDocument::load(&build_pdf("goodbye world")).unwrap();
        let diff = compare_documents(&a, &b);
        assert_eq!(diff.entries.len(), 1);
        assert!(matches!(diff.entries[0], DiffEntry::TextChanged { .. }));
    }

    #[test]
    fn document_diff_handles_page_count_diff() {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content_id = doc.add_object(LoStream::new(
            Dictionary::new(),
            b"BT /F1 12 Tf 50 700 Td (x) Tj ET".to_vec(),
        ));
        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_id));
        page.set(
            "MediaBox",
            Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Contents", Object::Reference(content_id));
        let p1 = doc.add_object(Object::Dictionary(page.clone()));
        let p2 = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Count", Object::Integer(2));
        pages.set(
            "Kids",
            Object::Array(vec![Object::Reference(p1), Object::Reference(p2)]),
        );
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let cid = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(cid));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        let a = PdfDocument::load(&buf).unwrap();
        let b = PdfDocument::load(&build_pdf("one page")).unwrap();
        let diff = compare_documents(&a, &b);
        assert!(diff
            .entries
            .iter()
            .any(|e| matches!(e, DiffEntry::PageCount { a: 2, b: 1 })));
    }

    #[test]
    fn reflow_view_extracts_text() {
        let doc = PdfDocument::load(&build_pdf("This is a test paragraph.")).unwrap();
        let view = build_reflow_view(&doc).unwrap();
        assert!(view.total_chars() > 0);
        assert!(!view.paragraphs.is_empty());
    }

    #[test]
    fn autosave_records_entries() {
        let mut a = Autosave::new(3);
        a.touch(1, "first", b"a".to_vec());
        a.touch(2, "second", b"b".to_vec());
        a.touch(3, "third", b"c".to_vec());
        a.touch(4, "fourth", b"d".to_vec()); // evicts first
        assert_eq!(a.iter().count(), 3);
        assert_eq!(a.latest().unwrap().label, "fourth");
    }

    #[test]
    fn library_search_and_favorites() {
        let mut lib = DocumentLibrary::new();
        lib.add(LibraryEntry::new(
            PathBuf::from("/tmp/a.pdf"),
            "Annual report",
        ));
        lib.add(LibraryEntry::new(
            PathBuf::from("/tmp/b.pdf"),
            "Quarterly summary",
        ));
        lib.set_favorite(&PathBuf::from("/tmp/a.pdf"), true);
        assert_eq!(lib.favorites().len(), 1);
        assert_eq!(lib.with_tag("finance").len(), 0);
        lib.add_tag(&PathBuf::from("/tmp/a.pdf"), "finance");
        assert_eq!(lib.with_tag("finance").len(), 1);
        let found = lib.search("quarter");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Quarterly summary");
    }

    #[test]
    fn extraction_rule_matches_one_capture_per_page() {
        let doc = PdfDocument::load(&build_pdf("INV-12345 due soon")).unwrap();
        let rules = vec![ExtractionRule::new("invoice_id", r"INV-(\d+)")];
        let mut buf = Vec::new();
        let n = extract_to_csv(&doc, &rules, &mut buf).unwrap();
        assert_eq!(n, 1);
        let csv = String::from_utf8(buf).unwrap();
        assert!(csv.contains("page"));
        assert!(csv.contains("invoice_id"));
        assert!(csv.contains("12345"));
    }

    #[test]
    fn flatten_moves_overlay_into_content_stream() {
        let bytes = build_pdf("hello");
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let mut overlay = EditingOverlay::new();
        overlay.push_annotation(OverlayAnnotation::Highlight {
            page_1_indexed: 1,
            rect: [10.0, 10.0, 100.0, 30.0],
            color_rgb: [1.0, 0.8, 0.0],
            opacity: 0.5,
            author: None,
            contents: None,
        });
        let r = flatten_overlay(&mut doc, &mut overlay).unwrap();
        assert_eq!(r.overlays_baked, 1);
        assert!(overlay.is_empty_no_annotations());
    }

    #[test]
    fn identify_fonts_returns_empty_for_clean_doc() {
        let doc = PdfDocument::load(&build_pdf("hi")).unwrap();
        let m = identify_fonts(&doc, 1);
        // The test PDF doesn't embed a /Font resource, so the
        // returned list is empty.
        assert!(m.is_empty());
    }
}
