//! Phase 10.1 — Minimum viable viewing experience.
//!
//! The MVP exposes a framework-agnostic [`PdfViewer`] controller that
//! drives the lower-level render pipeline. Nothing in this crate opens a
//! window: the `tpt-pdf-viewer` binary renders page 1 to a PNG, and an
//! embedder (a GUI host, a scripting harness, a test) drives `PdfViewer`
//! directly and consumes the produced bitmaps.
//!
//! Public surface:
//! - [`PdfViewer`] — load a document, navigate pages, control zoom / pan
//!   / fit / scroll mode, render pages into RGBA8 bitmaps via the
//!   [`render_pipeline`] pool, surface errors.
//! - [`GpuRenderer`] — software surface adapter that takes a bitmap and
//!   a viewport and produces a display-ready image. (The full wgpu path
//!   is plugged in here when present; until then, the `tiny-skia` path
//!   already exercised by `tpt-pdf-render` is reused.)
//! - [`Viewport`] — current scroll position + zoom level, in device
//!   pixels at the current DPI.
//! - [`DisplayMode`] — single-page or continuous-scroll.
//! - [`RenderTargetSize`] — `FitWindow`, `FitWidth`, or a fixed DPI.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tpt_pdf_core::{Page, PdfDocument, PdfError, PdfResult};
use tpt_pdf_render::page::PageRenderer;
use tpt_pdf_render::target::Bitmap;

use crate::editing::{EditingOverlay, FormFiller, PresentationMode, TextSelection};
use crate::extras::UndoStack;
use crate::measurement::{MeasurementController, MeasurementKind};
use crate::navigation::{History, HistoryEntry, LinkTarget};
use crate::ocr::{self, OcrEngine, OcrError, OcrPageResult};
use crate::render_pipeline::{
    JobPriority, Prefetcher, RenderConfig, RenderPool, RenderedPage, TileGrid,
};

/// Display mode for the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayMode {
    /// One page at a time; page navigation moves by 1.
    SinglePage,
    /// Pages stacked top-to-bottom; nav scrolls.
    Continuous,
}

/// How the rendered page should be sized into the viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RenderTargetSize {
    /// Render at exactly N device pixels per PDF point.
    FixedDpi(f32),
    /// Render at N DPI (multiplied by zoom). Equivalent to `FixedDpi`
    /// in the MVP; the viewer doesn't yet know the window size to do
    /// true fit-to-window scaling.
    FitDpi(f32),
}

impl Default for RenderTargetSize {
    fn default() -> Self {
        RenderTargetSize::FitDpi(96.0)
    }
}

/// Current scroll + zoom state in device pixels at the current DPI.
#[derive(Debug, Clone, Copy)]
pub struct Viewport {
    /// Horizontal scroll offset, in device pixels.
    pub x: f32,
    /// Vertical scroll offset, in device pixels.
    pub y: f32,
    /// Multiplier applied on top of the page's natural DPI.
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        }
    }
}

/// Viewer-specific errors that callers may want to pattern-match on.
///
/// The viewer re-uses the crate-wide [`PdfError`] for its result type;
/// these variants are surfaced through [`PdfError::Viewer`] so a single
/// error type flows across the whole stack. Pattern-match on
/// `PdfError::Viewer(msg)` (a human-readable string) or, for typed
/// checks, use the helpers below.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewerErrorKind {
    /// Page index out of range.
    PageOutOfRange { requested: usize, total: usize },
}

impl ViewerErrorKind {
    /// Human-readable description of the error.
    pub fn message(&self) -> String {
        match self {
            ViewerErrorKind::PageOutOfRange { requested, total } => {
                format!("page {requested} out of range (have {total})")
            }
        }
    }
}

/// Adapter that owns the display surface and consumes RGBA8 bitmaps.
///
/// The viewer does not own a GPU surface; it caches the most recent
/// bitmap so embedders can hand it to whatever windowing system is in
/// use. Tests assert on the bitmap bytes directly.
pub struct GpuRenderer {
    width: u32,
    height: u32,
    last_bitmap: Option<Bitmap>,
    /// Optional dark-mode toggle applied to the most recent bitmap on
    /// `apply_dark_mode_if_enabled`. Phase 10.5 hooks this up to
    /// Ctrl+d via [`crate::shell::apply_action`].
    dark_mode: bool,
}

impl GpuRenderer {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            last_bitmap: None,
            dark_mode: false,
        }
    }

    pub fn with_size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Hand the renderer the latest rendered bitmap. The renderer takes
    /// ownership (the bitmap is moved into the cache).
    pub fn present(&mut self, bitmap: Bitmap) {
        self.last_bitmap = Some(bitmap);
    }

    pub fn current(&self) -> Option<&Bitmap> {
        self.last_bitmap.as_ref()
    }

    pub fn current_bytes(&self) -> Option<&[u8]> {
        self.last_bitmap.as_ref().map(|b| b.data.as_slice())
    }

    pub fn dark_mode(&self) -> bool {
        self.dark_mode
    }

    /// Toggle dark-mode inversion. The next call to `apply_dark_mode`
    /// will mutate the cached bitmap in place.
    pub fn toggle_dark_mode(&mut self) -> bool {
        self.dark_mode = !self.dark_mode;
        self.dark_mode
    }

    /// Apply dark-mode inversion to the most recent bitmap, if enabled.
    /// Call after `present` to keep the on-screen surface in sync with
    /// the toggle.
    pub fn apply_dark_mode(&mut self) {
        if !self.dark_mode {
            return;
        }
        if let Some(bmp) = self.last_bitmap.as_mut() {
            bmp.data.as_chunks_mut::<4>().0.iter_mut().for_each(|px| {
                px[0] = 255 - px[0];
                px[1] = 255 - px[1];
                px[2] = 255 - px[2];
            });
        }
    }
}

/// Pages on each side of the current page that stay in the render cache
/// when the page changes. Pages outside this window are evicted (lazy loading).
const LAZY_WINDOW: usize = 2;

/// Number of undoable overlay edits kept per viewer.
const UNDO_HISTORY_LIMIT: usize = 100;

/// The MVP viewer. Owns the loaded document, the render pool, the
/// viewport state, the display surface, and the in-memory editing
/// overlay (annotations, ink, form values, presentation state).
pub struct PdfViewer {
    document: Arc<PdfDocument>,
    pool: RenderPool,
    current_page: usize,
    viewport: Viewport,
    display_mode: DisplayMode,
    target: RenderTargetSize,
    renderer: GpuRenderer,
    last_error: Option<String>,
    overlay: EditingOverlay,
    undo: UndoStack,
    history: History,
    prefetcher: Prefetcher,
    presentation: PresentationMode,
    measurement: MeasurementController,
    ocr_engine: Arc<dyn OcrEngine>,
}

impl PdfViewer {
    /// Load a document and prepare the render pool. The default viewport
    /// is page 1, zoom 1.0, single-page display, 96 DPI.
    pub fn new(document: PdfDocument) -> PdfResult<Self> {
        Self::with_config(document, RenderConfig::default())
    }

    /// Load a document with explicit render-pipeline configuration.
    pub fn with_config(document: PdfDocument, config: RenderConfig) -> PdfResult<Self> {
        let page_count = document.page_count();
        if page_count == 0 {
            return Err(PdfError::Viewer("document has no pages".into()));
        }
        let doc = Arc::new(document);
        let pool = RenderPool::new(doc.clone(), &config);
        let page_count = doc.page_count();
        let presentation = PresentationMode::new(page_count);
        Ok(Self {
            document: doc,
            pool,
            current_page: 0,
            viewport: Viewport::default(),
            display_mode: DisplayMode::SinglePage,
            target: RenderTargetSize::default(),
            renderer: GpuRenderer::new(800, 600),
            last_error: None,
            overlay: EditingOverlay::new(),
            undo: UndoStack::new(UNDO_HISTORY_LIMIT),
            history: History::default(),
            prefetcher: Prefetcher::new(),
            presentation,
            measurement: MeasurementController::new(),
            ocr_engine: ocr::default_ocr_engine(),
        })
    }

    /// Replace the OCR engine. Pass any `Arc<dyn OcrEngine>`. The default
    /// is [`ocr::default_ocr_engine`]: `TesseractOcrEngine` when the
    /// `ocr-tesseract` feature is on, otherwise `NullOcrEngine` (empty results).
    pub fn set_ocr_engine(&mut self, engine: Arc<dyn OcrEngine>) {
        self.ocr_engine = engine;
    }

    /// Run OCR on `page_1_indexed` at `dpi` using the active engine.
    /// The page is rendered to a bitmap internally; you don't need
    /// to call `render_to_bitmap` yourself.
    pub fn ocr_page(&self, page_1_indexed: usize, dpi: f64) -> Result<OcrPageResult, OcrError> {
        if page_1_indexed == 0 || page_1_indexed > self.page_count() {
            return Err(OcrError::Other(format!(
                "page {page_1_indexed} out of range"
            )));
        }
        ocr::ocr_page(
            &self.document,
            page_1_indexed,
            dpi,
            self.ocr_engine.as_ref(),
        )
    }

    /// Total number of pages in the loaded document.
    pub fn page_count(&self) -> usize {
        self.document.page_count()
    }

    /// 0-indexed current page.
    pub fn current_page(&self) -> usize {
        self.current_page
    }

    /// Move to a specific page (0-indexed). Returns an error if the page
    /// is out of range. The error variant is `PdfError::Viewer` carrying
    /// a [`ViewerErrorKind::PageOutOfRange`] description.
    pub fn goto_page(&mut self, page: usize) -> PdfResult<()> {
        if page >= self.page_count() {
            let kind = ViewerErrorKind::PageOutOfRange {
                requested: page,
                total: self.page_count(),
            };
            let msg = kind.message();
            self.last_error = Some(msg.clone());
            return Err(PdfError::Viewer(msg));
        }
        self.current_page = page;
        self.viewport.x = 0.0;
        self.viewport.y = 0.0;
        self.last_error = None;
        // Prefetch queued around the old page is now stale; drop it so the
        // user's page is rendered first.
        self.pool.cancel_prefetch();
        self.evict_distant_pages(LAZY_WINDOW);
        Ok(())
    }

    /// Jump to `page` (0-indexed, as [`PdfViewer::goto_page`]) and record
    /// the page being left so [`PdfViewer::history_back`] can return to it.
    /// Navigating to the current page records nothing.
    pub fn navigate_to(&mut self, page: usize) -> PdfResult<()> {
        if page == self.current_page {
            return self.goto_page(page);
        }
        let left = self.current_page;
        // An out-of-range page fails here, before anything is recorded.
        self.goto_page(page)?;
        self.history.push(HistoryEntry {
            page_1_indexed: left + 1,
            from: None,
        });
        Ok(())
    }

    /// Follow a link. Internal links navigate and are recorded in history;
    /// returns `Ok(false)` for external, file and other targets, which the
    /// embedder must handle itself.
    pub fn follow_link(&mut self, target: &LinkTarget) -> PdfResult<bool> {
        match target {
            // Link targets are 1-indexed; goto_page is 0-indexed.
            LinkTarget::Internal(page_1) if *page_1 >= 1 => {
                self.navigate_to(page_1 - 1)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Return to the previously recorded page. Returns `false` when there is
    /// no history.
    pub fn history_back(&mut self) -> bool {
        let here = self.current_history_entry();
        match self.history.go_back(here) {
            Some(entry) => self.goto_page(entry.page_1_indexed - 1).is_ok(),
            None => false,
        }
    }

    /// Redo a [`PdfViewer::history_back`]. Returns `false` when there is no
    /// forward history.
    pub fn history_forward(&mut self) -> bool {
        let here = self.current_history_entry();
        match self.history.go_forward(here) {
            Some(entry) => self.goto_page(entry.page_1_indexed - 1).is_ok(),
            None => false,
        }
    }

    pub fn can_history_back(&self) -> bool {
        self.history.can_go_back()
    }

    pub fn can_history_forward(&self) -> bool {
        self.history.can_go_forward()
    }

    fn current_history_entry(&self) -> HistoryEntry {
        HistoryEntry {
            page_1_indexed: self.current_page + 1,
            from: None,
        }
    }

    /// Advance one page if possible. Returns `false` if already on the
    /// last page.
    pub fn next_page(&mut self) -> bool {
        let next = self.current_page + 1;
        if next < self.page_count() {
            self.current_page = next;
            self.viewport.x = 0.0;
            self.viewport.y = 0.0;
            true
        } else {
            false
        }
    }

    /// Go back one page if possible. Returns `false` if already on the
    /// first page.
    pub fn previous_page(&mut self) -> bool {
        if self.current_page > 0 {
            self.current_page -= 1;
            self.viewport.x = 0.0;
            self.viewport.y = 0.0;
            true
        } else {
            false
        }
    }

    pub fn zoom(&self) -> f32 {
        self.viewport.zoom
    }

    /// Set a multiplicative zoom factor. Resets the scroll position so
    /// the page origin stays anchored.
    pub fn set_zoom(&mut self, zoom: f32) {
        self.viewport.zoom = zoom.clamp(0.05, 20.0);
        self.viewport.x = 0.0;
        self.viewport.y = 0.0;
    }

    /// Multiply the current zoom by `factor`.
    pub fn zoom_by(&mut self, factor: f32) {
        self.set_zoom(self.viewport.zoom * factor);
    }

    /// Reset zoom to 1.0 (page natural size).
    pub fn zoom_reset(&mut self) {
        self.set_zoom(1.0);
    }

    /// Pan (scroll) by a delta in device pixels.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.viewport.x += dx;
        self.viewport.y += dy;
    }

    /// Reset pan to origin.
    pub fn pan_reset(&mut self) {
        self.viewport.x = 0.0;
        self.viewport.y = 0.0;
    }

    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    pub fn display_mode(&self) -> DisplayMode {
        self.display_mode
    }

    pub fn set_display_mode(&mut self, mode: DisplayMode) {
        self.display_mode = mode;
    }

    pub fn target_size(&self) -> RenderTargetSize {
        self.target
    }

    pub fn set_target_size(&mut self, t: RenderTargetSize) {
        self.target = t;
    }

    pub fn renderer(&mut self) -> &mut GpuRenderer {
        &mut self.renderer
    }

    /// Borrow the renderer mutably for fine-grained operations
    /// (e.g. toggling dark mode without going through `resize`).
    pub fn renderer_mut(&mut self) -> &mut GpuRenderer {
        &mut self.renderer
    }

    /// Update the embedded renderer size in response to a window
    /// resize. Does not re-render; callers should call
    /// [`PdfViewer::render_current`] afterwards.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.renderer.width = width;
        self.renderer.height = height;
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn clear_error(&mut self) {
        self.last_error = None;
    }

    pub fn document(&self) -> &PdfDocument {
        &self.document
    }

    pub fn render_pool(&self) -> &RenderPool {
        &self.pool
    }

    /// Effective DPI under the current zoom + target-size policy.
    pub fn effective_dpi(&self) -> f32 {
        effective_dpi(self.viewport.zoom, self.target)
    }

    /// Compute the device-pixel size of the current page under the
    /// current target-size setting.
    pub fn current_page_pixel_size(&self) -> (u32, u32) {
        let page = match self.document.get_page(self.current_page + 1) {
            Ok(p) => p,
            Err(_) => return (self.renderer.width, self.renderer.height),
        };
        let (w, h) = page_pixel_size(&page, self.viewport.zoom, self.target);
        (w.max(1), h.max(1))
    }

    /// Queue background renders for the pages around the current page, at the
    /// current DPI, up to `budget` pages (the current page is excluded; it is
    /// rendered by [`PdfViewer::render_current`]). Pages already cached are
    /// skipped. Returns the number of jobs queued.
    pub fn prefetch_neighbours(&mut self, budget: usize) -> usize {
        let dpi = self.effective_dpi() as f64;
        let focus = self.current_page + 1;
        self.prefetcher.update_focus(focus);
        let candidates =
            self.prefetcher
                .suggested_pages(focus, self.page_count(), budget.saturating_add(1));
        let mut queued = 0;
        for page in candidates.into_iter().filter(|p| *p != focus).take(budget) {
            if self.pool.cached_page(page, dpi).is_some() {
                continue;
            }
            self.pool.submit_page(page, dpi, JobPriority::Prefetch);
            queued += 1;
        }
        queued
    }

    /// Whether `page_1_indexed` is in the render cache at the current DPI.
    pub fn is_page_cached(&self, page_1_indexed: usize) -> bool {
        let dpi = self.effective_dpi() as f64;
        self.pool.cached_page(page_1_indexed, dpi).is_some()
    }

    /// Drop cached renders of pages further than `window` pages from the
    /// current page. Pages are 1-indexed in the cache, as elsewhere.
    fn evict_distant_pages(&self, window: usize) {
        let cache = self.pool.cache();
        let current = self.current_page;
        for index in 0..self.page_count() {
            if index.abs_diff(current) > window {
                cache.invalidate_page(index + 1);
            }
        }
    }

    /// Render the tiles that cover the visible part of the current page, at
    /// the current DPI, and wait up to `timeout` for all of them. Use this at
    /// high zoom, where the page is larger than the window. When the whole
    /// page fits in the window this returns no tiles. Each returned page has
    /// its position in `request.tile`. Completions for other requests are
    /// discarded here.
    pub fn render_visible_tiles(
        &mut self,
        tile_size: u32,
        timeout: Duration,
    ) -> PdfResult<Vec<RenderedPage>> {
        let dpi = self.effective_dpi() as f64;
        let (page_w, page_h) = self.current_page_pixel_size();
        let (win_w, win_h) = (self.renderer.width(), self.renderer.height());
        if page_w <= win_w && page_h <= win_h {
            return Ok(Vec::new());
        }
        let vp = self.viewport;
        let view = (
            vp.x.max(0.0) as u32,
            vp.y.max(0.0) as u32,
            win_w,
            win_h,
        );
        let mut pending: HashSet<u64> = HashSet::new();
        for spec in TileGrid::new(page_w, page_h, tile_size).tiles_in(view) {
            pending.insert(self.pool.submit_tile(
                self.current_page + 1,
                dpi,
                spec,
                JobPriority::User,
            ));
        }
        let mut tiles = Vec::new();
        let deadline = Instant::now() + timeout;
        while !pending.is_empty() {
            let now = Instant::now();
            if now >= deadline {
                return Err(PdfError::Viewer(format!(
                    "{} tile(s) did not finish within the timeout",
                    pending.len()
                )));
            }
            for page in self.pool.wait_for_completion(deadline - now) {
                if pending.remove(&page.request.request_id) {
                    tiles.push(page);
                }
            }
        }
        Ok(tiles)
    }

    /// Render the current page using the background render pool and
    /// wait up to `timeout` for a completion. The latest bitmap is
    /// handed to the embedded renderer. Returns the bitmap on success.
    pub fn render_current(&mut self, timeout: Duration) -> PdfResult<RenderedPage> {
        let dpi = self.effective_dpi() as f64;
        let id = self
            .pool
            .submit_page(self.current_page + 1, dpi, JobPriority::User);
        let completed = self.pool.wait_for_completion(timeout);
        for mut page in completed {
            if page.request.request_id == id {
                let bitmap = std::mem::replace(&mut page.bitmap, empty_bitmap());
                self.last_error = None;
                self.renderer.last_bitmap = Some(bitmap);
                return Ok(page);
            }
            // Not our request — hand the bitmap to the renderer as a
            // background update.
            let bitmap = std::mem::replace(&mut page.bitmap, empty_bitmap());
            self.renderer.last_bitmap = Some(bitmap);
        }
        let drained = self.pool.poll_completed();
        if let Some(mut page) = drained.into_iter().next() {
            let bitmap = std::mem::replace(&mut page.bitmap, empty_bitmap());
            self.renderer.last_bitmap = Some(bitmap);
            return Ok(page);
        }
        let msg = "render timed out".to_string();
        self.last_error = Some(msg.clone());
        Err(PdfError::Render(msg))
    }

    /// Synchronous, single-threaded render that bypasses the worker
    /// pool. Useful for tests and CLI usage where background threading
    /// is unnecessary.
    pub fn render_current_sync(&mut self) -> PdfResult<Bitmap> {
        let page = self
            .document
            .get_page(self.current_page + 1)
            .map_err(|e| PdfError::Render(format!("get_page failed: {e}")))?;
        let dpi = self.effective_dpi() as f64;
        let renderer = PageRenderer::new();
        let bitmap = renderer
            .render_to_bitmap(&self.document, &page, dpi)
            .map_err(|e| PdfError::Render(format!("render failed: {e}")))?;
        self.last_error = None;
        self.renderer.last_bitmap = Some(Bitmap {
            width: bitmap.width,
            height: bitmap.height,
            data: bitmap.data.clone(),
        });
        Ok(bitmap)
    }

    /// Embedder hook for a host event loop. Returns `Ok(())` immediately.
    ///
    /// The viewer is headless: it has no winit window, no wgpu surface and
    /// no event loop. An embedder that owns a window drives the viewer with
    /// [`PdfViewer::render_current`] / [`PdfViewer::render_current_sync`] and
    /// the navigation and editing APIs, and this method does nothing. The
    /// `tpt-pdf-viewer` binary renders page 1 to a PNG and then calls it.
    pub fn run(&mut self) -> PdfResult<()> {
        Ok(())
    }

    /// Stop the background render workers and release cached pages.
    ///
    /// Joins every render worker thread, so it can block until in-flight
    /// page renders finish. Also drops the last presented bitmap. Safe to
    /// call more than once; `Drop` calls it. After shutdown, render calls
    /// do not complete because no workers remain.
    pub fn shutdown(&mut self) {
        self.pool.shutdown();
        self.renderer.last_bitmap = None;
    }

    // ============================================================
    // Phase 10.3 — in-memory editing surface
    // ============================================================

    pub fn overlay(&self) -> &EditingOverlay {
        &self.overlay
    }

    /// Direct mutable access to the overlay. Edits made through this
    /// reference are **not** recorded for undo; use [`PdfViewer::edit_overlay`]
    /// for undoable edits.
    pub fn overlay_mut(&mut self) -> &mut EditingOverlay {
        &mut self.overlay
    }

    /// Run `f` against the overlay as one undoable edit. A snapshot is taken
    /// before `f` runs and the edit is labelled `label`. Any pending redo
    /// steps are discarded.
    pub fn edit_overlay<R>(
        &mut self,
        label: impl Into<String>,
        f: impl FnOnce(&mut EditingOverlay) -> R,
    ) -> R {
        self.undo.snapshot(label, &self.overlay);
        f(&mut self.overlay)
    }

    /// Undo the most recent [`PdfViewer::edit_overlay`] edit. Returns its
    /// label, or `None` when there is nothing to undo.
    pub fn undo_edit(&mut self) -> Option<String> {
        self.undo.undo(&mut self.overlay)
    }

    /// Redo the most recently undone edit. Returns its label, or `None`.
    pub fn redo_edit(&mut self) -> Option<String> {
        self.undo.redo(&mut self.overlay)
    }

    pub fn can_undo_edit(&self) -> bool {
        self.undo.can_undo()
    }

    pub fn can_redo_edit(&self) -> bool {
        self.undo.can_redo()
    }

    /// Apply a [`FormFiller`] against the loaded document's widgets.
    /// The values are kept in the in-memory overlay only; use
    /// [`PdfViewer::form_filled_document`] to write them into a PDF.
    /// Returns the number of widgets that had a value in the filler.
    pub fn apply_form_filler(&mut self, filler: &FormFiller) -> usize {
        let values = filler.clone().into_values();
        for (name, value) in &values {
            self.overlay.set_form_value(name.clone(), value.clone());
        }
        crate::editing::fill_form(&self.document, filler)
    }

    /// Return a copy of the loaded document with `filler`'s values written
    /// into its AcroForm field `/V` entries. The viewer's document is not
    /// changed. Save the result with [`PdfDocument::save`].
    pub fn form_filled_document(&self, filler: &FormFiller) -> PdfResult<PdfDocument> {
        crate::editing::write_form_fields_to_pdf(&self.document, filler)
    }

    /// Build a per-page text selection (Phase 10.3 — copy-to-clipboard
    /// building block). `drag_rect` is in PDF user space, in points,
    /// origin bottom-left.
    pub fn select_text(
        &self,
        page_1_indexed: usize,
        drag_rect: [f64; 4],
    ) -> PdfResult<TextSelection> {
        crate::editing::select_text_on_page(&self.document, page_1_indexed, drag_rect)
    }

    /// Presentation / fullscreen mode shell. Phase 10.5 polish — the
    /// embedder drives the actual window fullscreen transition; the
    /// viewer just owns the page-walk state.
    pub fn enter_presentation(&mut self) {
        self.presentation.enter();
        self.overlay.enter_presentation();
    }

    pub fn exit_presentation(&mut self) {
        self.presentation.exit();
        self.overlay.exit_presentation();
    }

    pub fn is_presentation_active(&self) -> bool {
        self.presentation.is_active()
    }

    pub fn presentation_set_loop(&mut self, yes: bool) {
        self.presentation.set_loop(yes);
        self.overlay.set_presentation_loop(yes);
    }

    pub fn presentation_next(&mut self) -> bool {
        if self.presentation.next() {
            let page = self.presentation.current_page();
            let _ = self.goto_page(page.saturating_sub(1));
            true
        } else {
            false
        }
    }

    pub fn presentation_previous(&mut self) -> bool {
        if self.presentation.previous() {
            let page = self.presentation.current_page();
            let _ = self.goto_page(page.saturating_sub(1));
            true
        } else {
            false
        }
    }

    // ============================================================
    // Phase 10.6 — measurement tool
    // ============================================================

    /// Borrow the measurement controller (read-only).
    pub fn measurement(&self) -> &MeasurementController {
        &self.measurement
    }

    /// Borrow the measurement controller mutably.
    pub fn measurement_mut(&mut self) -> &mut MeasurementController {
        &mut self.measurement
    }

    /// Pick what kind of measurement to start on the next click
    /// (segment / polyline / polygon / area).
    pub fn set_measurement_kind(&mut self, kind: MeasurementKind) {
        self.measurement.set_kind(kind);
    }

    pub fn measurement_kind(&self) -> MeasurementKind {
        self.measurement.kind()
    }

    /// Record one click in PDF user space (origin bottom-left, points).
    /// Returns `Some(new_index)` when a measurement commits on this
    /// click (two-point segment after the second click), `None`
    /// otherwise. Page is 1-indexed.
    pub fn measurement_click(&mut self, page_1_indexed: usize, point: [f64; 2]) -> Option<usize> {
        self.measurement.click(page_1_indexed, point)
    }

    /// Finish the current polyline / polygon / area draft. No-op for
    /// two-point segments (the second click already commits).
    pub fn measurement_finish(&mut self) -> Option<usize> {
        self.measurement.finish()
    }

    /// Cancel the current draft without committing.
    pub fn measurement_cancel(&mut self) {
        self.measurement.cancel();
    }

    /// Calibrate the document with a user-drawn segment that has the
    /// given real-world length. Activates the calibration immediately.
    /// `document_key` is opaque — typically a path or content hash —
    /// so the calibration can be restored later via
    /// [`PdfViewer::measurement_recall_calibration`].
    pub fn measurement_calibrate(
        &mut self,
        document_key: impl Into<String>,
        unit: crate::measurement::Unit,
        segment: [f64; 4],
        real_length: f64,
    ) {
        use crate::measurement::Calibration;
        let cal = Calibration::from_segment(unit, segment, real_length);
        let key = document_key.into();
        self.measurement
            .set_mut()
            .remember_calibration(key.clone(), cal);
        let _ = self.measurement.set_mut().apply_saved_calibration(&key);
    }

    /// Recall and activate a previously-saved calibration by key.
    pub fn measurement_recall_calibration(&mut self, document_key: &str) -> bool {
        self.measurement
            .set_mut()
            .apply_saved_calibration(document_key)
    }
}

impl Drop for PdfViewer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Compute the (width, height) of a rendered page in device pixels under
/// the current zoom + target-size policy.
fn page_pixel_size(page: &Page, zoom: f32, target: RenderTargetSize) -> (u32, u32) {
    let (media_w, media_h) = page_media_size(page);
    let dpi = effective_dpi(zoom, target) as f64;
    let w = ((media_w / 72.0) * dpi).round() as u32;
    let h = ((media_h / 72.0) * dpi).round() as u32;
    (w.max(1), h.max(1))
}

fn effective_dpi(zoom: f32, target: RenderTargetSize) -> f32 {
    match target {
        RenderTargetSize::FixedDpi(dpi) => dpi * zoom,
        RenderTargetSize::FitDpi(dpi) => dpi * zoom,
    }
}

fn page_media_size(page: &Page) -> (f64, f64) {
    use tpt_pdf_core::object::Rect;
    let Rect { x1, y1, x2, y2 } = page.media_box();
    ((x2 - x1).abs(), (y2 - y1).abs())
}

fn empty_bitmap() -> Bitmap {
    Bitmap {
        width: 0,
        height: 0,
        data: Vec::new(),
    }
}
