# Changelog

All notable changes to the tpt-pdf workspace are recorded here. The format
follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Crates share a
workspace version and are not yet published to crates.io.

## [Unreleased]

Phase 11: review follow-ups, correctness, and adoption tooling. Items marked
*(in progress)* depend on work in the core, generation, render or viewer crates
that was still landing when this entry was written; check `todo.md` for their
current state.

### Breaking changes

- `tpt-pdf-generation`: `DigitalSigner::new(cert, rcgen::KeyPair)` has been
  removed. Use `DigitalSigner::self_signed(name)` or
  `DigitalSigner::from_pkcs8(cert_der, subject, pkcs8_der)`. The `rcgen`
  dependency is gone.
- `tpt-pdf-generation`: `DigitalSigner::verify` no longer returns a hard-coded
  `is_valid: false`. It is intended to delegate to the read-side check in
  `signatures.rs` and report the real status *(in progress)*. Code that relied
  on the old value must be reviewed.
- `tpt-pdf-generation`: `BatesNumbering` operations in `BatchOp` now apply the
  numbering instead of being silently ignored *(in progress)*. Batch output
  changes accordingly.
- `tpt-pdf-bindings/crates/tpt-pdf-capi`: the build no longer fails when
  `cbindgen` is missing. `TPT_PDF_SKIP_CBINDGEN` is honoured, and the committed
  `include/tpt_pdf.h` is used with a warning *(in progress)*.

### Added

- `tpt-pdf-cli`: new command-line tool (binary `tpt-pdf`) with `info`, `text`,
  `tables`, `extract` (md, json, csv, xlsx; OCR fallback when tesseract is
  available), `render`, `convert`, `merge`, `split`, `sign`, `verify`,
  `compliance`, `doctor`, `fix`, `redact --verify`, `mcp`, and `completions`.
  Global `--json`, stable exit codes (0 ok, 1 usage/IO, 2 PDF, 3 verification
  or compliance failure).
- `tpt-pdf-wasm`: WebAssembly bindings exporting text extraction, page count,
  table detection and Markdown conversion. Rendering is not exported.
- `fuzz/`: cargo-fuzz targets for the xref/loader and content-stream parser.
- Continuous integration: Windows and macOS build/test matrix, MSRV job,
  bindings job (C, C++, Python, Node, Go, Java), scheduled fuzzing, and a
  tag-triggered release workflow that packages `tpt-pdf-cli` for Linux, macOS
  and Windows.
- Packaging templates for a Homebrew formula and winget manifests under
  `packaging/`.
- `Dockerfile` (multi-stage, Rust 1.92 build, Debian slim runtime with
  `tesseract-ocr`) for `tpt-pdf` and `tpt-pdf-mcp`, plus `.dockerignore`. Not
  yet built: no Docker daemon was available when it was written.
- `examples/README.md`: lists the runnable examples, the C/C++ smoke programs,
  the CLI commands and the MCP tools.
- Publishing metadata on every publishable crate: `version` on internal path
  dependencies, `rust-version`, `documentation` (docs.rs), and docs.rs feature
  settings. `cargo publish --dry-run -p tpt-pdf-core` passes. The CI
  `publish-dry-run` job runs it and `cargo package --list` for all crates.
- `.github/workflows/python-wheels.yml`: cibuildwheel workflow that bundles the
  C library into the Python wheels.
- `CONTRIBUTING.md`, `SECURITY.md`, issue and pull request templates, and
  Dependabot configuration for cargo, GitHub Actions, npm and pip.

### Changed

- `README.md` rewritten: installation, a Rust example, CLI and MCP setup, the
  bindings status table, and the full crate list. Licence wording is
  MIT OR Apache-2.0. The viewer is documented as headless (no winit or wgpu).
- Go and Java bindings are listed as existing bindings rather than backlog.
- Python `pyproject.toml` added. Source installs do not bundle the native
  library; `TPT_PDF_CAPI_PATH` must point at it. The cibuildwheel workflow
  bundles it into the wheels.
- MSRV (`rust-version`) set to 1.92 in the workspace. It is derived from the
  `rust-version` fields of the locked dependency graph (the default `phase6`
  features of `tpt-pdf-render` pull in crates that need 1.92). A full build on
  1.92 has not been run yet.
- Go CI job reads its Go version from `go.mod` (it previously pinned 1.22, below
  the module's `go` line).
- Python loader: fixed the macOS platform check (`"darwin__"` never matched) and
  added the package directory to the search path.
- Node: `koffi` dependency corrected from `^0.1.0` to `^2.16.4`.
- Redaction is documented as an opaque overlay. Text under a redaction
  rectangle is still present in the content stream.

### Fixed

- `tpt-pdf-generation`: signature construction and verification are being
  rewritten as valid CMS SignedData *(in progress, Phase 11.B)*.
- Java: compiled `.class` files are no longer tracked (ignored via
  `.gitignore`). Their removal from the index is a manual step; see the
  repository notes.
- Root `.gitignore` covers `target/`, `*.class`, `node_modules/` and
  `__pycache__/`.
