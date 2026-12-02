# tpt-pdf-generation

PDF creation with font embedding, digital signatures, and compliance.

## Overview

`tpt-pdf-generation` provides a high-level document builder for creating new
PDFs from scratch, plus three supporting APIs that the rest of the workspace
builds on top of:

* **`PdfBuilder` / `PageBuilder` / `TableBuilder`** — fluent API for
  assembling pages with text, lines, rectangles, tables, and embedded images.
  Every page gets a `/Resources` dict, image content is emitted as a real
  FlateDecode-encoded XObject, and tables render with cell borders and grid
  lines.
* **Font embedding** — `FontEmbedder` parses a TrueType program and `PdfBuilder`
  lets you register a fully-embedded Type0 / CIDFontType2 / FontDescriptor /
  FontFile2 / ToUnicode hierarchy via `add_embedded_ttf` + `FontProgram`. The
  same subsetter used by `tpt-pdf-intelligence` drives the byte-level TTF
  rebuild, so output PDFs stay small.
  `FontEmbedder::embed_type1` embeds PFB/PFA Type 1 programs as a simple
  `Type1` font with a `FontFile` stream (Length1/2/3), `/Widths` from the
  charstring `hsbw` advances, and an ASCII `ToUnicode` CMap. It does not read
  glyph outlines or validate the font. FontDescriptor metrics for TrueType
  come from the head/hhea/OS2/post tables; StemV is a weight-based estimate.
  Base-14 text width estimates use AFM tables for Helvetica, Times-Roman and
  Courier.
* **Digital signatures** — `DigitalSigner::self_signed` builds a self-signed
  ECDSA-P256 X.509 certificate in DER (no `rcgen`). `sign_with_byte_range`
  writes a detached CMS `SignedData` (signedAttrs with contentType,
  signingTime and messageDigest; sid as IssuerAndSerialNumber; SHA-256;
  ecdsa-with-SHA256) into an ISO 32000-1 §12.8 `Sig` field. The file bytes
  are returned by `last_signed_pdf()`. `verify_bytes(pdf_bytes, doc)` checks
  the digest and the ECDSA signature. It does not validate a trust chain.
* **PDF/A + PDF/UA** — `PdfAValidator::make_compliant` injects XMP metadata
  with `pdfaid:part` / `pdfaid:conformance`. `PdfUAValidator::make_accessible`
  adds `MarkInfo /Marked true` and `pdfuaid:part` to the XMP packet.

## Quick start

```rust
use tpt_pdf_generation::{
    Color, PageBuilder, PageDimension, PdfBuilder, TableBuilder,
};

let mut builder = PdfBuilder::new();
let page = PageBuilder::new()
    .size(PageDimension::A4)
    .text(
        "Hello, World!",
        tpt_pdf_generation::TextStyle {
            font: "F1".to_string(),
            size: 24.0,
            color: Color::black(),
            ..Default::default()
        },
    )
    .table(
        TableBuilder::new(vec!["Col A", "Col B"])
            .row(vec!["1", "2"])
            .row(vec!["3", "4"]),
    );
builder.add_page(page);
let doc = builder.build()?;
doc.save(&mut std::io::stdout())?;
```

## Embedded TrueType fonts

`PdfBuilder::add_embedded_ttf` accepts a [`FontProgram`] (raw TTF bytes + the
glyphs you actually want to expose). Internally it builds the canonical
Type0 → CIDFontType2 → FontDescriptor → FontFile2 hierarchy plus a
`ToUnicode` CMap, so the resulting PDF is searchable and copy-pasteable in
any viewer. Pair it with `FontEmbedder::subset_ttf` to drop unused glyphs:

```rust
use tpt_pdf_generation::{EmbeddedGlyph, FontEmbedder, FontProgram, PdfBuilder};

let bytes = std::fs::read("font.ttf")?;
let mut used = std::collections::HashSet::new();
for c in "Hello".chars() { used.insert(c as u32); }
let subset = FontEmbedder::new().subset_ttf(&bytes, &used)?;

let program = FontProgram {
    font_bytes: subset,
    glyphs: used.iter().enumerate().map(|(i, c)| EmbeddedGlyph {
        gid: (i + 1) as u16,
        unicode: *c,
    }).collect(),
    base_font: "MySubset".to_string(),
};

let mut builder = PdfBuilder::new();
builder.add_embedded_ttf("F2", program);
// … use "F2" in TextStyle.font to render with the embedded font …
```

The low-level `embed_true_type` helper is also exported for callers that
manage their own object IDs.

## Signing a PDF

```rust
use tpt_pdf_generation::{DigitalSigner, PageBuilder, PdfBuilder};

let mut doc = PdfBuilder::new()
    .add_page(PageBuilder::new().text("Signed", Default::default()))
    .build()?;

let signer = DigitalSigner::self_signed("CN=TPT Test")?;
signer.sign_with_byte_range(&mut doc)?;
doc.save(&mut std::io::stdout())?;
```

`sign_with_byte_range` mutates the PDF in place to add an AcroForm signature.
The `Sig` dictionary carries a `/ByteRange [a b c d]` that references the
exact byte ranges used for the SHA-256 hash, and `/Contents <hex>` holds the
PKCS#7 detached signature.

## PDF/A + PDF/UA

```rust
use tpt_pdf_generation::{PdfAConformance, PdfAValidator, PdfUAValidator};

let mut doc = /* … build a document … */;

PdfAValidator::new().make_compliant(&mut doc, PdfAConformance::PdfA2B)?;
let report = PdfAValidator::new().validate(&doc, PdfAConformance::PdfA2B)?;
assert!(report.is_valid, "{:?}", report.errors);

PdfUAValidator::new().make_accessible(&mut doc)?;
let ua_report = PdfUAValidator::new().validate(&doc)?;
```

`make_compliant` adds the `pdfaid` namespace + part/conformance to the XMP
metadata and wires the catalog's `MarkInfo`/`Metadata` references.
`make_accessible` adds `MarkInfo /Marked true` and `pdfuaid:part`. Both are
minimal stubs — full conformance (font embedding rules, color spaces,
structure trees) still requires the caller to construct a conformant
document before invoking them.

## API surface

| Module | Contents |
| --- | --- |
| [`builder`] | `PdfBuilder`, `PageBuilder`, `TableBuilder`, `ImageData`, `Color`, `TextStyle`, `LineStyle`, `ShapeStyle`, `PageDimension` |
| [`compliance`] | `PdfAValidator`, `PdfAConformance`, `PdfUAValidator`, `ValidationReport`, `ValidationError`, `ValidationWarning` |
| [`embedder`] | `FontEmbedder`, `EmbeddedFont` |
| [`font_program`] | `embed_true_type`, `FontProgram`, `EmbeddedGlyph`, `EmbeddedFontObjects` |
| [`signer`] | `DigitalSigner`, `X509Certificate`, `SignatureStatus` |

Errors are surfaced as `tpt_pdf_core::PdfError::Generation(_)` so the
generation crate's `PdfResult<T>` matches the rest of the workspace.

## License

Dual-licensed under MIT OR Apache-2.0.