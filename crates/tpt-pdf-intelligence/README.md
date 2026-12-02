# tpt-pdf-intelligence

Layout-aware text extraction, table detection, font subsetting, and format
conversion for PDFs, as part of the [tpt-pdf](../../README.md) stack.

`tpt-pdf-intelligence` builds on [`tpt-pdf-core`](../tpt-pdf-core) to turn PDF
content into structured data: text blocks with bounding boxes, table grids, and
Markdown, HTML, JSON, or plain-text output.

## Features

- `TextExtractor`: plain text, Markdown, HTML, or `TextBlock`s with measured
  bounding boxes
- `TableDetector`: table grids recovered from text blocks by aligning rows and
  columns
- `FormatConverter`: whole-document conversion to Markdown, HTML, JSON, or text,
  with heading detection from font size
- `FontSubsetter`: TrueType subsetting, shared with `tpt-pdf-generation`
- `content_stream::parse_content_stream`: low-level tokenizer producing
  `PdfOperator` values

## Usage

```rust
use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::FormatConverter;

let doc = PdfDocument::load(&pdf_bytes)?;
let markdown = FormatConverter::pdf_to_markdown(&doc)?;
let text = FormatConverter::pdf_to_text(&doc)?;
```

## Documentation

API documentation is built with `cargo doc --open -p tpt-pdf-intelligence`. A
longer overview is in [`docs/lib.md`](docs/lib.md).

## Status

Pre-1.0. The API may change between minor versions.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
