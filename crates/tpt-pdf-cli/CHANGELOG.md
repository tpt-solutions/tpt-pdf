# Changelog

All notable changes to `tpt-pdf-cli` are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this crate adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `tpt-pdf` command-line tool with reading commands `info`, `text`, `tables`,
  `extract`, `convert` and `render`.
- `extract` writes Markdown, JSON, CSV or XLSX, and runs OCR on pages without a
  text layer when `tesseract` is available. `--no-ocr` turns OCR off.
- Editing commands `merge`, `split`, `fix` (with `--recompress`) and `redact`
  (repeatable `--rect`, with `--verify`).
- Signing and checking commands `sign` (self-signed P-256 by default, or
  `--key` and `--cert`), `verify`, `compliance` (PDF/A and PDF/UA, with
  `--pdfa`) and `doctor`.
- `mcp` command, which runs the MCP stdio server.
- `completions` command for bash, zsh, fish, PowerShell and elvish.
- Global `--json` flag for machine-readable output where a command supports it.
- Stable exit codes: 0 success, 1 usage or I/O error, 2 PDF could not be
  processed, 3 verification or compliance check failed.
- Release packaging metadata for `cargo binstall`, with archives for Linux,
  macOS and Windows.
