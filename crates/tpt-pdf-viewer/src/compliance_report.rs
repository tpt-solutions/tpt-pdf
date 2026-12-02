//! Phase 10.6 — viewer-side PDF/A + PDF/UA compliance report.
//!
//! Wraps `tpt_pdf_generation::{PdfAValidator, PdfUAValidator}` and
//! emits a single combined report the UI can render. This is the
//! "compliance report" action listed in the 10.6 backlog; the
//! underlying validators live in the generation crate because
//! they're mutating operations (PDF/A make_compliant writes a
//! metadata stream, PDF/UA make_accessible sets MarkInfo).
//!
//! The viewer wrapper never mutates the document — it just produces a
//! read-only report so an "is this PDF ready to archive?" UI can
//! present a list of errors / warnings to the user.

use serde::{Deserialize, Serialize};

use tpt_pdf_core::PdfDocument;
use tpt_pdf_generation::{PdfAConformance, PdfAValidator, PdfUAValidator, ValidationReport};

/// One error or warning from either validator.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComplianceIssue {
    pub code: String,
    pub message: String,
}

/// Summary of one validator's output.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ValidatorSummary {
    pub is_valid: bool,
    pub errors: Vec<ComplianceIssue>,
    pub warnings: Vec<ComplianceIssue>,
}

impl ValidatorSummary {
    fn from_report(r: &ValidationReport) -> Self {
        Self {
            is_valid: r.is_valid,
            errors: r
                .errors
                .iter()
                .map(|e| ComplianceIssue {
                    code: e.code.clone(),
                    message: e.message.clone(),
                })
                .collect(),
            warnings: r
                .warnings
                .iter()
                .map(|w| ComplianceIssue {
                    code: w.code.clone(),
                    message: w.message.clone(),
                })
                .collect(),
        }
    }
}

/// Combined PDF/A + PDF/UA report.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ComplianceReport {
    /// PDF/A validation result, if a conformance level was supplied.
    pub pdfa: Option<ValidatorSummary>,
    /// PDF/UA validation result (always run).
    pub pdfua: ValidatorSummary,
}

impl ComplianceReport {
    /// True if both reports have no errors. Warnings don't fail the
    /// report.
    pub fn is_compliant(&self) -> bool {
        let pdfa_ok = self.pdfa.as_ref().is_none_or(|r| r.is_valid);
        self.pdfua.is_valid && pdfa_ok
    }

    /// Total error count across both reports.
    pub fn error_count(&self) -> usize {
        let pdfa_err = self.pdfa.as_ref().map_or(0, |r| r.errors.len());
        pdfa_err + self.pdfua.errors.len()
    }

    /// Total warning count across both reports.
    pub fn warning_count(&self) -> usize {
        let pdfa_warn = self.pdfa.as_ref().map_or(0, |r| r.warnings.len());
        pdfa_warn + self.pdfua.warnings.len()
    }
}

/// Run the combined report. `pdfa` is `Some` to validate against a
/// specific conformance level; `None` skips PDF/A.
pub fn run_compliance_report(doc: &PdfDocument, pdfa: Option<PdfAConformance>) -> ComplianceReport {
    let mut report = ComplianceReport::default();
    if let Some(conformance) = pdfa {
        let r = PdfAValidator::new().validate(doc, conformance);
        let summary = match r {
            Ok(r) => ValidatorSummary::from_report(&r),
            Err(_) => ValidatorSummary {
                is_valid: false,
                errors: vec![ComplianceIssue {
                    code: "E_PDFA_INTERNAL".into(),
                    message: "PDF/A validator failed".into(),
                }],
                ..Default::default()
            },
        };
        report.pdfa = Some(summary);
    }
    let r = PdfUAValidator::new().validate(doc);
    report.pdfua = match r {
        Ok(r) => ValidatorSummary::from_report(&r),
        Err(_) => ValidatorSummary {
            is_valid: false,
            errors: vec![ComplianceIssue {
                code: "E_UA_INTERNAL".into(),
                message: "PDF/UA validator failed".into(),
            }],
            ..Default::default()
        },
    };
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Document, Stream as LoStream};
    use tpt_pdf_core::PdfDocument;

    fn build_pdf() -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"BT /F1 18 Tf 72 720 Td (X) Tj ET".to_vec();
        let content_id = doc.add_object(LoStream::new(lopdf::Dictionary::new(), content));
        let mut page = lopdf::Dictionary::new();
        page.set("Type", lopdf::Object::Name(b"Page".to_vec()));
        page.set("Parent", lopdf::Object::Reference(pages_id));
        page.set(
            "MediaBox",
            lopdf::Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Contents", lopdf::Object::Reference(content_id));
        let page_id = doc.add_object(lopdf::Object::Dictionary(page));
        let mut pages = lopdf::Dictionary::new();
        pages.set("Type", lopdf::Object::Name(b"Pages".to_vec()));
        pages.set("Count", lopdf::Object::Integer(1));
        pages.set(
            "Kids",
            lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
        );
        doc.objects
            .insert(pages_id, lopdf::Object::Dictionary(pages));
        let mut catalog = lopdf::Dictionary::new();
        catalog.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", lopdf::Object::Reference(pages_id));
        let catalog_id = doc.add_object(lopdf::Object::Dictionary(catalog));
        doc.trailer
            .set("Root", lopdf::Object::Reference(catalog_id));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    #[test]
    fn report_runs_without_panic_on_clean_pdf() {
        let doc = PdfDocument::load(&build_pdf()).unwrap();
        // Run make_compliant first so the wrapper-under-test sees a
        // structurally clean PDF; otherwise the test would conflate
        // "wrapper works" with "validator works on a non-PDF/A file".
        let mut doc = doc;
        tpt_pdf_generation::PdfAValidator::new()
            .make_compliant(&mut doc, PdfAConformance::PdfA2B)
            .unwrap();
        let r = run_compliance_report(&doc, Some(PdfAConformance::PdfA2B));
        assert!(r.pdfa.is_some());
        // After make_compliant the only remaining issues should be
        // warnings, not errors.
        assert!(r.error_count() == 0);
    }

    #[test]
    fn report_omits_pdfa_when_none() {
        let doc = PdfDocument::load(&build_pdf()).unwrap();
        let r = run_compliance_report(&doc, None);
        assert!(r.pdfa.is_none());
        // PDF/UA is always run.
        assert!(r.pdfua.errors.is_empty());
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn helper_counts_total_errors_and_warnings() {
        let mut r = ComplianceReport::default();
        r.pdfa = Some(ValidatorSummary {
            is_valid: false,
            errors: vec![ComplianceIssue {
                code: "E1".into(),
                message: "boom".into(),
            }],
            warnings: vec![ComplianceIssue {
                code: "W1".into(),
                message: "hmm".into(),
            }],
        });
        r.pdfua.warnings.push(ComplianceIssue {
            code: "W2".into(),
            message: "also".into(),
        });
        assert_eq!(r.error_count(), 1);
        assert_eq!(r.warning_count(), 2);
        assert!(!r.is_compliant());
    }
}
