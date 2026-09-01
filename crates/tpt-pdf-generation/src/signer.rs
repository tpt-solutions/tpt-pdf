use time::OffsetDateTime;
use tpt_pdf_core::PdfDocument;

pub struct DigitalSigner {
    pub certificate: X509Certificate,
    pub private_key: PrivateKey,
}

impl DigitalSigner {
    pub fn sign(&self, _doc: &mut PdfDocument) -> crate::PdfResult<()> {
        todo!("Implement digital signing (PKCS#7)")
    }

    pub fn verify(&self, _doc: &PdfDocument) -> crate::PdfResult<SignatureStatus> {
        todo!("Implement signature verification")
    }
}

pub struct SignatureStatus {
    pub is_valid: bool,
    pub signer: String,
    pub timestamp: Option<OffsetDateTime>,
    pub certificate_chain: Vec<X509Certificate>,
}

pub struct X509Certificate;
pub struct PrivateKey;
