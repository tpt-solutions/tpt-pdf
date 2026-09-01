# tpt-pdf-core

Low-level PDF object model and file format handling.

## Overview

`tpt-pdf-core` provides the foundation for all other `tpt-pdf` crates. It implements:

- PDF object model (dictionaries, arrays, streams, references)
- Cross-reference table and trailer parsing
- Compression support (FlateDecode, LZW, ASCII85)
- Encryption/decryption (RC4, AES)
- Incremental updates

## Usage

```rust
use tpt_pdf_core::PdfDocument;

fn main() -> anyhow::Result<()> {
    let data = std::fs::read("document.pdf")?;
    let doc = PdfDocument::load(&data)?;
    println!("Pages: {}", doc.page_count());
    Ok(())
}
```

## License

Dual-licensed under MIT OR Apache-2.0.
