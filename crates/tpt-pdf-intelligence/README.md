# tpt-pdf-intelligence

Layout-aware text extraction, table detection and format conversion for PDF
files, built on [`tpt-pdf-core`](../tpt-pdf-core/README.md).

## Overview

A PDF stores text as drawing instructions, not as paragraphs or tables.
`tpt-pdf-intelligence` runs a page's content stream, works out where each piece
of text sits, and rebuilds the reading order, headings and tables. The result
can be returned as plain text, Markdown, HTML, JSON, CSV or XLSX.

The crate works on the text layer that is already in the file. It does not
perform OCR. Scanned pages with no text layer yield no text; see
[Limitations](#limitations).

## Features

- **Content stream parsing.** The `content_stream` module tokenizes a page's
  operators into `PdfOperator` values, including text, path, colour, XObject
  and marked-content operators. Arrays keep their grouping, so `TJ` kerning
  arrays (with nested or hex strings) are read correctly.
- **Layout-aware extraction.** `TextExtractor` produces `TextBlock`s with
  bounding boxes that follow the rendered text cursor. It orders blocks into
  reading order and can detect multi-column layouts.
- **Per-glyph positions.** `page_glyphs` returns a `Glyph` for each character
  with its position, used for search highlights.
- **Table detection.** `TableDetector` groups text blocks into rows, aligns
  columns, and segments the page into tables. Multi-row tables are returned as
  one table, not one table per row.
- **Format conversion.** `FormatConverter` converts a whole document to
  Markdown, HTML, JSON or plain text. Headings are chosen from font size, bold
  and italic styling is applied, and tables become pipe or HTML tables.
- **Table export.** `table_to_csv` and `tables_to_csv` write CSV with an
  optional byte-order mark; `tables_to_xlsx_bytes` writes an XLSX workbook.
- **Font subsetting.** `FontSubsetter` collects the codepoints a document uses
  and rebuilds a TrueType font with only those glyphs.

## Installation

```sh
cargo add tpt-pdf-intelligence
```

## Quick start

```rust
use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::{FormatConverter, TextExtractor};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let doc = PdfDocument::load(&std::fs::read("report.pdf")?)?;

    // Whole document as Markdown.
    let markdown = FormatConverter::pdf_to_markdown(&doc)?;
    println!("{markdown}");

    // One page: text and tables.
    let extractor = TextExtractor::new().with_table_detection(true);
    let page = doc.get_page(1)?; // pages are 1-based
    let text = extractor.extract_to_string(&page, &doc)?;
    let tables = extractor.extract_tables(&page, &doc)?;
    println!("{} chars, {} tables", text.len(), tables.len());
    Ok(())
}
```

## Choosing an entry point

| Need | Use |
| --- | --- |
| Whole document as Markdown, HTML, JSON or text | `FormatConverter::pdf_to_markdown`, `pdf_to_html`, `pdf_to_json`, `pdf_to_text` |
| Text of one page | `TextExtractor::extract_to_string` (also `extract_to_markdown`, `extract_to_html`) |
| Tables on one page | `TextExtractor::extract_tables` (requires `with_table_detection(true)`) |
| Blocks with bounding boxes | `TextExtractor::extract_text_blocks` |
| Tables from your own blocks | `TableDetector::new().detect(&blocks)` |
| Glyph positions | `page_glyphs` |
| CSV or XLSX output | `table_export::table_to_csv`, `tables_to_csv`, `tables_to_xlsx_bytes` |

`TextExtractor` has builder options for column detection
(`with_column_detection`), table detection (`with_table_detection`) and
formatting (`with_formatting`).

## Modules

| Module | Purpose |
| --- | --- |
| `content_stream` | Content-stream tokenizer and `PdfOperator` AST. |
| `extractor` | `TextExtractor`, `TextBlock`, `Table`, `TableCell` and `ReadingOrder`. |
| `detector` | `TableDetector`. |
| `converter` | `FormatConverter`. |
| `glyphs` | `page_glyphs` and `Glyph`. |
| `table_export` | CSV and XLSX serialization of tables. |
| `subsetter` | `FontSubsetter` for TrueType subsetting. |

The crate re-exports `PdfError` and `PdfResult` from `tpt-pdf-core`.

## Limitations

- **No OCR.** Pages without a text layer produce no text. The CLI and the viewer
  can run Tesseract on such pages; see
  [`tpt-pdf-cli`](../tpt-pdf-cli/README.md#notes).
- **Heuristic layout.** Reading order, column detection and table detection
  rely on geometry. Unusual layouts (rotated text, overlapping tables, very
  irregular grids) can be split or merged differently from the page's visual
  intent. Check results on representative documents.
- **Subsetting is limited to the Basic Multilingual Plane.** `FontSubsetter`
  rejects a cmap with non-BMP codepoints with `Unsupported`.
- **Text width is estimated** by the block extractor. Per-glyph positions from
  `page_glyphs` are more exact and are the better choice for precise geometry.

## Documentation

- API reference: [docs.rs/tpt-pdf-intelligence](https://docs.rs/tpt-pdf-intelligence),
  or `cargo doc --open -p tpt-pdf-intelligence`.
- Module overview, supported operators and layout rules:
  [`docs/lib.md`](docs/lib.md).
- Changes: [`CHANGELOG.md`](CHANGELOG.md).

## Status

Pre-1.0. The API may change between minor versions.

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
