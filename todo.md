# tpt-pdf — Project Todo

TPT Solutions | Dual-licensed MIT OR Apache-2.0 | Pure-Rust PDF processing stack

Crates: `tpt-pdf-core`, `tpt-pdf-intelligence`, `tpt-pdf-render`, `tpt-pdf-generation`, `tpt-pdf-bindings`, `tpt-pdf-viewer`

---

## Phase 0 — Project Setup & Licensing

- [x] Initialize Cargo workspace with 5 member crates (tpt-pdf-core, tpt-pdf-intelligence, tpt-pdf-render, tpt-pdf-generation, tpt-pdf-viewer)
- [x] Add `LICENSE-MIT` and `LICENSE-APACHE` files, copyright TPT Solutions
- [x] Set `license = "MIT OR Apache-2.0"` and author/repo metadata in every crate's Cargo.toml
- [x] Create `deny.toml` dependency license allowlist (MIT, 0BSD, Zlib, Unicode-DFS-2016 — Apache-2.0-*only* crates excluded; dual-licensed MIT/Apache-2.0 deps are fine since they can be taken under MIT), deny GPL-3.0/AGPL-3.0
- [x] Set up CI (cargo build, test, clippy, fmt, `cargo deny check licenses`)
- [x] Write root `README.md` (mission, architecture overview, crate summary, licensing)
- [x] Establish per-crate test/doc scaffolding conventions

## Phase 1 — Core Foundation (`tpt-pdf-core`) — Months 1-3

- [ ] PDF object model (PdfDocument, Page, PdfObject, Stream, Filter) — core enums exist (`object.rs`), but several supporting types (`Annotation`, `ColorSpace`, `PropertiesDict`, `PagesRef`) are empty stubs and the model leans on `Option<lopdf::Document>` rather than being self-contained
- [ ] Cross-reference table parsing — delegated entirely to `lopdf::Document::load`; no native xref parser
- [ ] Compression support (FlateDecode, LZW, ASCII85) — FlateDecode + ASCII85/AsciiHex done and tested in `compression.rs`; `Filter::LzwDecode` returns `Unsupported`
- [ ] Basic encryption/decryption (RC4, AES) — `encryption.rs::decrypt_document`/`encrypt_document` are both `todo!()`, no aes/rc4 deps yet
- [x] Integration with lopdf
- [ ] Core API: `load`, `load_from_file`, `save`, `page_count`, `get_page`, `catalog` — all present, but `get_page()`/`extract_resource_dictionary` treats spec-optional `/Resources` as mandatory, breaking on pages without it (this is what fails the `tpt-pdf-generation` round-trip test below)
- [x] Tests: load/parse/save round-trip — `can_round_trip_pdf` passes; note `can_load_and_save_pdf` actually exercises a failure path, not a success round-trip
- [ ] Docs: tpt-pdf-core API docs
- [ ] **Milestone:** Can load, parse, and save any PDF file — blocked by LZW/JBIG2/JPX/encryption gaps and the `/Resources`-required bug

## Phase 2 — Content Intelligence (`tpt-pdf-intelligence`) — Months 4-6

- [x] Content stream parser (PdfOperator AST, `parse_content_stream`) — `content_stream.rs` tokenizer + `parse_tokens` cover text/path/color/xobject/marked-content ops; caveat: `TJ` only pops a single `String`, doesn't model the full mixed string/number array
- [ ] Layout-aware text extraction (TextExtractor, reading order, column detection) — `ReadingOrder` sort works; `detect_columns` is just a sort by `x1` (no real clustering), and block bounding boxes use a hardcoded `x2 = x1 + 100.0` rather than measured width
- [ ] Algorithmic table detection (TableDetector) — `detector.rs` groups blocks into rows by y-proximity but emits one `Table` per row instead of merging aligned rows; row-grouping placeholder, not real table detection
- [ ] Font subsetting (FontSubsetter) — `collect_used_glyphs` works; `subset_ttf` is `todo!()`
- [x] Format conversion (PDF → Markdown/HTML/JSON/text) — `FormatConverter` implements all four via `TextExtractor`; markdown/HTML logic is simplistic (line-trim/join, basic entity escaping) but functional
- [ ] Tests: extraction accuracy on sample PDFs — only test is a placeholder (`assert!(true, ...)`)
- [ ] Docs: tpt-pdf-intelligence API docs
- [ ] **Milestone:** Can extract structured text and tables from PDFs — basic text extraction works; table detection too naive for real documents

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

- [ ] Document builder API (PdfBuilder, PageBuilder, TableBuilder) — `PdfBuilder`/`PageBuilder` produce real lopdf-backed docs with text/line/rect content, but `ContentElement::Image` emits a bare `cm` with no XObject, `TableBuilder` output is a literal `% Table rendering not yet implemented` comment, and generated pages never get a `/Resources` dict (see the core bug noted above)
- [ ] Font embedding and subsetting (FontEmbedder: TTF/Type1/CID) — `embed_ttf`/`embed_type1`/`embed_cid_font`/`subset_ttf` all `todo!()`
- [ ] Digital signatures (DigitalSigner, PKCS#7, SHA-256) — `signer.rs::sign`/`verify` both `todo!()` (rcgen/x509-cert deps present but unused)
- [ ] PDF/A compliance (PdfAValidator: validate + make_compliant) — both `todo!()`
- [ ] PDF/UA compliance (PdfUAValidator, accessibility tagging) — both `todo!()`
- [ ] Tests: generated-PDF conformance validation — the one test, `can_build_pdf`, currently **fails** (`extract_resource_dictionary` errors on the missing `/Resources` key); no PDF/A or PDF/UA conformance tests exist
- [ ] Docs: tpt-pdf-generation API docs
- [ ] **Milestone:** Can create production-quality PDFs from scratch — font embedding/signing/PDF-A/PDF-UA unimplemented and the one integration test fails

## Phase 8 — Language Bindings (`tpt-pdf-bindings`) — Months 22-24

- [ ] C ABI crate (`tpt-pdf-capi`): `extern "C"` wrapper over `tpt-pdf-core`/`-intelligence`/`-render`/`-generation` using opaque handle structs (e.g. `TptPdfDocument*`) for all public types
- [ ] Error handling across the FFI boundary (error-code return values + `tpt_pdf_last_error_message()`-style accessor; no panics/unwinds across `extern "C"`)
- [ ] Explicit alloc/free pairs for every handle and buffer returned to C callers (no implicit Rust-side drops across the boundary)
- [ ] `cbindgen` config + generated `tpt_pdf.h` header, checked for staleness in CI
- [ ] Build as both `cdylib` and `staticlib`; verify linking from a minimal C smoke-test program
- [ ] C++ header-only RAII wrapper (`tpt_pdf.hpp`) over the C ABI — idiomatic classes/exceptions instead of raw handles, no separate build/packaging story
- [ ] Python package wrapping the C ABI via `ctypes`/`cffi` (not PyO3), covering load/save, text/table extraction, render-to-bitmap, and document-building APIs
- [ ] Node.js package via `napi-rs`, covering the same API surface with native `Buffer`/Promise support
- [ ] Packaging: prebuilt wheels (Python, via `cibuildwheel`) and prebuilt native modules (Node, via `napi-rs` CLI) per-platform, published to PyPI/npm
- [ ] Tests: C smoke tests against the header, Python test suite against the wheel, Node test suite against the npm package, round-trip parity checks against the native Rust API
- [ ] Docs: C/C++ API reference (from header/doc comments), Python and Node API docs/README with install + quickstart
- [ ] Backlog note (not scheduled): Go (`cgo`) and Java/JVM (JNI/Panama) bindings are viable on-demand later against the same C ABI, deferred for now due to higher build/runtime complexity relative to current demand
- [ ] **Milestone:** A PDF can be loaded, text/tables extracted, and a new PDF generated from C, C++, Python, and Node.js without touching Rust

## Phase 9 — Print Production — Months 25-27

- [ ] PostScript output target (PostScriptRenderTarget)
- [ ] High-DPI rendering (HighDpiRenderTarget, 300/600 DPI)
- [ ] Print marks and bleeds
- [ ] Color separation
- [ ] Tests: print-output validation
- [ ] Docs: print production guide
- [ ] **Milestone:** Can send PDFs directly to printers with correct output

## Phase 10 — Viewer Application (`tpt-pdf-viewer`) — Months 28-30

### 10.0 Foundational (blocks everything else)

- [x] Fix `wgpu` version pin (now `"22"`, resolves) and confirm `cargo check -p tpt-pdf-viewer` builds — builds clean
- [x] Create missing `app.rs`, `interactive.rs`, `form.rs` — now exist on disk, but their logic (`PdfViewer::new`/`run`, zoom/search/annotations, `FormFiller`) is entirely `todo!()` stubs; real implementation still tracked under 10.1+
- [x] Add a `main.rs` / `[[bin]]` target — exists now
- [ ] Share one `PdfError`/`PdfResult` type instead of each crate (core/render/intelligence/viewer) redefining its own
- [ ] Add `tpt-pdf-generation` dependency once save/export features (annotations, redaction, page ops) need it

### 10.1 Minimum viable viewing experience

- [ ] Open file (CLI arg + native file-open dialog, e.g. `rfd`) and render page 1
- [ ] Page navigation: next/prev, jump-to-page, page count
- [ ] Zoom in/out/fit-width/fit-page, pan (drag + scroll)
- [ ] Continuous-scroll and single-page display modes
- [ ] Window resize handling that re-flows current page
- [ ] Surface load/render errors to the user (`PdfError::Viewer` exists but nothing displays it)

### 10.2 Navigation & wayfinding

- [ ] Outline/bookmarks panel (read the PDF's own `/Outlines` tree)
- [ ] Thumbnail sidebar
- [ ] Text search with match highlighting + next/prev navigation
- [ ] Clickable hyperlinks and internal GoTo links
- [ ] Back/forward history for link jumps

### 10.3 Interactivity & annotation

- [ ] Text selection and copy-to-clipboard (needs glyph-to-text mapping)
- [ ] Annotations: highlight (multi-color, adjustable multiply-blend opacity so text stays legible), underline, squiggly underline (spell-check style), strikethrough, free-text notes — persisted back into the PDF
- [ ] Freehand/ink drawing tool (pen, adjustable color/width) for stylus/touch markup, plus an eraser for ink annotations
- [ ] Shape/symbol annotations: line, arrow, rectangle, oval, polygon, cloud (revision cloud), speech/callout bubble
- [ ] Stamp library (Approved/Draft/Confidential/Void/Reviewed, etc.) plus custom stamps from a user image
- [ ] Comment/review panel: sidebar listing every annotation/comment, jump-to-location on click, reply threads, mark-resolved status, filter by author/type; track author + timestamp per comment
- [ ] Text block / "typewriter" tool (free-form text placed anywhere on a page)
- [ ] Visual signatures (drawn/typed/image stamp) — distinct from cryptographic signing
- [ ] Form filling (`FormFiller`, `FormField` variants) — text/checkbox/radio/dropdown with tab order
- [ ] Digital signature status indicator (valid/invalid/unsigned)
- [ ] Print support (feeds into Phase 9)

### 10.4 Performance & rendering architecture

- [ ] Async/background page rendering (never block UI thread)
- [ ] Page-level render cache with eviction
- [ ] Prefetch adjacent pages while idle
- [ ] Tiled/incremental rendering at high zoom
- [ ] Lazy page loading for large documents (memory ceiling strategy)

### 10.5 Accessibility & polish

- [ ] Full keyboard navigation (arrows, PgUp/Dn, Home/End, Ctrl+F, zoom shortcuts)
- [ ] Screen-reader / accessibility tree support (ties into Phase 7 PDF/UA)
- [ ] Dark mode / night page-inversion
- [ ] Presentation/fullscreen mode
- [ ] Multi-document (tabs/windows) + recent-files list
- [ ] Drag-and-drop file opening

### 10.6 Power features

- [ ] Table → spreadsheet export (CSV/XLSX) from `TableDetector` output, with grid-overlay preview
- [ ] Manual measurement (click-to-measure with user-set scale/calibration; persist calibration per-document; imperial/metric)
- [ ] Auto/vector-snapped measurement + area/perimeter tools (needs vector geometry exposed by `tpt-pdf-render`, not just rasterized bitmaps)
- [ ] Page organizer: reorder/rotate/delete/insert/extract/merge/split via thumbnails
- [ ] Real redaction (removes underlying content, not just an overlay) with a pre-save coverage check
- [ ] Watermarking / stamping, incl. Bates numbering for legal/discovery
- [ ] File-size optimization (recompress/downsample/strip unused objects) with before/after preview
- [ ] Metadata editor (title/author/keywords/XMP)
- [ ] Scanned-page text: local OCR binding (e.g. Tesseract) **and/or** optional MCP integration to hand page images to a connected AI model for parsing — pluggable/opt-in so the core viewer stays offline-capable
- [ ] Pattern/field extraction (regex or labeled-value rules) to CSV, single-file or batch
- [ ] Batch mode for the above operations across a folder of PDFs
- [ ] OCG (layer) visibility toggle
- [ ] Revision overlay/compare between two versions of a drawing
- [ ] Color identifier / eyedropper (RGB/CMYK/hex/spot-color name)
- [ ] Font identification for selected text (embedded font name; reuse embedded subset glyphs; standard-14/metric-compatible fallback; true visual-similarity matching for non-embedded fonts is a stretch goal, likely via an existing matcher rather than in-house)
- [ ] In-viewer cryptographic signature creation (local cert/PKCS#12)
- [ ] Print/production preflight checks (missing fonts, non-CMYK in print docs, low-res images)
- [ ] PDF/A / PDF/UA compliance report action (wraps Phase 7 validators)

### 10.7 Collaboration & modern-viewer expectations

- [ ] Full undo/redo across all edit operations, plus autosave and crash recovery
- [ ] Open-password protection UI: set/remove the password required to *open* a file (surfaces `tpt-pdf-core`'s encryption module). No permission-restriction UI (disallow printing/copying/editing) — those PDF permission flags are advisory only and unenforceable once a viewer has decrypted and rendered the page, so building UI around them would be security theater
- [ ] General document compare: text/visual diff between two arbitrary PDFs with redline-style output (distinct from the CAD-specific revision overlay in 10.6, which overlays drawings rather than diffing text)
- [ ] Document-library conveniences: recent files, favorites/tags, folders, search across multiple documents (not just the open one)
- [ ] "Flatten and export": save a copy with annotations baked into the page content, for sharing a final reviewed version
- [ ] Send-to-sign workflow: request a signature from someone else, vs. self-signing only
- [ ] Reflow/immersive single-column reading view, useful for accessibility and small screens
- No cloud storage integration — stays a local-file tool; explicitly out of scope

### 10.8 Tests & docs

- [ ] Decide UI test approach (winit headless testing, screenshot-diffing, or a scripting harness) before building features
- [ ] Example PDFs / fixtures covering encrypted, malformed, huge, vector-heavy, form-heavy documents
- [ ] Docs: viewer user guide, kept in sync with shipped (not aspirational) features
- [ ] **Milestone:** Complete, standalone PDF viewer application

**Suggested sequencing:** 10.0 → 10.1 (gated on `tpt-pdf-render` rasterizing something) → 10.2 → 10.3 → 10.4 → 10.5 → 10.6 (gated on table detection / OCG parsing / vector geometry from lower layers) → 10.7 → 10.8 throughout. Some 10.6/10.7 items are cheap once `tpt-pdf-generation` exists (metadata, watermarking, page reorder, flatten-export); others (OCR/MCP parsing, revision-overlay compare, pattern extraction, document compare) are substantial sub-projects deserving their own planning pass.

## Ongoing / Release

- [ ] Continuous `cargo deny check licenses` compliance
- [ ] Track success metrics:
  - [ ] 100% pass rate on PDF specification test suites
  - [ ] Render a 100-page PDF in < 2 seconds on modern hardware
  - [ ] Successfully render 95% of PDFs from real-world sources
  - [ ] Complete coverage of PDF 1.7 specification (ISO 32000-1)
  - [ ] Zero GPL/AGPL or Apache-only (non-dual-licensed) dependencies in the entire dependency tree
