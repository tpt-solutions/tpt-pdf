//! Build the viewer fixture PDFs to `crates/tpt-pdf-viewer/fixtures/`.
//!
//! Run with `cargo run -p tpt-pdf-viewer --example build_fixtures`.
//! Each file is regenerated on every run; the builders are the source
//! of truth and these are the pre-built copies downstream consumers
//! can check into the repo or ship to CI.

use std::fs;
use std::path::PathBuf;

use tpt_pdf_viewer::fixtures::{
    encrypted_with_password, form_like, malformed, multi_page, simple, vector_heavy,
};

fn main() {
    let dest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures");
    fs::create_dir_all(&dest).expect("create fixtures dir");

    write(&dest, "simple.pdf", &simple());
    write(&dest, "multi_page.pdf", &multi_page(100));
    write(&dest, "vector_heavy.pdf", &vector_heavy());
    write(&dest, "form_like.pdf", &form_like());
    let (bytes, password) = encrypted_with_password();
    write(&dest, "encrypted.pdf", &bytes);
    write(&dest, "malformed.pdf", &malformed());

    println!(
        "wrote 6 fixtures to {} (encrypted password: {:?})",
        dest.display(),
        password
    );
}

fn write(dir: &std::path::Path, name: &str, bytes: &[u8]) {
    let path = dir.join(name);
    fs::write(&path, bytes).expect("write fixture");
    eprintln!("  {} ({} bytes)", path.display(), bytes.len());
}