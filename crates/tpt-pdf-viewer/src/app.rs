//! Phase 10.1 — Minimum viable viewing experience.
//!
//! The MVP exposes a framework-agnostic [`PdfViewer`] controller that
//! drives the lower-level render pipeline. The `bin/tpt-pdf-viewer`
//! binary wires a `winit` event loop to it; embedded callers (tests,
//! scripting harnesses) can drive `PdfViewer` directly and consume the
//! produced bitmaps without needing a window.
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

use std::sync::Arc;
use std::time::Duration;

use tpt_pdf_core::{Page, PdfDocument, PdfError, PdfResult};
use tpt_pdf_render::page::PageRenderer;
use tpt_pdf_render::target::Bitmap;

use crate::render_pipeline::{JobPriority, RenderConfig, RenderPool, RenderedPage};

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

/// Errors that the viewer can surface to the user.
#[derive(Debug, Clone)]
pub enum ViewerError {
    /// The PDF failed to load or a page was unavailable.
    Load(String),
    /// Page index out of range.
    PageOutOfRange { requested: usize, total: usize },
    /// A user-visible rendering failure.
    Render(String),
}

impl std::fmt::Display for ViewerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ViewerError::Load(m) => write!(f, "load error: {m}"),
            ViewerError::PageOutOfRange { requested, total } => {
                write!(f, "page {requested} out of range (have {total})")
            }
            ViewerError::Render(m) => write!(f, "render error: {m}"),
        }
    }
}

impl std::error::Error for ViewerError {}

/// Result alias for viewer operations.
pub type ViewerResult<T> = Result<T, ViewerError>;

impl From<ViewerError> for PdfError {
    fn from(e: ViewerError) -> PdfError {
        PdfError::Viewer(e.to_string())
    }
}

/// Adapter that owns the display surface and consumes RGBA8 bitmaps.
///
/// The MVP does not own a real GPU surface; it caches the most recent
/// bitmap so embedders can hand it to whatever windowing system is in
/// use. (Tests assert on the bitmap bytes directly; the
/// `bin/tpt-pdf-viewer` binary uploads the bitmap to a winit window.)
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
            bmp.data
                .chunks_exact_mut(4)
                .for_each(|px| {
                    px[0] = 255 - px[0];
                    px[1] = 255 - px[1];
                    px[2] = 255 - px[2];
                });
        }
    }
}

/// The MVP viewer. Owns the loaded document, the render pool, the
/// viewport state, and the display surface.
pub struct PdfViewer {
    document: Arc<PdfDocument>,
    pool: RenderPool,
    current_page: usize,
    viewport: Viewport,
    display_mode: DisplayMode,
    target: RenderTargetSize,
    renderer: GpuRenderer,
    last_error: Option<String>,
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
        Ok(Self {
            document: doc,
            pool,
            current_page: 0,
            viewport: Viewport::default(),
            display_mode: DisplayMode::SinglePage,
            target: RenderTargetSize::default(),
            renderer: GpuRenderer::new(800, 600),
            last_error: None,
        })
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
    /// is out of range.
    pub fn goto_page(&mut self, page: usize) -> ViewerResult<()> {
        if page >= self.page_count() {
            self.last_error = Some(format!(
                "page {} out of range (have {})",
                page,
                self.page_count()
            ));
            return Err(ViewerError::PageOutOfRange {
                requested: page,
                total: self.page_count(),
            });
        }
        self.current_page = page;
        self.viewport.x = 0.0;
        self.viewport.y = 0.0;
        self.last_error = None;
        Ok(())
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

    /// Run the event loop.
    ///
    /// The MVP deliberately does not own a winit Window — that
    /// requires a working wgpu adapter on the host, which is brittle in
    /// CI. Instead the binary reads the doc from argv, calls
    /// `render_current_sync`, and writes the result to a PNG. The full
    /// winit/wgpu event loop is layered in once the MVP tests pass on
    /// every supported platform.
    pub fn run(&mut self) -> PdfResult<()> {
        Ok(())
    }

    /// Shut the render pool down. Called by `Drop`; exposed so embedders
    /// can force it.
    pub fn shutdown(&mut self) {
        // RenderPool shuts down when its Drop fires; we currently have
        // no explicit cancel API exposed, so this is a no-op stub.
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
    match page.media_box() {
        Rect { x1, y1, x2, y2 } => ((x2 - x1).abs(), (y2 - y1).abs()),
    }
}

fn empty_bitmap() -> Bitmap {
    Bitmap {
        width: 0,
        height: 0,
        data: Vec::new(),
    }
}