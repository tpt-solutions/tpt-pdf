//! Minimal headless CLI entry point for the `tpt-pdf-viewer` binary.
//!
//! Usage: `tpt-pdf-viewer <input.pdf> [output.png]`. Loads the PDF,
//! renders page 1, and writes it to `output.png` when a path is given.
//! There is no window or event loop: `PdfViewer::run` is a no-op, and an
//! embedder with its own window drives the viewer through the library API.

use std::path::PathBuf;

use tpt_pdf_core::PdfDocument;
use tpt_pdf_viewer::PdfViewer;

fn main() -> tpt_pdf_viewer::PdfResult<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or_else(|| {
        tpt_pdf_core::PdfError::Viewer("usage: tpt-pdf-viewer <input.pdf> [output.png]".into())
    })?;
    let output: Option<PathBuf> = args.next().map(PathBuf::from);

    let data = std::fs::read(&path)?;
    let document = PdfDocument::load(&data)?;
    let mut viewer = PdfViewer::new(document)?;
    let bitmap = viewer.render_current_sync()?;
    match output {
        Some(p) => {
            bitmap.save_as_png(&p)?;
            eprintln!(
                "rendered page 1 ({}x{}) to {}",
                bitmap.width,
                bitmap.height,
                p.display()
            );
        }
        None => {
            eprintln!(
                "rendered page 1 ({}x{}), no output path supplied",
                bitmap.width, bitmap.height
            );
        }
    }
    viewer.run()
}
