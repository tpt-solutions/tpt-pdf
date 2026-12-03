# tpt-pdf-viewer

The headless engine behind a PDF viewer, plus an MCP server that lets AI
assistants open, read, search, render and check PDFs.

`tpt-pdf-viewer` has no window, no GPU surface and no event loop. It is a set of
framework-agnostic controllers that an application drives: page navigation,
zoom and pan, tabs, search, annotations, editing overlays, measurement,
eyedropper sampling, outlines, OCR hooks and a compliance report. An embedder
owns the window and calls into these controllers.

## Overview

The entry point is `PdfViewer`, which wraps a `tpt_pdf_core::PdfDocument` and
renders pages on demand. The renderer is `tpt-pdf-render`, text comes from
`tpt-pdf-intelligence`, and compliance comes from `tpt-pdf-generation`.

The crate ships two binaries:

- **`tpt-pdf-viewer`** is a minimal command-line entry point. It renders page 1
  of a PDF to a PNG file.
- **`tpt-pdf-mcp`** is a Model Context Protocol server over stdio. It exposes
  PDF operations to MCP-aware clients such as Claude Desktop and IDE plugins.

## Features

### Viewing

- **Pages and navigation.** `goto_page` (0-based), `next_page`,
  `previous_page`, and back and forward history through `history_back` and
  `history_forward`.
- **Zoom, pan and display.** `set_zoom`, `zoom_by`, `pan_by`, `DisplayMode` and
  `Viewport`. `resize` updates the target size.
- **Dark mode.** Colour inversion for on-screen reading, with `toggle_dark_mode`.
- **Tabs and shortcuts.** `TabbedViewer` and `TabManager` for multiple open
  documents, with keyboard shortcuts and a recent-files list in `shell`.
- **Background rendering.** `render_pipeline` provides `RenderPool` (worker
  threads and a priority queue), `PageCache` (bounded LRU), `Prefetcher` (pages
  near the current one) and `TileGrid` (tiles for high-zoom rendering).

### Reading content

- **Search.** `search` and `SearchController` find text across pages. Each
  `SearchHit` gives the page, character offset, match length and surrounding
  context.
- **Outlines and links.** `outlines` reads the bookmark tree. `navigation`
  handles clickable links.
- **Tables.** `table_overlay` draws detected table cells over a rendered page.

### Annotating and editing

- **Annotations.** `annotations` reads existing `/Annot` entries.
- **Editing overlay.** `editing` keeps edits in memory. `persist` writes them
  into the document so they survive a save and reload.
- **Measurement.** `measurement` provides click-to-measure building blocks.
- **Eyedropper.** `eyedropper` samples the colour at a point in a rendered page.

### Checking and securing

- **Compliance report.** `run_compliance_report` runs PDF/A and PDF/UA checks
  for display.
- **Open passwords.** `set_open_password` and `remove_open_password` change the
  password needed to open a file.
- **OCR hook.** `set_ocr_engine` accepts any `OcrEngine`. `ocr-tesseract` adds
  `TesseractOcrEngine`, which runs the `tesseract` command.

## Quick start

```rust
use std::path::Path;
use tpt_pdf_core::PdfDocument;
use tpt_pdf_viewer::{search, PdfViewer};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let doc = PdfDocument::load(&std::fs::read("report.pdf")?)?;
    let hits = search(&doc, "invoice");
    println!("{} hits", hits.len());

    let mut viewer = PdfViewer::new(doc)?;
    viewer.goto_page(1)?; // 0-based: the second page
    let bitmap = viewer.render_current_sync()?;
    bitmap.save_as_png(Path::new("viewer.png"))?;
    Ok(())
}
```

## Command-line usage

```sh
cargo install tpt-pdf-viewer

tpt-pdf-viewer report.pdf                # render page 1, report its size only
tpt-pdf-viewer report.pdf page-1.png     # render page 1 to a PNG
```

The first argument is the input PDF. The optional second argument is the PNG to
write. For rendering other pages or a larger image, use
[`tpt-pdf-cli render`](../tpt-pdf-cli/README.md) or the library API.

## MCP server

`tpt-pdf-mcp` speaks newline-delimited JSON-RPC on stdin and stdout. Register
it in an MCP client's configuration, for example:

```json
{
  "mcpServers": {
    "tpt-pdf": {
      "command": "tpt-pdf-mcp"
    }
  }
}
```

The `tpt-pdf` command-line tool also starts the same server with
`tpt-pdf mcp`.

The server exposes these tools:

| Tool | Purpose |
| --- | --- |
| `pdf_open` | Open a PDF by path and return a `doc_id`. |
| `pdf_close` | Release an open document. |
| `pdf_list_pages` | Page count and per-page MediaBox. |
| `pdf_extract_text` | Embedded text of one page, or of the whole document. |
| `pdf_render_page` | Render a page to an image. |
| `pdf_search` | Search for text across the document. |
| `pdf_tables` | Detect tables on a page. |
| `pdf_to_markdown` | Convert the document to Markdown. |
| `pdf_compliance_check` | PDF/A and PDF/UA conformance report. |
| `pdf_sign_status` | Digital signature status. |
| `pdf_redact` | Redact rectangles. |
| `pdf_ocr` | OCR a page that has no text layer. |

Most tools take a `doc_id` from `pdf_open`. Page numbers in tool arguments are
1-based (`page_1_indexed`).

## Feature flags

| Feature | Default | Enables |
| --- | --- | --- |
| `ocr-tesseract` | no | `TesseractOcrEngine`, which shells out to the `tesseract` command. Tesseract must be installed separately and on `PATH`. |

## Limitations

- **Not a windowed application.** The crate does not draw to a screen. An
  embedder that needs a window must supply one and call the controllers.
  [`docs/USER_GUIDE.md`](docs/USER_GUIDE.md) describes how an embedder drives
  them.
- **Editing is an overlay until persisted.** Changes are held in memory until
  `persist_overlay` or `persist_overlay_to_bytes` writes them.
- **OCR needs an engine.** Without `ocr-tesseract` or a custom `OcrEngine`,
  pages with no text layer return no text.
- Pre-1.0. The API may change between minor versions.

## Related crates

- [`tpt-pdf-core`](../tpt-pdf-core/README.md), the document model.
- [`tpt-pdf-render`](../tpt-pdf-render/README.md), page rendering.
- [`tpt-pdf-intelligence`](../tpt-pdf-intelligence/README.md), text and tables.
- [`tpt-pdf-generation`](../tpt-pdf-generation/README.md), signatures and
  compliance.
- [`tpt-pdf-cli`](../tpt-pdf-cli/README.md), the `tpt-pdf` command-line tool.

## Documentation

- API reference: [docs.rs/tpt-pdf-viewer](https://docs.rs/tpt-pdf-viewer), or
  `cargo doc --open -p tpt-pdf-viewer`.
- Embedder overview and design: [`docs/lib.md`](docs/lib.md).
- User guide for embedders: [`docs/USER_GUIDE.md`](docs/USER_GUIDE.md).
- Changes: [`CHANGELOG.md`](CHANGELOG.md).

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
