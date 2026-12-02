# tpt-pdf-viewer

A GPU-accelerated PDF viewer built on the [tpt-pdf](../../README.md) stack.

`tpt-pdf-viewer` is the optional GUI layer. It ships a `tpt-pdf-viewer` binary
and a `tpt-pdf-mcp` MCP server binary. The crate also exposes
framework-agnostic building blocks for the viewer.

## Features

- Background page rendering with a priority job queue, bounded LRU page cache,
  and prefetching around the current page
- Building blocks for interactive features: annotations, measurement,
  eyedropper, editing, password handling, search, and a compliance report
- Optional OCR through the `ocr-tesseract` feature

## Running

The `tpt-pdf-viewer` binary currently renders page 1 of a PDF, optionally saving
it as a PNG:

```sh
cargo run -p tpt-pdf-viewer --release -- path/to/document.pdf out.png
```

The interactive window is still under development.

To enable Tesseract-backed OCR, build with `--features ocr-tesseract`. This
requires the `tesseract` CLI to be installed separately.

## Feature flags

| Feature         | Default | Enables                                              |
|-----------------|---------|------------------------------------------------------|
| `ocr-tesseract` | off     | OCR engine that shells out to the `tesseract` CLI    |

## Documentation

API documentation is built with `cargo doc --open -p tpt-pdf-viewer`. See
[`docs/USER_GUIDE.md`](docs/USER_GUIDE.md) for end-user instructions and
[`docs/lib.md`](docs/lib.md) for the internal architecture.

## Status

Pre-1.0. Some advanced controllers are still in progress.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
