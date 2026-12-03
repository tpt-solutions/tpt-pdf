# Changelog

All notable changes to `tpt-pdf-viewer` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this crate adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `tpt-pdf-viewer` binary: a headless command-line entry point that renders
  page 1 of a PDF to PNG. It opens no window.
- `tpt-pdf-mcp` binary: a Model Context Protocol server over stdio, exposing
  twelve `pdf_*` tools (open, close, list pages, extract text, render, search,
  tables, Markdown, compliance check, signature status, redact and OCR).
- `PdfViewer` controller for navigation, history, zoom, pan, dark mode and
  display modes, with `TabbedViewer` for multiple documents.
- `render_pipeline` module: `RenderPool`, `PageCache`, `Prefetcher`, and
  `TileGrid` for background rendering, bounded caching, prefetch, and high-zoom
  tiling.
- Annotations, measurement, eyedropper, editing, password, persistence, search,
  navigation, outlines, and compliance-report modules.
- `ocr-tesseract` feature gate for Tesseract-backed OCR.
