# tpt-pdf-render

Basic PDF rasteriser. Converts a PDF document page into a bitmap (RGBA8) by
walking the page's content stream, executing its operators against a graphics
state, and painting onto a `tiny-skia` pixel buffer.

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
│    text state, rendering mode)                           │
│  • maintains RenderingContext (path under construction,  │
│    text matrices)                                        │
│  • resolves fonts and images from RenderResources          │
│    (raw lopdf::Document + Resources dictionary)          │
│  • emits draw calls onto a RenderTarget                  │
└────────┬─────────────────────────────────────────────────┘
         │ fill_path / stroke_path / draw_image /
         │ draw_glyph_bitmap
         ▼
┌──────────────────────────────────────────────────────────┐
│ BitmapRenderTarget                                       │
│   • anti-aliased path fill & stroke via tiny-skia        │
│   • image compositing via tiny-skia Pixmap               │
│   • glyph bitmap → manual premultiplied-alpha blend     │
│   • converts into a `Bitmap` (RGBA8 Vec<u8>) on finish  │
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
| `font`      | TrueType font loading via `ttf-parser`, glyph rasteriser, FontKind tags  |
| `image`     | JPEG + raw sample decoding; JPX/JBIG2/CCITT are gated behind `phase6`   |
| `page`      | `PageRenderer` — the entry point most callers want                       |
| `pipeline`  | Experimental tessellate / rasterize / blend API (Phase 4 work)           |
| `target`    | `RenderTarget` trait, `BitmapRenderTarget`, `Bitmap`, high-DPI / PS stubs |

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

Only `DeviceGray`, `DeviceRGB`, `DeviceCMYK`, `CalGray`, `CalRGB`, `Lab`, and
`ICCBased` are reachable. ICC profile parsing is a `phase6` feature; CMYK
falls back to the naïve `(1-c)(1-k)` formula, which is acceptable for
on-screen rendering but not print.

## Fonts

`Font::from_bytes` accepts TrueType / OpenType (`sfnt`-prefixed) bytes parsed
through `ttf-parser`. Type1 / CFF / CIDFont programs are recognised by their
file format (so the embedded-font resolver can pick the right `FontKind`) but
only TrueType outlines are rasterised today; CFF/Type1 fall back to a system
sans-serif so text is not dropped. Hinting and subpixel rendering are wired up
but default to off (Phase 3 contract).

## Phase 3 status

Implemented:
- `PageRenderer::render_to_bitmap` for any page that uses RGB/CMYK fills,
  strokes, rectangles, lines, true-text rendering with embedded TrueType, and
  DCTDecode image XObjects.
- Operator execution for the common path-construction + paint operators,
  save/restore state, text-object begin/end, font selection, and nested Form
  XObjects.
- Save-as-PNG and save-as-JPEG output.

Not in this phase:
- Clip enforcement (operators are accepted and the flag cleared, but the clip
  itself isn't applied — Phase 4).
- Gradient/pattern fills, transparency groups, blend modes — Phase 4.
- Hinted text, subpixel rendering, Type 1 / CFF / CIDFont — Phase 5.
- ICC profile-driven colour, JPEG2000 / JBIG2 / CCITT — Phase 6.

## License

Dual-licensed under MIT OR Apache-2.0.