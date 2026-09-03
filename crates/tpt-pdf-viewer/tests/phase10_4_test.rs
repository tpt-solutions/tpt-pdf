//! Phase 10.4 — Performance & rendering architecture integration tests.
//!
//! Covers the public `render_pipeline` surface that 10.1 / 10.2 / 10.3
//! build on top of: the LRU `PageCache`, the `Prefetcher` policy, the
//! `TileGrid` math, the `render_tile` cropping helper, and the `RenderPool`
//! end-to-end (background render, cache reuse, prefetch cancellation,
//! priority ordering).
//!
//! Anything that needs a winit/wgpu surface lives in the `app` module and
//! isn't exercised here.

use std::sync::Arc;
use std::time::Duration;

use tpt_pdf_core::PdfDocument;
use tpt_pdf_generation::{PageBuilder, PdfBuilder};
use tpt_pdf_render::target::Bitmap;
use tpt_pdf_viewer::{
    render_tile, CacheStats, JobPriority, PageCache, Prefetcher, RenderConfig, RenderPool,
    TileGrid, TileSpec,
};

fn make_doc(pages: usize) -> Arc<PdfDocument> {
    let mut b = PdfBuilder::new();
    for _ in 0..pages {
        b.add_page(PageBuilder::new());
    }
    Arc::new(b.build().expect("build pdf"))
}

// ---------------------------------------------------------------- TileGrid

#[test]
fn tile_grid_covers_page() {
    let g = TileGrid::new(1024, 768, 256);
    let tiles: Vec<_> = g.tiles().collect();
    assert_eq!(tiles.len(), 12);
    for t in &tiles {
        assert!(t.x + t.width <= 1024);
        assert!(t.y + t.height <= 768);
    }
    let mut sorted = tiles.clone();
    sorted.sort_by_key(|t| (t.y, t.x));
    sorted.dedup();
    assert_eq!(sorted.len(), tiles.len(), "no duplicate tiles");
}

#[test]
fn tile_grid_clips_last_column_and_row() {
    let g = TileGrid::new(1000, 800, 256);
    let tiles: Vec<_> = g.tiles().collect();
    for t in tiles.iter().filter(|t| t.x == 3 * 256) {
        assert_eq!(t.width, 1000 - 3 * 256);
    }
    for t in tiles.iter().filter(|t| t.y == 3 * 256) {
        assert_eq!(t.height, 800 - 3 * 256);
    }
}

#[test]
fn tile_grid_viewport_filters_correctly() {
    let g = TileGrid::new(1000, 800, 256);
    let visible = g.tiles_in((300, 200, 400, 300));
    assert!(!visible.is_empty());
    for t in &visible {
        let overlaps =
            t.x < 300 + 400 && t.x + t.width > 300 && t.y < 200 + 300 && t.y + t.height > 200;
        assert!(overlaps, "tile {t:?} does not overlap viewport");
    }
}

#[test]
fn tile_grid_viewport_outside_returns_empty() {
    let g = TileGrid::new(1000, 800, 256);
    let v = g.tiles_in((5000, 5000, 10, 10));
    assert!(v.is_empty());
}

// ---------------------------------------------------------------- render_tile

#[test]
fn render_tile_crops_correctly() {
    let mut full = Bitmap {
        width: 100,
        height: 100,
        data: vec![0u8; 100 * 100 * 4],
    };
    for (i, b) in full.data.iter_mut().enumerate() {
        *b = (i & 0xFF) as u8;
    }
    let tile = TileSpec {
        x: 10,
        y: 20,
        width: 30,
        height: 40,
    };
    let out = render_tile(&full, 100, 100, tile);
    assert_eq!(out.width, 30);
    assert_eq!(out.height, 40);
    let expected = full.data[20 * 100 * 4 + 10 * 4];
    assert_eq!(out.data[0], expected);
    // Last pixel of the first row lives at column offset (30-1) in the
    // cropped tile, byte index (30-1)*4 within the cropped tile data.
    let expected_last = full.data[20 * 100 * 4 + (10 + 30 - 1) * 4];
    assert_eq!(out.data[(30 - 1) * 4], expected_last);
}

#[test]
fn render_tile_passthrough_when_tile_is_full_page() {
    let full = Bitmap {
        width: 50,
        height: 50,
        data: vec![7u8; 50 * 50 * 4],
    };
    let tile = TileSpec {
        x: 0,
        y: 0,
        width: 50,
        height: 50,
    };
    let out = render_tile(&full, 50, 50, tile);
    assert_eq!(out.width, 50);
    assert_eq!(out.height, 50);
    assert_eq!(out.data, full.data);
}

#[test]
fn render_tile_out_of_bounds_returns_blank() {
    let full = Bitmap {
        width: 10,
        height: 10,
        data: vec![0u8; 10 * 10 * 4],
    };
    let tile = TileSpec {
        x: 100,
        y: 0,
        width: 20,
        height: 20,
    };
    let out = render_tile(&full, 10, 10, tile);
    assert_eq!(out.width, 20);
    assert_eq!(out.height, 20);
    assert!(out.data.iter().all(|b| *b == 0));
}

// ---------------------------------------------------------------- Prefetcher

#[test]
fn prefetcher_focuses_then_fans_out() {
    let p = Prefetcher::new();
    let plan = p.suggested_pages(5, 10, 4);
    assert_eq!(plan, vec![5, 6, 4, 7], "BFS outward from focus");
}

#[test]
fn prefetcher_clamps_to_total_pages() {
    let p = Prefetcher::new();
    let plan = p.suggested_pages(1, 5, 10);
    assert_eq!(plan, vec![1, 2, 3, 4, 5], "no out-of-range entries");
}

#[test]
fn prefetcher_update_focus() {
    let mut p = Prefetcher::new();
    p.update_focus(42);
    assert_eq!(p.last_focus(), Some(42));
}

// ---------------------------------------------------------------- PageCache
//
// Cache-key internals are private; we exercise the cache through
// `RenderPool::cached_page` and `cache_stats()` (which go through the
// same `PageCache` underneath).

fn make_solid_bitmap(w: u32, h: u32) -> Bitmap {
    Bitmap {
        width: w,
        height: h,
        data: vec![0u8; (w as usize) * (h as usize) * 4],
    }
}

#[test]
fn render_pool_caches_user_request() {
    let doc = make_doc(1);
    let pool = RenderPool::new(Arc::clone(&doc), &RenderConfig::default());
    pool.submit_page(1, 72.0, JobPriority::User);
    let _ = pool.wait_for_completion(Duration::from_secs(5));
    let cached = pool
        .cached_page(1, 72.0)
        .expect("page 1 should be cached after render");
    assert!(cached.bitmap.width > 0);
    assert!(cached.page_pixel_width > 0);
}

#[test]
fn render_pool_cache_hits_skip_rerender() {
    let doc = make_doc(1);
    let pool = RenderPool::new(Arc::clone(&doc), &RenderConfig::default());
    pool.submit_page(1, 72.0, JobPriority::User);
    let _ = pool.wait_for_completion(Duration::from_secs(5));
    let before: CacheStats = pool.cache_stats();
    pool.submit_page(1, 72.0, JobPriority::User);
    let _ = pool.wait_for_completion(Duration::from_secs(5));
    let after: CacheStats = pool.cache_stats();
    assert!(
        after.hits > before.hits,
        "expected cache hit: before={before:?} after={after:?}"
    );
}

#[test]
fn render_pool_invalidate_page_drops_cache_entries() {
    let doc = make_doc(2);
    let pool = RenderPool::new(Arc::clone(&doc), &RenderConfig::default());
    pool.submit_page(1, 72.0, JobPriority::User);
    pool.submit_page(2, 72.0, JobPriority::User);
    // `wait_for_completion` returns after the FIRST completion; loop
    // until both pages have settled into the cache so this isn't a race.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        let _ = pool.wait_for_completion(Duration::from_millis(200));
        if pool.cache().len() >= 2 {
            break;
        }
    }
    let cache: Arc<PageCache> = pool.cache();
    let pre: usize = cache.len();
    assert!(pre >= 2, "expected at least 2 cache entries, got {pre}");
    cache.invalidate_page(1);
    let post: usize = cache.len();
    assert!(post < pre, "invalidation should drop page 1 entries");
}

// ---------------------------------------------------------------- RenderPool

#[test]
fn render_pool_renders_user_request() {
    let doc = make_doc(1);
    let pool = RenderPool::new(
        Arc::clone(&doc),
        &RenderConfig {
            worker_count: 2,
            max_cache_bytes: 16 * 1024 * 1024,
            default_dpi: 72.0,
            tile_size: 128,
        },
    );
    assert_eq!(pool.page_count(), 1);
    let id = pool.submit_page(1, 72.0, JobPriority::User);
    assert!(id > 0);
    let done = pool.wait_for_completion(Duration::from_secs(5));
    assert_eq!(done.len(), 1);
    assert!(done[0].bitmap.width > 0);
    assert!(done[0].bitmap.height > 0);
    let stats = pool.cache_stats();
    assert!(stats.hits + stats.misses >= 1);
}

#[test]
fn render_pool_cancel_prefetch_drops_pending() {
    let doc = make_doc(6);
    let pool = RenderPool::new(
        Arc::clone(&doc),
        &RenderConfig {
            worker_count: 1,
            max_cache_bytes: 4 * 1024 * 1024,
            default_dpi: 72.0,
            tile_size: 128,
        },
    );
    for p in 1..=6 {
        pool.submit_page(p, 72.0, JobPriority::Prefetch);
    }
    pool.cancel_prefetch();
    let _ = pool.wait_for_completion(Duration::from_millis(200));
    // Subsequent user requests still work — no leaked state.
    pool.submit_page(1, 72.0, JobPriority::User);
    let done = pool.wait_for_completion(Duration::from_secs(5));
    assert_eq!(done.len(), 1);
}

#[test]
fn render_pool_user_request_jumps_prefetch_queue() {
    let doc = make_doc(2);
    let pool = RenderPool::new(
        Arc::clone(&doc),
        &RenderConfig {
            worker_count: 1,
            max_cache_bytes: 4 * 1024 * 1024,
            default_dpi: 72.0,
            tile_size: 128,
        },
    );
    for p in 1..=2 {
        pool.submit_page(p, 72.0, JobPriority::Prefetch);
    }
    let user_id = pool.submit_page(1, 72.0, JobPriority::User);
    let done = pool.wait_for_completion(Duration::from_secs(5));
    let first = done.first().expect("at least one completion");
    assert_eq!(
        first.request.request_id, user_id,
        "user request should complete first (priority)"
    );
    assert_eq!(first.request.priority, JobPriority::User);
}

#[test]
fn render_pool_lru_evicts_old_pages_under_pressure() {
    let doc = make_doc(8);
    let pool = RenderPool::new(
        Arc::clone(&doc),
        &RenderConfig {
            worker_count: 1,
            // Tiny budget: each 100x100 RGBA = 40000 bytes; budget covers ~10.
            // 1-page worth of headroom means at most 10 entries before eviction.
            max_cache_bytes: 40_000 * 6,
            default_dpi: 72.0,
            tile_size: 128,
        },
    );
    for p in 1..=8 {
        pool.submit_page(p, 100.0, JobPriority::User);
    }
    let _ = pool.wait_for_completion(Duration::from_secs(15));
    let s: CacheStats = pool.cache_stats();
    assert!(s.evictions >= 1, "expected LRU evictions: {s:?}");
    assert!(s.bytes <= 40_000 * 6 + 40_000);
}

// ---------------------------------------------------------------- render_tile edge cases
// (additional integration with actual rendered pages)

#[test]
fn render_pool_tile_submission_works() {
    let doc = make_doc(1);
    let pool = RenderPool::new(
        Arc::clone(&doc),
        &RenderConfig {
            worker_count: 1,
            max_cache_bytes: 16 * 1024 * 1024,
            default_dpi: 72.0,
            tile_size: 128,
        },
    );
    // Page 1 from a default PageBuilder is letter-ish; just submit a tile
    // covering the upper-left quadrant and verify the worker completes it.
    let id = pool.submit_tile(
        1,
        72.0,
        TileSpec {
            x: 0,
            y: 0,
            width: 64,
            height: 64,
        },
        JobPriority::User,
    );
    let done = pool.wait_for_completion(Duration::from_secs(5));
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].request.request_id, id);
    // The tile should be the requested size (assuming the page renders
    // large enough; otherwise the tile is clipped to the page bounds).
    assert!(done[0].bitmap.width <= 64);
    assert!(done[0].bitmap.height <= 64);
}

// ----------------------------------------------------------------- Bitmap helpers

#[test]
fn bitmap_round_trip_size() {
    // Tiny helper that ensures the public `Bitmap` type is what the
    // pipeline hands back; nothing fancy, just exercises the integration.
    let bm = make_solid_bitmap(8, 8);
    assert_eq!(bm.data.len(), 8 * 8 * 4);
}
