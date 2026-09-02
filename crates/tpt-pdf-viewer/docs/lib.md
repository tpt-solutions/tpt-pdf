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
