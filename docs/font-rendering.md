# Font rendering pipeline

`tpt-pdf-render` rasterises embedded font programs in PDF content streams into
glyph bitmaps that the rest of the rendering pipeline composites onto the page
pixmap. Phase 5 added TrueType hinting, ClearType-style subpixel rendering,
Type 1 / CIDFont program dispatch, and a working TTF subsetter.

This document is the entry point for anyone changing the rasterizer or wiring
a new font format in.

## High-level flow

```
PDF content stream
    ↓ execute operators
OperatorExecutor.show_text
    ↓ font program lookup
resolve_font_program  →  (FontKind, Vec<u8>)
    ↓ construct Font
Font::from_kind
    ↓ codepoint → glyph id
Font::glyph_index
    ↓ outline → device pixels
FontRenderer::render_glyph  →  GlyphBitmap
    ↓ composite
RenderTarget::draw_glyph_bitmap
```

`OperatorExecutor` holds a font cache keyed by `/Resources/Font/<name>`. Each
entry is either an `Rc<Font>` parsed from the embedded program, or the system
fallback font when no program can be loaded. Subsetting happens upstream of
this path: `tpt_pdf_intelligence::FontSubsetter::subset_ttf` produces a new
TTF that contains only the glyphs we need, and the embedded font dictionary
in the generated PDF references that subset.

## Font kinds

`FontKind` (in `crates/tpt-pdf-render/src/font.rs`) tags every `Font` with the
on-disk program format:

| `FontKind`     | PDF key       | `/Subtype`             | Used by                                |
| -------------- | ------------- | ---------------------- | -------------------------------------- |
| `TrueType`     | `/FontFile2`  | `TrueType`, `OpenType` | Rendered natively via `ttf-parser`.    |
| `OpenType`     | `/FontFile2`  | `OpenType`             | Same path as TrueType.                 |
| `Type1`        | `/FontFile`   | `Type1`, `MMType1`     | Tagged for future interpreter; today falls back to system font. |
| `Cff`          | `/FontFile3`  | (Type 1 in CFF)        | Tagged; today falls back to system font. |
| `CidFont`      | `/FontFile3`  | `Type0` w/ CIDFont     | Tagged; today falls back to system font. |

The executor's `resolve_font_program` walks the font dictionary's `/Subtype`,
follows `/DescendantFonts` for Type 0 composites, picks the right `/FontFile{2,3}`
key, and returns the program bytes plus the `FontKind`. The kind lets us know
which interpreter owns each program; today only `TrueType` is rendered, but
the dispatch means a future CFF interpreter can slot in without changing the
executor.

## TrueType rendering: hinting

`ttf-parser` parses TTF tables but doesn't ship a bytecode interpreter, so
TrueType's hinting instructions are unavailable. We emulate the *visual*
outcome of hinting with a raster-side grid-fit pass that snaps stem positions
to the device-pixel grid before the outline is rasterised.

`HintingMode` (set via `FontRenderer::with_hinting(...)` or
`OperatorExecutor::with_text_rasterization(...)`):

| Mode     | Snap strength | Visible effect                                          |
| -------- | ------------- | ------------------------------------------------------- |
| `None`   | 0.0           | Pure outline AA. Stem positions fall wherever they do.  |
| `Slight` | 0.25          | Stem-only alignment; no horizontal scale change.        |
| `Medium` | 0.6           | Stem + x-height rounding at small PPEM.                 |
| `Full`   | 1.0           | All outline points snap to nearest device pixel.        |

For `Slight/Medium/Full` we apply `apply_grid_fit` to the glyph-to-device
matrix before outline extraction: the x-scale is interpolated toward the
integer-pixel-snapped value by `snap_strength`. The y-scale is left alone so
text height is preserved exactly. Strength scales with `snap_strength` rather
than `1.0` because full snap at, e.g., 11pt shifts sub-pixel anti-aliasing
inside the stem into pixel-aligned bands that look *worse* than a partial
snap; the empirical constants were chosen to match what most renderers ship.

## Subpixel rendering

`SubpixelMode` controls horizontal ClearType-style RGB/BGR sampling and the
optional vertical pass for Vrgb/Vbgr:

| Mode     | Channels | Pass                                    |
| -------- | -------- | --------------------------------------- |
| `None`   | 1        | Greyscale AA                            |
| `Rgb`    | 3        | Horizontal R/G/B triplet                |
| `Bgr`    | 3        | Horizontal, R/B swapped                 |
| `Vrgb`   | 4        | Horizontal + vertical R/G/B             |
| `Vbgr`   | 4        | Horizontal + vertical, R/B swapped      |

`rasterize_greyscale_with_offset` re-rasterises the same outline at fractional
pixel offsets (`-1/3, 0, +1/3` horizontal; `0, ±1/3` vertical for V modes),
then packs the coverages into per-pixel channels:

* For `Rgb`, the leftmost sample goes into R, the middle into G, the rightmost
  into B. The result is what LCD panels render: every pixel has its own
  red/green/blue coverage trio.
* For `Bgr`, the channels are reversed — same data, different order — which
  matches a subpanel mounted in the opposite orientation.
* For `Vrgb` / `Vbgr`, the vertical pass adds an independent sample pair into
  R/B and the middle sample into G, then takes `min(255, h + v)` per channel.

The compositor (`blend_over_rgb` in `target.rs`) blends each channel
independently: the destination's red channel is shifted by the source's red
coverage, green by green, blue by blue. This is the same ClearType
compositing model that Windows shipped for over a decade.

## Subsetting

`FontSubsetter::subset_ttf` (in `crates/tpt-pdf-intelligence/src/subsetter.rs`)
takes the source TTF bytes and a set of codepoints, and returns a new TTF
that contains only:

* `.notdef` (always preserved)
* One entry in the rewritten `cmap` per requested codepoint, mapped to a new
  sequential glyph ID
* One entry in the rewritten `glyf`, `loca`, and `hmtx` per kept glyph
* A new `maxp` reporting the reduced glyph count
* Verbatim copies of every other table (`head`, `hhea`, `post`, `name`,
  `OS/2`, …) with `head.indexToLocFormat` promoted to `Long` and
  `head.checksumAdjustment` recomputed at write time

The subsetter handles simple (non-composite) glyphs by copying their raw
records from the source `glyf` table. Composite glyphs that reference a
dropped component become `.notdef` (10 zero bytes). Layout tables (`GPOS`,
`GSUB`) are passed through verbatim; if they reference dropped glyph IDs the
subset font will still load but shaping may be incorrect — for PDF embedding
where the consumer is a renderer (not a shaping engine), this is acceptable.

`render`'s `subset_font_for_text(font_data, text)` is a thin wrapper that
calls `FontSubsetter::subset_ttf` with the codepoints in `text`.

`generation`'s `FontEmbedder::subset_ttf` delegates to the intelligence
subsetter; generation now actually shrinks embedded fonts when callers pass
a non-empty used-glyph set.

## Adding a new font format

To plug a CFF interpreter into Phase 5's scaffolding:

1. Add a variant to `FontKind` (e.g. `OpenTypeCff`).
2. In `resolve_font_program`, map the new PDF dictionary pattern to that kind.
3. Add a match arm in `FontRenderer::render_truetype_glyph`'s caller
   (`render_glyph`) that dispatches to the new interpreter.
4. If the interpreter produces per-glyph coverage directly, reuse the
   `GlyphBitmap` structure; otherwise re-encode the outline through
   `tiny_skia::Path` first.

The compositor side of the rasterizer doesn't need to change — `GlyphBitmap`
is the same struct regardless of source format.

## Pixel-diff tests

`crates/tpt-pdf-render/tests/integration_test.rs` (added in Phase 5) has four
invariants-level tests instead of golden-image compares:

* `raster_is_deterministic_across_calls` — same input → same bitmap
* `bgr_subpixel_swaps_red_and_blue_channels_of_rgb` — channel-order correctness
* `hinting_advances_with_size_proportionally` — scaling sanity
* `subset_then_render_keeps_target_codepoints` — end-to-end subset → render

Golden-image diffing is intentionally avoided because:
1. Reference bitmaps depend on the host font (Arial on Windows, DejaVu on Linux)
2. Subpixel rendering produces slightly different fringing on different LCD
   subpixel layouts
3. Float rounding in `tiny-skia` is platform-stable, but the platform's
   installed font version may not be

The invariants give us a small, fast, deterministic check that the rasterizer
is doing the right thing without brittleness to font or platform differences.