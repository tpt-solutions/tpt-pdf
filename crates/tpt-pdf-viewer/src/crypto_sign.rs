use std::path::Path;

use tpt_pdf_core::PdfDocument;
use tpt_pdf_generation::DigitalSigner;

use crate::PdfResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertSource {
    SelfSigned,
    Pkcs8,
}

pub struct SignerHandle {
    pub subject: String,
    pub source: CertSource,
}

pub fn self_signed_signer(name: &str) -> PdfResult<DigitalSigner> {
    DigitalSigner::self_signed(name)
}

pub fn pkcs8_signer(cert_der: Vec<u8>, subject: String, pkcs8_der: &[u8]) -> PdfResult<DigitalSigner> {
    DigitalSigner::from_pkcs8(cert_der, subject, pkcs8_der)
}

/// UI-friendly wrapper: sign a PDF, write to disk, return the CMS signature
/// bytes. Note: `DigitalSigner::sign` currently stores the signature on the
/// signer (it's a PKCS#7 CMS blob, not a fully injected PDF signature with
/// `/ByteRange` and incremental-update `/Contents`). The bytes are returned
/// so a higher layer can call out to a proper PDF signature injector.
pub fn sign_and_save(
    signer: &DigitalSigner,
    src: &PdfDocument,
    dest: impl AsRef<Path>,
) -> PdfResult<Vec<u8>> {
    let mut doc = src.clone();
    signer.sign(&mut doc)?;
    let mut buf = Vec::new();
    doc.save(&mut buf)?;
    if let Some(parent) = dest.as_ref().parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(dest, &buf)?;
    Ok(signer.last_signature().unwrap_or_default())
}
