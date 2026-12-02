# tpt-pdf-cli

Command-line tool for PDF files, built on the tpt-pdf crates. The binary is
called `tpt-pdf`.

```sh
cargo install tpt-pdf-cli
```

Or download a prebuilt archive from the GitHub releases page (`cargo binstall
tpt-pdf-cli` works with the same archives).

## Examples

```sh
tpt-pdf info report.pdf                       # pages, version, metadata, encryption
tpt-pdf text report.pdf --page 2              # plain text of one page
tpt-pdf tables invoice.pdf --json             # detected tables as JSON
tpt-pdf extract scan.pdf --format md -o scan.md   # Markdown; OCR if tesseract is installed
tpt-pdf extract stmt.pdf --format xlsx -o stmt.xlsx
tpt-pdf render report.pdf --page 1 --dpi 200 -o page1.png
tpt-pdf convert report.pdf --to html -o report.html
tpt-pdf merge a.pdf b.pdf -o both.pdf
tpt-pdf split both.pdf -d pages/
tpt-pdf sign contract.pdf -o signed.pdf --name "Jane Doe"
tpt-pdf verify signed.pdf                     # exit 3 if unsigned or invalid
tpt-pdf compliance archive.pdf --pdfa 2b      # PDF/A and PDF/UA report
tpt-pdf doctor archive.pdf                    # preflight + compliance + fixes
tpt-pdf fix archive.pdf -o fixed.pdf          # remediate what can be fixed automatically
tpt-pdf redact form.pdf --rect 1,72,700,300,720 -o redacted.pdf --verify
tpt-pdf completions bash > /etc/bash_completion.d/tpt-pdf
```

Run `tpt-pdf <command> --help` for all options.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success |
| 1 | Usage error, or a file could not be read or written |
| 2 | The PDF could not be parsed or processed |
| 3 | A verification or compliance check failed (signature, PDF/A, PDF/UA, redaction) |

Errors are printed as a single `error: ...` line on stderr.

## Notes

- `redact` overdraws the region and adds `/Redact` annotations. The text under
  the rectangle is still in the content stream, so `--verify` will currently
  report it. It is a visual redaction, not content removal.
- `sign` creates a self-signed P-256 certificate unless `--key` and `--cert`
  are given. Self-signed signatures verify structurally but do not chain to a
  trusted root.
- OCR uses the `tesseract` command when it is on `PATH`. Without it, pages with
  no text layer produce a note and no text.
- `mcp` starts the MCP stdio server (same as the `tpt-pdf-mcp` binary).

## License

MIT OR Apache-2.0
