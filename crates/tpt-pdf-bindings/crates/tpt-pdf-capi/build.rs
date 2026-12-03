use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let include_dir = manifest_dir.join("include");
    let header_path = include_dir.join("tpt_pdf.h");
    let config_path = manifest_dir.join("cbindgen.toml");

    println!("cargo:rerun-if-changed=cbindgen.toml");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=include/tpt_pdf.h");

    println!("cargo:rerun-if-env-changed=TPT_PDF_SKIP_CBINDGEN");

    // Header regeneration is opt-in via skip: the committed include/tpt_pdf.h is
    // used as-is when cbindgen is unavailable or explicitly skipped.
    if std::env::var_os("TPT_PDF_SKIP_CBINDGEN").is_some() {
        return;
    }

    let cbindgen = std::process::Command::new("cbindgen")
        .arg("--config")
        .arg(&config_path)
        .arg("--crate")
        .arg("tpt-pdf-capi")
        .arg("--output")
        .arg(&header_path)
        .output();

    match cbindgen {
        Ok(out) if out.status.success() => {}
        Ok(out) => {
            println!(
                "cargo:warning=cbindgen failed (exit {:?}); using committed header. stderr: {}",
                out.status.code(),
                String::from_utf8_lossy(&out.stderr).trim(),
            );
        }
        Err(e) => {
            println!(
                "cargo:warning=cbindgen not found ({e}); using committed include/tpt_pdf.h. \
                 Install with `cargo install cbindgen --locked` to regenerate it."
            );
        }
    }
}
