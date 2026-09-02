use tpt_pdf_core::PdfDocument;
use tpt_pdf_generation::{PdfAConformance, PdfAValidator, PdfUAValidator, ValidationReport};

use crate::PdfResult;

#[derive(Debug, Clone, Default)]
pub struct ComplianceReport {
    pub pdfa: Option<ValidationReport>,
    pub pdfua: Option<ValidationReport>,
}

pub fn run(doc: &PdfDocument, conformance: Option<PdfAConformance>) -> PdfResult<ComplianceReport> {
    let mut report = ComplianceReport::default();
    if let Some(c) = conformance {
        let v = PdfAValidator::new();
        let r = v.validate(doc, c)?;
        report.pdfa = Some(r);
    }
    let uav = PdfUAValidator::new();
    let r = uav.validate(doc)?;
    report.pdfua = Some(r);
    Ok(report)
}
