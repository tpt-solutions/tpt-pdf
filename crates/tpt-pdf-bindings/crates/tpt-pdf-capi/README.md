# tpt-pdf-capi

A C ABI for the [tpt-pdf](https://github.com/TPT-Solutions/tpt-pdf) stack. Load,
save, extract, render and generate PDFs from C and C++ through an opaque-handle
API. The Python, Node, Go and Java bindings in the parent directory all call
this library.

## Overview

The crate builds three artifacts from one source:

- `cdylib`: `tpt_pdf_capi.dll`, `libtpt_pdf_capi.so` or `libtpt_pdf_capi.dylib`
- `staticlib`: `tpt_pdf_capi.lib` or `libtpt_pdf_capi.a`
- `rlib`, for Rust callers that want the same functions

The C interface is declared in [`include/tpt_pdf.h`](include/tpt_pdf.h). It is
generated from the doc comments on each `extern "C"` function, so the header is
the authoritative API reference. A C++ header, `include/tpt_pdf.hpp`, is also
provided.

## Features

- **Documents.** Load from bytes or a file path, save to bytes or a file, count
  pages and read MediaBoxes.
- **Text and conversion.** Extract text from a page, or convert one page or the
  whole document to Markdown, HTML or JSON. Tables on a page are returned as
  `TableRect` entries with their cell text, described in the header.
- **Rendering.** Render a page to an RGBA bitmap or to PNG bytes at a given DPI.
- **Generation.** Build a new document with a builder: set metadata, add pages
  with text, rectangles, lines and images.
- **Errors.** Each call clears the last-error slot first. Read the message with
  `tpt_pdf_last_error_message`.

## Building

```sh
cargo build -p tpt-pdf-capi --release
```

The shared and static libraries are written to `target/release/`, with
platform-specific file names.

`build.rs` regenerates `include/tpt_pdf.h` by running the `cbindgen` binary if it
is installed (`cargo install cbindgen --locked`). If `cbindgen` is missing, or
`TPT_PDF_SKIP_CBINDGEN` is set, the committed header is used and a warning is
printed. `cbindgen` is not linked into the library.

## Example

This example is written against the committed header, but it has not been
compiled in this repository yet. The smoke programs in
[`examples/`](examples/) are the tested reference.

```c
#include <stdio.h>
#include <stdint.h>
#include <stddef.h>
#include "tpt_pdf.h"

int main(void) {
    struct TptPdfPdfDocument *doc =
        tpt_pdf_document_load_from_file((const uint8_t *)"input.pdf");
    if (doc == NULL) {
        uint8_t *err = tpt_pdf_last_error_message();
        fprintf(stderr, "load failed: %s\n", (const char *)err);
        tpt_pdf_string_free(err);
        return 1;
    }

    printf("pages: %lld\n", (long long)tpt_pdf_document_page_count(doc));

    /* Page numbers are 1-indexed. */
    uint8_t *text = tpt_pdf_document_extract_page_text(doc, 1);
    if (text != NULL) {
        printf("%s\n", (const char *)text);
        tpt_pdf_string_free(text);
    }

    size_t len = 0;
    uint8_t *png = tpt_pdf_document_render_page_png(doc, 1, 150.0, &len);
    if (png != NULL) {
        FILE *f = fopen("page-1.png", "wb");
        if (f != NULL) {
            fwrite(png, 1, len, f);
            fclose(f);
        }
        tpt_pdf_buffer_free(png, len);
    }

    tpt_pdf_document_free(doc);
    return 0;
}
```

Compile and link against the library, for example on Linux or macOS:

```sh
cc -I crates/tpt-pdf-bindings/crates/tpt-pdf-capi/include example.c \
   -L target/release -ltpt_pdf_capi -o example
```

The smoke programs show the MSVC and MinGW commands for Windows.

## Conventions

- **Handles.** Every opaque handle has a matching `_free` function:
  `tpt_pdf_document_free` and `tpt_pdf_builder_free`. Freeing `NULL` is safe.
- **Ownership of returned memory.** Strings and buffers returned to C are
  heap-allocated. Free strings with `tpt_pdf_string_free` and buffers with
  `tpt_pdf_buffer_free`, passing the length for buffers.
- **Failure.** Pointer-returning functions return `NULL` on failure. Functions
  that return an `int32_t` return an error code. Call
  `tpt_pdf_last_error_message` for detail. It returns an empty string when no
  error is pending.
- **Panics.** Every entry point catches panics and reports them as
  `TPT_PDF_ERR_INTERNAL`, so a panic does not unwind into C.
- **Page numbers.** Page arguments are 1-indexed.

## Limitations

- Pre-1.0. The C ABI may change between minor versions.
- The header is regenerated at build time only when `cbindgen` is available.
  Commit the regenerated header when you change the exported API.
- The Python, Node, Go and Java bindings are described in
  [`docs/lib.md`](../../docs/lib.md).

## Related crates

- [`tpt-pdf-core`](../../../tpt-pdf-core/README.md), the document model.
- [`tpt-pdf-intelligence`](../../../tpt-pdf-intelligence/README.md), text and
  table extraction.
- [`tpt-pdf-render`](../../../tpt-pdf-render/README.md), rendering.
- [`tpt-pdf-generation`](../../../tpt-pdf-generation/README.md), document
  creation.

## Documentation

- The C header, [`include/tpt_pdf.h`](include/tpt_pdf.h), is the API reference.
- Binding overview for every language: [`docs/lib.md`](../../docs/lib.md).
- Changes: [`CHANGELOG.md`](CHANGELOG.md).

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either of [MIT](../../../../LICENSE-MIT) or
[Apache-2.0](../../../../LICENSE-APACHE), at your option.
