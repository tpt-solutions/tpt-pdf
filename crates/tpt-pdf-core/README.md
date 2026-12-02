# tpt-pdf-core

Low-level PDF object model and file-format handling for the
[tpt-pdf](../../README.md) stack.

`tpt-pdf-core` is the foundation crate. Every other `tpt-pdf` crate builds on
it for parsing, object access, compression, and encryption.

## Features

- PDF object model: dictionaries, arrays, streams, and indirect references
- Cross-reference table and trailer parsing, including multi-section files
- Compression: FlateDecode, LZW, ASCII85, and ASCIIHex (decode and encode)
- Encryption and decryption: RC4 and AES
- Incremental updates, with the underlying `lopdf` document preserved for
  full-fidelity round-trips
- Document metadata (`/Info` fields and XMP packets)

## Usage

```rust
use tpt_pdf_core::PdfDocument;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let data = std::fs::read("document.pdf")?;
    let doc = PdfDocument::load(&data)?;
    println!("Pages: {}", doc.page_count());
    Ok(())
}
```

## Documentation

API documentation is built with `cargo doc --open -p tpt-pdf-core`. A
longer overview is in [`docs/lib.md`](docs/lib.md).

## Status

Pre-1.0. The API may change between minor versions.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
