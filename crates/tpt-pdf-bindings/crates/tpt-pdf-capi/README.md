# tpt-pdf-capi

C ABI for the [tpt-pdf](../../../../README.md) stack. Load, save, extract, render,
and generate PDFs from C and C++ through an opaque-handle API.

This crate builds as a `cdylib` (`tpt_pdf_capi.dll` / `.so` / `.dylib`), a
`staticlib` (`tpt_pdf_capi.lib` / `.a`), and an `rlib`.

## Building

```sh
cargo build -p tpt-pdf-capi --release
```

The C header `include/tpt_pdf.h` is generated from the `///` doc comments on
each `extern "C"` function. `build.rs` invokes the `cbindgen` binary, which must
be installed separately.

## Conventions

- Every fallible call clears the last-error slot first. Use
  `tpt_pdf_last_error_message` to read the message after a failure.
- Panics are caught and reported as `TPT_PDF_ERR_INTERNAL`.
- Pointer-returning functions return null on failure.
- Strings and buffers returned to C must be freed with `tpt_pdf_string_free` or
  `tpt_pdf_buffer_free`. Every handle must be freed with its matching `_free`.

## Documentation

See [`docs/lib.md`](../../docs/lib.md) for the binding overview, and the
generated header for the full API reference. The Python, Node, Go, and Java
bindings in the parent directory all wrap this library.

## Status

Pre-1.0. The C ABI may change between minor versions.

## License

Licensed under either of [MIT](../../../../LICENSE-MIT) or
[Apache-2.0](../../../../LICENSE-APACHE), at your option.
