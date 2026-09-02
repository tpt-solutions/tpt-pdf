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
            eprintln!(
                "cbindgen failed (exit {:?}):\n--- stdout ---\n{}\n--- stderr ---\n{}",
                out.status.code(),
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
            );
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!(
                "cbindgen not found ({e}). Install with `cargo install cbindgen --locked` \
                 (or set TPT_PDF_SKIP_CBINDGEN=1 to skip header generation in this build)."
            );
            std::process::exit(1);
        }
    }
}