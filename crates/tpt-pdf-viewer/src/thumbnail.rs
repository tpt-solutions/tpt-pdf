//! Thumbnail sidebar — small per-page rasters cached for the side panel.
//!
//! `ThumbnailCache` lazily renders each requested page to a small
//! RGBA bitmap at a fixed `target_height`. LRU eviction keeps memory
//! bounded; the cache is per-instance so the UI can keep multiple
//! caches (e.g. one for the current document, one for a preview
//! window) without coordinating.
//!
//! Rendering reuses the existing `tpt_pdf_render::PageRenderer` so
//! the thumbnails benefit from the same content-stream and font
//! pipeline as the main viewport.

use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::page::PageRenderer;
use tpt_pdf_render::target::Bitmap;

/// One thumbnail, with the page number it came from and its rendered
/// size in pixels.
#[derive(Debug, Clone)]
pub struct Thumbnail {
    pub page: u32,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Thumbnail {
    /// Convert into the renderer's `Bitmap` (which is what the rest of
    /// the viewer pipeline expects for upload-to-GPU / PNG export).
    pub fn into_bitmap(self) -> Bitmap {
        Bitmap {
            width: self.width,
            height: self.height,
            data: self.data,
        }
    }

    pub fn as_bitmap(&self) -> Bitmap {
        Bitmap {
            width: self.width,
            height: self.height,
            data: self.data.clone(),
        }
    }
}

/// Configuration for the cache. Sensible defaults are provided via
/// [`ThumbnailCache::with_default_size`].
#[derive(Debug, Clone)]
pub struct ThumbnailConfig {
    /// Target page height in pixels. The page width is derived from
    /// the source page's aspect ratio.
    pub target_height: u32,
    /// Maximum cached byte count. `0` means "no limit" (use for tests).
    pub max_bytes: u64,
    /// DPI for the render. 36 DPI is plenty for a 144-px-tall thumb.
    pub dpi: f64,
}

impl Default for ThumbnailConfig {
    fn default() -> Self {
        ThumbnailConfig {
            target_height: 144,
            max_bytes: 32 * 1024 * 1024,
            dpi: 36.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    page: u32,
    height_q: u32,
}

struct Entry {
    thumbnail: Thumbnail,
    bytes: u64,
}

/// Bounded LRU cache of page thumbnails.
pub struct ThumbnailCache {
    config: ThumbnailConfig,
    entries: HashMap<Key, Entry>,
    order: VecDeque<Key>,
    current_bytes: u64,
    hits: AtomicU64,
    misses: AtomicU64,
    evictions: AtomicU64,
    failed: Vec<Key>,
}

impl ThumbnailCache {
    pub fn new(config: ThumbnailConfig) -> Self {
        ThumbnailCache {
            config,
            entries: HashMap::new(),
            order: VecDeque::new(),
            current_bytes: 0,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            evictions: AtomicU64::new(0),
            failed: Vec::new(),
        }
    }

    pub fn with_default_size() -> Self {
        Self::new(ThumbnailConfig::default())
    }

    pub fn config(&self) -> &ThumbnailConfig {
        &self.config
    }

    pub fn stats(&self) -> ThumbnailStats {
        ThumbnailStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            evictions: self.evictions.load(Ordering::Relaxed),
            bytes: self.current_bytes,
            entries: self.entries.len(),
        }
    }

    /// Get a previously-cached thumbnail without rendering anything.
    pub fn peek(&self, page: u32) -> Option<&Thumbnail> {
        let key = Key {
            page,
            height_q: self.config.target_height,
        };
        self.entries.get(&key).map(|e| &e.thumbnail)
    }

    /// Render the page (or fetch from the cache) and return the
    /// resulting bitmap. Failures are recorded so the UI can mark
    /// the page as unrenderable instead of trying again on every
    /// repaint.
    pub fn get(&mut self, doc: &PdfDocument, page: u32) -> Option<Thumbnail> {
        let key = Key {
            page,
            height_q: self.config.target_height,
        };
        if self.failed.contains(&key) {
            return None;
        }
        if let Some(entry) = self.entries.get(&key) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            self.order.retain(|k| k != &key);
            self.order.push_back(key);
            return Some(entry.thumbnail.clone());
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        match render_thumbnail(doc, page, self.config.dpi, self.config.target_height) {
            Some(thumb) => {
                self.insert(key, thumb);
                self.peek(page).cloned()
            }
            None => {
                self.failed.push(key);
                None
            }
        }
    }

    /// Render every page of the document and cache the results. The
    /// resulting `Vec` is in page order. Pages that fail to render
    /// appear as `None` so the UI can still draw a placeholder.
    pub fn render_all(&mut self, doc: &PdfDocument) -> Vec<Option<Thumbnail>> {
        (1..=doc.page_count() as u32)
            .map(|p| self.get(doc, p))
            .collect()
    }

    pub fn invalidate(&mut self, page: u32) {
        let key = Key {
            page,
            height_q: self.config.target_height,
        };
        if let Some(entry) = self.entries.remove(&key) {
            self.current_bytes = self.current_bytes.saturating_sub(entry.bytes);
        }
        self.order.retain(|k| k != &key);
        self.failed.retain(|k| k != &key);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.failed.clear();
        self.current_bytes = 0;
    }

    fn insert(&mut self, key: Key, thumb: Thumbnail) {
        let bytes = (thumb.width as u64) * (thumb.height as u64) * 4;
        if let Some(prev) = self.entries.remove(&key) {
            self.current_bytes = self.current_bytes.saturating_sub(prev.bytes);
        }
        self.order.retain(|k| k != &key);
        self.order.push_back(key);
        self.entries.insert(key, Entry { thumbnail: thumb, bytes });
        self.current_bytes += bytes;
        self.evict_until_under_budget();
    }

    fn evict_until_under_budget(&mut self) {
        if self.config.max_bytes == 0 {
            return;
        }
        while self.current_bytes > self.config.max_bytes {
            let victim = match self.order.pop_front() {
                Some(k) => k,
                None => break,
            };
            if let Some(entry) = self.entries.remove(&victim) {
                self.current_bytes = self.current_bytes.saturating_sub(entry.bytes);
                self.evictions.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThumbnailStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub bytes: u64,
    pub entries: usize,
}

fn render_thumbnail(doc: &PdfDocument, page: u32, dpi: f64, target_height: u32) -> Option<Thumbnail> {
    if target_height == 0 {
        return None;
    }
    let core_page = doc.get_page(page as usize).ok()?;
    let page_height_pts = (core_page.media_box.y2 - core_page.media_box.y1).abs();
    let page_width_pts = (core_page.media_box.x2 - core_page.media_box.x1).abs();
    if page_height_pts <= 0.0 || page_width_pts <= 0.0 {
        return None;
    }
    let target_height_f = target_height as f64;
    let scale = target_height_f / page_height_pts;
    let target_width = ((page_width_pts * scale).round() as u32).max(1);
    let target_h = (target_height_f.round() as u32).max(1);
    let renderer = PageRenderer::new();
    let bitmap = renderer
        .render_to_bitmap(doc, &core_page, dpi * scale)
        .ok()?;
    if bitmap.width == 0 || bitmap.height == 0 {
        return None;
    }
    // Resample to the target width while preserving aspect ratio.
    let sampled = resample_rgba(&bitmap.data, bitmap.width, bitmap.height, target_width, target_h);
    Some(Thumbnail {
        page,
        width: target_width,
        height: target_h,
        data: sampled,
    })
}

fn resample_rgba(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return out;
    }
    for y in 0..dst_h {
        let sy = ((y as u64 * src_h as u64) / dst_h as u64) as u32;
        for x in 0..dst_w {
            let sx = ((x as u64 * src_w as u64) / dst_w as u64) as u32;
            let si = ((sy * src_w + sx) as usize) * 4;
            let di = ((y * dst_w + x) as usize) * 4;
            out[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_renders_and_caches_thumbnail() {
        use tpt_pdf_generation::{PageBuilder, PdfBuilder};
        let mut builder = PdfBuilder::new();
        builder.add_page(PageBuilder::new());
        let doc = builder.build().expect("build");
        let mut cache = ThumbnailCache::with_default_size();
        let thumb = cache.get(&doc, 1).expect("thumbnail");
        assert!(thumb.width > 0);
        assert!(thumb.height > 0);
        // Second hit should be served from the cache.
        let stats_before = cache.stats();
        let _ = cache.get(&doc, 1).expect("second get");
        let stats_after = cache.stats();
        assert!(stats_after.hits > stats_before.hits);
    }

    #[test]
    fn cache_invalidates_per_page() {
        use tpt_pdf_generation::{PageBuilder, PdfBuilder};
        let mut builder = PdfBuilder::new();
        for _ in 0..3 {
            builder.add_page(PageBuilder::new());
        }
        let doc = builder.build().expect("build");
        let mut cache = ThumbnailCache::with_default_size();
        let _ = cache.get(&doc, 1);
        let _ = cache.get(&doc, 2);
        assert!(cache.peek(1).is_some());
        assert!(cache.peek(2).is_some());
        cache.invalidate(1);
        assert!(cache.peek(1).is_none());
        assert!(cache.peek(2).is_some());
    }

    #[test]
    fn render_all_returns_one_per_page() {
        use tpt_pdf_generation::{PageBuilder, PdfBuilder};
        let mut builder = PdfBuilder::new();
        for _ in 0..4 {
            builder.add_page(PageBuilder::new());
        }
        let doc = builder.build().expect("build");
        let mut cache = ThumbnailCache::new(ThumbnailConfig {
            target_height: 32,
            ..Default::default()
        });
        let all = cache.render_all(&doc);
        assert_eq!(all.len(), 4);
    }

    #[test]
    fn failed_pages_do_not_block_other_renders() {
        use tpt_pdf_generation::{PageBuilder, PdfBuilder};
        let mut builder = PdfBuilder::new();
        builder.add_page(PageBuilder::new());
        let doc = builder.build().expect("build");
        let mut cache = ThumbnailCache::new(ThumbnailConfig {
            target_height: 64,
            ..Default::default()
        });
        // Ask for a page that doesn't exist; the cache records the
        // failure so subsequent calls return None without re-trying.
        let bad = cache.get(&doc, 99);
        assert!(bad.is_none());
        let good = cache.get(&doc, 1);
        assert!(good.is_some());
    }
}
