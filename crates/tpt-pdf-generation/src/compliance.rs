use tpt_pdf_core::PdfDocument;

pub struct PdfAValidator;

impl PdfAValidator {
    pub fn validate(
        &self,
        _doc: &PdfDocument,
        _conformance: PdfAConformance,
    ) -> crate::PdfResult<ValidationReport> {
        todo!("Implement PDF/A validation")
    }

    pub fn make_compliant(
        &self,
        _doc: &mut PdfDocument,
        _conformance: PdfAConformance,
    ) -> crate::PdfResult<()> {
        todo!("Implement PDF/A compliance")
    }
}

pub enum PdfAConformance {
    PdfA1B,
    PdfA2B,
    PdfA3B,
    PdfA1A,
    PdfA2A,
    PdfA3A,
}

pub struct ValidationReport {
    pub is_valid: bool,
    pub errors: Vec<ValidationError>,
    pub warnings: Vec<ValidationWarning>,
}

pub struct ValidationError;
pub struct ValidationWarning;

pub struct PdfUAValidator;

impl PdfUAValidator {
    pub fn validate(&self, _doc: &PdfDocument) -> crate::PdfResult<ValidationReport> {
        todo!("Implement PDF/UA validation")
    }

    pub fn make_accessible(&self, _doc: &mut PdfDocument) -> crate::PdfResult<()> {
        todo!("Implement PDF/UA accessibility tagging")
    }
}
