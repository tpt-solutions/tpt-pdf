# tpt-pdf bindings

This directory ships three language bindings over the tpt-pdf C ABI:

| Subdir | Language | Distribution | How it loads the C library |
|--------|----------|--------------|-----------------------------|
| `crates/tpt-pdf-capi/` | C / C++ | `cdylib` (`tpt_pdf_capi.dll` / `.so` / `.dylib`) and `staticlib` (`tpt_pdf_capi.lib` / `.a`) | Direct link |
| `python/tpt_pdf/` | Python (≥3.8) | `pip install` (publishable to PyPI) | `ctypes.CDLL` — pure-Python, no C compiler needed |
| `node/` | Node.js (≥18) | `npm install @tpt-solutions/tpt-pdf` | `koffi` (a Node-API binding helper, installed as a dep) |

All three expose the same surface:

- **Document**: load / save / round-trip a PDF from disk or bytes.
- **DocumentBuilder** + **PageBuilder**: fluent API to create new PDFs with text, rectangles, and lines.
- **Text extraction**: `extract_page_text`, `to_markdown`, `to_html`, `to_json`.
- **Render-to-bitmap**: `render_page(doc, page, dpi)` returns an RGBA8 byte buffer.

## Building the C ABI once

```bash
cargo build -p tpt-pdf-capi --release
```

produces both `target/release/tpt_pdf_capi.dll` (or `.so`) and
`target/release/tpt_pdf_capi.lib` (or `.a`).

## C smoke test

`crates/tpt-pdf-capi/examples/c_smoke.c` builds a 1-page PDF, saves it,
re-loads it, and prints the page count. Build with:

```bash
cl /std:c11 /I crates\tpt-pdf-bindings\crates\tpt-pdf-capi\include ^
   /MD /Fe:c_smoke.exe ^
   crates\tpt-pdf-bindings\crates\tpt-pdf-capi\examples\c_smoke.c ^
   /link /LIBPATH:target\release tpt_pdf_capi.lib
```

(On Linux/macOS substitute `cc` and `target/release/libtpt_pdf_capi.a`.)

A Rust proxy of the same program lives in
`crates/tpt-pdf-capi/tests/c_smoke.rs` — it runs the same external-symbol
sequence through the FFI declarations and works on hosts without a C
toolchain.

## C++ RAII wrapper

`crates/tpt-pdf-bindings/crates/tpt-pdf-capi/include/tpt_pdf.hpp` is a
header-only C++17 wrapper that exposes `tpt::Document`, `tpt::DocumentBuilder`,
`tpt::PageBuilder`, and `tpt::Error` (a `std::runtime_error` subclass).

```cpp
#include "tpt_pdf.hpp"

tpt::Document out = tpt::DocumentBuilder()
    .metadata("title", "author")
    .add_page(
        tpt::PageBuilder()
        .size_a4()
        .text("Hello, tpt-pdf!", 12.0, 0.0f, 0.0f, 0.0f, 50.0, 750.0)
    )
    .build();
out.save_to_file("out.pdf");
```

Smoke example: `examples/tpt_pdf_cpp_smoke.cpp`.

## Python (`python/tpt_pdf/`)

```bash
cd crates/tpt-pdf-bindings/python
python -m unittest discover -s tpt_pdf/tests
```

The library is auto-located. Set `TPT_PDF_CAPI_PATH` to override the
search.

```python
import tpt_pdf

doc = tpt_pdf.Document.load("input.pdf")
print(doc.page_count)
text = doc.extract_page_text(1)
```

## Node (`node/`)

```bash
cd crates/tpt-pdf-bindings/node
npm install
npm test
```

Requires `koffi` as a runtime dependency — it uses Node-API (NAPI) under
the hood, so no native build step is needed on the consumer's machine.

```js
const tpt = require('@tpt-solutions/tpt-pdf');
const doc = tpt.Document.load('input.pdf');
console.log(doc.pageCount);
```

## Memory ownership

Every `*_free` C function is safe to call on NULL. Every heap allocation
returned across the boundary (strings, buffers, bitmaps, handles) has a
matching `_free`. The C++ wrapper uses `std::unique_ptr`-style deleters,
the Python wrapper uses `__del__`, and the Node wrapper uses explicit
`.close()` methods plus internal cleanup on GC.

Errors are surfaced through a thread-local last-error slot
(`tpt_pdf_last_error_message`) on the C side and converted into
`tpt::Error` / `tpt_pdf.Error` / `TptPdfError` exceptions in the
language wrappers.

## Packaging (future work)

- **Python wheels**: `cibuildwheel` against `target/release/tpt_pdf_capi.{so,dll,dylib}` per platform.
- **Node prebuilt binaries**: `prebuildify` or `node-pre-gyp` against the same shared library.
- **Go (`cgo`) and Java/JVM (JNI/Panama)** backlogs are intentionally deferred — they share the same C ABI once the language bindings are stable.