# tpt-pdf-generation

Create new PDF documents with embedded fonts, digital signatures, and
compliance checks, as part of the [tpt-pdf](../../README.md) stack.

## Features

- `PdfBuilder`, `PageBuilder`, and `TableBuilder`: a fluent API for text,
  lines, rectangles, tables, and images
- Font embedding: TrueType programs embedded as Type0 / CIDFontType2 with a
  subsetted `FontFile2` and `ToUnicode` map
- Digital signatures: self-signed ECDSA P-256 certificates and PDF signatures
  computed over the signed byte range (`sign_with_byte_range`)
- PDF/A validation and structural fixes (`PdfAValidator`)
- Metadata, watermarking, page reordering, and form filling helpers

## Usage

```rust
use tpt_pdf_generation::{PageBuilder, PdfBuilder, TextStyle};

let page = PageBuilder::new().text(
    "Hello, world",
    TextStyle { size: 24.0, ..Default::default() },
);
let mut builder = PdfBuilder::new();
builder.add_page(page);
let document = builder.build()?;
let mut out = std::fs::File::create("hello.pdf")?;
document.save(&mut out)?;
```

## Documentation

API documentation is built with `cargo doc --open -p tpt-pdf-generation`. A
longer overview is in [`docs/lib.md`](docs/lib.md).

## Status

Pre-1.0. The API may change between minor versions. The PDF/A validator covers
the most common structural checks; the full PDF/A conformance rules are not yet
implemented.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
