# @tpt-solutions/tpt-pdf (Node.js)

Node.js bindings for the tpt-pdf C ABI, loaded at runtime with
[koffi](https://koffi.dev).

## Requirements

- Node 18 or newer.
- The native library built from this repository:
  `cargo build -p tpt-pdf-capi --release`.
- `TPT_PDF_CAPI_PATH` set to the full path of the library file (`tpt_pdf_capi.dll`,
  `libtpt_pdf_capi.so` or `libtpt_pdf_capi.dylib`). Without it the loader walks
  up from the package directory looking for a `target/` build.

## Dependency

`koffi` is pinned to `^2.16.4`, the 2.x line this code was written against and
verified with in the lockfile. Newer `koffi` 3.x releases exist and have not
been tested here.

## Status

Not published to npm yet. Prebuilt per-platform packages are not set up.
