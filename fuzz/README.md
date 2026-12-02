# Fuzz targets

cargo-fuzz targets for the untrusted-input paths:

- `xref_loader`: xref table/stream parsing and the full `PdfDocument::load`.
- `content_stream`: content-stream operator parsing and text-block extraction.

Run (requires `cargo install cargo-fuzz` and a nightly toolchain):

```sh
cargo +nightly fuzz run xref_loader -- -max_total_time=300
cargo +nightly fuzz run content_stream -- -max_total_time=300
```

This directory is its own workspace and is not a member of the root workspace.
The scheduled `.github/workflows/fuzz.yml` runs each target for a few minutes;
pull requests only check that the targets build.
