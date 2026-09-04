# tpt-pdf-viewer

GPU-accelerated PDF viewer application.

## Overview

`tpt-pdf-viewer` provides a complete PDF viewer with window management and
interactive features.

## Phase 10.4 — Performance & rendering architecture

The `render_pipeline` module is the core of Phase 10.4. It gives the viewer:

- **Background rendering.** [`RenderPool`] spins up `worker_count` background
  threads that pull jobs off a priority queue. The UI thread never blocks on
  page rasterisation.
- **Bounded LRU page cache.** [`PageCache`] keeps rasterised pages in memory
  up to `max_cache_bytes`; older entries are evicted to stay under the
  budget. Stats (hits, misses, evictions, bytes) are exposed via
  [`CacheStats`].
- **Priority job queue.** [`JobPriority::User`] jobs jump [`JobPriority::Prefetch`]
  jobs, so a page change isn't stalled by background work.
- **Prefetcher.** [`Prefetcher::suggested_pages`] walks outward from the
  user's current page in BFS order (`focus, focus±1, focus±2, ...`),
  bounded by a budget, so the pool always has a useful backlog of pages to
  keep in cache.
- **Tiled rendering at high zoom.** [`TileGrid`] computes the tile layout
  for a page at the requested DPI; [`render_tile`] crops a full-page render
  to a sub-region. The pool supports `submit_tile` so the UI thread can
  schedule a tile-sized job directly.
- **Lazy / cancelable prefetch.** [`RenderPool::cancel_prefetch`] clears the
  prefetch queue and any in-flight prefetch requests, so opening a new
  document or jumping to a far page doesn't waste worker time on stale
  work.

### Quick start

```rust
use std::sync::Arc;
use tpt_pdf_core::PdfDocument;
use tpt_pdf_viewer::{
    JobPriority, RenderConfig, RenderPool, TileSpec,
};

let doc = Arc::new(PdfDocument::load(&pdf_bytes)?);
let pool = RenderPool::new(doc, &RenderConfig::default());

// Kick off a user render for page 1 at 96 DPI.
pool.submit_page(1, 96.0, JobPriority::User);

// Queue a few prefetch jobs for nearby pages.
for p in 2..=4 {
    pool.submit_page(p, 96.0, JobPriority::Prefetch);
}

// Poll for completions; drain on every frame.
for done in pool.poll_completed() {
    upload_to_gpu(&done.bitmap);
}

// Or, at high zoom, ask for individual tiles.
let grid = TileGrid::new(done.page_pixel_width, done.page_pixel_height, 512);
for tile in grid.tiles_in(viewport) {
    pool.submit_tile(done.request.page_number, 192.0, tile, JobPriority::User);
}
```

### Backpressure

`RenderPool::max_jobs_in_flight` is `worker_count * 2`. Beyond that,
additional submits still enqueue but workers see a longer wait. Callers that
need strict backpressure (e.g. the memory ceiling for "lazy page loading")
should call `cache.cache().invalidate_page(p)` when the user scrolls away
from a page to make room for the new one.

## Phase 10.3 — Interactive editing surface (in-memory)

The `editing` module gives embedders everything they need to build
annotation, form-fill, and presentation UIs on top of `PdfViewer`:

- **`EditingOverlay`** — owns every edit a user has made against the
  loaded document. Variants cover `Highlight`, `Underline`,
  `StrikeOut`, `Squiggly`, `FreeText`, `Ink`, `Shape`, `Stamp`,
  `Typewriter`, `Signature`, `Callout`, and `Comment` (with author,
  timestamp, replies, resolved flag).
- **`FormFiller`** — text / checkbox / radio / choice / choice-index
  form-field value book. Pair with the read-only
  `annotations::form_fields` walker via `fill_form` and `form_tab_order`.
- **`select_text_on_page`** / **`TextSelection`** — character-level
  text selection for highlight tools and copy-to-clipboard, built on
  top of `TextExtractor`.
- **`PresentationMode`** — minimal fullscreen / presentation shell.
  `apply_action(viewer, KeyAction::TogglePresentation)` wires the F5
  key.
- **`handle_file_drop`** / **`FileDropEvent`** — single-entry-point
  classifier for winit-style drop events.
- **`build_accessible_summary`** — read-only screen-reader summary
  (headings + body + link count) per page.

```rust
use tpt_pdf_viewer::{
    EditingOverlay, FormFiller, OverlayAnnotation,
    select_text_on_page, FileDropEvent, handle_file_drop,
};

// Push a highlight onto page 1.
let mut overlay = EditingOverlay::new();
overlay.push_annotation(OverlayAnnotation::Highlight { /* ... */ });

// Fill a form.
let mut filler = FormFiller::new();
filler.set_text("email", "hi@example.com");
filler.set_checked("agree", true);

// Select text inside a drag rect.
let sel = select_text_on_page(&doc, 1, [50.0, 700.0, 250.0, 715.0])?;
let s = sel.to_string(); // → "hi@example.com"
```

Write-back to disk is intentionally out of scope here — see
`tpt-pdf-generation::compliance` for the PDF/A + PDF/UA validators that
mutate the document, and the future "annotation persistence" phase
for the actual `/Annot` write-back path.

## Phase 10.6 — Measurement tool

The `measurement` module gives embedders a framework-agnostic
click-to-measure controller with calibration, imperial/metric units,
and GeoJSON export.

- **`Unit`** — `Point`, `Millimeter`, `Centimeter`, `Inch`, `Foot`, `Pica`.
  Conversions go through `Unit::from_points` / `to_points` and respect
  the active calibration.
- **`Calibration`** — `points_per_unit` scale that maps PDF user
  space to a real-world length. Build from a user-drawn segment via
  `Calibration::from_segment(unit, [x1, y1, x2, y2], real_length)`.
  Default = identity (1 pt = 1 pt); a `default_for(unit)` factory
  applies the standard PostScript 72-pt-per-inch convention.
- **`Measurement`** — `Segment`, `Polyline`, `Perimeter`, `Area`.
  `length_points()` and `area_points_sq()` give the raw geometry;
  the per-variant `length_points` is the perimeter for `Perimeter`.
- **`MeasurementSet`** — per-document collection with
  `remember_calibration` / `recall_calibration` for cross-document
  persistence, plus a flat list of measurements and per-page filters.
- **`MeasurementController`** — stateful driver: `set_kind`,
  `click`, `finish`, `cancel`. Two-click segments commit on the
  second click; multi-point polylines / polygons commit on
  `finish()`.
- **`format_length` / `format_area`** — UI-side string formatters.
- **`to_geojson`** — serialise every measurement as a
  `FeatureCollection` (LineString for open paths, Polygon for closed
  ones) with the active calibration baked into the feature
  properties.

```rust
use tpt_pdf_viewer::{
    format_length, to_geojson, Calibration, MeasurementController, MeasurementKind, Unit,
};
use tpt_pdf_viewer::PdfViewer;

let mut viewer: PdfViewer = /* load a PDF */;
viewer.set_measurement_kind(MeasurementKind::Segment);

// Calibrate: the 72-pt segment is 1 inch.
viewer.measurement_calibrate("path/to/doc.pdf", Unit::Inch, [0.0, 0.0, 72.0, 0.0], 1.0);

viewer.measurement_click(1, [10.0, 10.0]);
viewer.measurement_click(1, [82.0, 10.0]); // 72 pt → 1.00 in

let m = &viewer.measurement().set().measurements()[0];
let label = format_length(
    m.length_points(),
    Unit::Inch,
    viewer.measurement().set().calibration(),
    2,
);
assert_eq!(label, "1.00 in");

let geojson = to_geojson(viewer.measurement().set());
```

A future phase will layer **vector-snapped** measurement + area /
perimeter tools on top of geometry that `tpt-pdf-render` exposes;
this manual version works on raw PDF user-space points.

## Phase 10.6 — Eyedropper, OCG layers, redaction, batch, in-viewer signing

A handful of viewer-grade features share the same "framework-agnostic
controller" pattern. Each lives in its own module under
`crates/tpt-pdf-viewer/src/`:

- **`eyedropper`** — `sample_bitmap`, `sample_bitmap_3x3`,
  `ColorSample { pixel, x, y, page_1_indexed }`. Reads the rendered
  RGBA8 buffer at a device-pixel point, returns `#rrggbb` /
  `#rrggbbaa` plus float RGB/RGBA and a naive CMYK preview.
  `pdf_point_to_device` converts a PDF-point click to device pixels
  at the current DPI / zoom.
- **`tpt_pdf_core::ocg`** — `LayerState`, `extract`, `apply`. Reads
  the catalog's `/OCProperties /OCGs` (with name + visibility from
  `/OFF`); `apply` mutates the document to record the new
  visibility. Empty `LayerState` for documents without OCGs.
- **`tpt_pdf_core::redact`** — `PageRedactions`, `CoverageReport`,
  `commit`. Overdraws opaque black in the page's content stream
  (z-on-top), emits a real `/Redact` annotation per rect, and
  refuses to commit if any rect extends outside the page's
  `/MediaBox`. The overdraw is the visual flatten; the `/Redact`
  annotation is the semantic marker a downstream consumer respects.
- **`extras::run_batch`** — `BatchOp` (Recompress / Strip / Optimize
  / EnsureXmp / BatesNumbering) applied to every `.pdf` in a folder;
  non-PDFs are silently skipped. Outputs land in `<input>.out.pdf`.
- **`extras::self_sign_in_viewer`** — wraps
  `tpt_pdf_generation::DigitalSigner::self_signed` and
  `sign_with_byte_range`; returns the signed bytes.
- **`extras::make_sign_request`** — produces a JSON sidecar with
  the document SHA-256, page + rect for the signature widget, and
  the intended signer's email; pair with the recipient's signer to
  complete the round trip.
- **`compliance_report`** — `run_compliance_report` returns a
  `ComplianceReport` covering PDF/A + PDF/UA. Wraps the validators
  in `tpt-pdf-generation`; never mutates the document.

## Phase 10.7 — Undo/redo, autosave, flatten, compare, reflow, library

A second cluster of viewer features rounds out the "modern
viewer" surface:

- **`extras::UndoStack`** + **`extras::Autosave`** — bounded
  past/future history keyed by labels, plus a small ring of
  autosave snapshots the embedder feeds from its own write step.
- **`extras::flatten_overlay`** — bake the editing overlay's
  highlights, underlines, ink, and shapes into a new content
  stream appended to each page. FreeText / Typewriter / Stamp /
  Signature are skipped (they need a real font / image stack).
- **`extras::compare_documents`** + **`DocumentDiff`** — per-page
  text diff, with `TextChanged` / `PageOnlyIn{A,B}` /
  `PageCount` entries. A `revision_overlay` helper does the CAD
  redline version (rasterise "new" + overlay on "old" at 30%
  alpha).
- **`extras::build_reflow_view`** — single-column reading view:
  every page's text blocks, in order, with origin page + font
  size + heading flag.
- **`extras::DocumentLibrary`** — favorites, tags, full-text
  search over title + path, touch-tracking. The data model layer
  for a "document library" sidebar.
- **`extras::extract_to_csv`** — regex / labeled-value rules over
  the extracted text, written to CSV with one column per rule.
- **`password`** — `set_open_password` (Standard handler with
  permissive defaults) and `remove_open_password` (strip the
  /Encrypt dict after a successful decrypt). Permission flags
  are intentionally not exposed — see the doc-comment in
  `password.rs` for why.
- **`persist::persist_overlay`** + **`persist_overlay_to_bytes`**
  — write each `OverlayAnnotation` to a real `/Annot` entry on
  the page's `/Annots` array; round-trips through
  `PdfDocument::load` and the read-only `annotations_on_page`
  extractor.
- **`extras::identify_fonts`** — embedded `BaseFont` name plus a
  best-effort Standard 14 hint for the most common aliases.

## UI test approach

**Decision:** the `tpt-pdf-viewer` library is framework-agnostic and is
covered by **integration tests that drive `PdfViewer` directly**, with no
window, GPU, or winit involved. The `bin/tpt-pdf-viewer` binary is a thin
CLI that loads a PDF, renders page 1, and writes a PNG; it exists as a
smoke test for the binary build path and to give humans something to point a
shell at, not as a tested target.

Why this approach:

- **Headless CI.** `wgpu` adapters and `winit` event loops are brittle in
  CI containers (no display server, no GPU, sometimes no audio). The
  current binary already works around this by writing a PNG and exiting;
  we keep that pattern.
- **Pure-Rust controllers.** Every controller the viewer exposes
  (`PdfViewer`, `RenderPool`, `PageCache`, `Prefetcher`, `TileGrid`,
  `TabManager`, `SearchController`, etc.) is pure data + threads. They
  don't need a real window to be exercised. The integration tests in
  `crates/tpt-pdf-viewer/tests/` cover load, navigation, zoom clamping,
  pan, mode round-trip, resize, sync + pool render, tiling, prefetch,
  cache eviction, invalidation, and cancel — without ever creating a
  `Window`.
- **No screenshot diffing.** Screenshot tests are flaky across platforms
  (font rasterisation, gamma, AA) and require a baseline per OS. We have
  no continuous render-quality bar that would justify the maintenance
  cost.
- **Embedders drive their own event loop.** Real winit/wgpu integration
  code lives in downstream applications that consume `tpt-pdf-viewer` as
  a library; those apps are responsible for their own UI testing.

When (and only when) a real winit/wgpu event loop is added to the
binary, the test approach will move to:

1. **winit's `EventLoop::run_on_demand` in test mode** for dispatch-level
   tests of the event loop itself.
2. **Headless `wgpu` adapter selection** (e.g. `wgpu` with the
   `vulkan-portability` feature on Linux CI, software `lavapipe` on
   runners without a GPU) for surface-level smoke tests.
3. **Golden-bitmap regression tests** for rasterised page bitmaps, kept
   per-platform and regenerated by a reviewed script — not automatic
   snapshot updates.

Until then, the framework-agnostic integration tests are the contract;
new features that depend on the window system (`WinitWindow`, GPU upload)
are explicitly out of the test matrix.

## Usage

```rust
use tpt_pdf_viewer::PdfViewer;

fn main() -> anyhow::Result<()> {
    // ...
    Ok(())
}
```

## License

Dual-licensed under MIT OR Apache-2.0.
