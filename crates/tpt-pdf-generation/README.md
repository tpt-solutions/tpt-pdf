# tpt-pdf-generation

Create PDF files from code, and make existing ones production-ready. This crate
provides a fluent page builder, TrueType font embedding, digital signatures,
PDF/A and PDF/UA conformance checks, preflight reports, watermarks and Bates
numbering. It is built on [`tpt-pdf-core`](../tpt-pdf-core/README.md) and
[`tpt-pdf-intelligence`](../tpt-pdf-intelligence/README.md).

## Overview

There are two kinds of work in this crate:

1. **Authoring.** `PdfBuilder` assembles a document from `PageBuilder` pages.
   Pages hold text, lines, rectangles, images and tables. Fonts can be the
   standard PDF base fonts or TrueType programs embedded with a `ToUnicode` map.
2. **Finishing.** Operations on an existing `PdfDocument`: sign it, check
   conformance, add a structure tree for accessibility, add watermarks or Bates
   numbers, repair missing `ToUnicode` maps, and run preflight checks.

Preflight checks report problems. They do not fix them. Fixes are separate
operations, such as `make_compliant` and `make_accessible`.

## Features

- **Fluent document builder.** `PdfBuilder`, `PageBuilder` and `TableBuilder`
  with page sizes (`PageDimension::A4`, `Letter`, `Legal`, `Custom`), text at a
  position or in flow, lines, rectangles, images (`ImageData::from_rgba`) and
  bordered tables with a `TableStyle`.
- **Document metadata.** `DocumentMetadata` for the `/Info` dictionary, set with
  `PdfBuilder::set_metadata`.
- **Font embedding.** `FontEmbedder` and `embed_true_type` embed a TrueType
  program as Type0 / CIDFontType2 with a FontDescriptor, a FontFile2 stream and
  a `ToUnicode` CMap. `PdfBuilder::add_embedded_ttf` registers one for use.
- **Digital signatures.** `DigitalSigner` writes a detached PKCS#7 signature
  with a real `/ByteRange` and `/Contents`, using ECDSA P-256 and SHA-256.
  `signature_status` reads the signatures already in a file.
- **PDF/A and PDF/UA.** `PdfAValidator` checks conformance and can add the
  `pdfaid` identifier (`make_compliant`). `PdfUAValidator` checks accessibility
  and adds the `pdfuaid` identifier and `MarkInfo` (`make_accessible`).
  Validators return a `ValidationReport` of errors and warnings.
- **Structure trees.** `build_structure_tree` adds a `/StructTreeRoot` for
  tagged PDF.
- **ToUnicode repair.** `add_missing_to_unicode` adds maps to simple fonts
  (Type1, MMType1 and TrueType) that lack one, and returns a `ToUnicodeReport`.
- **Preflight.** `run_preflight` with a `PreflightConfig` returns a
  `PreflightReport` of `PreflightIssue`s, with `is_clean` and `issue_counts`
  helpers.
- **Watermarks and numbering.** `apply_text_watermark` stamps a `Watermark` on
  every page, with text, size and rotation. `apply_bates_numbering` adds
  sequential identifiers.

## Installation

```sh
cargo add tpt-pdf-generation
```

## Quick start

```rust
use tpt_pdf_generation::{
    DigitalSigner, PageBuilder, PageDimension, PdfBuilder, PdfUAValidator, Point, TextStyle,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let page = PageBuilder::new()
        .size(PageDimension::A4)
        .text_at(
            "Hello, tpt-pdf",
            TextStyle { size: 24.0, bold: true, ..TextStyle::default() },
            Point { x: 72.0, y: 720.0 },
        );

    let mut builder = PdfBuilder::new();
    builder.add_page(page);
    let mut doc = builder.build()?;

    // Check accessibility conformance (PDF/UA).
    let report = PdfUAValidator::new().validate(&doc)?;
    let _ = report;

    // Sign with a generated self-signed P-256 certificate.
    let signer = DigitalSigner::self_signed("Jane Doe")?;
    signer.sign_with_byte_range(&mut doc)?;

    let mut file = std::fs::File::create("hello.pdf")?;
    doc.save(&mut file)?;
    Ok(())
}
```

`PdfBuilder::build` returns a `tpt_pdf_core::PdfDocument`, so the same save,
signing and compliance calls apply to built and loaded documents alike.

## Signing

- `DigitalSigner::self_signed(name)` generates a P-256 key and a self-signed
  certificate. This is convenient for development and internal use.
- `DigitalSigner::from_pkcs8(...)` uses your own key and certificate, for
  signatures that chain to a trusted root.
- `sign` and `sign_with_byte_range` write the signature into the document.

A self-signed signature verifies structurally, but its certificate does not
chain to a trusted root, so it does not establish who signed. Use a CA-issued
certificate when the signer's identity matters.

## Modules

| Module | Purpose |
| --- | --- |
| `builder` | `PdfBuilder`, `PageBuilder`, `TableBuilder`, styles and geometry. |
| `embedder`, `font_program` | `FontEmbedder`, `FontProgram`, `embed_true_type`. |
| `signer`, `signatures` | `DigitalSigner`, `X509Certificate`, `signature_status`, `SignatureReport`. |
| `compliance` | `PdfAValidator`, `PdfUAValidator`, `ValidationReport`. |
| `preflight` | `run_preflight`, `PreflightConfig`, `PreflightReport`. |
| `structtree` | `build_structure_tree`. |
| `to_unicode` | `add_missing_to_unicode`, `ToUnicodeReport`. |
| `watermark` | `Watermark`, `apply_text_watermark`, `apply_bates_numbering`. |

The crate re-exports `PdfError` and `PdfResult` from `tpt-pdf-core`. Errors from
this crate are `PdfError::Generation`.

## Limitations

- Conformance checks cover the basic passes. They are not a substitute for a
  full PDF/A or PDF/UA validator, and a passing report does not guarantee
  acceptance by a standards authority.
- Signature verification is structural. It does not build a trust chain.
- Pre-1.0. The API may change between minor versions.

## Documentation

- API reference: [docs.rs/tpt-pdf-generation](https://docs.rs/tpt-pdf-generation),
  or `cargo doc --open -p tpt-pdf-generation`.
- Builder, font and signing guide: [`docs/lib.md`](docs/lib.md).
- Changes: [`CHANGELOG.md`](CHANGELOG.md).

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
