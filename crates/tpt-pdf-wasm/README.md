# tpt-pdf-wasm

WebAssembly bindings for [tpt-pdf](../../README.md), built with `wasm-bindgen`.
Use it to read PDFs in the browser without a server round trip.

## Exports

| Function | Returns | Notes |
| --- | --- | --- |
| `page_count(bytes)` | `number` | Throws on unparseable input. |
| `extract_text(bytes)` | `string` | Pages joined with form feed (`\f`). |
| `detect_tables_json(bytes, page)` | `string` (JSON) | `page` is 1-based; JSON is `[table][row][cell]`. |
| `to_markdown(bytes)` | `string` | Whole document. |

Functions that can fail return a `Result`, which becomes a thrown JavaScript
`Error` carrying the message.

Rendering (`render_page_png`) is not exported: the render crate has not been
verified for `wasm32-unknown-unknown` (it depends on `tiny-skia` and optional
native decoders).

## Build

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-pack
wasm-pack build crates/tpt-pdf-wasm --target web
```

Status: `cargo test -p tpt-pdf-wasm` passes on the host, and
`cargo build -p tpt-pdf-wasm --target wasm32-unknown-unknown --release` produces
the cdylib. The `wasm-pack` JavaScript glue and a browser smoke test have not
been run.

## Usage

```js
import init, { extract_text } from "./pkg/tpt_pdf_wasm.js";
await init();
const bytes = new Uint8Array(await file.arrayBuffer());
console.log(extract_text(bytes));
```
