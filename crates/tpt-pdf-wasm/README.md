# tpt-pdf-wasm

WebAssembly bindings for tpt-pdf, built with
[`wasm-bindgen`](https://crates.io/crates/wasm-bindgen). Read, extract, convert
and render PDFs in the browser without sending the file to a server.

## Overview

The module takes the raw bytes of a PDF, such as a `Uint8Array` from
`File.arrayBuffer()`, and returns text, JSON, Markdown or PNG. It is a thin
layer over [`tpt-pdf-core`](../tpt-pdf-core/README.md),
[`tpt-pdf-intelligence`](../tpt-pdf-intelligence/README.md) and
[`tpt-pdf-render`](../tpt-pdf-render/README.md). Nothing is written to disk and
no network access is made.

## Exports

| Function | Returns | Notes |
| --- | --- | --- |
| `page_count(bytes)` | `number` | Throws on unparseable input. |
| `extract_text(bytes)` | `string` | All pages, separated by form feed (`\f`). |
| `detect_tables_json(bytes, page)` | `string` (JSON) | `page` is 1-based. The JSON is `[table][row][cell]`. |
| `to_markdown(bytes)` | `string` | Whole document. |
| `render_page_png(bytes, page, dpi)` | `Uint8Array` | `page` is 1-based. `dpi` must be a positive number. Returns PNG bytes. |

Functions that fail throw a JavaScript `Error` carrying the message.

## Build

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-pack
wasm-pack build crates/tpt-pdf-wasm --target web
```

This writes the JavaScript glue and `.wasm` file to `crates/tpt-pdf-wasm/pkg/`.

## Usage

```js
import init, { extract_text, render_page_png } from "./pkg/tpt_pdf_wasm.js";

await init();

const bytes = new Uint8Array(await file.arrayBuffer());

console.log(extract_text(bytes));

const png = render_page_png(bytes, 1, 150);
const url = URL.createObjectURL(new Blob([png], { type: "image/png" }));
document.querySelector("img").src = url;
```

Tables come back as JSON:

```js
import { detect_tables_json } from "./pkg/tpt_pdf_wasm.js";

const tables = JSON.parse(detect_tables_json(bytes, 1));
// tables[0][0] is the first row of the first table, as an array of cell strings.
```

## Limitations

- **Memory.** The whole file is held in memory, and each call parses the
  document again. For many calls on one file, parse once in your own code and
  reuse the result in Rust.
- **Rendering cost.** Rendering runs on the main thread unless you move the call
  into a Web Worker. Large pages at high DPI take noticeable time and memory.
- **Browser testing.** The crate builds for `wasm32-unknown-unknown`, and its
  host unit tests pass. The `wasm-pack` JavaScript glue and an in-browser smoke
  test have not yet been run.
- **No OCR.** Pages without a text layer produce no text. OCR needs an external
  engine, which is not available in the browser.
- Pre-1.0. The API may change between minor versions.

## Documentation

- API reference: [docs.rs/tpt-pdf-wasm](https://docs.rs/tpt-pdf-wasm), or
  `cargo doc --open -p tpt-pdf-wasm`.
- Changes: [`CHANGELOG.md`](CHANGELOG.md).

## Minimum supported Rust version

Rust 1.92.

## License

Licensed under either of [MIT](../../LICENSE-MIT) or
[Apache-2.0](../../LICENSE-APACHE), at your option.
