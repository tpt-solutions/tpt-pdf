# tpt-pdf-cli

A command-line tool for inspecting, extracting, rendering, converting, merging,
splitting, signing, checking and redacting PDF files. It is built on the
tpt-pdf crates, and the binary is called `tpt-pdf`.

## Installation

From crates.io:

```sh
cargo install tpt-pdf-cli
```

Or download a prebuilt archive from the GitHub releases page. `cargo binstall
tpt-pdf-cli` installs the same archives.

Optional: OCR uses the `tesseract` command when it is on `PATH`. Install it
separately if you need text from scanned pages.

## Quick start

```sh
tpt-pdf info report.pdf                           # pages, version, metadata, encryption
tpt-pdf text report.pdf --page 2                  # plain text of one page
tpt-pdf tables invoice.pdf --json                 # detected tables as JSON
tpt-pdf render report.pdf --page 1 --dpi 200 -o page1.png
tpt-pdf convert report.pdf --to html -o report.html
tpt-pdf merge a.pdf b.pdf -o both.pdf
```

Run `tpt-pdf <command> --help` for every option of a command.

## Commands

### Reading

| Command | What it does |
| --- | --- |
| `info <file>` | Page count, PDF version, metadata, encryption and page sizes. |
| `text <file> [--page N]` | Extracted text of all pages, or one 1-based page. |
| `tables <file> [--page N]` | Detected tables. |
| `extract <file> [--format md\|json\|csv\|xlsx] [-o PATH] [--page N] [--no-ocr]` | Text and tables as Markdown, JSON, CSV or XLSX. Writes to stdout unless `-o` is given. XLSX requires `-o`. |
| `convert <file> [--to md\|html\|json\|txt] [-o PATH]` | Whole document as Markdown, HTML, JSON or plain text. |
| `render <file> [--page N] [--dpi D] [-o PATH]` | One page as a PNG. Defaults to 150 DPI and `page-<N>.png`. |

### Editing

| Command | What it does |
| --- | --- |
| `merge <files...> -o PATH` | Concatenates two or more PDFs in the order given. |
| `split <file> -d DIR` | Writes each page to its own file in `DIR`, creating it if needed. |
| `fix <file> -o PATH [--recompress]` | Applies the automatic remediations it knows and writes a new file. `--recompress` also recompresses Flate streams. |
| `redact <file> --rect PAGE,X1,Y1,X2,Y2 ... -o PATH [--verify]` | Redacts rectangles in PDF user space (origin bottom-left). `--rect` is repeatable. `--verify` re-extracts text from the output and fails if text remains under a rectangle. |

### Signing and checking

| Command | What it does |
| --- | --- |
| `sign <file> -o PATH [--name NAME] [--key KEY --cert CERT]` | Signs the file. Uses a generated self-signed P-256 certificate unless `--key` (DER PKCS#8) and `--cert` (DER X.509) are given. |
| `verify <file>` | Checks digital signatures and reports their status. |
| `compliance <file> [--pdfa LEVEL]` | Checks PDF/UA, and PDF/A at `LEVEL` if given (for example `1b`, `2b`, `3b`, `1a`). |
| `doctor <file> [--pdfa LEVEL]` | Preflight, compliance, structure, encryption and signature report, with suggested fixes. |

### Utilities

| Command | What it does |
| --- | --- |
| `mcp` | Runs the MCP stdio server. Same server as the `tpt-pdf-mcp` binary in [`tpt-pdf-viewer`](../tpt-pdf-viewer/README.md#mcp-server). |
| `completions <shell>` | Prints a shell completion script for `bash`, `zsh`, `fish`, `powershell` or `elvish`. |

## Global options

`--json` is accepted by every command. It requests machine-readable output where
a command supports it, for example `tables --json`.

## Examples

```sh
tpt-pdf extract scan.pdf --format md -o scan.md        # Markdown; OCR if tesseract is installed
tpt-pdf extract stmt.pdf --format xlsx -o stmt.xlsx    # detected tables as a workbook
tpt-pdf split both.pdf -d pages/                       # one file per page in pages/
tpt-pdf sign contract.pdf -o signed.pdf --name "Jane Doe"
tpt-pdf verify signed.pdf                              # exit 3 if unsigned or invalid
tpt-pdf compliance archive.pdf --pdfa 2b               # PDF/A-2b and PDF/UA report
tpt-pdf doctor archive.pdf                             # preflight, compliance and fixes
tpt-pdf fix archive.pdf -o fixed.pdf                   # remediate what can be fixed automatically
tpt-pdf redact form.pdf --rect 1,72,700,300,720 -o redacted.pdf --verify
tpt-pdf completions bash > /etc/bash_completion.d/tpt-pdf
```

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. |
| 1 | Usage error, or a file could not be read or written. |
| 2 | The PDF could not be parsed or processed. |
| 3 | A verification or compliance check failed (signature, PDF/A, PDF/UA or redaction). |

Errors are printed as a single `error: ...` line on stderr.

## Notes

- **Redaction is visual.** `redact` overdraws the region and adds `/Redact`
  annotations. The text under the rectangle is still in the content stream, so
  `--verify` currently reports it. Do not rely on `redact` to remove sensitive
  text until text removal is verified.
- **Signatures are self-signed by default.** Self-signed signatures verify
  structurally but do not chain to a trusted root. Pass `--key` and `--cert` to
  sign with a certificate issued by a CA.
- **OCR is optional.** It uses `tesseract` when it is on `PATH`. Without it,
  pages with no text layer produce a note and no text. `extract --no-ocr` turns
  OCR off explicitly.

## Related crates

The CLI is a thin front end over these libraries. Use them directly when you
need the same operations inside your own code.

- [`tpt-pdf-core`](../tpt-pdf-core/README.md), document model, redaction and
  page operations.
- [`tpt-pdf-intelligence`](../tpt-pdf-intelligence/README.md), text, tables and
  conversion.
- [`tpt-pdf-render`](../tpt-pdf-render/README.md), rendering.
- [`tpt-pdf-generation`](../tpt-pdf-generation/README.md), signing and
  compliance.
- [`tpt-pdf-viewer`](../tpt-pdf-viewer/README.md), the MCP server.

## Documentation

- Command help: `tpt-pdf --help` and `tpt-pdf <command> --help`.
- Changes: [`CHANGELOG.md`](CHANGELOG.md).

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
