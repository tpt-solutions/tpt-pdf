# Changelog

All notable changes to `tpt-pdf-intelligence` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this crate adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `TextExtractor` for plain text, Markdown, HTML, and bounding-box `TextBlock`s.
- `TableDetector` for grid-based table detection from text blocks.
- `FormatConverter` for PDF to Markdown, HTML, JSON, and text, with font-size-aware
  headings, bold and italic styling, and pipe or HTML tables.
- `FontSubsetter` for collecting used codepoints and subsetting TrueType fonts.
- `content_stream::parse_content_stream` for tokenizing content streams into
  `PdfOperator` values.
- Table export support: CSV (`table_to_csv`, `tables_to_csv`) and XLSX
  (`tables_to_xlsx_bytes`).
- Per-glyph positions with `page_glyphs` and `Glyph`, used for search highlights.
- `TextExtractor` options: `with_column_detection`, `with_table_detection`, and
  `with_formatting`.
