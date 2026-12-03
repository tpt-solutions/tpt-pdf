# tpt-pdf-core

The object model and file-format layer of the [tpt-pdf](https://github.com/TPT-Solutions/tpt-pdf)
stack. `tpt-pdf-core` loads, inspects, edits and saves PDF files. Every other
crate in the workspace builds on it.

## Overview

`PdfDocument` is the entry point. It parses a PDF from bytes or a file, gives
access to pages, resources and the document catalog, and writes the document
back out. The underlying [`lopdf`](https://crates.io/crates/lopdf) document is
kept alongside the parsed view, so objects you do not touch round-trip with
full fidelity.

The crate also contains the lower-level building blocks that the rest of the
stack uses directly: the cross-reference parser, the stream filters, the
Standard security handler, and operations on pages, metadata, optional content
(layers), redaction and file size.

Use `tpt-pdf-core` on its own when you only need to read or rewrite PDF
structure. For text extraction, rendering or creating new documents, use the
crates listed under [Related crates](#related-crates).

## Features

- **Load and save.** `PdfDocument::load`, `load_from_file` and `save`, with a
  preserved `lopdf` document for round-trips.
- **Page access.** Page count, `get_page` (1-based), media boxes, and page
  resources. Pages without `/Resources` load cleanly.
- **Page operations.** Delete, rotate, reorder, extract, insert blank pages and
  merge documents (`pages` module).
- **Cross-reference parsing.** Classic xref tables and trailers, including
  multi-section files produced by incremental updates (`xref` module).
- **Stream filters.** FlateDecode, LZW, ASCII85 and ASCIIHex, with decoders and
  encoders. `encode_stream_with_level` controls Flate compression.
- **Encryption.** The Standard security handler: RC4 (revisions 2 and 3) and
  AES-128 (revisions 4 and 5). `decrypt_document` opens protected files and
  `encrypt_document` writes them.
- **Metadata.** Read and write the `/Info` dictionary (`DocumentInfo`,
  `set_metadata`) and XMP packets (`XmpPacket`).
- **Optional content.** List layers (OCGs) and set their visibility
  (`extract_ocg`, `apply_ocg_state`).
- **Redaction primitives.** Coverage reports and commits for redaction
  rectangles (`redact` module). See [Limitations](#limitations).
- **Size optimization.** Recompress Flate streams and strip unreferenced
  objects, with a `SizeReport` of the result (`optimize` module).

## Installation

```sh
cargo add tpt-pdf-core
```

Or add it to `Cargo.toml` directly:

```toml
[dependencies]
tpt-pdf-core = "0.1"
```

## Quick start

```rust
use tpt_pdf_core::PdfDocument;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("input.pdf")?;
    let doc = PdfDocument::load(&bytes)?;
    println!("pages: {}", doc.page_count());

    let page = doc.get_page(1)?; // pages are 1-based here
    let _resources = page.get_resources();

    let mut out = Vec::new();
    doc.save(&mut out)?;
    Ok(())
}
```

`get_page` is 1-based, and `page_count` returns the number of pages.

## Modules

| Module | Purpose |
| --- | --- |
| `document` | `PdfDocument`, `Page`, `Catalog` and `ResourceDictionary`. |
| `object` | Object-model types: `Rect`, `Stream`, `Annotation`, `Color` and others. |
| `xref` | Cross-reference table and trailer parsing. |
| `compression` | Stream filters: `decode_stream`, `encode_stream`, `encode_stream_with_level`. |
| `encryption` | Standard security handler: `decrypt_document`, `encrypt_document`, key derivation and RC4/AES primitives. |
| `pages` | Delete, rotate, reorder, extract, insert and merge pages. |
| `metadata` | `/Info` and XMP metadata. |
| `ocg` | Optional content groups (layers). |
| `redact` | Redaction rectangles, coverage reports and commits. |
| `optimize` | Stream recompression, unused-object removal and `SizeReport`. |
| `error` | `PdfError` and the `PdfResult` alias. |

The crate re-exports `lopdf`, so callers can reach the underlying document
without adding a second dependency.

## Architecture

```
tpt-pdf-cli, tpt-pdf-viewer, tpt-pdf-wasm, tpt-pdf-capi
        |
tpt-pdf-render    tpt-pdf-generation
        |                  |
        +-- tpt-pdf-intelligence --+
                    |
            tpt-pdf-core  (this crate)
```

`tpt-pdf-core` depends on no other tpt-pdf crate.

## Limitations

- Pre-1.0. The API may change between minor versions.
- Redaction is a visual overlay plus a `/Redact` annotation until text removal
  under the rectangle is verified. The CLI's `redact --verify` reports any text
  that remains. See the [CLI notes](../tpt-pdf-cli/README.md#notes).
- JBIG2 and JPEG 2000 streams are reported as `Unsupported` by this crate.
  Decoding them is the job of `tpt-pdf-render`, behind its `phase6` feature.

## Related crates

| Crate | Role |
| --- | --- |
| [`tpt-pdf-intelligence`](../tpt-pdf-intelligence/README.md) | Text extraction, table detection and format conversion. |
| [`tpt-pdf-render`](../tpt-pdf-render/README.md) | Page rendering to bitmaps and PostScript. |
| [`tpt-pdf-generation`](../tpt-pdf-generation/README.md) | Creating PDFs, font embedding, signatures and compliance. |
| [`tpt-pdf-viewer`](../tpt-pdf-viewer/README.md) | Headless viewer engine and MCP server. |
| [`tpt-pdf-cli`](../tpt-pdf-cli/README.md) | The `tpt-pdf` command-line tool. |

## Documentation

- API reference: [docs.rs/tpt-pdf-core](https://docs.rs/tpt-pdf-core), or
  `cargo doc --open -p tpt-pdf-core`.
- Architecture overview: [`docs/lib.md`](docs/lib.md).
- Changes: [`CHANGELOG.md`](CHANGELOG.md).

## Minimum supported Rust version

Rust 1.92, as set by `rust-version` in the workspace manifest.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.

Contributions are welcome. See [CONTRIBUTING.md](../../CONTRIBUTING.md).
