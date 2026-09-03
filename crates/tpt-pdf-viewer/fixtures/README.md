# tpt-pdf-viewer fixtures

Pre-built PDFs used by integration tests and CI. The source of truth is
the builder functions in `src/fixtures.rs`; this directory holds the
serialised output for downstream consumers and to make `git`-diffing
across a release simpler.

## Files

| File             | Builder              | Description |
|------------------|----------------------|-------------|
| `simple.pdf`     | `fixtures::simple()` | 1 page, 1 text run, 1 rectangle. |
| `multi_page.pdf` | `fixtures::multi_page(100)` | 100 pages of "Page N of 100". |
| `vector_heavy.pdf` | `fixtures::vector_heavy()` | 24 rectangles + 20 lines on one page. |
| `form_like.pdf`  | `fixtures::form_like()` | 1 page with a 3-column table. |
| `encrypted.pdf`  | `fixtures::encrypted_with_password()` | Standard-handler encryption, RC4-128, password `opensesame`. |
| `malformed.pdf`  | `fixtures::malformed()` | Header + garbage; meant to fail to load. |

## Regenerating

```sh
cargo run -p tpt-pdf-viewer --example build_fixtures
```

The script always overwrites — there's no incremental cache to keep
in sync.

## Using from another crate

```rust
use tpt_pdf_viewer::{
    simple, multi_page, vector_heavy, form_like,
    encrypted_with_password, malformed,
};

let bytes = simple();
let (enc, password) = encrypted_with_password();
```

The `load` helper is re-exported as `tpt_pdf_viewer::load_fixture` so
tests don't have to spell out the full `PdfDocument::load` call:

```rust
use tpt_pdf_viewer::load_fixture;
let doc = load_fixture(&simple()).unwrap();
```