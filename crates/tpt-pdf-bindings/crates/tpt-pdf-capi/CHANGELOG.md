# Changelog

All notable changes to `tpt-pdf-capi` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this crate adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- C ABI over an opaque-handle API, built as `cdylib`, `staticlib` and `rlib`.
- Document functions: load from bytes or a file, save to bytes or a file, page
  count, and MediaBox.
- Text and conversion functions: page text, page Markdown and HTML, whole
  document Markdown, HTML and JSON, and page tables as `TableRect` entries.
- Rendering functions: render a page to a bitmap or to PNG bytes.
- Generation functions: builder creation, page builders with text, rectangle,
  line and image elements, metadata, and `tpt_pdf_builder_build`.
- Memory and error helpers: `tpt_pdf_string_free`, `tpt_pdf_buffer_free`,
  `tpt_pdf_bitmap_free`, `tpt_pdf_last_error_message` and `tpt_pdf_version`.
- C header `include/tpt_pdf.h` and C++ header `include/tpt_pdf.hpp`.
- `build.rs` regenerates the header with `cbindgen` when it is installed. If it
  is missing, or `TPT_PDF_SKIP_CBINDGEN` is set, the committed header is used
  with a warning, and the build does not fail.
- Panics are caught at every entry point and reported as `TPT_PDF_ERR_INTERNAL`.
