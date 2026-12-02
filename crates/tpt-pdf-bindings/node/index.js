// @tpt-solutions/tpt-pdf — Node.js bindings over the tpt_pdf C ABI.
//
// Usage:
//   const tpt = require('@tpt-solutions/tpt-pdf');
//   const doc = tpt.Document.load('input.pdf');
//   console.log(doc.pageCount);
//
// The library is located dynamically; set TPT_PDF_CAPI_PATH to override
// the search.
//
// Requires `koffi` (>=0.1) for FFI.

'use strict';

const fs = require('node:fs');
const path = require('node:path');

let koffi;
try {
  koffi = require('koffi');
} catch (err) {
  throw new Error(
    '@tpt-solutions/tpt-pdf requires the `koffi` package. ' +
    'Install with `npm install koffi`.'
  );
}

// ---------------------------------------------------------------------------
// Library loading
// ---------------------------------------------------------------------------

function findLibraryPath() {
  const override = process.env.TPT_PDF_CAPI_PATH;
  if (override) return override;

  const libName = (() => {
    if (process.platform === 'win32') return 'tpt_pdf_capi.dll';
    if (process.platform === 'darwin') return 'libtpt_pdf_capi.dylib';
    return 'libtpt_pdf_capi.so';
  })();

  const candidates = [];
  // Walk up from this file looking for a `target/{release,debug}` dir
  // (handy when this package lives inside a Rust workspace).
  let dir = __dirname;
  for (let i = 0; i < 8; i++) {
    candidates.push(path.join(dir, 'target', 'release', libName));
    candidates.push(path.join(dir, 'target', 'debug', libName));
    dir = path.dirname(dir);
  }
  for (const c of candidates) {
    if (fs.existsSync(c)) return c;
  }
  return libName;
}

const lib = koffi.load(findLibraryPath());

// ---------------------------------------------------------------------------
// Structs
// ---------------------------------------------------------------------------

const RectStruct = koffi.struct('TptPdfRect', {
  x1: 'double',
  y1: 'double',
  x2: 'double',
  y2: 'double',
});

const BitmapStruct = koffi.struct('TptPdfBitmap', {
  width: 'uint32_t',
  height: 'uint32_t',
  data: koffi.pointer('uint8_t'),
  data_len: 'size_t',
});

// ---------------------------------------------------------------------------
// Function bindings
// ---------------------------------------------------------------------------

const tpt_pdf_version = lib.func('const char *tpt_pdf_version(void)');

const tpt_pdf_document_free = lib.func('void tpt_pdf_document_free(void *doc)');
const tpt_pdf_builder_free = lib.func('void tpt_pdf_builder_free(void *builder)');
const tpt_pdf_page_builder_free = lib.func('void tpt_pdf_page_builder_free(void *page)');
const tpt_pdf_bitmap_free = lib.func('void tpt_pdf_bitmap_free(void *bitmap)');
// `char *` (not uint8_t *) because koffi's 'str' type is char*. The same
// pointer is passed to the Rust side, so the ABI is unchanged.
const tpt_pdf_string_free = lib.func('void tpt_pdf_string_free(char *ptr)');
// Owned C strings: koffi converts the returned pointer to a JS string and
// calls tpt_pdf_string_free on it. Decoding with koffi.decode(ptr, 'string')
// crashes on these pointers, so do not use it.
const TptOwnedStr = koffi.disposable('TptOwnedStr', 'str', tpt_pdf_string_free);
const tpt_pdf_last_error_message = lib.func('TptOwnedStr tpt_pdf_last_error_message(void)');
const tpt_pdf_buffer_free = lib.func('void tpt_pdf_buffer_free(uint8_t *ptr, size_t len)');

const tpt_pdf_document_load = lib.func('void *tpt_pdf_document_load(const uint8_t *data, size_t len)');
const tpt_pdf_document_load_from_file = lib.func('void *tpt_pdf_document_load_from_file(const char *path)');
// `_Out_` makes koffi write the length back into the JS array passed below.
const tpt_pdf_document_save = lib.func('uint8_t *tpt_pdf_document_save(void *doc, _Out_ size_t *out_len)');
const tpt_pdf_document_save_to_file = lib.func('int32_t tpt_pdf_document_save_to_file(void *doc, const char *path)');
const tpt_pdf_document_page_count = lib.func('int64_t tpt_pdf_document_page_count(void *doc)');
const tpt_pdf_document_page_media_box = lib.func('TptPdfRect tpt_pdf_document_page_media_box(void *doc, size_t page_number)');

const tpt_pdf_document_to_markdown = lib.func('TptOwnedStr tpt_pdf_document_to_markdown(void *doc)');
const tpt_pdf_document_to_html = lib.func('TptOwnedStr tpt_pdf_document_to_html(void *doc)');
const tpt_pdf_document_to_json = lib.func('TptOwnedStr tpt_pdf_document_to_json(void *doc)');
const tpt_pdf_document_extract_page_text = lib.func('TptOwnedStr tpt_pdf_document_extract_page_text(void *doc, size_t page_number)');

const tpt_pdf_document_render_page_bitmap = lib.func('void *tpt_pdf_document_render_page_bitmap(void *doc, size_t page_number, double dpi)');

const tpt_pdf_builder_new = lib.func('void *tpt_pdf_builder_new(void)');
const tpt_pdf_builder_set_metadata = lib.func('int32_t tpt_pdf_builder_set_metadata(void *builder, const uint8_t *title, size_t title_len, const uint8_t *author, size_t author_len)');
const tpt_pdf_builder_add_page = lib.func('int32_t tpt_pdf_builder_add_page(void *builder, void *page)');
const tpt_pdf_builder_build = lib.func('void *tpt_pdf_builder_build(void *builder)');

const tpt_pdf_page_builder_new = lib.func('void *tpt_pdf_page_builder_new(void)');
const tpt_pdf_page_builder_set_size_letter = lib.func('void tpt_pdf_page_builder_set_size_letter(void *page)');
const tpt_pdf_page_builder_set_size_a4 = lib.func('void tpt_pdf_page_builder_set_size_a4(void *page)');
const tpt_pdf_page_builder_add_text = lib.func('int32_t tpt_pdf_page_builder_add_text(void *page, const uint8_t *text, size_t text_len, double font_size, float r, float g, float b, double x, double y)');
const tpt_pdf_page_builder_add_rect = lib.func('int32_t tpt_pdf_page_builder_add_rect(void *page, double x1, double y1, double x2, double y2, uint8_t has_fill, float fr, float fg, float fb, uint8_t has_stroke, float sr, float sg, float sb, double stroke_width)');
const tpt_pdf_page_builder_add_line = lib.func('int32_t tpt_pdf_page_builder_add_line(void *page, double x1, double y1, double x2, double y2, double width, float r, float g, float b)');

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function takeLastError() {
  return tpt_pdf_last_error_message() || '';
}

function check(rc) {
  if (rc !== 0) throw new Error(`tpt-pdf: ${takeLastError() || 'error ' + rc}`);
}

function utf8Bytes(s) {
  return Buffer.from(s, 'utf8');
}

// ---------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------

class Document {
  constructor(handle) {
    this._handle = handle;
  }

  get pageCount() {
    return Number(tpt_pdf_document_page_count(this._handle));
  }

  pageMediaBox(pageNumber1Indexed) {
    const r = tpt_pdf_document_page_media_box(this._handle, pageNumber1Indexed);
    return { x1: r.x1, y1: r.y1, x2: r.x2, y2: r.y2 };
  }

  extractPageText(pageNumber1Indexed) {
    const text = tpt_pdf_document_extract_page_text(this._handle, pageNumber1Indexed);
    // NULL means failure; an empty string is a valid result.
    if (text === null) throw new Error('tpt-pdf: ' + takeLastError());
    return text;
  }

  toMarkdown() {
    const text = tpt_pdf_document_to_markdown(this._handle);
    // NULL means failure; an empty string is a valid result.
    if (text === null) throw new Error('tpt-pdf: ' + takeLastError());
    return text;
  }

  toHtml() {
    const text = tpt_pdf_document_to_html(this._handle);
    // NULL means failure; an empty string is a valid result.
    if (text === null) throw new Error('tpt-pdf: ' + takeLastError());
    return text;
  }

  toJson() {
    const text = tpt_pdf_document_to_json(this._handle);
    // NULL means failure; an empty string is a valid result.
    if (text === null) throw new Error('tpt-pdf: ' + takeLastError());
    return text;
  }

  renderPage(pageNumber1Indexed, dpi = 96.0) {
    const ptr = tpt_pdf_document_render_page_bitmap(this._handle, pageNumber1Indexed, dpi);
    if (!ptr) throw new Error('tpt-pdf: ' + takeLastError());
    const bmp = koffi.decode(ptr, BitmapStruct);
    const buf = Buffer.from(koffi.decode(bmp.data, koffi.array('uint8_t', bmp.data_len)));
    tpt_pdf_bitmap_free(ptr);
    return { width: bmp.width, height: bmp.height, data: buf };
  }

  saveToBytes() {
    const lenPtr = [0];
    const ptr = tpt_pdf_document_save(this._handle, lenPtr);
    if (!ptr) throw new Error('tpt-pdf: ' + takeLastError());
    try {
      return Buffer.from(koffi.decode(ptr, koffi.array('uint8_t', lenPtr[0])));
    } finally {
      tpt_pdf_buffer_free(ptr, lenPtr[0]);
    }
  }

  saveToFile(path) {
    check(tpt_pdf_document_save_to_file(this._handle, path));
  }

  close() {
    if (this._handle) {
      tpt_pdf_document_free(this._handle);
      this._handle = null;
    }
  }
}

Document.load = function load(path) {
  const handle = tpt_pdf_document_load_from_file(path);
  if (!handle) throw new Error('tpt-pdf: ' + takeLastError());
  return new Document(handle);
};

Document.loadBytes = function loadBytes(data) {
  const buf = Buffer.isBuffer(data) ? data : Buffer.from(data);
  const handle = tpt_pdf_document_load(buf, buf.length);
  if (!handle) throw new Error('tpt-pdf: ' + takeLastError());
  return new Document(handle);
};

// ---------------------------------------------------------------------------
// PageBuilder / DocumentBuilder
// ---------------------------------------------------------------------------

class PageBuilder {
  constructor(handle) {
    this._handle = handle;
  }

  sizeLetter() {
    tpt_pdf_page_builder_set_size_letter(this._handle);
    return this;
  }

  sizeA4() {
    tpt_pdf_page_builder_set_size_a4(this._handle);
    return this;
  }

  text(text, fontSize, r, g, b, x, y) {
    const buf = utf8Bytes(text);
    check(tpt_pdf_page_builder_add_text(this._handle, buf, buf.length, fontSize, r, g, b, x, y));
    return this;
  }

  rect(x1, y1, x2, y2, opts = {}) {
    check(tpt_pdf_page_builder_add_rect(
      this._handle, x1, y1, x2, y2,
      opts.fill ? 1 : 0, opts.fr ?? 0, opts.fg ?? 0, opts.fb ?? 0,
      opts.stroke ? 1 : 0, opts.sr ?? 0, opts.sg ?? 0, opts.sb ?? 0,
      opts.strokeWidth ?? 1.0,
    ));
    return this;
  }

  line(x1, y1, x2, y2, width, r, g, b) {
    check(tpt_pdf_page_builder_add_line(this._handle, x1, y1, x2, y2, width, r, g, b));
    return this;
  }

  close() {
    if (this._handle) {
      tpt_pdf_page_builder_free(this._handle);
      this._handle = null;
    }
  }
}

PageBuilder.create = function create() {
  const handle = tpt_pdf_page_builder_new();
  if (!handle) throw new Error('tpt-pdf: ' + takeLastError());
  return new PageBuilder(handle);
};

class DocumentBuilder {
  constructor(handle) {
    this._handle = handle;
    this._attached = [];
  }

  metadata(title, author) {
    const t = utf8Bytes(title);
    const a = utf8Bytes(author);
    check(tpt_pdf_builder_set_metadata(this._handle, t, t.length, a, a.length));
    return this;
  }

  addPage(page) {
    const handle = page._handle;
    page._handle = null;
    check(tpt_pdf_builder_add_page(this._handle, handle));
    this._attached.push(page);
    return this;
  }

  build() {
    const handle = tpt_pdf_builder_build(this._handle);
    this._handle = null;  // consumed
    if (!handle) throw new Error('tpt-pdf: ' + takeLastError());
    return new Document(handle);
  }

  close() {
    if (this._handle) {
      tpt_pdf_builder_free(this._handle);
      this._handle = null;
    }
  }
}

DocumentBuilder.create = function create() {
  const handle = tpt_pdf_builder_new();
  if (!handle) throw new Error('tpt-pdf: ' + takeLastError());
  return new DocumentBuilder(handle);
};

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

module.exports = {
  Document,
  PageBuilder,
  DocumentBuilder,
  version() {
    return tpt_pdf_version();
  },
  Error: class TptPdfError extends Error {
    constructor(message) {
      super(message);
      this.name = 'TptPdfError';
    }
  },
};