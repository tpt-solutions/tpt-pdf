//! Phase 10.4 — Performance & rendering architecture for the viewer.
//!
//! Provides the building blocks used by `PdfViewer` to keep page rendering
//! off the UI thread, cache rasterised pages with bounded memory, prefetch
//! adjacent pages while the user is idle, and incrementally repaint a
//! high-zoom viewport via tiles.
//!
//! Public surface:
//! - [`RenderConfig`] — knobs (worker count, max cached bytes, DPI, tile size).
//! - [`RenderRequest`] / [`RenderedPage`] — what callers ask for and receive.
//! - [`Bitmap`] — RGBA8 image type the pipeline hands around. The viewer
//!   uploads these directly to wgpu; the render pool caches them in an LRU
//!   bounded by total bytes.
//! - [`RenderPool`] — owns the worker threads and a [`PageCache`]; submit
//!   requests, poll for completed work, cancel outstanding work on shutdown.
//! - [`PageCache`] — LRU cache of full-page bitmaps; usable on its own.
//! - [`Prefetcher`] — policy layer that turns "current page" into a set of
//!   background requests.
//! - [`TileGrid`] / [`render_tile`] — incremental high-zoom rendering.
//!
//! All public types are `Send + Sync` (or wrapped in `Arc`) so they can be
//! shared between a winit event-loop thread and worker threads.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use tpt_pdf_core::{Page, PdfDocument};
use tpt_pdf_render::page::PageRenderer;
use tpt_pdf_render::target::Bitmap;

/// How a worker should handle a job. Prefetched work uses lower priority so
/// user-driven requests jump the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobPriority {
    User,
    Prefetch,
}

/// What the caller wants rendered. `Dpi` and `Tile` are both optional — a
/// full-page render is requested by leaving `tile` as `None`.
#[derive(Debug, Clone)]
pub struct RenderRequest {
    pub page_number: usize,
    pub dpi: f64,
    pub tile: Option<TileSpec>,
    pub priority: JobPriority,
    /// Monotonic id so callers can correlate completions with submissions.
    pub request_id: u64,
}

/// One tile of a page, in pixel coordinates relative to the requested DPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileSpec {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Result delivered back to the UI. `bitmap` is always non-empty for
/// completed work; the page's MediaBox dimensions are echoed back so callers
/// can position the tile without re-querying the document.
pub struct RenderedPage {
    pub request: RenderRequest,
    pub bitmap: Bitmap,
    pub page_pixel_width: u32,
    pub page_pixel_height: u32,
}

/// Top-level configuration.
#[derive(Debug, Clone)]
pub struct RenderConfig {
    pub worker_count: usize,
    pub max_cache_bytes: usize,
    pub default_dpi: f64,
    pub tile_size: u32,
}

impl Default for RenderConfig {
    fn default() -> Self {
        RenderConfig {
            worker_count: 2,
            max_cache_bytes: 256 * 1024 * 1024,
            default_dpi: 96.0,
            tile_size: 512,
        }
    }
}

// -------------------------------------------------------------------- PageCache

/// LRU cache of full-page bitmaps keyed by `(page_number, dpi_rounded, tile)`.
/// Counts bytes (`width * height * 4`) toward `max_bytes` and evicts the
/// least-recently-used entry when over budget.
pub struct PageCache {
    inner: Mutex<PageCacheInner>,
    max_bytes: usize,
    current_bytes: AtomicU64,
    hits: AtomicU64,
    misses: AtomicU64,
    evictions: AtomicU64,
}

struct PageCacheInner {
    entries: HashMap<CacheKey, CacheEntry>,
    order: VecDeque<CacheKey>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CacheKey {
    page: usize,
    /// dpi as integer hundredths to bucket near-identical zoom levels together
    dpi_q: u32,
    tile: Option<TileKey>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TileKey {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

struct CacheEntry {
    bitmap: Bitmap,
    page_pixel_width: u32,
    page_pixel_height: u32,
    bytes: u64,
}

impl PageCache {
    pub fn new(max_bytes: usize) -> Self {
        PageCache {
            inner: Mutex::new(PageCacheInner {
                entries: HashMap::new(),
                order: VecDeque::new(),
            }),
            max_bytes,
            current_bytes: AtomicU64::new(0),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            evictions: AtomicU64::new(0),
        }
    }

    pub fn get(&self, key: CacheKey) -> Option<RenderedBitmap> {
        let mut guard = self.inner.lock().expect("PageCache mutex poisoned");
        let entry = match guard.entries.get(&key) {
            Some(e) => e,
            None => {
                self.misses.fetch_add(1, Ordering::Relaxed);
                return None;
            }
        };
        let bitmap = Bitmap {
            width: entry.bitmap.width,
            height: entry.bitmap.height,
            data: entry.bitmap.data.clone(),
        };
        let page_pixel_width = entry.page_pixel_width;
        let page_pixel_height = entry.page_pixel_height;
        guard.order.retain(|k| k != &key);
        guard.order.push_back(key);
        self.hits.fetch_add(1, Ordering::Relaxed);
        Some(RenderedBitmap {
            bitmap,
            page_pixel_width,
            page_pixel_height,
        })
    }

    pub fn insert(&self, key: CacheKey, bitmap: Bitmap, page_w: u32, page_h: u32) {
        let bytes = (bitmap.width as u64) * (bitmap.height as u64) * 4;
        let mut guard = self.inner.lock().expect("PageCache mutex poisoned");
        if let Some(prev) = guard.entries.remove(&key) {
            self.current_bytes.fetch_sub(prev.bytes, Ordering::Relaxed);
        }
        guard.order.retain(|k| k != &key);
        guard.order.push_back(key);
        guard.entries.insert(
            key,
            CacheEntry {
                bitmap,
                page_pixel_width: page_w,
                page_pixel_height: page_h,
                bytes,
            },
        );
        self.current_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.evict_until_under_locked(&mut guard);
    }

    pub fn invalidate_page(&self, page: usize) {
        let mut guard = self.inner.lock().expect("PageCache mutex poisoned");
        let to_remove: Vec<CacheKey> = guard
            .entries
            .keys()
            .filter(|k| k.page == page)
            .copied()
            .collect();
        for k in to_remove {
            if let Some(e) = guard.entries.remove(&k) {
                self.current_bytes.fetch_sub(e.bytes, Ordering::Relaxed);
            }
            guard.order.retain(|x| x != &k);
        }
    }

    pub fn clear(&self) {
        let mut guard = self.inner.lock().expect("PageCache mutex poisoned");
        guard.entries.clear();
        guard.order.clear();
        self.current_bytes.store(0, Ordering::Relaxed);
    }

    pub fn current_bytes(&self) -> u64 {
        self.current_bytes.load(Ordering::Relaxed)
    }

    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .expect("PageCache mutex poisoned")
            .entries
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            evictions: self.evictions.load(Ordering::Relaxed),
            bytes: self.current_bytes.load(Ordering::Relaxed),
            entries: self.len(),
        }
    }

    fn evict_until_under_locked(&self, guard: &mut PageCacheInner) {
        while self.current_bytes.load(Ordering::Relaxed) as usize > self.max_bytes
            && !guard.order.is_empty()
        {
            if let Some(victim) = guard.order.pop_front() {
                if let Some(entry) = guard.entries.remove(&victim) {
                    self.current_bytes.fetch_sub(entry.bytes, Ordering::Relaxed);
                    self.evictions.fetch_add(1, Ordering::Relaxed);
                }
            } else {
                break;
            }
        }
    }
}

/// Lightweight `(Bitmap, page_w, page_h)` triple returned by [`PageCache::get`].
pub struct RenderedBitmap {
    pub bitmap: Bitmap,
    pub page_pixel_width: u32,
    pub page_pixel_height: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub bytes: u64,
    pub entries: usize,
}

impl CacheKey {
    fn from_request(req: &RenderRequest) -> Self {
        CacheKey {
            page: req.page_number,
            dpi_q: (req.dpi * 100.0).round() as u32,
            tile: req.tile.map(|t| TileKey {
                x: t.x,
                y: t.y,
                width: t.width,
                height: t.height,
            }),
        }
    }
}

// ------------------------------------------------------------------- Prefetcher

/// Tracks "where the user is looking" and produces a stream of suggested
/// prefetch jobs ordered by likely relevance (next/prev pages first, then
/// one page further out, etc.).
#[derive(Debug, Default)]
pub struct Prefetcher {
    last_focus: Option<usize>,
}

impl Prefetcher {
    pub fn new() -> Self {
        Prefetcher { last_focus: None }
    }

    pub fn update_focus(&mut self, page: usize) {
        self.last_focus = Some(page);
    }

    /// Return the page numbers that should be prefetched around `focus`,
    /// ordered by priority. Stops at `budget`. Out-of-range pages are
    /// filtered out by the caller.
    pub fn suggested_pages(&self, focus: usize, total_pages: usize, budget: usize) -> Vec<usize> {
        let mut out = Vec::with_capacity(budget);
        if budget == 0 || total_pages == 0 {
            return out;
        }
        let mut offsets: Vec<i64> = Vec::with_capacity(budget + 1);
        offsets.push(0);
        for d in 1..=(total_pages as i64) {
            offsets.push(d);
            offsets.push(-d);
        }
        for off in offsets {
            if out.len() >= budget {
                break;
            }
            let candidate = focus as i64 + off;
            if candidate >= 1 && (candidate as usize) <= total_pages {
                out.push(candidate as usize);
            }
        }
        out.dedup();
        out
    }

    pub fn last_focus(&self) -> Option<usize> {
        self.last_focus
    }
}

// ----------------------------------------------------------------- TileGrid

/// Computes the tile layout for a page of `pixel_w x pixel_h` at the given
/// `tile_size`. The last column/row may be shorter to fit the page.
#[derive(Debug, Clone)]
pub struct TileGrid {
    pub page_width: u32,
    pub page_height: u32,
    pub tile_size: u32,
    pub columns: u32,
    pub rows: u32,
}

impl TileGrid {
    pub fn new(page_width: u32, page_height: u32, tile_size: u32) -> Self {
        let tile = tile_size.max(1);
        let columns = page_width.div_ceil(tile).max(1);
        let rows = page_height.div_ceil(tile).max(1);
        TileGrid {
            page_width,
            page_height,
            tile_size: tile,
            columns,
            rows,
        }
    }

    pub fn tiles(&self) -> impl Iterator<Item = TileSpec> + '_ {
        (0..self.rows).flat_map(move |row| {
            (0..self.columns).map(move |col| {
                let x = col * self.tile_size;
                let y = row * self.tile_size;
                let w = (x + self.tile_size).min(self.page_width) - x;
                let h = (y + self.tile_size).min(self.page_height) - y;
                TileSpec {
                    x,
                    y,
                    width: w,
                    height: h,
                }
            })
        })
    }

    /// Which tiles overlap a viewport rectangle, used to drive incremental
    /// repaints at high zoom.
    pub fn tiles_in(&self, viewport: (u32, u32, u32, u32)) -> Vec<TileSpec> {
        let (vx, vy, vw, vh) = viewport;
        let vx2 = vx.saturating_add(vw).min(self.page_width);
        let vy2 = vy.saturating_add(vh).min(self.page_height);
        if vx >= vx2 || vy >= vy2 {
            return Vec::new();
        }
        let col_start = vx / self.tile_size;
        let col_end = vx2.saturating_sub(1) / self.tile_size;
        let row_start = vy / self.tile_size;
        let row_end = vy2.saturating_sub(1) / self.tile_size;
        let mut out = Vec::new();
        for row in row_start..=row_end {
            for col in col_start..=col_end {
                let x = col * self.tile_size;
                let y = row * self.tile_size;
                let w = (x + self.tile_size).min(self.page_width) - x;
                let h = (y + self.tile_size).min(self.page_height) - y;
                out.push(TileSpec {
                    x,
                    y,
                    width: w,
                    height: h,
                });
            }
        }
        out
    }
}

/// Render a single tile by clipping a full-page render to `tile`.
pub fn render_tile(
    full: &Bitmap,
    page_pixel_width: u32,
    page_pixel_height: u32,
    tile: TileSpec,
) -> Bitmap {
    if tile.x == 0 && tile.y == 0 && tile.width == full.width && tile.height == full.height {
        return Bitmap {
            width: full.width,
            height: full.height,
            data: full.data.clone(),
        };
    }
    if full.width != page_pixel_width || full.height != page_pixel_height {
        return Bitmap {
            width: tile.width,
            height: tile.height,
            data: vec![0; (tile.width as usize) * (tile.height as usize) * 4],
        };
    }
    let x2 = (tile.x + tile.width).min(full.width);
    let y2 = (tile.y + tile.height).min(full.height);
    if tile.x >= full.width || tile.y >= full.height || x2 <= tile.x || y2 <= tile.y {
        return Bitmap {
            width: tile.width,
            height: tile.height,
            data: vec![0; (tile.width as usize) * (tile.height as usize) * 4],
        };
    }
    let w = x2 - tile.x;
    let h = y2 - tile.y;
    let stride = full.width as usize * 4;
    let row_bytes = w as usize * 4;
    let mut data = vec![0u8; row_bytes * h as usize];
    for row in tile.y..y2 {
        let start = row as usize * stride + tile.x as usize * 4;
        let out_row_start = (row - tile.y) as usize * row_bytes;
        data[out_row_start..out_row_start + row_bytes]
            .copy_from_slice(&full.data[start..start + row_bytes]);
    }
    Bitmap {
        width: w,
        height: h,
        data,
    }
}

// ---------------------------------------------------------------------- RenderPool

struct JobEnvelope {
    request: RenderRequest,
}

struct CompletedJob {
    request: RenderRequest,
    result: tpt_pdf_core::PdfResult<RenderedPage>,
}

struct PoolInner {
    queue_user: VecDeque<JobEnvelope>,
    queue_prefetch: VecDeque<JobEnvelope>,
    in_flight: HashMap<u64, JobEnvelope>,
    completed: VecDeque<CompletedJob>,
    next_request_id: u64,
    cancel: bool,
}

/// Background render pool. Submit requests, drain completions, tear down on
/// drop. Thread-safe.
pub struct RenderPool {
    doc: Arc<PdfDocument>,
    cache: Arc<PageCache>,
    inner: Arc<Mutex<PoolInner>>,
    cv: Arc<Condvar>,
    workers: Vec<thread::JoinHandle<()>>,
    worker_count: usize,
    max_jobs_in_flight: usize,
    shutdown: Arc<AtomicBool>,
}

impl RenderPool {
    /// Build a pool around an already-parsed document. The pool borrows the
    /// document via `Arc` so the worker threads can outlive the caller's
    /// stack frame (e.g. inside an event loop).
    pub fn new(doc: Arc<PdfDocument>, config: &RenderConfig) -> Self {
        let cache = Arc::new(PageCache::new(config.max_cache_bytes));
        let inner = Arc::new(Mutex::new(PoolInner {
            queue_user: VecDeque::new(),
            queue_prefetch: VecDeque::new(),
            in_flight: HashMap::new(),
            completed: VecDeque::new(),
            next_request_id: 1,
            cancel: false,
        }));
        let cv = Arc::new(Condvar::new());
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker_count = config.worker_count.max(1);
        let mut workers = Vec::with_capacity(worker_count);
        for worker_idx in 0..worker_count {
            let doc = Arc::clone(&doc);
            let cache = Arc::clone(&cache);
            let inner = Arc::clone(&inner);
            let cv = Arc::clone(&cv);
            let shutdown = Arc::clone(&shutdown);
            let handle = thread::Builder::new()
                .name(format!("tpt-pdf-render-{worker_idx}"))
                .spawn(move || worker_loop(doc, cache, inner, cv, shutdown))
                .expect("failed to spawn render worker");
            workers.push(handle);
        }
        RenderPool {
            doc,
            cache,
            inner,
            cv,
            workers,
            worker_count,
            max_jobs_in_flight: worker_count * 2,
            shutdown,
        }
    }

    /// Submit a render request. Returns the assigned `request_id`. The
    /// request is queued for background execution; poll [`poll_completed`]
    /// for results.
    pub fn submit(&self, mut request: RenderRequest) -> u64 {
        let mut guard = self.inner.lock().expect("RenderPool mutex poisoned");
        let id = guard.next_request_id;
        guard.next_request_id += 1;
        request.request_id = id;
        let queue = match request.priority {
            JobPriority::User => &mut guard.queue_user,
            JobPriority::Prefetch => &mut guard.queue_prefetch,
        };
        queue.push_back(JobEnvelope {
            request: request.clone(),
        });
        self.cv.notify_one();
        id
    }

    /// Submit a full-page render at the default DPI.
    pub fn submit_page(&self, page_number: usize, dpi: f64, priority: JobPriority) -> u64 {
        self.submit(RenderRequest {
            page_number,
            dpi,
            tile: None,
            priority,
            request_id: 0,
        })
    }

    /// Submit a tile render.
    pub fn submit_tile(
        &self,
        page_number: usize,
        dpi: f64,
        tile: TileSpec,
        priority: JobPriority,
    ) -> u64 {
        self.submit(RenderRequest {
            page_number,
            dpi,
            tile: Some(tile),
            priority,
            request_id: 0,
        })
    }

    /// Drain all completed jobs, returning them in FIFO order. Non-blocking.
    pub fn poll_completed(&self) -> Vec<RenderedPage> {
        let mut out = Vec::new();
        let mut guard = self.inner.lock().expect("RenderPool mutex poisoned");
        while let Some(done) = guard.completed.pop_front() {
            guard.in_flight.remove(&done.request.request_id);
            match done.result {
                Ok(rendered) => out.push(rendered),
                Err(_err) => {
                    // Errors are dropped silently at the moment; a future phase
                    // can surface them via a dedicated error channel.
                }
            }
        }
        out
    }

    /// Block up to `timeout` for at least one completion. Returns whatever
    /// was ready when the wait ended.
    pub fn wait_for_completion(&self, timeout: Duration) -> Vec<RenderedPage> {
        let started = Instant::now();
        let inner_arc = Arc::clone(&self.inner);
        let cv = Arc::clone(&self.cv);
        let guard = inner_arc.lock().expect("RenderPool mutex poisoned");
        let _ = cv.wait_timeout_while(guard, timeout, |inner| {
            inner.completed.is_empty() && !inner.cancel && started.elapsed() < timeout
        });
        self.poll_completed()
    }

    /// Try to look up a fully-rendered page in the cache (no rendering work
    /// performed).
    pub fn cached_page(&self, page: usize, dpi: f64) -> Option<RenderedBitmap> {
        let key = CacheKey {
            page,
            dpi_q: (dpi * 100.0).round() as u32,
            tile: None,
        };
        self.cache.get(key)
    }

    pub fn cache_stats(&self) -> CacheStats {
        self.cache.stats()
    }

    pub fn cache(&self) -> Arc<PageCache> {
        Arc::clone(&self.cache)
    }

    pub fn page_count(&self) -> usize {
        self.doc.page_count()
    }

    /// Cancel any queued prefetch work. User-priority queued jobs are
    /// retained so an in-flight page change still completes.
    pub fn cancel_prefetch(&self) {
        let mut guard = self.inner.lock().expect("RenderPool mutex poisoned");
        guard.queue_prefetch.clear();
        let to_cancel: Vec<u64> = guard
            .in_flight
            .iter()
            .filter(|(_, env)| env.request.priority == JobPriority::Prefetch)
            .map(|(id, _)| *id)
            .collect();
        for id in to_cancel {
            guard.in_flight.remove(&id);
        }
    }

    /// Block until all in-flight jobs finish, then exit. Idempotent.
    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        {
            let mut guard = self.inner.lock().expect("RenderPool mutex poisoned");
            guard.cancel = true;
        }
        self.cv.notify_all();
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }

    pub fn worker_count(&self) -> usize {
        self.worker_count
    }

    pub fn max_jobs_in_flight(&self) -> usize {
        self.max_jobs_in_flight
    }
}

impl Drop for RenderPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn worker_loop(
    doc: Arc<PdfDocument>,
    cache: Arc<PageCache>,
    inner: Arc<Mutex<PoolInner>>,
    cv: Arc<Condvar>,
    shutdown: Arc<AtomicBool>,
) {
    loop {
        let job = {
            let mut guard = inner.lock().expect("RenderPool mutex poisoned");
            loop {
                if shutdown.load(Ordering::Acquire) && guard.queue_user.is_empty() {
                    return;
                }
                if !guard.queue_user.is_empty() {
                    break guard.queue_user.pop_front();
                }
                if !guard.queue_prefetch.is_empty() {
                    break guard.queue_prefetch.pop_front();
                }
                guard = cv.wait(guard).expect("RenderPool condvar poisoned");
            }
        };
        let Some(job) = job else { return };
        let request = job.request.clone();
        let request_id = request.request_id;
        {
            let mut guard = inner.lock().expect("RenderPool mutex poisoned");
            guard.in_flight.insert(request_id, job);
        }
        let result = run_job(&doc, &cache, &request);
        {
            let mut guard = inner.lock().expect("RenderPool mutex poisoned");
            guard.completed.push_back(CompletedJob { request, result });
        }
        // The same condvar wakes idle workers and threads waiting for results.
        // notify_one can wake an idle worker instead of the waiting caller,
        // which then sleeps until its timeout. Wake everyone.
        cv.notify_all();
    }
}

fn run_job(
    doc: &PdfDocument,
    cache: &PageCache,
    request: &RenderRequest,
) -> tpt_pdf_core::PdfResult<RenderedPage> {
    let key = CacheKey::from_request(request);
    if let Some(hit) = cache.get(key) {
        return Ok(RenderedPage {
            request: request.clone(),
            bitmap: hit.bitmap,
            page_pixel_width: hit.page_pixel_width,
            page_pixel_height: hit.page_pixel_height,
        });
    }
    let page = doc.get_page(request.page_number)?;
    let (bitmap, (page_pixel_width, page_pixel_height)) =
        render_page_or_tile(doc, &page, request.dpi, request.tile)?;
    let cached_bitmap = Bitmap {
        width: bitmap.width,
        height: bitmap.height,
        data: bitmap.data.clone(),
    };
    cache.insert(key, cached_bitmap, page_pixel_width, page_pixel_height);
    Ok(RenderedPage {
        request: request.clone(),
        bitmap,
        page_pixel_width,
        page_pixel_height,
    })
}

/// Render a full page, or only one tile of it. A tile is rendered directly
/// from its region, so the cost follows the tile size rather than the page.
/// Returns the bitmap and the full page size in device pixels at `dpi`.
fn render_page_or_tile(
    doc: &PdfDocument,
    page: &Page,
    dpi: f64,
    tile: Option<TileSpec>,
) -> tpt_pdf_core::PdfResult<(Bitmap, (u32, u32))> {
    let renderer = PageRenderer::new();
    match tile {
        None => {
            let full = renderer.render_to_bitmap(doc, page, dpi)?;
            let size = (full.width, full.height);
            Ok((full, size))
        }
        Some(t) => {
            let size = tpt_pdf_render::page::page_pixel_size(page, dpi);
            let region = renderer.render_region(doc, page, dpi, (t.x, t.y, t.width, t.height))?;
            Ok((region, size))
        }
    }
}
