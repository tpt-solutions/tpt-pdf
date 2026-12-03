# tpt-pdf-render

A pure-Rust PDF page renderer. `tpt-pdf-render` executes a page's content
stream and paints it into a bitmap, or writes it out as PostScript. It is built
on [`tiny-skia`](https://crates.io/crates/tiny-skia) for rasterization,
[`lyon`](https://crates.io/crates/lyon_tessellation) for path tessellation, and
[`ttf-parser`](https://crates.io/crates/ttf-parser) for font outlines.

## Overview

`PageRenderer` is the entry point. It takes a page from `tpt-pdf-core`, runs
the operators through an executor that tracks the graphics state, and paints
each operation into a render target. The default target is a bitmap. The same
operator stream can also drive the PostScript writer, which implements the same
render-target trait.

Rendering uses no native libraries. Optional decoders for JBIG2, JPEG 2000 and
CCITT fax are pure Rust too, and they sit behind the `phase6` feature.

## Features

- **Operator execution.** Graphics state, the `q`/`Q` stack, paths, clipping
  (non-zero and even-odd), and text state. Clip depth is restored correctly on
  `Q`.
- **Fonts.** TrueType, OpenType, Type 1, CFF and CID-keyed fonts. Type 0 fonts
  with CMaps (including `Identity-H`/`Identity-V`) and `/CIDToGIDMap` are
  supported. A system font is used when a program is not embedded.
- **Font rendering controls.** `HintingMode` (Slight, Medium, Full) snaps stems
  to the pixel grid. This is an emulation, not a bytecode interpreter.
  `SubpixelMode` offers RGB, BGR, vertical RGB and vertical BGR coverage.
- **Colour.** DeviceGray, DeviceRGB, DeviceCMYK, CalGray, CalRGB, Lab, ICCBased
  (with parsed RGB primaries), Separation and DeviceN. Tint transforms cover
  sampled, exponential and constant functions. Bradford adaptation between
  D50 and D65 is included.
- **Shadings and patterns.** Function-based, axial and radial shadings (types
  1 to 3), and tiling patterns with a pattern cache.
- **Blend modes and opacity.** Normal, Multiply, Screen, Overlay, Darken and
  Lighten, with fill and stroke alpha.
- **Images.** JPEG and PNG by default. With `phase6`, JPEG 2000, JBIG2 and CCITT
  G3/G4 decoding, including `/Decode [1 0]` inversion.
- **Output targets.** `BitmapRenderTarget` for raster output (PNG and JPEG
  export through `Bitmap`), and `PostScriptWriter` for PostScript Level 2.
- **Partial rendering.** `render_region` renders a rectangle of the page at a
  given DPI. Its cost scales with the region, not the whole page. The viewer's
  tiling is built on this.
- **Print support.** `print` provides printer's marks, bleed geometry and CMYK
  colour separation.

## Installation

```sh
cargo add tpt-pdf-render
```

## Quick start

```rust
use std::path::Path;
use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::PageRenderer;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let doc = PdfDocument::load(&std::fs::read("report.pdf")?)?;
    let page = doc.get_page(1)?; // pages are 1-based
    let bitmap = PageRenderer::new().render_to_bitmap(&doc, &page, 150.0)?;
    bitmap.save_as_png(Path::new("page-1.png"))?;
    Ok(())
}
```

`render_to_bitmap` takes the DPI as a float. A US Letter page at 150 DPI is
1275 by 1650 pixels.

## Feature flags

| Feature | Default | Enables |
| --- | --- | --- |
| `phase6` | yes | JPEG 2000 (`hayro-jpeg2000`), JBIG2 (`hayro-jbig2`) and CCITT (`hayro-ccitt`) decoders. |

To build without the extra decoders:

```sh
cargo add tpt-pdf-render --no-default-features
```

Images that use those codecs are not decoded in this build. Everything else
renders as normal.

## Modules

| Module | Purpose |
| --- | --- |
| `page` | `PageRenderer` and `RasterFormat`, the entry point. |
| `executor` | Operator execution and graphics state. |
| `target` | `RenderTarget` trait, `Bitmap` and `BitmapRenderTarget`. |
| `font` | Font loading, hinting and subpixel rendering. |
| `cff`, `cidfont` | CFF charstring interpreter; CMaps and CID fonts. |
| `color` | Colour spaces, ICC profiles, CMYK conversion. |
| `image` | Image decoding (`ImageDecoder`, `ImageFormat`). |
| `inline_image` | Inline images in content streams. |
| `shading` | Shadings and tiling patterns. |
| `pipeline` | Path tessellation, rasterization and `BlendMode`. |
| `postscript` | `PostScriptWriter`. |
| `print` | Printer's marks, bleed and colour separation. |
| `geometry` | Geometry helpers. |

## Limitations

- **Hinting is emulated.** The `ttf-parser` dependency has no bytecode
  interpreter, so TrueType hinting snaps stems to the grid rather than running
  font instructions.
- **Some transparency features are deferred.** Soft masks and transparency
  groups are not yet implemented. [`docs/lib.md`](docs/lib.md) lists the
  current deferred features.
- Pre-1.0. The API may change between minor versions.

## Related crates

- [`tpt-pdf-core`](../tpt-pdf-core/README.md) provides the document model.
- [`tpt-pdf-intelligence`](../tpt-pdf-intelligence/README.md) supplies the
  content-stream parser that the executor uses.
- [`tpt-pdf-viewer`](../tpt-pdf-viewer/README.md) builds on this crate for
  interactive viewing.

## Documentation

- API reference: [docs.rs/tpt-pdf-render](https://docs.rs/tpt-pdf-render), or
  `cargo doc --open -p tpt-pdf-render`.
- Pipeline overview, coordinate spaces and font rendering:
  [`docs/lib.md`](docs/lib.md).
- Changes: [`CHANGELOG.md`](CHANGELOG.md).

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
