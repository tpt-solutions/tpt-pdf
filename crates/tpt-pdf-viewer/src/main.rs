use tpt_pdf_core::PdfDocument;
use tpt_pdf_viewer::PdfViewer;

fn main() -> tpt_pdf_viewer::PdfResult<()> {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).map(|s| s.as_str());

    let document = match path {
        Some(p) => {
            let data = std::fs::read(p)?;
            PdfDocument::load(&data)?
        }
        None => {
            eprintln!("Usage: tpt-pdf-viewer <file.pdf>");
            std::process::exit(1);
        }
    };

    let mut viewer = PdfViewer::new(document)?;
    viewer.run()
}
