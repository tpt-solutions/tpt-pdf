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

## Packaging (future work — CI publishing deferred until C ABI is stable)

The package directories exist and run locally; what is **not** wired up
is a CI workflow that builds prebuilt binaries and publishes them to
PyPI / npm. This section captures the steps to do that, so the work is
just "turn it on" once the C ABI stops churning.

### Python wheels

Build platform wheels locally with:

```bash
pipx run cibuildwheel \
  --output-dir wheelhouse \
  --config-file crates/tpt-pdf-bindings/python/pyproject.toml \
  crates/tpt-pdf-bindings/python
```

Prerequisites on the build host:

- `cibuildwheel` (or `pipx install cibuildwheel`).
- A Rust toolchain stable enough to build the workspace; the wheel
  build script invokes `cargo build -p tpt-pdf-capi --release`.
- The shared library built once and placed in the wheel source tree,
  OR a `pip`-installable `[project.scripts]` step that shells out to
  `cargo` and writes the resulting `.so`/`.dll`/`.dylib` into the
  wheel's `tpt_pdf/` data directory.

The current `python/tpt_pdf/__init__.py` already auto-loads the C
library from `target/release` or `$TPT_PDF_CAPI_PATH`. To publish a
real wheel:

1. Build the C ABI: `cargo build -p tpt-pdf-capi --release`.
2. Copy `target/release/libtpt_pdf_capi.{so,dll,dylib}` into
   `python/tpt_pdf/_native/`.
3. Configure `pyproject.toml` to bundle that directory (via
   `tool.setuptools.package-data` or `[tool.maturin]` if we ever move
   to maturin — pure ctypes keeps things simple).
4. Run `cibuildwheel` for each platform (`--platform linux`, `macos`,
   `windows`).
5. Upload with `twine upload wheelhouse/*.whl`.

### Node prebuilt binaries

Today the Node wrapper ships source + `koffi` as a runtime dependency,
so it builds on the consumer's machine. To ship prebuilt `.node`
binaries:

1. Build the C ABI per platform: `cargo build -p tpt-pdf-capi --release`.
2. Use `prebuildify` (or `napi-rs` codegen if the wrapper graduates
   from `koffi` to a full napi-rs build):

   ```bash
   npx prebuildify --runtime napi \
     --target 18 20 22 \
     --strip \
     -a target/release/tpt_pdf_capi.node \
     -o node/prebuilds
   ```

3. `npm publish` after committing the prebuilds.

### CI workflow sketch

```yaml
# .github/workflows/publish-bindings.yml (sketch, not yet wired up)
name: publish bindings
on:
  push:
    tags: ['v*']
jobs:
  python-wheels:
    runs-on: ${{ matrix.os }}
    strategy:
      matrix:
        os: [ubuntu-latest, macos-latest, windows-latest]
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-python@v5
      - uses: dtolnay/rust-toolchain@stable
      - run: cargo build -p tpt-pdf-capi --release
      - run: pipx run cibuildwheel --output-dir wheelhouse
      - uses: pypa/gh-action-pypi-publish@release
        with:
          packages-dir: wheelhouse
  node-prebuilds:
    runs-on: ${{ matrix.os }}
    strategy:
      matrix:
        os: [ubuntu-latest, macos-latest, windows-latest]
    steps:
      - uses: actions/checkout@v4
      - uses: actions/setup-node@v4
        with:
          registry-url: https://registry.npmjs.org
      - run: cargo build -p tpt-pdf-capi --release
      - run: npx prebuildify
      - run: npm ci && npm test
      - run: npm publish
        env:
          NODE_AUTH_TOKEN: ${{ secrets.NPM_TOKEN }}
```

### Why this is deferred

The C ABI (`tpt-pdf-capi`) is still adding functions as the underlying
crates evolve. Each ABI change breaks every wheel and prebuild on
every platform. Publishing real artifacts now means a high
churn-to-user ratio and a real risk of pinning a broken ABI. The plan
is to ship from source (`cargo install tpt-pdf-cli`, `pip install`
from sdist, `npm install` with `koffi`) until the surface stabilises
to the point that new functions are rare.

### Deferred backlogs (not scheduled)

- **Go (`cgo`)** bindings over the same C ABI; deferred for higher
  build-tool complexity vs. current demand.
- **Java/JVM (JNI / Panama)** bindings; same reasoning.