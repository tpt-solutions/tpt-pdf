# Changelog

All notable changes to `tpt-pdf-core` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this crate adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- PDF object model (`PdfDocument`, `Page`, `PdfObject`, `Stream`, `Filter`) with
  constructors and unit tests.
- Cross-reference table parsing: `parse_xref`, `find_xref_offset`, and
  `parse_trailer_dict`, with multi-section support.
- Compression filters: FlateDecode, LZW, ASCII85, and ASCIIHex, with encoders
  and round-trip tests.
- RC4 and AES encryption and decryption.
- Document metadata editing (`metadata::{DocumentInfo, set_metadata, XmpPacket}`).
