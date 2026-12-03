# Changelog

All notable changes to `tpt-pdf-generation` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this crate adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `PdfBuilder`, `PageBuilder`, and `TableBuilder` fluent document API, with
  FlateDecode image XObjects and bordered tables.
- `FontEmbedder` and `add_embedded_ttf` for embedded Type0 / CIDFontType2 fonts.
- `DigitalSigner::self_signed` and `sign_with_byte_range` for ECDSA P-256
  signatures over the PDF byte range.
- `PdfAValidator` with `validate` and `make_compliant`.
- Metadata editing, watermarking, page reordering, and form-filling helpers.
- `DigitalSigner::from_pkcs8` for signing with a caller-supplied key and
  certificate.
- `run_preflight` with `PreflightConfig`, `PreflightReport`, and
  `PreflightIssue`. Preflight reports problems and does not fix them.
- `signature_status` and `SignatureReport` for reading signatures in a file.
- `PdfUAValidator` with `validate` and `make_accessible`, and
  `build_structure_tree` for tagged PDF.
- `add_missing_to_unicode` and `ToUnicodeReport` for simple fonts without a
  `ToUnicode` map.
- `apply_text_watermark` with `Watermark`, and `apply_bates_numbering`.

### Removed

- `DigitalSigner::new(cert, rcgen::KeyPair)`. Use `DigitalSigner::self_signed`
  or `DigitalSigner::from_pkcs8`. The `rcgen` dependency is gone.

