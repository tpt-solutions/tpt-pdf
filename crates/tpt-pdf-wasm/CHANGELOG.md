# Changelog

All notable changes to `tpt-pdf-wasm` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this crate adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `page_count`, `extract_text`, `detect_tables_json` and `to_markdown`, which
  take the bytes of a PDF and return a count, text, JSON or Markdown.
- `render_page_png`, which renders one page at a given DPI and returns PNG bytes.
- Host unit tests for the logic behind each export. The logic is in plain Rust
  functions, so it runs without a browser.
- Build for `wasm32-unknown-unknown` as a `cdylib` and `rlib`.
