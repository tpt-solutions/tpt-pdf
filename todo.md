# tpt-pdf — Project Todo

TPT Solutions | Dual-licensed MIT OR Apache-2.0 | Pure-Rust PDF processing stack

Crates: `tpt-pdf-core`, `tpt-pdf-intelligence`, `tpt-pdf-render`, `tpt-pdf-generation`, `tpt-pdf-viewer`

---

## Phase 0 — Project Setup & Licensing

- [ ] Initialize Cargo workspace with 5 member crates (tpt-pdf-core, tpt-pdf-intelligence, tpt-pdf-render, tpt-pdf-generation, tpt-pdf-viewer)
- [ ] Add `LICENSE-MIT` and `LICENSE-APACHE` files, copyright TPT Solutions
- [ ] Set `license = "MIT OR Apache-2.0"` and author/repo metadata in every crate's Cargo.toml
- [ ] Create `deny.toml` dependency license allowlist (MIT, 0BSD, Zlib, Unicode-DFS-2016 — Apache-2.0-*only* crates excluded; dual-licensed MIT/Apache-2.0 deps are fine since they can be taken under MIT), deny GPL-3.0/AGPL-3.0
- [ ] Set up CI (cargo build, test, clippy, fmt, `cargo deny check licenses`)
- [ ] Write root `README.md` (mission, architecture overview, crate summary, licensing)
- [ ] Establish per-crate test/doc scaffolding conventions

## Phase 1 — Core Foundation (`tpt-pdf-core`) — Months 1-3

- [ ] PDF object model (PdfDocument, Page, PdfObject, Stream, Filter)
- [ ] Cross-reference table parsing
- [ ] Compression support (FlateDecode, LZW, ASCII85)
- [ ] Basic encryption/decryption (RC4, AES)
- [ ] Integration with lopdf
- [ ] Core API: `load`, `load_from_file`, `save`, `page_count`, `get_page`, `catalog`
- [ ] Tests: load/parse/save round-trip
- [ ] Docs: tpt-pdf-core API docs
- [ ] **Milestone:** Can load, parse, and save any PDF file

## Phase 2 — Content Intelligence (`tpt-pdf-intelligence`) — Months 4-6

- [ ] Content stream parser (PdfOperator AST, `parse_content_stream`)
- [ ] Layout-aware text extraction (TextExtractor, reading order, column detection)
- [ ] Algorithmic table detection (TableDetector)
- [ ] Font subsetting (FontSubsetter)
- [ ] Format conversion (PDF → Markdown/HTML/JSON/text)
- [ ] Tests: extraction accuracy on sample PDFs
- [ ] Docs: tpt-pdf-intelligence API docs
- [ ] **Milestone:** Can extract structured text and tables from PDFs

## Phase 3 — Basic Rendering (`tpt-pdf-render`) — Months 7-9

- [ ] Operator execution engine (OperatorExecutor, GraphicsState, RenderingContext)
- [ ] Basic font rendering (TrueType, no hinting)
- [ ] Simple color spaces (DeviceRGB, DeviceGray)
- [ ] JPEG image decoding
- [ ] Render to bitmap (PageRenderer, BitmapRenderTarget)
- [ ] Tests: reference-image rendering checks
- [ ] Docs: rendering pipeline overview
- [ ] **Milestone:** Can render simple PDFs to PNG images

## Phase 4 — Advanced Graphics — Months 10-12

- [ ] Path tessellation (lyon) and rasterization (tiny-skia)
- [ ] Transparency groups and blend modes
- [ ] Patterns and gradients
- [ ] Clipping paths
- [ ] Anti-aliasing
- [ ] Tests: complex vector graphics regression suite
- [ ] Docs: update rendering architecture docs
- [ ] **Milestone:** Can render PDFs with complex vector graphics

## Phase 5 — Font Rendering Excellence — Months 13-15

- [ ] TrueType hinting (Slight/Medium/Full)
- [ ] Subpixel rendering (Rgb/Bgr/Vrgb/Vbgr)
- [ ] Type 1 and CIDFont support
- [ ] Font subsetting integrated into render pipeline
- [ ] Tests: pixel-diff tests across sizes and hinting modes
- [ ] Docs: font rendering pipeline docs
- [ ] **Milestone:** Pixel-perfect text rendering at all sizes

## Phase 6 — Advanced Color & Images — Months 16-18

- [ ] ICC profile parsing and color conversion
- [ ] CMYK and spot color support (Separation, DeviceN)
- [ ] JPEG2000 decoding
- [ ] JBIG2 decoding
- [ ] CCITT fax decoding
- [ ] Tests: color-space conversion accuracy
- [ ] Docs: color management docs
- [ ] **Milestone:** Can render print-ready PDFs with complex color spaces

## Phase 7 — PDF Generation (`tpt-pdf-generation`) — Months 19-21

- [ ] Document builder API (PdfBuilder, PageBuilder, TableBuilder)
- [ ] Font embedding and subsetting (FontEmbedder: TTF/Type1/CID)
- [ ] Digital signatures (DigitalSigner, PKCS#7, SHA-256)
- [ ] PDF/A compliance (PdfAValidator: validate + make_compliant)
- [ ] PDF/UA compliance (PdfUAValidator, accessibility tagging)
- [ ] Tests: generated-PDF conformance validation
- [ ] Docs: tpt-pdf-generation API docs
- [ ] **Milestone:** Can create production-quality PDFs from scratch

## Phase 8 — Print Production — Months 22-24

- [ ] PostScript output target (PostScriptRenderTarget)
- [ ] High-DPI rendering (HighDpiRenderTarget, 300/600 DPI)
- [ ] Print marks and bleeds
- [ ] Color separation
- [ ] Tests: print-output validation
- [ ] Docs: print production guide
- [ ] **Milestone:** Can send PDFs directly to printers with correct output

## Phase 9 — Viewer Application (`tpt-pdf-viewer`) — Months 25-27

- [ ] Window management (winit) + GPU-accelerated rendering (wgpu)
- [ ] Interactive features: zoom, pan, search, bookmarks
- [ ] Annotations (highlight, underline, note)
- [ ] Form filling (FormFiller, FormField variants)
- [ ] Tests: automated UI smoke tests
- [ ] Docs: viewer user guide
- [ ] **Milestone:** Complete, standalone PDF viewer application

## Ongoing / Release

- [ ] Continuous `cargo deny check licenses` compliance
- [ ] Track success metrics:
  - [ ] 100% pass rate on PDF specification test suites
  - [ ] Render a 100-page PDF in < 2 seconds on modern hardware
  - [ ] Successfully render 95% of PDFs from real-world sources
  - [ ] Complete coverage of PDF 1.7 specification (ISO 32000-1)
  - [ ] Zero GPL/AGPL or Apache-only (non-dual-licensed) dependencies in the entire dependency tree
