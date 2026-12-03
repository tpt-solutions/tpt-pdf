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
- TrueType, OpenType, Type 1, CFF, and CID font rendering, with CMap support
  (including `Identity-H`/`Identity-V`) and `/CIDToGIDMap`.
- Hinting emulation (`HintingMode`) and subpixel modes (`SubpixelMode`).
- Colour spaces: DeviceGray, DeviceRGB, DeviceCMYK, CalGray, CalRGB, Lab,
  ICCBased, Separation, and DeviceN, with tint transforms and D50/D65
  adaptation.
- Axial, radial, and function-based shadings, and tiling patterns with a
  pattern cache.
- Clipping (non-zero and even-odd), and blend modes with fill and stroke alpha.
- `PageRenderer` with `render_to_bitmap`, `render_region` for partial rendering,
  and `render_to_postscript`.
- `BitmapRenderTarget` and `Bitmap` with PNG and JPEG export.
- `PostScriptWriter` for PostScript Level 2 output.
- `print` module: printer's marks, bleed geometry, and CMYK colour separation.
