# Contributing to tpt-pdf

Thanks for helping. This repository is a Cargo workspace; the crates are listed
in the README.

## Setup

- Rust stable (see `rust-version` in the crate manifests for the minimum).
- For the bindings: a C compiler, Python 3.9+ with `pytest`, Node 18+, Go 1.21+,
  and a JDK for Java. Each binding needs the C library built first:
  `cargo build -p tpt-pdf-capi --release`.
- Optional: `tesseract` on `PATH` for OCR tests; `cargo-fuzz` and a nightly
  toolchain for fuzzing.

## Before you open a pull request

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
```

CI runs these on Linux, Windows and macOS, plus an MSRV job and the bindings.

## Guidelines

- Keep changes focused. A bug fix does not need surrounding cleanup.
- Add a test for each behaviour change. PDF fixtures live in
  `crates/tpt-pdf-viewer/fixtures/`; prefer generating a small fixture in code
  over committing a large binary.
- Public API changes go in `CHANGELOG.md` under *Unreleased*. Mark breaking
  changes explicitly.
- Dependencies: check the licence is MIT, Apache-2.0 or compatible (`cargo deny`
  enforces this). Avoid GPL-licensed code.
- Do not commit build output (`target/`, `*.class`, `node_modules/`,
  `__pycache__/`). These are ignored by `.gitignore`.

## Licence

By contributing you agree that your contribution is licensed under the MIT or
Apache-2.0 licence, at the user's option, matching the rest of the project.
