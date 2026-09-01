# tpt-pdf-intelligence

Layout-aware text extraction, table detection, and format conversion.

## Overview

`tpt-pdf-intelligence` extracts structured content from PDF documents with layout awareness.

## Usage

```rust
use tpt_pdf_intelligence::TextExtractor;

fn main() -> anyhow::Result<()> {
    let extractor = TextExtractor::new()
        .with_column_detection(true)
        .with_table_detection(true);
    // ...
    Ok(())
}
```

## License

Dual-licensed under MIT OR Apache-2.0.
