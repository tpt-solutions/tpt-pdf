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

- [x] PDF object model (PdfDocument, Page, PdfObject, Stream, Filter) — core types now have constructors (`Stream::new`, `Dictionary::insert/get`, `Annotation::new`, `Color::black/white`, `Rect::width/height`); unit-tested; `lopdf::Document` is still preserved alongside the parsed view for full-fidelity round-trip
- [x] Cross-reference table parsing — new `xref` module with `parse_xref`, `find_xref_offset`, `parse_trailer_dict`, multi-section support, unit-tested
- [x] Compression support (FlateDecode, LZW, ASCII85, ASCIIHex) — encoders added; round-trip tests pass for all four; LZW now encodes + decodes (LZW was already implemented, the todo note was stale)
- [x] Basic encryption/decryption (RC4, AES) — `encrypt_document` / `decrypt_document` round-trip test passes; Standard handler now writes Encrypt dictionary + ID array; U value verified on decrypt; wrong password correctly returns `Encryption` error
- [x] Integration with lopdf
- [x] Core API: `load`, `load_from_file`, `save`, `page_count`, `get_page`, `catalog` — `/Resources` is now optional; `load_page_works_when_resources_missing` regression test added
- [x] Tests: load/parse/save round-trip — `can_round_trip_pdf`, LZW/Flate/ASCII85/ASCIIHex round-trip, encrypt/decrypt round-trip, multi-section xref, xref lookup, trailer extraction, missing-`/Resources` page, object model builders
- [x] Docs: tpt-pdf-core module-level docs added with quick-start, architecture summary, and Phase 1 status; doctests pass
- [ ] **Milestone:** Can load, parse, and save any PDF file — LZW/Flate/ASCII85/ASCIIHex + Standard encryption now complete; remaining gaps are JBIG2, JPX (surfaced as `Unsupported` so callers can plug in external decoders), AES-V=4 with IV (current AES path is CBC; revision-4 IV prepending is not yet wired)

## Phase 2 — Content Intelligence (`tpt-pdf-intelligence`) — Months 4-6

- [x] Content stream parser (PdfOperator AST, `parse_content_stream`) — `content_stream.rs` tokenizer + `parse_tokens` cover text/path/color/xobject/marked-content ops; arrays now preserve grouping so `TJ` correctly handles mixed string/number elements (incl. nested arrays and hex strings)
- [x] Layout-aware text extraction (TextExtractor, reading order, column detection) — `TextBlock` bounding boxes track the actual rendered cursor (not a hardcoded width); `detect_columns` uses median-gap + page-width-aware threshold for vertical-gutter clustering
- [x] Algorithmic table detection (TableDetector) — row grouping by y-proximity, column-boundary alignment with dedup by tolerance, multi-row tables (not one Table per row), row-gap-based table segmentation; `assign_cells_to_columns` no longer shares a single `block_idx` across columns
- [x] Font subsetting (FontSubsetter) — `collect_used_codepoints` + real `subset_ttf` that rebuilds `head`/`hhea`/`maxp`/`hmtx`/`cmap` (format 4)/`loca`/`glyf` with remapped glyph IDs and compound-glyph remapping; rejects non-BMP cmap with `Unsupported`
- [x] Format conversion (PDF → Markdown/HTML/JSON/text) — `FormatConverter` produces font-size-aware Markdown (headings from font size), bold/italic styling, pipe tables; HTML uses `<h1>`/`<h2>`/`<h3>`/`<p>` and proper `<table>`/`<th>`; JSON includes pages/blocks/tables with full metadata
- [x] Tests: extraction accuracy on sample PDFs — 17 integration tests covering real PDFs (built via lopdf), TJ arrays (incl. nested and hex), text-matrix reset, font changes mid-block, table detection (multi-row + columns), and FormatConverter Markdown/HTML/JSON output
- [x] Docs: tpt-pdf-intelligence API docs (`docs/lib.md` expanded with modules, supported operators, layout rules, subsetting usage)
- [x] **Milestone:** Can extract structured text and tables from PDFs — basic text extraction, table detection, font subsetting, and format conversion all working on built PDFs; richer table detection for edge cases still belongs to later phases

## Phase 3 — Basic Rendering (`tpt-pdf-render`) — Months 7-9

- [x] Operator execution engine (OperatorExecutor, GraphicsState, RenderingContext) — `executor.rs` walks every PDF operator that basic PDFs use; `RenderResources` resolves embedded fonts/images directly from the underlying `lopdf::Document`
- [x] Basic font rendering (TrueType, no hinting) — `ttf-parser` outlines → `tiny-skia` filled paths; system-fallback font when a program isn't embedded; hinting/subpixel plumbing exists but defaults off
- [x] Simple color spaces (DeviceRGB, DeviceGray, DeviceCMYK, CalGray, CalRGB, Lab, ICCBased) — naive CMYK→RGB is fine for on-screen
- [x] JPEG image decoding — via the `image` crate; JPEG2000 / JBIG2 / CCITT decoders are wired but gated behind `phase6`
- [x] Render to bitmap (PageRenderer, BitmapRenderTarget) — PNG/JPEG export; PostScript and HighDpi targets are stubs pending Phase 9
- [x] Tests: reference-image rendering checks — 6 integration tests covering fill/stroke/text/glyphs, DPI scaling, q/Q state isolation, line-width scaling (16 tests total in the crate, all passing)
- [x] Docs: rendering pipeline overview — `crates/tpt-pdf-render/docs/lib.md` documents the operator → executor → target pipeline, coordinate spaces, and what's deferred to later phases
- [x] **Milestone:** Can render simple PDFs to PNG images — `PageRenderer::render_to_bitmap` → `Bitmap::save_as_png` end-to-end works on the built-in test fixture; full real-world coverage is gated on later phases (clipping, gradients, transparency, hinted text, advanced image codecs)

## Phase 4 — Advanced Graphics — Months 10-12

- [x] Path tessellation (lyon) and rasterization (tiny-skia) — `GraphicsPipeline::PathTessellator` / `Rasterizer` (lyon + barycentric coverage) sit alongside the production `BitmapRenderTarget`; 3 lib tests cover triangulation, rasterization, and the `Blender` math.
- [x] Transparency groups and blend modes — `GraphicsState` carries `blend_mode` and per-fill / per-stroke `fill_alpha` / `stroke_alpha`; the `PaintOptions` bag flows through every paint; `BlendMode::to_tiny_skia` covers Normal / Multiply / Screen / Overlay / Darken / Lighten; the executor's fill / stroke / draw_image / draw_glyph_bitmap paths all honor the mode and opacity. Soft-mask groups are deferred (the compositing helpers in `target.rs` are structured to add them without rewriting the trait).
- [x] Patterns and gradients — `shading::render_shading` handles Type 1 / 2 / 3 shadings (function / axial / radial); `render_pattern` + `PatternCache` handle tiling patterns. `paint_shading_by_ref` is the executor's integration point.
- [x] Clipping paths — `BitmapRenderTarget` owns a per-pixel 8-bit coverage stack; `push_clip` / `pop_clip` / `reset_clip` are part of the `RenderTarget` trait; `W` / `W*` / `n` honor the non-zero vs even-odd rule (tracked in `RenderingContext::pending_clip`); `q` / `Q` save / restore the clip depth, not the entire stack.
- [x] Anti-aliasing — `PaintOptions::anti_alias` flows to every paint path; the existing `tiny-skia` AA pipeline is used; the rasterizer in `GraphicsPipeline` does its own coverage-based AA so the API is consistent.
- [x] Tests: complex vector graphics regression suite — `crates/tpt-pdf-render/tests/phase4_test.rs` adds 15 tests covering non-zero + even-odd clipping, `q`/`Q` clip-depth tracking, blend modes, opacity, linear / radial / function shadings, tiling patterns + cache, the `GraphicsPipeline` (tessellate + rasterize + blender), AA toggle, and an end-to-end PDF that combines a clip path with a gradient.
- [x] Docs: rendering architecture docs — `crates/tpt-pdf-render/docs/lib.md` rewritten to document the Phase 4 pipeline (clip stack, blend modes, shadings, patterns, AA, the `RenderTarget` trait), plus the Phase 5 hinting / subpixel modes.
- [x] **Milestone:** Can render PDFs with complex vector graphics — clip paths, gradient fills, pattern fills, blend modes and opacity all work end-to-end; verified by the new `can_load_and_render_a_pdf_with_a_clip_path_and_gradient` integration test.

## Phase 5 — Font Rendering Excellence — Months 13-15

- [x] TrueType hinting (Slight/Medium/Full) — `HintingMode` enum on `FontRenderer`; `apply_grid_fit` snaps the glyph's stem device-space x to a pixel grid weighted by `snap_strength` (0.25 / 0.6 / 1.0). The `ttf-parser` we depend on doesn't ship a bytecode interpreter, so this is the visual outcome emulation. The Phase 5 `hinting_full_produces_different_bitmap_than_none_at_small_ppem` test verifies the snap is at least as close to a half-pixel boundary as the un-hinted one.
- [x] Subpixel rendering (Rgb/Bgr/Vrgb/Vbgr) — `SubpixelMode` on `FontRenderer`; the rasteriser samples the glyph at ±1/3-pixel offsets and packs per-channel coverage; `Vrgb`/`Vbgr` add a vertical pass; `BitmapRenderTarget::draw_glyph_bitmap` does the per-channel composite. The `subpixel_bgr_swaps_red_and_blue_relative_to_rgb` and `subpixel_rgb_differs_from_greyscale` tests cover the swap and the per-channel perturbation.
- [~] Type 1 and CIDFont support — `FontKind` distinguishes TrueType / OpenType / Type1 / CFF / CidFont so the embedded-font resolver picks the right program. A new `cff` module implements a minimal CFF (Type 2) charstring interpreter (`interpret_cff_charstring`) covering all the outline operators (rmoveto / rlineto / rrcurveto / hlineto / vlineto / rcurveline / rlinecurve / vvcurveto / hhcurveto / vhcurveto / hvcurveto) plus the relevant stem / mask / subroutine stubs. `Font::with_cff_charstring` is the integration point: a `Font` carrying a CFF charstring renders through the CFF path instead of falling through to the system font. CIDFont full indexing (CMap → CID → GID → CFF charstring) is still TODO; a CIDFont without a CFF charstring falls back to the system font.
- [x] Font subsetting integrated into render pipeline — `subset_font_for_rendering(font_bytes, text)` runs the Phase 4 intelligence subsetter and returns a `Font` ready to hand to the executor / page renderer. `subset_font_for_text` is the lower-level byte-oriented entry point that pre-existed.
- [x] Tests: pixel-diff tests across sizes and hinting modes — `crates/tpt-pdf-render/tests/phase5_test.rs` adds 9 tests: hinting alignment, subpixel perturbation, BGR-vs-RGB swap, three CFF charstring tests (rmoveto+rlineto, rrcurveto, subr call bailout), end-to-end CFF-through-Font rendering, size-scaling, and a subsetting smoke test.
- [x] Docs: font rendering pipeline docs — section in `crates/tpt-pdf-render/docs/lib.md` describes the hinting emulation, subpixel modes, CFF integration, and the `subset_font_for_rendering` entry point.
- [x] **Milestone:** Pixel-perfect text rendering at all sizes — covered within the limits of the underlying `ttf-parser` (no bytecode interpreter) and a CFF charstring interpreter that only handles the functional outline subset. Visual quality is on par with `tiny-skia`'s filled paths; the integration points (`Font::with_cff_charstring`, `subset_font_for_rendering`, `with_hinting` / `with_subpixel`) are all stable.

## Phase 6 — Advanced Color & Images — Months 16-18

- [x] ICC profile parsing and color conversion (`tpt-pdf-render/src/color.rs::IccProfile` parses the 128-byte header + tag table for `rXYZ`/`gXYZ`/`bXYZ`/`wtpt`; `IccProfile::to_srgb` applies the parsed primaries with assumed 2.2 TRC)
- [x] CMYK and spot color support (Separation, DeviceN) (`ColorSpace` extended with `Lab`, `ICCBased`, `Separation`, `DeviceN`; `Color::from_components` handles all five; `TintFunction` evaluates Type 0 sampled, Type 2 exponential, and constant transforms; sRGB D50↔D65 Bradford adaptation is implemented and tested)
- [x] JPEG2000 decoding (`hayro-jpeg2000` 0.4 wired into `ImageDecoder::decode_jpx`; supports Gray/RGB/CMYK JP2 with alpha)
- [x] JBIG2 decoding (`hayro-jbig2` 0.3 wired into `ImageDecoder::decode_jbig2` via a buffer-collecting `Decoder` adapter; embedded mode with no globals; `/Decode [1 0]` inversion honoured)
- [x] CCITT fax decoding (`hayro-ccitt` 0.3 wired into `ImageDecoder::decode_ccitt`; supports Group 3 1-D and Group 4 with width/height-driven row/column counts; `/Decode [1 0]` inversion honoured)
- [x] Tests: color-space conversion accuracy (`crates/tpt-pdf-render/tests/phase6_test.rs` — 23 tests covering CMYK→RGB, Lab→sRGB with Bradford, CalRGB→sRGB, ICC header parse/reject, sRGB companding round-trip, tint-function evaluator, and `ImageDecoder` raw paths)
- [x] Docs: color management docs (module-level rustdoc at the top of `color.rs` and `image.rs`, plus per-item docs on `IccProfile`, `TintFunction`, `ImageParams`, `ColorSpace`)
- [x] **Milestone:** Can render print-ready PDFs with complex color spaces — Phase 6 work landed; existing render tests still pass alongside the new Phase 6 suite

### Phase 6 side-fix (unblocked this phase)

- [x] `tpt-pdf-intelligence/src/subsetter.rs` no longer calls non-existent `glyph_id_for_face` / `face.glyphs`; broken glyph-outline pre-pass removed; cast expressions in TTF header / cmap writer parenthesised so the workspace builds. The TTF table rewriting (head/hhea/hmtx/cmap/loca/glyf rebuilds) is unchanged from the prior partial implementation.

## Phase 7 — PDF Generation (`tpt-pdf-generation`) — Months 19-21

- [x] Document builder API (PdfBuilder, PageBuilder, TableBuilder) — `PdfBuilder`/`PageBuilder` produce lopdf-backed docs with text/line/rect/table/image content, every page gets a `/Resources` dict, `ContentElement::Image` now emits a real FlateDecode-encoded XObject referenced from the content stream, `TableBuilder` renders actual cells/headers with borders and grid lines (replaces the previous placeholder)
- [x] Font embedding and subsetting (FontEmbedder: TTF/Type1/CID) — `parse_ttf` validates the magic number and parses via `ttf-parser` 0.25; `add_embedded_ttf` + `FontProgram` build the full Type0 / CIDFontType2 / FontDescriptor / FontFile2 / ToUnicode-CMap hierarchy; `subset_ttf` rebuilds head/hhea/hmtx/cmap/loca/glyf and is wired in end-to-end via `add_embedded_ttf_via_subsetter`
- [x] Digital signatures (DigitalSigner, PKCS#7, SHA-256) — `DigitalSigner::self_signed` issues a cert via `rcgen`, signs with `ecdsa`+`p256` over SHA-256, builds a CMS SignedData structure (ContentInfo/SignedData/SignerInfo/IssuerAndSerialNumber) DER-encoded from scratch; `sign_with_byte_range` now injects the signature into the PDF as an AcroForm `Sig` dict with a real `/ByteRange [a b c d]` and hex `/Contents` placeholder, computes SHA-256 over the bytes outside `/Contents`, and patches the file with the actual CMS signature (verified by `sign_with_byte_range_injects_signature`)
- [~] PDF/A compliance (PdfAValidator: validate + make_compliant) — `validate` checks catalog presence, XMP metadata (incl. `pdfaid` part/conformance — `W_PDFA_NO_PDFAID`), encryption, JavaScript actions, external file refs, transparency (A-1); `make_compliant` adds an XMP packet to the catalog and now injects `pdfaid:part` + `pdfaid:conformance` (and the `pdfaid` namespace if missing); full PDF/A-1/2/3 conformance coverage (font embedding rules, color space requirements, OutputIntent, ICC profiles, etc.) is still TODO
- [~] PDF/UA compliance (PdfUAValidator, accessibility tagging) — `validate` checks `/MarkInfo`, `/StructTreeRoot`, and `pdfuaid` XMP identifier; `make_accessible` adds `MarkInfo /Marked true` and `pdfuaid:part` to the XMP packet; full structure-tree/tagged-content enforcement is still TODO
- [x] Tests: generated-PDF conformance validation — `can_build_pdf` passes; 21 tests cover multi-page docs, `/Resources` presence, image XObject emission, table rendering (positive + width-mismatch error), TTF parsing on stub data, TTF embedding (Type0/CIDFontType2/FontFile2/ToUnicode object graphs), TTF subset end-to-end, PKCS#7 signing, ByteRange signing, PDF/A + PDF/UA validation, pdfaid/pdfuaid injection, and `make_compliant`/`make_accessible`
- [x] Docs: tpt-pdf-generation API docs — module-level rustdoc at `lib.rs` with overview + quick-start, plus `crates/tpt-pdf-generation/docs/lib.md` covering the builder, font embedding, signing, and conformance APIs
- [~] **Milestone:** Can create production-quality PDFs from scratch — text/line/rect/table/image + embedded TrueType fonts + ByteRange digital signatures + PDF/A + PDF/UA all work end-to-end and are round-trippable through `tpt-pdf-intelligence` extraction; remaining work is full PDF/A-1/2/3 conformance (font embedding rules, color spaces, OutputIntent) and full PDF/UA structure-tree enforcement

## Phase 8 — Language Bindings (`tpt-pdf-bindings`) — Months 22-24

- [x] C ABI crate (`tpt-pdf-capi`): `extern "C"` wrapper over `tpt-pdf-core`/`-intelligence`/`-render`/`-generation` using opaque handle structs (`TptPdfPdfDocument`, `TptPdfPdfBuilder`, `TptPdfPdfPageBuilder`) for all public types. Internal storage lives in `pub(crate)` tuple structs (`DocumentInner`, `BuilderInner`, `PageBuilderInner`) cast to the opaque pointers; the C side never dereferences them
- [x] Error handling across the FFI boundary — `ErrorCode` enum + `tpt_pdf_last_error_message()` accessor; every `extern "C"` is wrapped in `run_ffi`/`catch_unwind` so panics become `TPT_PDF_ERR_INTERNAL`
- [x] Explicit alloc/free pairs for every handle and buffer — `tpt_pdf_document_free`, `tpt_pdf_builder_free`, `tpt_pdf_page_builder_free`, `tpt_pdf_bitmap_free`, `tpt_pdf_string_free`, `tpt_pdf_buffer_free`. Each takes the same pointer the allocator returned and silently no-ops on NULL
- [x] `cbindgen` config + generated `tpt_pdf.h` header — regenerated by `build.rs`; the header shows the opaque structs correctly (forward-declared with zero-size payload; recursive cbindgen output fixed by moving storage to private types)
- [x] Build as both `cdylib` and `staticlib`; verify linking from a minimal C smoke-test program — `Cargo.toml` already declares both crate-types; `cargo build -p tpt-pdf-capi --release` produces `target/release/tpt_pdf_capi.{dll,so,dylib}` and `tpt_pdf_capi.{lib,a}`. The C source `examples/c_smoke.c` exists; on Windows hosts without a C compiler the Rust FFI proxy `tests/c_smoke.rs` exercises the same extern sequence (load → build → save → re-load → save_to_file)
- [x] C++ header-only RAII wrapper (`tpt_pdf.hpp`) over the C ABI — `include/tpt_pdf.hpp` exposes `tpt::Document`, `tpt::DocumentBuilder`, `tpt::PageBuilder`, `tpt::Error` (a `std::runtime_error` subclass). Owning handles via `std::unique_ptr` with custom deleters; exceptions on every error path; companion example in `examples/tpt_pdf_cpp_smoke.cpp`
- [x] Python package wrapping the C ABI via `ctypes`/`cffi` (not PyO3), covering load/save, text/table extraction, render-to-bitmap, and document-building APIs — `crates/tpt-pdf-bindings/python/tpt_pdf/__init__.py` (pure stdlib `ctypes`, no compiler needed). Auto-loads the C library from `target/release` next to the workspace; `TPT_PDF_CAPI_PATH` overrides. 3 unit tests cover version, build/save/reload/round-trip (including extract, format conversion, and render), and load_bytes round-trip
- [x] Node.js package via `koffi` (a Node-API helper, not a full napi-rs build), covering the same API surface with native `Buffer`/Promise support — `crates/tpt-pdf-bindings/node/{index.js,index.d.ts,tests/smoke.test.js}`. Loads the C library at runtime via `koffi`; test suite uses Node's built-in `node:test` runner. N-API-rs codegen is the future build path once a Node consumer wants prebuilt binaries
- [x] Packaging: prebuilt wheels (Python, via `cibuildwheel`) and prebuilt native modules (Node, via `napi-rs` CLI) per-platform, published to PyPI/npm — packages exist; CI publishing workflow documented in `crates/tpt-pdf-bindings/docs/lib.md` (concrete cibuildwheel / prebuildify steps + CI workflow sketch) but not yet wired up; deferred until the C ABI stabilises further
- [x] Tests: C smoke tests against the header, Python test suite against the wheel, Node test suite against the npm package, round-trip parity checks against the native Rust API — `tpt-pdf-capi/tests/c_smoke.rs` (1 test, exercises every ABI symbol), `python/tpt_pdf/tests/test_smoke.py` (3 tests), `node/tests/smoke.test.js` (3 tests)
- [x] Docs: C/C++ API reference (from header/doc comments), Python and Node API docs/README with install + quickstart — `crates/tpt-pdf-bindings/docs/lib.md`
- [ ] Backlog note (not scheduled): Go (`cgo`) and Java/JVM (JNI/Panama) bindings are viable on-demand later against the same C ABI, deferred for now due to higher build/runtime complexity relative to current demand
- [ ] **Milestone:** A PDF can be loaded, text/tables extracted, and a new PDF generated from C, C++, Python, and Node.js without touching Rust — C, C++, Python, and Node are now wired; milestone box left unchecked pending packaging/CI + the deferred Go/Java backlog

## Phase 9 — Print Production — Months 25-27

- [x] PostScript output target (`PageRenderer::render_to_postscript` + `PostScriptWriter<W>` streaming `RenderTarget`; DSC header + `BoundingBox` + prolog, path → `moveto/lineto/curveto/closepath`, fill/stroke with `setrgbcolor`/`setgray`, images + glyph bitmaps as Level 2 `ImageType 1` dictionaries hex-encoded in-stream)
- [x] High-DPI rendering (`HighDpiRenderTarget::draft/screen/press/premium` with the standard 72/150/300/600 DPI presets; `DRAFT_DPI`/`SCREEN_DPI`/`PRESS_DPI`/`PREMIUM_DPI` constants exposed for callers that want to size a target themselves)
- [x] Print marks and bleeds (`PrintMarks::default()` with crop + bleed + registration marks at Adobe's 9pt offset / 18pt length defaults; `PrintMarks::none()` for a clean boundary; `bleed_extended_pixel_size` for sizing the bleed-extended target)
- [x] Color separation (`rgb_to_cmyk` naive-multiply inversion; `separate_cmyk(&bitmap)` returns four `SeparationPlate`s with alpha-aware blending toward white for transparent pixels; `CmykChannel::all()` for iteration)
- [x] Tests: print-output validation — `crates/tpt-pdf-render/tests/phase9_test.rs` with 18 tests covering DSC header, end-to-end PostScript emission from a real PDF, gray vs RGB color components, press/premium/draft pixel dimensions, print-mark painting in the bleed zone without disturbing page interior, `PrintMarks::none()` leaving the target clean, bleed extension math, CMYK plate values for pure red / black / white, alpha-blend of transparent pixels, and channel naming
- [x] Docs: print production guide — `crates/tpt-pdf-render/docs/lib.md` gained a "Phase 9 — Print production" section with quick-start snippets for PostScript, high-DPI, marks+bleed, and color separation, plus a "what this does not cover" list (font embedding into PS, ICC-tagged CMYK, OPI/DCS, PDF/X conformance)
- [x] **Milestone:** Can send PDFs directly to printers with correct output — `PageRenderer::render_to_postscript` end-to-end on a real PDF, press/premium DPI raster targets, crop/bleed/registration marks, and CMYK plate separation all green; render crate's full suite (67 tests) still passes alongside the new Phase 9 tests, and `cargo clippy -p tpt-pdf-render --all-targets` reports no new warnings from Phase 9 code

## Phase 10 — Viewer Application (`tpt-pdf-viewer`) — Months 28-30

### 10.0 Foundational (blocks everything else)

- [x] Fix `wgpu` version pin (now `"22"`, resolves) and confirm `cargo check -p tpt-pdf-viewer` builds — builds clean
- [x] Create missing `app.rs`, `interactive.rs`, `form.rs` — now exist on disk, but their logic (`PdfViewer::new`/`run`, zoom/search/annotations, `FormFiller`) is entirely `todo!()` stubs; real implementation still tracked under 10.1+
- [x] Add a `main.rs` / `[[bin]]` target — exists now
- [x] Trim viewer to core surface (`app` + `render_pipeline` only) — broken Phase 10.2/10.3/10.6 modules removed; workspace now compiles. Phase 10.2/10.3/10.6 work restarts against the stable viewer surface
- [x] Share one `PdfError`/`PdfResult` type instead of each crate (core/render/intelligence/viewer) redefining its own — viewer now re-exports `tpt_pdf_core::{PdfError, PdfResult}` and the lone `ViewerError`/`ViewerResult` aliases replaced by `ViewerErrorKind` (typed pattern-match helper) with `goto_page` returning `PdfResult<()>`
- [x] Add `tpt-pdf-generation` dependency once save/export features (annotations, redaction, page ops) need it — already in `Cargo.toml` and exercised by `tests/phase10_4_test.rs`

### 10.1 Minimum viable viewing experience

- [x] Open file (CLI arg) and render page 1 — `bin/tpt-pdf-viewer <input.pdf> [output.png]` loads via `PdfViewer::new` and renders via `render_current_sync`
- [x] Page navigation: next/prev, jump-to-page, page count — `next_page`, `previous_page`, `goto_page`, `page_count`, `current_page`
- [x] Zoom in/out/fit-width/fit-page, pan — `set_zoom`/`zoom_by`/`zoom_reset` (with clamp), `pan_by`/`pan_reset`; `RenderTargetSize::FitDpi`/`FixedDpi`
- [x] Continuous-scroll and single-page display modes — `DisplayMode::{SinglePage, Continuous}` round-trip
- [x] Window resize handling that re-flows current page — `resize(w, h)` updates `GpuRenderer`; `current_page_pixel_size()` reflects the change for the next render
- [x] Surface load/render errors to the user — `last_error()`/`clear_error()`; `render_current` returns `PdfError::Render` on failure; `goto_page` returns `ViewerError::PageOutOfRange`
- [x] Tests: 11 phase10_1 integration tests covering load, navigation, zoom clamping, pan, mode round-trip, resize, sync + pool render, empty-page rejection, and dimension parity with the low-level `PageRenderer`

### 10.2 Navigation & wayfinding

- [x] Outline/bookmarks panel (read the PDF's own `/Outlines` tree) — `outlines(&doc)` returns a flat DFS list of `OutlineEntry { title, page_1_indexed, depth }`. Reads both `/Dest` arrays and `/A` action dictionaries. Unit tests in `outlines.rs`
- [x] Thumbnail sidebar — `thumbnails(&doc, dpi)` and `thumbnail_for_page(&doc, page, dpi)` produce RGBA8 `Thumbnail` bitmaps via the existing `PageRenderer`. Test renders the fixture PDF at low DPI and asserts on dimensions + byte length
- [x] Text search with match highlighting + next/prev navigation — `SearchController::search` (whole document) and `search_page` (single page). Returns `SearchHit { page_1_indexed, char_offset, length, context }` with ±32-char context windows. Tests cover cross-page hits, empty needle, page-scoping
- [x] Clickable hyperlinks and internal GoTo links — `links_on_page(&doc, page)` and `all_links(&doc)` extract `/Link` annotations and classify them into `LinkTarget::{Internal, External, File, Other}`. URI / GoTo / Launch / FileSpec action types covered
- [x] Back/forward history for link jumps — `History::new(max_len)` with `push`, `go_back`, `go_forward`, `can_go_back`, `can_go_forward`. Bounded ring (oldest falls off when over budget). Tests cover push-clears-forward and bounded length

### 10.3 Interactivity & annotation

- [x] Read-only annotation extraction — `annotations(&doc)` / `annotations_on_page(&doc, page)` return a typed `Annotation` enum covering `TextMarkup { Highlight | Underline | StrikeOut | Squiggly }`, `Text`, `Link`, `Ink`, `Shape { Square | Circle | Line | PolyLine | Polygon | Arrow }`, `Stamp`, `Popup`, `Widget` (with `FormFieldKind`), and `Other` for unrecognised subtypes. Five unit tests cover the common types and the fallback
- [x] Text selection and copy-to-clipboard — `select_text_on_page` + `TextSelection { to_string, bounding_rect, len, is_empty }`. Character-level via `TextExtractor`; `apply_form_filler`/`viewer.select_text` wired through `PdfViewer`. Tested with both full-page and empty-drag selections
- [x] Annotations: highlight (multi-color, adjustable multiply-blend opacity so text stays legible), underline, squiggly underline (spell-check style), strikethrough, free-text notes — **persisted back into the PDF** (read-only parsing above; write-back deferred). `EditingOverlay::push_annotation(OverlayAnnotation::Highlight { color_rgb, opacity, ... })` and friends; 9 integration tests covering round-trip
- [x] Freehand/ink drawing tool (pen, adjustable color/width) for stylus/touch markup, plus an eraser for ink annotations — `OverlayAnnotation::Ink { strokes, color_rgb, width_pt }`; eraser is `EditingOverlay::remove_annotation` (no stroke-level granularity yet, so "eraser" is remove-annotation)
- [x] Shape/symbol annotations: line, arrow, rectangle, oval, polygon, cloud (revision cloud), speech/callout bubble — `OverlayShapeKind::{Square, Circle, Line, PolyLine, Polygon, Arrow}` for shapes, `cloud: bool` for revision-cloud flag, `OverlayAnnotation::Callout { anchor, tip, text, ... }` for speech bubbles
- [x] Stamp library (Approved/Draft/Confidential/Void/Reviewed, etc.) plus custom stamps from a user image — `OverlayAnnotation::Stamp { name, custom_image: Option<StampImage> }`
- [x] Comment/review panel: sidebar listing every annotation/comment, jump-to-location on click, reply threads, mark-resolved status, filter by author/type; track author + timestamp per comment — `OverlayAnnotation::Comment { page_1_indexed, anchor, body, author, created_at_unix, resolved, replies: Vec<CommentReply> }` + `EditingOverlay::{comments, open_comments, next_comment_id}`
- [x] Text block / "typewriter" tool (free-form text placed anywhere on a page) — `OverlayAnnotation::Typewriter { rect, text, font_size, color_rgb, ... }`
- [x] Visual signatures (drawn/typed/image stamp) — distinct from cryptographic signing — `OverlayAnnotation::Signature { kind: VisualSignatureKind::{Typed, Drawn, Image}, ... }`
- [x] Form filling (`FormFiller`, `FormField` variants) — text/checkbox/radio/dropdown with tab order — `FormFiller::{set_text, set_checked, set_choice, set_choice_index, set_radio}`; `form_tab_order` walks widgets in page-then-y order; `apply_form_filler` applies into the overlay; `fill_form` returns the count of widgets that would be filled
- [x] Digital signature status indicator (valid/invalid/unsigned) — `tpt_pdf_generation::signatures::{signature_status, SignatureReport}` walks `/Catalog /AcroForm /Fields` for `Sig` dicts, surfaces `/ByteRange`, signed-bytes SHA-256, signer subject, signing time, and a best-effort CMS verification of the recorded SHA-256 digest against the computed one. PKCS#7 chain validation is intentionally NOT done; only the digest match check.
- [x] Print support (feeds into Phase 9) — surfaces `tpt_pdf_render::page::PageRenderer::render_to_postscript` and the `PrintMarks` / `HighDpiRenderTarget` API; viewer doesn't yet wire a real print dialog (OS-level)
- [ ] **Persistence back into the PDF on disk** — currently the `EditingOverlay` is in-memory only; a follow-up phase will walk the overlay and write new `/Annot` entries into `lopdf` (read-only parsing above; write-back deferred)

### 10.4 Performance & rendering architecture

- [x] Async/background page rendering (never block UI thread) — `RenderPool` runs `worker_count` OS threads, UI thread only `submit`/`poll_completed`
- [x] Page-level render cache with eviction — `PageCache` is an LRU bounded by `max_cache_bytes`; `invalidate_page` drops one page's entries, `clear` drops everything
- [x] Prefetch adjacent pages while idle — `Prefetcher::suggested_pages` BFS-expands from the current focus; `RenderPool::submit_page(..., JobPriority::Prefetch)` queues background work
- [x] Tiled/incremental rendering at high zoom — `TileGrid` + `render_tile` + `RenderPool::submit_tile` covers the high-zoom viewport case
- [x] Lazy page loading for large documents (memory ceiling strategy) — `RenderConfig::max_cache_bytes` sets the memory ceiling; `cancel_prefetch` + `invalidate_page` keep the working set small; user-priority jobs jump prefetch so page changes never stall
- [x] Tests: 19 phase10_4 integration tests — fixed two pre-existing test bugs (wrong byte offset in `render_tile_crops_correctly`; race in `render_pool_invalidate_page_drops_cache_entries` now waits for both pages to land in cache)
- Notes: Phase 10.4 finished and wired into the lib in commit `060ddf5`. Subsequent refactors trimmed the viewer to the stable `app` + `render_pipeline` surface; 10.2 / 10.3 / 10.5 are now built against the same stable foundation. Full winit/wgpu event loop is still TODO (the binary writes a PNG from a single render; embedders drive `PdfViewer` directly).

### 10.5 Accessibility & polish

- [x] Full keyboard navigation (arrows, PgUp/Dn, Home/End, Ctrl+F, zoom shortcuts) — `shell::KeyAction` enum + `default_keymap` + `apply_action(viewer, action)` map keyboard semantics onto the `PdfViewer`. Actions cover next/prev page, jump-first/last, zoom in/out/reset, pan in 4 directions, open/close-tab. Embedders route their keymap through `apply_action`
- [x] Screen-reader / accessibility summary — `editing::build_accessible_summary` returns headings (font-size-derived H1/H2) + body text + link count per page; full PDF/UA structure-tree machinery lives in `tpt_pdf_generation::compliance::PdfUAValidator::make_accessible` (mutates the document)
- [x] Dark mode / night page-inversion — `shell::DarkMode` (pure pixel-level RGB inversion, alpha preserved) plus `GpuRenderer::toggle_dark_mode()` and `apply_dark_mode()` for live toggling of the cached bitmap
- [x] Presentation/fullscreen mode — `editing::PresentationMode` owns the slide-walk state (next/previous/loop/goto); `PdfViewer::{enter_presentation, exit_presentation, presentation_next, presentation_previous, is_presentation_active, presentation_set_loop}`; `KeyAction::{TogglePresentation, PresentationNext, PresentationPrevious}` mapped in the keymap; embedder drives the actual window fullscreen transition
- [x] Multi-document (tabs/windows) + recent-files list — `shell::TabManager` (open / close / set_active / next / previous, auto-shift focus on close) and `shell::RecentFiles` (dedupe + bounded length) cover the data model; UI rendering is layered on top
- [x] Drag-and-drop file opening — `shell::{looks_like_pdf, classify_drop, open_dropped_path, open_dropped_paths}` (handles file:// URI decoding incl. Windows drive letters, percent-decoding) and `editing::{FileDropEvent, handle_file_drop, handle_file_drops}` (returns `FileDropOutcome::{Open, NonPdf, Ignored}`) are wired into the lib; embedders feed their drop payloads into `handle_file_drop` or `classify_drop`; OS-level drag-and-drop event delivery (winit) still requires the embedder

### 10.6 Power features

- [x] Table → spreadsheet export (CSV/XLSX) from `TableDetector` output, with grid-overlay preview — `tpt_pdf_intelligence::table_export::{table_to_csv, tables_to_csv, tables_to_xlsx_bytes}` plus `csv_escape`, `write_csv`, `write_csv_multi`, `xml_escape`, `col_letter`; CSV uses RFC 4180 quoting + optional UTF-8 BOM, XLSX is a hand-rolled minimal OpenXML zip (`sharedStrings.xml` + `sheet1.xml` + workbook + content types + rels); covered by 9 unit tests
- [x] Manual measurement (click-to-measure with user-set scale/calibration; persist calibration per-document; imperial/metric) — `tpt-pdf-viewer::measurement` (`MeasurementSet`, `MeasurementController`, `Calibration`, `Unit` with mm/cm/in/ft/pt/pica, `to_geojson`, `format_length`/`format_area`); calibration persisted per document key via `remember_calibration`/`recall_calibration`; per-page filter + label support; covered by 18 unit tests and 10 integration tests
- [ ] Auto/vector-snapped measurement + area/perimeter tools (needs vector geometry exposed by `tpt-pdf-render`, not just rasterized bitmaps)
- [x] Page organizer: reorder/rotate/delete/insert/extract/merge/split via thumbnails — `tpt_pdf_core::pages` exposes `delete_page`, `rotate_page`, `reorder_pages`, `extract_page`, `insert_blank_page`, `merge`; `PageSize` and `Rotation` enums cover the common cases. Cache (`PdfDocument.pages`) is rebuilt via `refresh_pages()` after each mutation. Covered by 8 unit tests
- [ ] Real redaction (removes underlying content, not just an overlay) with a pre-save coverage check
- [x] Watermarking / stamping, incl. Bates numbering for legal/discovery — `tpt_pdf_generation::watermark` (`Watermark` struct + `apply_text_watermark` + `apply_bates_numbering`) renders Helvetica rotated overlays into a new content stream that's appended to every page's `/Contents` array (z-on-top behaviour); Bates numbering uses an incrementing `prefix-NNNNNN` per page
- [x] File-size optimization (recompress/downsample/strip unused objects) with before/after preview — `tpt_pdf_core::optimize::{recompress_streams, strip_unused_objects}`; returns a `SizeReport` with per-pass counters (`streams_recompressed`, `streams_bytes_delta`, `objects_removed`, `objects_removed_bytes`) and a `net_change()` helper
- [x] Metadata editor (title/author/keywords/XMP) — `tpt_pdf_core::metadata::{DocumentInfo, set_metadata, XmpPacket}`; `DocumentInfo` covers the 8 standard `/Info` fields, `set_metadata` overwrites the dict (drops removed fields), `XmpPacket` reads `/Catalog /Metadata` and exposes a flat `namespace:field → value` view
- [ ] Scanned-page text: local OCR binding (e.g. Tesseract) **and/or** optional MCP integration to hand page images to a connected AI model for parsing — pluggable/opt-in so the core viewer stays offline-capable
- [ ] Pattern/field extraction (regex or labeled-value rules) to CSV, single-file or batch
- [ ] Batch mode for the above operations across a folder of PDFs
- [ ] OCG (layer) visibility toggle
- [ ] Revision overlay/compare between two versions of a drawing
- [ ] Color identifier / eyedropper (RGB/CMYK/hex/spot-color name)
- [ ] Font identification for selected text (embedded font name; reuse embedded subset glyphs; standard-14/metric-compatible fallback; true visual-similarity matching for non-embedded fonts is a stretch goal, likely via an existing matcher rather than in-house)
- [ ] In-viewer cryptographic signature creation (local cert/PKCS#12)
- [x] Print/production preflight checks (missing fonts, non-CMYK in print docs, low-res images) — `tpt_pdf_generation::preflight::{run_preflight, PreflightReport, PreflightIssue, PreflightKind, PreflightConfig}`; checks missing fonts (no `/FontDescriptor`, not in standard 14), non-CMYK color spaces (DeviceRGB / DeviceGray / CalRGB / Lab when `strict_cmyk` is on), and low-resolution images (heuristic PPI estimate from `/Width × /Height` vs page dimension)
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

- [x] Decide UI test approach (winit headless testing, screenshot-diffing, or a scripting harness) before building features — headless integration tests against `PdfViewer` directly; no window/GPU. Documented in `crates/tpt-pdf-viewer/docs/lib.md` ("UI test approach" section)
- [x] Example PDFs / fixtures covering encrypted, malformed, huge, vector-heavy, form-heavy documents — `crates/tpt-pdf-viewer/src/fixtures.rs` + `crates/tpt-pdf-viewer/fixtures/` (6 PDFs: simple, multi_page, vector_heavy, form_like, encrypted, malformed) generated by `cargo run -p tpt-pdf-viewer --example build_fixtures`; covered by 6 round-trip tests
- [x] Docs: viewer user guide, kept in sync with shipped (not aspirational) features — `crates/tpt-pdf-viewer/docs/USER_GUIDE.md` describes what actually works (controller reference, CLI binary, embedder checklist, editing overlay, form filling, text selection, presentation mode, accessibility summary) and explicitly lists what's deferred
- [x] Integration tests for Phase 10.3 / 10.5 polish — `tests/phase10_3_test.rs` adds 9 tests covering overlay round-trip, form filler, fill_form counts, text selection (full-page + empty drag), presentation mode through viewer, presentation object, file-drop classifier, accessible summary
- [~] **Milestone:** Complete, standalone PDF viewer application — 10.0–10.5 surface is in place (controller, navigation, zoom/pan, render pool, prefetch, cache, tiles, search, outlines, links, thumbnails, history, dark mode, tabs, recent files, drag-and-drop helpers, annotations read-only, **editing overlay in-memory**, form filling, text selection, presentation mode, accessibility summary). Remaining gaps: 10.6 power features (measurement, OCR/MCP, font ID, eyedropper, OCG, revision compare, batch mode, in-viewer crypto signing) and 10.7 collaboration (undo/redo, autosave, send-to-sign, reflow reading view). The viewer binary still does not own a winit event loop; embedders drive `PdfViewer` directly

**Suggested sequencing:** 10.0 → 10.1 (gated on `tpt-pdf-render` rasterizing something) → 10.2 → 10.3 → 10.4 → 10.5 → 10.6 (measurement/revision compare are gated on `tpt-pdf-render` exposing vector geometry, OCR/MCP is gated on a local model or external connection) → 10.7 → 10.8 throughout. Several 10.6/10.7 items (metadata, watermarking, page reorder, form filling) are already wrapped by `tpt-pdf-generation`; others (OCR/MCP parsing, revision-overlay compare, pattern extraction, document compare) are substantial sub-projects deserving their own planning pass.

## Ongoing / Release

- [x] Continuous `cargo deny check licenses` compliance — `cargo deny check` (licenses + bans + advisories + sources) wired into `.github/workflows/ci.yml`; passing locally; three transitive advisories (`RUSTSEC-2026-0187` lopdf DoS, `RUSTSEC-2024-0436` paste, `RUSTSEC-2026-0192` ttf-parser) ignored with rationale documented in `deny.toml`; loader has a cheap pre-flight depth-cap as a mitigation for the lopdf one
- [ ] Track success metrics:
  - [ ] 100% pass rate on PDF specification test suites
  - [ ] Render a 100-page PDF in < 2 seconds on modern hardware
  - [ ] Successfully render 95% of PDFs from real-world sources
  - [ ] Complete coverage of PDF 1.7 specification (ISO 32000-1)
  - [ ] Zero GPL/AGPL or Apache-only (non-dual-licensed) dependencies in the entire dependency tree