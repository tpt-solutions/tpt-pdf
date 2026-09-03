# tpt-pdf-viewer — User Guide

This guide describes the parts of the viewer that are actually shipped
as of the version that bundles this document. As the todo at the root
of the repo tracks, lots of features are planned but not built yet;
they are not documented here. When a feature lands, this guide (not
just the rustdoc) gets updated.

## What you get today

- A library crate, `tpt-pdf-viewer`, that gives you a framework-agnostic
  controller for loading a PDF, navigating it, controlling the viewport,
  and rendering pages into RGBA8 bitmaps.
- A render pool with a bounded LRU cache, a prefetcher, and tile-based
  rendering at high zoom.
- Controllers for outlines, thumbnails, text search, links, history,
  read-only annotations, tabs, recent files, and dark mode.
- A tiny `tpt-pdf-viewer` binary that loads a PDF and writes page 1 to
  a PNG — useful as a smoke test for the build pipeline and as a CLI
  tool for grabbing a page.

## What you don't get (yet)

The following are listed in `todo.md` as future work and are **not** in
this release. Anything in this list will silently do nothing or return
`None`:

- Annotation **persistence** back into the PDF on disk (the overlay
  stores edits in memory; nothing writes them out yet)
- OCR / scanned-page text recognition
- Real redaction (overlay-only is supported; real content removal is deferred)
- Drag-and-drop *file opening* through a real OS event loop — the
  helpers exist (`shell::open_dropped_path`, `shell::classify_drop`,
  `editing::handle_file_drop`) but the embedder wires them up to its
  winit drop event

> Note: form **filling**, annotation **authoring** (highlight/ink/shape
> /stamp/signature/comment/typewriter), text **selection** for
> copy-to-clipboard, presentation / fullscreen mode, screen-reader
> summaries, manual **measurement** with calibration, and the
> in-memory `EditingOverlay` data model **are** in this release; only
> the write-back to disk (and vector-snapped auto-measurement) are
> deferred.

## Library: 30-second tour

```rust
use std::sync::Arc;
use tpt_pdf_core::PdfDocument;
use tpt_pdf_viewer::{
    JobPriority, PdfViewer, RenderConfig, RenderPool,
};

let bytes = std::fs::read("input.pdf")?;
let doc = PdfDocument::load(&bytes)?;
let mut viewer = PdfViewer::new(doc)?;

// Synchronous render for tests / CLI:
let bitmap = viewer.render_current_sync()?;

// Or use the pool (background rendering, prefetch, cache):
let pool = RenderPool::new(Arc::new(PdfDocument::load(&bytes)?), &RenderConfig::default());
pool.submit_page(1, 96.0, JobPriority::User);
for done in pool.poll_completed() {
    upload_to_gpu(&done.bitmap);
}
```

## CLI binary

```sh
cargo build -p tpt-pdf-viewer --release
./target/release/tpt-pdf-viewer input.pdf page-1.png
```

Without an output path it prints the dimensions of page 1 to stderr and
exits. The binary does not currently take a page-number argument; it
always writes page 1.

## Controller reference

### Navigation

| Method                        | Description                                    |
|-------------------------------|------------------------------------------------|
| `next_page()`                 | Advance if not on the last page. Returns bool. |
| `previous_page()`             | Go back if not on the first page.              |
| `goto_page(0-based index)`    | Jump to a page; returns `PdfError::Viewer` if out of range. |
| `page_count()`                | Total pages.                                   |
| `current_page()`              | 0-based index of the current page.             |

### Zoom and pan

| Method                       | Description                                     |
|------------------------------|-------------------------------------------------|
| `set_zoom(factor)`           | Multiply-onto-DPI; clamped to `[0.05, 20.0]`.   |
| `zoom_by(factor)`            | Multiplicative relative to the current zoom.    |
| `zoom_reset()`               | Back to 1.0 (page natural size).                |
| `pan_by(dx, dy)`             | Scroll by device pixels.                        |
| `pan_reset()`                | Back to origin.                                 |

### Display

| Method                            | Description                                |
|-----------------------------------|--------------------------------------------|
| `set_display_mode(SinglePage)`    | One page at a time. Default.               |
| `set_display_mode(Continuous)`    | All pages stacked top-to-bottom.           |
| `set_target_size(FixedDpi(150.0))` | Render at exactly 150 DPI.                 |
| `set_target_size(FitDpi(96.0))`   | Render at 96 DPI × current zoom.           |
| `resize(width, height)`           | Update the embedded renderer size.         |

### Rendering

| Method                                | Description                                       |
|---------------------------------------|---------------------------------------------------|
| `render_current_sync()`               | Render now on the calling thread.                 |
| `render_current(timeout)`             | Submit to the pool and wait up to `timeout`.      |
| `current_page_pixel_size()`           | `(width, height)` in device pixels.               |
| `effective_dpi()`                     | DPI under the current zoom + target-size policy.  |

### Errors

| Method                | Description                                       |
|-----------------------|---------------------------------------------------|
| `last_error()`        | Most recent error string, if any.                |
| `clear_error()`       | Drop the cached error.                           |

Errors are surfaced as `tpt_pdf_core::PdfError` (the unified type across
the whole stack). `goto_page` returns `PdfError::Viewer` for
out-of-range; render failures return `PdfError::Render`.

### Embedding the render pool directly

`PdfViewer` wraps the pool, but if you have your own UI thread you can
drive `RenderPool` directly:

```rust
let pool = RenderPool::new(doc.clone(), &RenderConfig::default());

// User request — jumps the queue.
let req = pool.submit_page(1, 96.0, JobPriority::User);

// Prefetch the next few pages.
for p in 2..=4 {
    pool.submit_page(p, 96.0, JobPriority::Prefetch);
}

// Drain on every frame.
for done in pool.poll_completed() {
    upload(&done.bitmap);
}
```

The pool's LRU cache is bounded by `RenderConfig::max_cache_bytes`.
Manual helpers:

- `pool.invalidate_page(p)` — drop one page's cache entries.
- `pool.cancel_prefetch()` — drop pending and in-flight prefetch jobs.
- `pool.shutdown()` — join worker threads.

### Tiles

```rust
use tpt_pdf_viewer::{TileGrid, render_tile};

let page_w = 2480; let page_h = 3508;  // A4 @ 300 DPI
let grid = TileGrid::new(page_w, page_h, 512);
for tile in grid.tiles_in(viewport) {
    pool.submit_tile(page_number, 300.0, tile, JobPriority::User);
}
```

### Search, outlines, links, history

```rust
use tpt_pdf_viewer::{
    SearchController, History, all_links, outlines, thumbnail_for_page,
};

let mut search = SearchController::new();
for hit in search.search(&doc, "needle") {
    println!("page {} char {}: {}", hit.page_1_indexed, hit.char_offset, hit.context);
}

let mut history = History::new(64);
history.push(/* ... */);

let toc = outlines(&doc);
let links = all_links(&doc);
let thumb = thumbnail_for_page(&doc, 1, 36.0)?;  // 36 DPI thumbnail
```

### Annotations (read-only)

```rust
use tpt_pdf_viewer::{annotations, Annotation, TextMarkupKind, ShapeKind};

for ann in annotations(&doc) {
    match ann {
        Annotation::TextMarkup { kind: TextMarkupKind::Highlight, .. } => { /* ... */ }
        Annotation::Shape { kind: ShapeKind::Square, .. } => { /* ... */ }
        Annotation::Widget { .. } => { /* form field placeholder */ }
        _ => {}
    }
}
```

### Editing overlay (in-memory)

Phase 10.3 adds an `EditingOverlay` that lives inside `PdfViewer`. Use
it to author highlights, ink, shapes, stamps, comments, typewriters,
visual signatures, and form values — all kept in memory until the
embedder explicitly persists them (write-back is a later phase).

```rust
use tpt_pdf_viewer::{
    EditingOverlay, FormFiller, FormValue, OverlayAnnotation,
    OverlayShapeKind, VisualSignatureKind,
};

// Push a highlight onto page 1.
let mut viewer: PdfViewer = PdfViewer::new(doc)?;
let id = viewer.overlay_mut().push_annotation(OverlayAnnotation::Highlight {
    page_1_indexed: 1,
    rect: [72.0, 700.0, 200.0, 715.0],
    color_rgb: [1.0, 0.85, 0.0],
    opacity: 0.4,
    author: Some("me".into()),
    contents: Some("important".into()),
});

// Iterate every edit the user has made on page 1.
for a in viewer.overlay().annotations_on_page(1) { /* ... */ }
```

The supported variants cover the common authoring needs:

- `Highlight` / `Underline` / `StrikeOut` / `Squiggly` (with color,
  opacity, author, contents)
- `FreeText` (sticky note body in a free rect)
- `Ink` (multiple strokes, color, pen width)
- `Shape` (line / arrow / square / circle / polyline / polygon; with
  stroke color, optional fill, stroke width, revision-cloud flag)
- `Stamp` (named stock stamp or custom RGBA image)
- `Typewriter` (free-form text block placed anywhere)
- `Signature` (typed / drawn / image-based; distinct from
  cryptographic signing)
- `Callout` (speech-bubble anchored to a page rect)
- `Comment` (with author, timestamp, optional anchor rect, replies,
  resolved flag — the data model for the comment/review panel)

### Form filling

```rust
use tpt_pdf_viewer::{FormFiller, form_tab_order};

let mut filler = FormFiller::new();
filler.set_text("email", "test@example.com");
filler.set_checked("agree", true);
filler.set_choice("country", "NZ");

let applied = viewer.apply_form_filler(&filler);
let tab_order = form_tab_order(&doc); // ["email", "country", ...]
```

Values are kept in the overlay; persistence to the PDF on disk is a
later phase.

### Text selection (copy-to-clipboard)

```rust
use tpt_pdf_viewer::select_text_on_page;

let sel = viewer.select_text(1, [50.0, 700.0, 250.0, 715.0])?;
let text = sel.to_string(); // send this to the clipboard
let rect = sel.bounding_rect(); // highlight this region in the UI
```

Selection is character-level using the existing `TextExtractor`. It's
good enough for "highlight this passage" / "copy this string" but is
*not* glyph-perfect — a real viewer with a glyph cache can do better.

### Presentation mode

```rust
viewer.enter_presentation();
loop {
    if !viewer.presentation_next() { break; } // hits the last page
    // render the new current_page() and redraw
}
viewer.presentation_set_loop(true); // wraps at the end
viewer.exit_presentation();
```

`apply_action(viewer, KeyAction::TogglePresentation)` wires the F5 key.

### Measurement

Click-to-measure with user-set calibration, imperial / metric units,
and GeoJSON export. Lives in `tpt_pdf_viewer::measurement`. The
controller works on raw PDF user-space points; an auto-snap-to-vector
pass is deferred until `tpt-pdf-render` exposes vector geometry.

```rust
use tpt_pdf_viewer::{
    format_length, to_geojson, Calibration, MeasurementKind, Unit,
};

let mut viewer /* = ... */;
viewer.set_measurement_kind(MeasurementKind::Segment);

// Calibrate: tell the tool that 72 PDF points on this page is 1 inch.
viewer.measurement_calibrate(
    "path/to/doc.pdf",       // opaque doc key for cross-document recall
    Unit::Inch,
    [0.0, 0.0, 72.0, 0.0],   // user-drawn segment in PDF points
    1.0,                     // real-world length
);

// Click two points — the second click commits a Segment.
viewer.measurement_click(1, [10.0, 10.0]);
viewer.measurement_click(1, [82.0, 10.0]);

let m = &viewer.measurement().set().measurements()[0];
let label = format_length(
    m.length_points(),
    Unit::Inch,
    viewer.measurement().set().calibration(),
    2,
);
// → "1.00 in"

// Export everything as GeoJSON for a GIS tool.
let geojson = to_geojson(viewer.measurement().set());
```

The controller also supports `MeasurementKind::Polyline`,
`Polygon`, and `Area` (multi-click paths committed via
`measurement_finish()`; `measurement_cancel()` drops the in-progress
draft without committing). Calibrations are persisted per document
key via `remember_calibration` / `recall_calibration`.

### Screen-reader / accessibility summary

```rust
use tpt_pdf_viewer::build_accessible_summary;

let summary = build_accessible_summary(&doc, 1)?;
for h in &summary.headings {
    println!("H{}: {}", h.level, h.text);
}
println!("{}", summary.body_text); // feed to a TTS engine
```

This is a *summary* view of the page; the full PDF/UA tagged structure
tree is wired into `tpt-pdf-generation::compliance::PdfUAValidator::make_accessible`,
which mutates the document.

### Drag-and-drop helpers

These are framework-agnostic helpers for embedders building a real GUI.
Given a string payload (a path or a `file://` URI from a browser drop),
the helpers classify it and either load it, skip it, or surface a
non-PDF.

```rust
use tpt_pdf_viewer::{classify_drop, open_dropped_paths, DropKind};

match classify_drop(payload) {
    DropKind::Pdf(path) => viewer.open(path)?,
    DropKind::FileUri(path) => viewer.open(path)?,
    DropKind::NonPdf(_) => show_error("only PDFs are supported"),
    DropKind::Unknown | DropKind::Bytes => {}
}
```

For multi-file drops, or to drive straight from a winit-style event:

```rust
use tpt_pdf_viewer::{FileDropEvent, handle_file_drop, FileDropOutcome};

let event = FileDropEvent::new(payload);
match handle_file_drop(&event) {
    FileDropOutcome::Open(doc, path) => /* load into viewer */,
    FileDropOutcome::NonPdf(p) => show_error(format!("{p:?} isn't a PDF")),
    FileDropOutcome::Ignored => {}
}
```

### Keyboard map (embedders)

The `shell` module exposes a `KeyAction` enum and a `default_keymap`
that returns a human-readable description of the default binding.
`apply_action(viewer, action)` mutates the viewer. Your UI code maps
its keymap (winit, Qt, GTK, whatever) onto `KeyAction` values; the
viewer doesn't care what kind of input it came from.

```rust
use tpt_pdf_viewer::{KeyAction, apply_action, default_keymap};

apply_action(&mut viewer, KeyAction::NextPage);
println!("{}", default_keymap(KeyAction::OpenFile)); // "Ctrl+o"
```

### Dark mode

`GpuRenderer::toggle_dark_mode()` flips a flag. The next
`apply_dark_mode()` call inverts the cached bitmap in place
(`(255-r, 255-g, 255-b)`, alpha preserved). The standalone
`shell::DarkMode` helper does the same in pure pixel-buffer form.

### Drag-and-drop helpers

These are framework-agnostic helpers for embedders building a real GUI.
Given a string payload (a path or a `file://` URI from a browser drop),
the helpers classify it and either load it, skip it, or surface a
non-PDF.

```rust
use tpt_pdf_viewer::{classify_drop, open_dropped_paths, DropKind};

match classify_drop(payload) {
    DropKind::Pdf(path) => viewer.open(path)?,
    DropKind::FileUri(path) => viewer.open(path)?,
    DropKind::NonPdf(_) => show_error("only PDFs are supported"),
    DropKind::Unknown | DropKind::Bytes => {}
}
```

For multi-file drops:

```rust
for (path, result) in open_dropped_paths(&payloads) {
    match result {
        Ok(doc) => tabs.open(path, doc.page_count()),
        Err(e) => log_warn(format!("{path:?}: {e}")),
    }
}
```

## Embedding checklist

To embed `tpt-pdf-viewer` in your own application:

1. Add `tpt-pdf-viewer = { path = "../tpt-pdf-viewer" }` to your
   `Cargo.toml` (or publish it to a registry).
2. Load bytes via `PdfDocument::load(&bytes)`.
3. Construct `PdfViewer::new(doc)?`.
4. Hook the embedder's input layer to `shell::apply_action` for keys
   and to `shell::open_dropped_paths` for drag-and-drop.
5. On a render-completion notification from the pool, call
   `viewer.renderer_mut().present(bitmap)` (or hand the bitmap to your
   GPU upload code directly — the viewer caches only one).

## Performance notes

- The render pool is bounded; `RenderConfig::worker_count` defaults to
  the host CPU count and `RenderConfig::max_cache_bytes` defaults to
  256 MiB. Tune both in your `Config`.
- Prefetch is enabled by default. If you load documents at random
  (no consistent reading order), call `pool.cancel_prefetch()` after
  each page change.
- Tile-based rendering kicks in once `page_pixel_size` is larger than
  `RenderConfig::tile_size` (default 512 px). For most 96-DPI viewing
  you stay on the full-page path.

## Tests

`cargo test -p tpt-pdf-viewer` runs:

- 23 lib tests covering navigation, render pool, cache, prefetch,
  tiles, drag-and-drop classification, file-URI decoding, dark-mode,
  tab manager, recent files.
- 19 integration tests covering end-to-end `PdfViewer` flows including
  load, navigation, zoom clamping, pan, mode round-trip, resize, sync
  + pool render, tiling, prefetch, cache eviction, invalidation, and
  cancel.

These run without a window or GPU; see `docs/lib.md` for the rationale
behind the headless-only test approach.