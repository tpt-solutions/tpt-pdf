# Changelog

All notable changes to `tpt-pdf-capi` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this crate adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- C ABI over the opaque-handle API for document load, save, text extraction,
  page rendering, and PDF generation.
- `tpt_pdf_last_error_message` error reporting and `TPT_PDF_*` error codes.
- Panic containment on every `extern "C"` entry point.
- `cdylib`, `staticlib`, and `rlib` build outputs.
