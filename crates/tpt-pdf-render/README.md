# tpt-pdf-render

Pixel-accurate PDF rendering to RGBA bitmaps, as part of the
[tpt-pdf](../../README.md) stack.

`tpt-pdf-render` walks a page's content stream, executes its operators against
a graphics state, and paints the result onto a
[`tiny-skia`](https://crates.io/crates/tiny-skia) pixel buffer.

## Features

- Operator execution engine with a graphics state (CTM, colours, line styles)
- Font rendering pipeline built on `ttf-parser`
- Vector paths tessellated with `lyon`
- Image decoding for JPEG and PNG
- Decoders for JBIG2, JPEG 2000, and CCITT behind the `phase6` feature (on by default)
  fax

## Usage

Rendering is driven from a loaded `tpt-pdf-core` document. Render a page to an
RGBA8 buffer at a given DPI through the crate's public API; see the
[API documentation](#documentation).

## Features flags

| Feature  | Default | Enables                                              |
|----------|---------|------------------------------------------------------|
| `phase6` | on      | JBIG2, JPEG 2000, and CCITT image decoders           |

## Documentation

API documentation is built with `cargo doc --open -p tpt-pdf-render`. A
description of the rendering pipeline is in [`docs/lib.md`](docs/lib.md).

## Status

Pre-1.0. The API may change between minor versions.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
