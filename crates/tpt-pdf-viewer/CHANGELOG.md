# Changelog

All notable changes to `tpt-pdf-viewer` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this crate adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `tpt-pdf-viewer` desktop binary with a `winit` event loop and `wgpu` renderer.
- `tpt-pdf-mcp` MCP server binary.
- `render_pipeline` module: `RenderPool`, `PageCache`, `Prefetcher`, and
  `TileGrid` for background rendering, bounded caching, prefetch, and high-zoom
  tiling.
- Annotations, measurement, eyedropper, editing, password, persistence, search,
  navigation, outlines, and compliance-report modules.
- `ocr-tesseract` feature gate for Tesseract-backed OCR.
