# Changelog

All notable changes to `tpt-pdf-render` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this crate adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- PDF operator execution engine with graphics-state tracking.
- Font rendering pipeline using `ttf-parser`.
- Path tessellation via `lyon` and rasterisation via `tiny-skia`.
- JPEG and PNG image decoding.
- `phase6` feature gate for JBIG2, JPEG 2000, and CCITT decoders.
