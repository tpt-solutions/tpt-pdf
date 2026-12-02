# tpt-pdf-render

PDF rasteriser. Converts a PDF document page into a bitmap (RGBA8) by walking
the page's content stream, executing its operators against a graphics state,
and painting onto a `tiny-skia` pixel buffer.

## Rendering pipeline

```
                  ┌─────────────────┐
                  │ tpt-pdf-core    │
                  │   PdfDocument +  │
                  │   Page          │
                  └────────┬────────┘
                           │ page.media_box(), extract_content_streams
                           ▼
┌──────────────────────────────────────────────────────────┐
│ content_stream.rs (tpt-pdf-intelligence)                │
│   raw bytes → Vec<PdfOperator>                           │
└────────┬─────────────────────────────────────────────────┘
         │ operators
         ▼
┌──────────────────────────────────────────────────────────┐
│ OperatorExecutor                                         │
│  • maintains GraphicsState (CTM, colours, line style,    │
│    text state, rendering mode, blend mode, alpha)         │
│  • maintains RenderingContext (path under construction,  │
│    text matrices, pending clip rule)                     │
│  • resolves fonts / images / shadings from RenderResources│
│  • emits draw calls onto a RenderTarget                  │
└────────┬─────────────────────────────────────────────────┘
         │ fill_path / stroke_path / draw_image /
         │ draw_glyph_bitmap / push_clip / pop_clip
         ▼
┌──────────────────────────────────────────────────────────┐
│ BitmapRenderTarget                                       │
│  • per-pixel clip stack (intersected with the path on    │
│    each `push_clip`, used as a coverage mask on paint)   │
│  • anti-aliased path fill & stroke via tiny-skia         │
│  • image compositing via tiny-skia Pixmap + Mask         │
│  • glyph bitmap → manual premultiplied-alpha blend      │
│  • phase-4 blend modes (Normal/Multiply/Screen/         │
│    Overlay/Darken/Lighten) applied at composite time     │
│  • converts into a `Bitmap` (RGBA8 Vec<u8>) on finish   │
└────────┬─────────────────────────────────────────────────┘
         │ Bitmap
         ▼
   save_as_png / save_as_jpeg / render_to_image
```

## Module layout

| Module      | Purpose                                                                  |
| ----------- | ------------------------------------------------------------------------ |
| `color`     | `Color` (RGBA), `ColorSpace`, simple CMYK→RGB conversion, ICC stubs     |
| `executor`  | `OperatorExecutor`, `GraphicsState`, `RenderingContext`, `RenderResources`, `Matrix`, `Path` |
| `font`      | TrueType / OpenType via `ttf-parser`, glyph rasteriser, hinting + subpixel modes |
| `image`     | JPEG, raw 1/2/4/8/16-bit samples, JPX/JBIG2/CCITT (on by default via `phase6`) |
| `inline_image` | Inline image (`BI`/`ID`/`EI`) splitting and stream filter decoding (ASCIIHex, ASCII85, RunLength, Flate, LZW) |
| `page`      | `PageRenderer` — the entry point most callers want                       |
| `pipeline`  | `PathTessellator` (lyon) + `Rasterizer` + `Blender` for triangle-level access |
| `shading`   | Linear (Type 2) / radial (Type 3) / function (Type 1) shadings; tiling patterns |
| `target`    | `RenderTarget` trait, `BitmapRenderTarget`, `HighDpiRenderTarget` (72/150/300/600 dpi presets), `Bitmap`, `PaintOptions` |
| `postscript` | `PostScriptWriter`: PostScript Level 2 output (DSC header, paths, clips, images, glyph stencils) |
| `print`     | `PrintMarks` (crop/bleed/registration), bleed sizing, `rgb_to_cmyk`, `separate_cmyk` |

## Quick start

```rust
use tpt_pdf_core::PdfDocument;
use tpt_pdf_render::PageRenderer;

fn main() -> tpt_pdf_render::PdfResult<()> {
    let bytes = std::fs::read("sample.pdf")?;
    let doc = PdfDocument::load(&bytes)?;
    let page = doc.get_page(1)?;

    let bitmap = PageRenderer::new().render_to_bitmap(&doc, &page, 144.0)?;
    bitmap.save_as_png(std::path::Path::new("page-1.png"))?;
    Ok(())
}
```

## Coordinate spaces

PDF user space has its origin at the lower-left corner of the page's
`MediaBox`, y-up. Device space (the bitmap) has origin top-left, y-down. The
executor builds paths and image placements in user space; the page renderer
constructs an initial CTM (a uniform `dpi/72` scale with a y-flip anchored to
the MediaBox's top-left) before running the content stream, so every operator
sees coordinates it can compose with the page's own CTM operators and still
land in device space by the time they reach `RenderTarget`.

## Colour

`DeviceGray`, `DeviceRGB`, `DeviceCMYK`, `CalGray`, `CalRGB`, `Lab`,
`ICCBased`, `Separation`, `DeviceN` are all reachable. ICC profile parsing
treats the header and `rXYZ`/`gXYZ`/`bXYZ`/`wtpt` tags; CMYK falls back to the
naïve `(1-c)(1-k)` formula (adequate for on-screen rendering, not print).
Spot-colour tint transforms honour Type 0 / 2 / constant functions.

## Fonts

`Font::from_bytes` accepts TrueType / OpenType (`sfnt`-prefixed) bytes parsed
through `ttf-parser`. Type 1 / CFF / CIDFont programs are recognised by their
file format (so the embedded-font resolver can pick the right `FontKind`) but
only TrueType outlines are rasterised today; CFF / Type 1 fall back to a
system sans-serif so text is not dropped.

`FontRenderer` honours the Phase 5 hinting modes (`Slight` / `Medium` / `Full`
emulated via a pixel-grid snap on the glyph's stem position) and the subpixel
modes (`Rgb` / `Bgr` / `Vrgb` / `Vbgr`) by sampling the glyph outline at
±1/3-pixel offsets and packing the per-channel coverage into a 3- or 4-byte
glyph bitmap. The composite path (`BitmapRenderTarget::draw_glyph_bitmap`)
applies the same coverage-aware blend.

## Clipping, transparency, gradients, patterns

`BitmapRenderTarget` keeps a per-pixel 8-bit coverage stack. `W` / `W*` /
`EvenOddClip` / `n` install the current path; subsequent paints are masked to
the intersection of all active clips. Blend modes and per-fill / per-stroke
alpha ride on `PaintOptions`; the underlying modes cover the PDF functional
subset (`Normal`, `Multiply`, `Screen`, `Overlay`, `Darken`, `Lighten`).
Shadings (linear, radial, function) and tiling patterns are sampled into an
`Image` and drawn through the executor's CTM, so they honour both the active
clip and the active blend mode.

## Phase 4 + 5 status

Implemented (Phases 4 and 5):
- Clipping via the `W` / `W*` / `n` operator trio, with a per-pixel coverage
  stack and `q` / `Q` depth tracking.
- Blend modes (the PDF functional subset) and fill / stroke alpha.
- Linear (Type 2), radial (Type 3) and function (Type 1) shadings, with
  fallback for unsupported function shapes.
- Tiling patterns (`PatternType 1`) including `XStep` / `YStep`.
- Hinting emulation (Slight / Medium / Full) and ClearType-style subpixel
  rendering (Rgb / Bgr / Vrgb / Vbgr).
- Triangle-level pipeline (`PathTessellator` + `Rasterizer` + `Blender`) for
  callers that want geometry rather than a bitmap.
- `RenderTarget` trait is the integration point: `BitmapRenderTarget` is the
  production implementation. `PostScriptWriter` and `HighDpiRenderTarget` are
  implemented in Phase 9 (see the `postscript` and `print` modules for limits).

Not in this phase:
- Soft masks and transparency groups (deferred to a future phase; the
  compositing helpers in `target.rs` are structured to make adding them
  straightforward).
- Type 1 / CFF / CIDFont glyph extraction (programs are recognised but the
  outline interpreter is not in place; text falls back to the system font).
