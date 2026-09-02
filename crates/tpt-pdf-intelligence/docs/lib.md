# tpt-pdf-intelligence

Layout-aware text extraction, table detection, font subsetting, and format conversion for PDFs.

## Overview

`tpt-pdf-intelligence` builds on `tpt-pdf-core` to produce **structured** content out of PDF documents: text blocks with measured bounding boxes, table grids, and downstream conversions to Markdown / HTML / JSON / plain text. It also implements TTF font subsetting for use by `tpt-pdf-generation`.

## Modules

| Item | Purpose |
| --- | --- |
| `TextExtractor` | Extract plain text, Markdown, HTML, or `TextBlock`s with bounding boxes |
| `TableDetector` | Find table grids from `TextBlock`s by aligning rows/columns |
| `FontSubsetter` | Collect used codepoints, subset a TTF font |
| `FormatConverter` | Whole-document PDF → Markdown / HTML / JSON / text |
| `content_stream::parse_content_stream` | Lower-level tokenizer → `Vec<PdfOperator>` |

## Quick start

```rust
use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::{TextExtractor, FormatConverter};

let doc = PdfDocument::load(&pdf_bytes)?;
let page = doc.get_page(1)?;

// Plain text + blocks
let extractor = TextExtractor::new()
    .with_column_detection(true)
    .with_table_detection(true);

let text = extractor.extract_to_string(&page, &doc)?;
let blocks = extractor.extract_text_blocks(&page, &doc)?;
let tables = extractor.extract_tables(&page, &doc)?;

// Whole-document conversions
let md  = FormatConverter::pdf_to_markdown(&doc)?;
let html = FormatConverter::pdf_to_html(&doc)?;
let json = FormatConverter::pdf_to_json(&doc)?;
```

## Content stream parsing supports

The content stream tokenizer handles:

- `BT` / `ET` text blocks
- `Tf` (font + size), `Tc`/`Tw`/`Th`/`Ts`/`Tr` (text state)
- `Td` / `Tm` (absolute and relative text positioning)
- `Tj` (show text)
- `TJ` with **mixed string / number arrays**, including nested arrays and hex strings (`<48656c6c6f>`)
- All standard path, color, marked-content, and XObject operators (`m`, `l`, `c`, `v`, `y`, `re`, `f*`, `W*`, `rg`, `k`, `Do`, `BMC`/`BDC`/`EMC`, ...)

## Layout-aware text blocks

Each `TextBlock` carries:

- `text` — UTF-8-decoded string
- `bbox` — measured `x1, y1, x2, y2` in PDF user space
- `font`, `font_size`, `is_bold`, `is_italic` — derived from the font name and size at draw time

Block bounding boxes track the actual rendered cursor (`x` and `y`), not a hardcoded approximation. A `Td` / `Tm` that moves the cursor emits a new block. A `Tf` font switch within an unbroken run also splits blocks.

## Column detection

`TextExtractor::with_column_detection(true)` clusters blocks into vertical "column gutters" by sorting centers, computing median gaps, and splitting where the gap exceeds `max(3 × median, 8 % of page width)`.

## Table detection

`TableDetector` works in two passes:

1. **Row grouping** — sort by `y1`, group blocks whose `y1` is within `min_row_gap`.
2. **Column alignment** — compute column boundaries from x1/x2 of all cells, dedupe within `alignment_tolerance`, then assign each row's cells to columns.
4. **Table segmentation** — split merged row groups into separate tables by row-gap spikes.

Tunable via `TableDetector` fields: `min_row_gap`, `min_col_gap`, `alignment_tolerance`, `min_cells`.

## TTF font subsetting

`FontSubsetter` collects the codepoints used across `TextBlock`s and rebuilds a smaller TrueType font:

```rust
let used = subsetter.collect_used_codepoints(&blocks);
let subset_bytes = subsetter.subset_ttf(&original_ttf, &used)?;
```

The subsetter rebuilds `head`, `hhea`, `maxp`, `hmtx`, `cmap` (format 4), `loca`, and `glyf` with remapped glyph IDs. Compound (referenced) glyph remapping is performed inside `glyf`. Non-BMP (>U+FFFF) cmap entries are rejected with `PdfError::Unsupported`.

## Format conversion

`FormatConverter` uses `TextBlock` metadata to produce higher-quality output than raw text concatenation:

- **Markdown** — font size 24+ → `#` heading, 18+ → `##`, 14+ → `###`; bold/italic → `**` / `*`; detected tables → pipe tables
- **HTML** — `<h1>` / `<h2>` / `<h3>` / `<p>` by font size; `<strong>` / `<em>`; `<table>` with `<th>` header rows when `has_header`
- **JSON** — full structured dump of pages, blocks (text + bbox + font info), and tables (cells, has_header, bbox)

## License

Dual-licensed under MIT OR Apache-2.0.