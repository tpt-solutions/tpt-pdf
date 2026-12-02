# tpt-pdf

**Pure-Rust PDF processing: parse, extract, render, generate, sign and check PDFs.**
Licensed under MIT OR Apache-2.0.

tpt-pdf is a set of Rust crates for working with PDF files, plus a command-line
tool, an MCP server for AI assistants, a WebAssembly build and bindings for C,
Python, Node.js, Go and Java. Everything runs headless: there is no GUI toolkit
dependency.

## Install

The crates are not on crates.io yet (see *Crates* below). Until they are, install
from a checkout:

```sh
cargo install --path crates/tpt-pdf-cli        # installs the `tpt-pdf` binary
```

Once published, the commands are `cargo install tpt-pdf-cli`, or
`cargo binstall tpt-pdf-cli` for the prebuilt archives attached to each GitHub
release (Linux, macOS, Windows).

Library, once published:

```sh
cargo add tpt-pdf-core
cargo add tpt-pdf-intelligence   # text, tables, Markdown/HTML/JSON conversion
```

From a checkout, use a path dependency instead, e.g.
`tpt-pdf-core = { path = "crates/tpt-pdf-core" }`.

## Rust example

```rust
use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::FormatConverter;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = std::fs::read("input.pdf")?;
    let doc = PdfDocument::load(&bytes)?;
    println!("pages: {}", doc.page_count());

    let markdown = FormatConverter::pdf_to_markdown(&doc)?;
    std::fs::write("input.md", markdown)?;
    Ok(())
}
```

## Command line

```sh
tpt-pdf info report.pdf                           # pages, version, metadata, encryption
tpt-pdf text report.pdf --page 2                  # plain text of one page
tpt-pdf tables invoice.pdf --json                 # detected tables as JSON
tpt-pdf extract scan.pdf --format md -o scan.md   # Markdown (OCR if tesseract is installed)
tpt-pdf extract stmt.pdf --format xlsx -o stmt.xlsx
tpt-pdf render report.pdf --page 1 --dpi 200 -o page1.png
tpt-pdf convert report.pdf --to html -o report.html
tpt-pdf merge a.pdf b.pdf -o both.pdf
tpt-pdf split both.pdf -d pages/
tpt-pdf sign contract.pdf -o signed.pdf --name "Jane Doe"
tpt-pdf verify signed.pdf                         # exit 3 if unsigned or invalid
tpt-pdf compliance archive.pdf --pdfa 2b          # PDF/A and PDF/UA report
tpt-pdf doctor archive.pdf                        # preflight, compliance, suggested fixes
tpt-pdf fix archive.pdf -o fixed.pdf              # apply automatic remediations
tpt-pdf redact form.pdf --rect 1,72,700,300,720 -o redacted.pdf --verify
tpt-pdf completions bash > tpt-pdf.bash           # shell completions (bash, zsh, fish, powershell, elvish)
```

Exit codes: `0` success, `1` usage or I/O error, `2` PDF error, `3` verification
or compliance failed. Add `--json` for machine-readable output where it applies.
See [`crates/tpt-pdf-cli`](crates/tpt-pdf-cli/README.md) for details.

Redaction draws an opaque overlay and adds `/Redact` annotations. The text
under the rectangle is still in the file, so `redact --verify` currently reports
it. Do not rely on redaction for sensitive text until content removal lands.

## MCP server (AI assistants)

`tpt-pdf-mcp` is a stdio [Model Context Protocol](https://modelcontextprotocol.io)
server exposing `pdf_open`, `pdf_close`, `pdf_list_pages`, `pdf_extract_text`,
`pdf_render_page` and `pdf_search`. Build it from this repository:

```sh
cargo build --release -p tpt-pdf-viewer --bin tpt-pdf-mcp
```

Claude Desktop (`claude_desktop_config.json`), using an absolute path:

```json
{
  "mcpServers": {
    "tpt-pdf": {
      "command": "/absolute/path/to/target/release/tpt-pdf-mcp"
    }
  }
}
```

Claude Code:

```sh
claude mcp add tpt-pdf -- /absolute/path/to/target/release/tpt-pdf-mcp
# or, with the CLI installed:
claude mcp add tpt-pdf -- tpt-pdf mcp
```

## Bindings

| Language | Location | Status |
| --- | --- | --- |
| C | `crates/tpt-pdf-bindings/crates/tpt-pdf-capi` (`include/tpt_pdf.h`) | Built as a cdylib/staticlib; C smoke test in `cargo test -p tpt-pdf-capi`. |
| C++ | same header, `examples/tpt_pdf_cpp_smoke.cpp` | Smoke example only. |
| Python | `crates/tpt-pdf-bindings/python` (ctypes) | Source package with tests. Not on PyPI. `.github/workflows/python-wheels.yml` builds cibuildwheel wheels that bundle the C library (not yet validated on runners); a plain source install still needs `TPT_PDF_CAPI_PATH`. |
| Node.js | `crates/tpt-pdf-bindings/node` (koffi) | Source package with tests. Not on npm. Needs `TPT_PDF_CAPI_PATH` set to the library file. |
| Go | `crates/tpt-pdf-bindings/go/tptpdf` (dynamic load) | Source package with tests. |
| Java | `crates/tpt-pdf-bindings/java` (Panama FFM, Java 22+) | Source with a smoke test. |

All bindings load the C library at runtime. None are published to their package
registries yet.

## WebAssembly

[`crates/tpt-pdf-wasm`](crates/tpt-pdf-wasm/README.md) exports text extraction,
table detection, page count and Markdown conversion for use in the browser.
Rendering is not exported yet.

## Crates

| Crate | Purpose | Published |
| --- | --- | --- |
| `tpt-pdf-core` | Object model, xref, compression, encryption, page operations, redaction overlay | No (0.1.0 in workspace) |
| `tpt-pdf-intelligence` | Content-stream parser, layout-aware text, table detection, Markdown/HTML/JSON/CSV/XLSX export | No |
| `tpt-pdf-render` | Rasteriser: operator execution, fonts, images, colour, page geometry | No |
| `tpt-pdf-generation` | Document generation, font embedding, ECDSA-P256 signatures, PDF/A and PDF/UA checks, preflight | No |
| `tpt-pdf-viewer` | Headless viewer library: render pipeline, search, annotations, OCR hooks, compliance report, MCP server (`tpt-pdf-mcp`) | No |
| `tpt-pdf-cli` | The `tpt-pdf` command-line tool | No |
| `tpt-pdf-capi` | C ABI over the crates above (bindings are built on it) | No |
| `tpt-pdf-wasm` | WebAssembly bindings (`wasm-bindgen`) | No |
| `fuzz/` | cargo-fuzz targets (separate workspace, not published) | No |

Publishing has not happened yet. Internal path dependencies carry
`version = "0.1.0"`, and `tpt-pdf-core` passes `cargo publish --dry-run`. The
other crates can only pass once core is on crates.io, so they must be published
in dependency order (core, intelligence, render, generation, viewer, capi, cli,
wasm). See [CHANGELOG.md](CHANGELOG.md) and [examples/README.md](examples/README.md).

## Architecture

```
tpt-pdf-cli, tpt-pdf-viewer (incl. tpt-pdf-mcp), tpt-pdf-capi, tpt-pdf-wasm
        |
tpt-pdf-generation   tpt-pdf-render
        |                 |
        +---- tpt-pdf-intelligence
                  |
             tpt-pdf-core
```

## Development

```sh
cargo build --workspace --all-targets
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo deny check
```

Contribution guidelines are in [CONTRIBUTING.md](CONTRIBUTING.md). Security
reports go through [SECURITY.md](SECURITY.md).

## Packaging

Templates for a Homebrew formula and winget manifests are in
[`packaging/`](packaging/). They contain `@PLACEHOLDER@` values that are filled
in from a release. They are not submitted anywhere yet.

## License

Dual-licensed under the [MIT license](LICENSE-MIT) or the
[Apache License, Version 2.0](LICENSE-APACHE), at your option.
