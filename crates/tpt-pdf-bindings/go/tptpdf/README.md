# tptpdf — Go bindings for tpt-pdf

Go bindings for the [tpt-pdf](https://github.com/tpt-solutions/tpt-pdf) C ABI.
The library is loaded dynamically at runtime via `dlopen` / `LoadLibrary`,
so consumers don't need a Rust toolchain at build time — only the
precompiled `tpt_pdf_capi.{so,dll,dylib}` at runtime.

## Install

```bash
go get github.com/tpt-solutions/tpt-pdf
```

## Quick start

```go
package main

import (
    "fmt"
    "log"

    "github.com/tpt-solutions/tpt-pdf/tptpdf"
)

func main() {
    doc, err := tptpdf.LoadFile("input.pdf")
    if err != nil {
        log.Fatal(err)
    }
    defer doc.Close()

    fmt.Println("pages:", doc.PageCount())

    md, err := doc.ToMarkdown()
    if err != nil {
        log.Fatal(err)
    }
    fmt.Println(md)
}
```

## Building the C ABI

The bindings need a compiled `tpt_pdf_capi` shared library. From the
repository root:

```bash
cargo build -p tpt-pdf-capi --release
```

This produces (in `target/release`):

* Linux: `libtpt_pdf_capi.so`
* macOS: `libtpt_pdf_capi.dylib`
* Windows: `tpt_pdf_capi.dll`

The Go binding looks for the library in this order:

1. `TPT_PDF_CAPI_PATH` environment variable
2. `target/release/` or `target/debug/` walking up from the executable
3. The system dynamic loader's default search path

## CGo requirement

`dlopen` requires CGo. Build with `CGO_ENABLED=1` and a C compiler
(`gcc`, `clang`, or MSVC's `cl`) on the `PATH`.

## API surface

| Go | C symbol |
| --- | --- |
| `tptpdf.LoadFile` | `tpt_pdf_document_load_from_file` |
| `tptpdf.LoadBytes` | `tpt_pdf_document_load` |
| `(*Document).Close` | `tpt_pdf_document_free` |
| `(*Document).PageCount` | `tpt_pdf_document_page_count` |
| `(*Document).ToMarkdown` | `tpt_pdf_document_to_markdown` |
| `(*Document).ToHTML` | `tpt_pdf_document_to_html` |
| `(*Document).ToJSON` | `tpt_pdf_document_to_json` |
| `(*Document).ToText` | `tpt_pdf_document_to_text` |
| `(*Document).Save` | `tpt_pdf_document_save` |
| `(*Document).SaveToFile` | `tpt_pdf_document_save_to_file` |
| `tptpdf.NewBuilder` | `tpt_pdf_builder_new` |
| `(*DocumentBuilder).NewPage` | `tpt_pdf_builder_begin_page` |
| `(*PageBuilder).Text` | `tpt_pdf_page_builder_text` |
| `tptpdf.Version` | `tpt_pdf_version` |
| `tptpdf.LastError` | `tpt_pdf_last_error_message` |

## License

Dual-licensed under MIT OR Apache-2.0, at your option.
