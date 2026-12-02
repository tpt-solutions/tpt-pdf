# Examples

This folder holds documentation for running tpt-pdf. The runnable code lives
next to each crate.

## Runnable Rust examples

Run from the repository root with `cargo run -p <crate> --example <name>`.

| Crate | Example | Command | Status |
|---|---|---|---|
| `tpt-pdf-core` | `core_example` | `cargo run -p tpt-pdf-core --example core_example` | Placeholder: prints one line. No PDF API use yet. |
| `tpt-pdf-intelligence` | `intelligence_example` | `cargo run -p tpt-pdf-intelligence --example intelligence_example` | Placeholder: prints one line. |
| `tpt-pdf-render` | `render_example` | `cargo run -p tpt-pdf-render --example render_example` | Placeholder: prints one line. |
| `tpt-pdf-generation` | `generation_example` | `cargo run -p tpt-pdf-generation --example generation_example` | Placeholder: prints one line. |
| `tpt-pdf-viewer` | `viewer_example` | `cargo run -p tpt-pdf-viewer --example viewer_example` | Placeholder: prints one line. |
| `tpt-pdf-viewer` | `build_fixtures` | `cargo run -p tpt-pdf-viewer --example build_fixtures` | Real: regenerates the six PDFs in `crates/tpt-pdf-viewer/fixtures/`. |

The placeholder examples are stubs. For working usage, see the crate
documentation and the integration tests under `crates/*/tests/`, or the
`tpt-pdf` CLI below.

## C and C++ examples (C ABI)

Located in `crates/tpt-pdf-bindings/crates/tpt-pdf-capi/examples/`:

- `c_smoke.c`: C program against `include/tpt_pdf.h`.
- `tpt_pdf_cpp_smoke.cpp`: C++ program against `include/tpt_pdf.hpp`.

Build the library first with `cargo build -p tpt-pdf-capi --release`, then link
against `target/release/tpt_pdf_capi` (`.so`, `.dylib`, `.dll`, or `.a`/`.lib`).

## Other language bindings

Each binding has its own README:

- Python: `crates/tpt-pdf-bindings/python/` (ctypes; set `TPT_PDF_CAPI_PATH`)
- Node: `crates/tpt-pdf-bindings/node/README.md`
- Go: `crates/tpt-pdf-bindings/go/tptpdf/README.md`
- Java: `crates/tpt-pdf-bindings/java/` (`src/main/java`, `src/test/java`)

## CLI: `tpt-pdf`

Install from the workspace with `cargo install --path crates/tpt-pdf-cli`, or
run `cargo run -p tpt-pdf-cli -- <command>`. Global flags: `--json` (machine
output), `--version`. Exit codes: 0 success, 1 bad arguments or I/O error,
2 the PDF could not be read or processed, 3 a verification or compliance
check failed.

```sh
tpt-pdf info input.pdf                       # metadata and page count
tpt-pdf text input.pdf [--page N]            # extracted text
tpt-pdf tables input.pdf [--page N]          # detected tables
tpt-pdf extract input.pdf --format md|json|csv|xlsx [-o out] [--page N] [--no-ocr]
tpt-pdf render input.pdf --page 1 --dpi 150 -o page-1.png
tpt-pdf convert input.pdf --to md|html|json|txt [-o out]
tpt-pdf merge a.pdf b.pdf -o merged.pdf
tpt-pdf split input.pdf -d out-dir/
tpt-pdf sign input.pdf -o signed.pdf [--name "Signer"] [--key key.der --cert cert.der]
tpt-pdf verify signed.pdf                    # signature status
tpt-pdf compliance input.pdf [--pdfa 2b]     # PDF/A and PDF/UA checks
tpt-pdf doctor input.pdf [--pdfa 2b]         # preflight report with suggested fixes
tpt-pdf fix input.pdf -o fixed.pdf [--recompress]
tpt-pdf redact input.pdf --rect 1,50,700,300,720 -o redacted.pdf   # PAGE,X1,Y1,X2,Y2
tpt-pdf mcp                                  # MCP stdio server
tpt-pdf completions bash|zsh|fish|powershell
```

Known gap: `redact --verify` currently fails on every redaction, because
redaction only overlays boxes and does not remove the underlying text (see
todo.md, 11.E).

Run `tpt-pdf <command> --help` for the full option list.

## MCP server

`tpt-pdf mcp` and the standalone `tpt-pdf-mcp` binary (from `tpt-pdf-viewer`)
serve the same JSON-RPC tools over stdio. The tools are `pdf_open`, `pdf_close`,
`pdf_list_pages`, `pdf_extract_text`, `pdf_render_page`, `pdf_search`,
`pdf_tables`, `pdf_to_markdown`, `pdf_compliance_check`, `pdf_sign_status`,
`pdf_redact`, and `pdf_ocr` (only when built with the `ocr-tesseract` feature). See the root
README for Claude Desktop and Claude Code configuration.

## Docker

The root `Dockerfile` builds both `tpt-pdf` and `tpt-pdf-mcp`:

```sh
docker build -t tpt-pdf .
docker run --rm -v "$PWD:/data" tpt-pdf info /data/input.pdf
```
