//! Digital signing of PDFs with an ECDSA P-256 key.
//!
//! [`DigitalSigner::sign_with_byte_range`] produces a detached PKCS#7
//! (CMS `SignedData`) signature in an ISO 32000-1 §12.8 `Sig` dictionary.
//! The CMS carries `signedAttrs` (contentType, signingTime, messageDigest),
//! `sid` as `IssuerAndSerialNumber`, `digestAlgorithm` SHA-256 and
//! `signatureAlgorithm` ecdsa-with-SHA256. The ECDSA signature is computed
//! over the DER of the `signedAttrs` SET, hashed exactly once.
//!
//! Verification lives in [`crate::signatures`]; [`DigitalSigner::verify_bytes`]
//! delegates to it.

use pkcs8::DecodePrivateKey;
use sha2::{Digest, Sha256};
use signature::Signer;
use time::OffsetDateTime;
use tpt_pdf_core::PdfDocument;

use lopdf::{Dictionary, Object, StringFormat};

use crate::der::{self, oid};
use crate::signatures;

type SigningKey = ecdsa::SigningKey<p256::NistP256>;

/// Number of bytes reserved for the CMS blob inside `/Contents`. A P-256
/// CMS with one certificate is about 1 KB, so 8 KB leaves ample headroom.
const CONTENTS_RESERVED_BYTES: usize = 8192;

pub struct DigitalSigner {
    pub certificate: X509Certificate,
    signing_key: SigningKey,
    last_signature: std::sync::Mutex<Option<Vec<u8>>>,
    last_signed_pdf: std::sync::Mutex<Option<Vec<u8>>>,
}

impl DigitalSigner {
    /// Create a self-signed ECDSA P-256 signing certificate. The certificate
    /// is built here in DER (no `rcgen`, which pulls in `ring`).
    /// `name` may be a bare common name or `CN=<name>`.
    pub fn self_signed(name: &str) -> crate::PdfResult<Self> {
        let common_name = name.strip_prefix("CN=").unwrap_or(name);
        let signing_key = generate_p256_key()?;
        let cert_der = build_self_signed_cert(&signing_key, common_name)?;
        Ok(Self {
            certificate: X509Certificate {
                der: cert_der,
                subject: name.to_string(),
            },
            signing_key,
            last_signature: std::sync::Mutex::new(None),
            last_signed_pdf: std::sync::Mutex::new(None),
        })
    }

    /// Build a signer from a DER certificate and a PKCS#8 P-256 private key.
    /// The certificate must parse as X.509 with an EC P-256 public key.
    pub fn from_pkcs8(
        cert_der: Vec<u8>,
        subject: String,
        pkcs8_der: &[u8],
    ) -> crate::PdfResult<Self> {
        let signing_key = SigningKey::from_pkcs8_der(pkcs8_der)
            .map_err(|e| crate::PdfError::Generation(format!("pkcs8 load: {}", e)))?;
        if der::parse_certificate(&cert_der).is_none() {
            return Err(crate::PdfError::Generation(
                "signing certificate is not a parseable X.509 DER structure".into(),
            ));
        }
        Ok(Self {
            certificate: X509Certificate {
                der: cert_der,
                subject,
            },
            signing_key,
            last_signature: std::sync::Mutex::new(None),
            last_signed_pdf: std::sync::Mutex::new(None),
        })
    }

    /// Compute a detached CMS signature over the serialised document and
    /// keep it for [`DigitalSigner::last_signature`]. The document itself
    /// is not modified; use [`DigitalSigner::sign_with_byte_range`] to embed
    /// a signature in the file.
    pub fn sign(&self, doc: &mut PdfDocument) -> crate::PdfResult<()> {
        let inner = doc
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Generation("no inner document".into()))?;

        let mut buf = Vec::new();
        inner
            .clone()
            .save_to(&mut buf)
            .map_err(crate::PdfError::Io)?;

        let digest: [u8; 32] = Sha256::digest(&buf).into();
        let cms = build_cms_signed_data(
            &digest,
            OffsetDateTime::now_utc(),
            &self.signing_key,
            &self.certificate.der,
        )?;
        self.store_last(cms)
    }

    pub fn last_signature(&self) -> Option<Vec<u8>> {
        self.last_signature.lock().ok().and_then(|g| g.clone())
    }

    /// The exact file bytes produced by the most recent
    /// [`DigitalSigner::sign_with_byte_range`] call. A signed PDF must be
    /// written from these bytes: re-serialising the `PdfDocument` changes the
    /// signed range and breaks the signature.
    pub fn last_signed_pdf(&self) -> Option<Vec<u8>> {
        self.last_signed_pdf.lock().ok().and_then(|g| g.clone())
    }

    fn store_last(&self, cms: Vec<u8>) -> crate::PdfResult<()> {
        *self
            .last_signature
            .lock()
            .map_err(|e| crate::PdfError::Generation(format!("lock: {}", e)))? = Some(cms);
        Ok(())
    }

    /// Sign `doc` in place with a PDF digital signature.
    ///
    /// A `Sig` dictionary is added as the value of a field in
    /// `/AcroForm /Fields` (and listed in `/SigFields`). Its `/ByteRange` is
    /// patched to cover everything except the `/Contents` hex string, the
    /// SHA-256 of those bytes is signed, and the CMS blob is written into the
    /// reserved `/Contents` slot. The result is re-loaded into `doc`.
    pub fn sign_with_byte_range(&self, doc: &mut PdfDocument) -> crate::PdfResult<()> {
        let mut inner = doc
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Generation("no inner document".into()))?
            .clone();
        let now = OffsetDateTime::now_utc();

        // Signature dictionary with placeholders. `/ByteRange` gets 10-digit
        // values so the final integers always fit the same serialised width.
        let sig_id = (inner.max_id + 1, 0);
        inner.max_id += 1;
        let field_id = (inner.max_id + 1, 0);
        inner.max_id += 1;

        let mut sig = Dictionary::new();
        sig.set("Type", Object::Name(b"Sig".to_vec()));
        sig.set("Filter", Object::Name(b"Adobe.PPKLite".to_vec()));
        sig.set("SubFilter", Object::Name(b"adbe.pkcs7.detached".to_vec()));
        sig.set(
            "M",
            Object::String(pdf_date(now).into_bytes(), StringFormat::Literal),
        );
        sig.set(
            "ByteRange",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(9_999_999_999),
                Object::Integer(9_999_999_999),
                Object::Integer(9_999_999_999),
            ]),
        );
        sig.set(
            "Contents",
            Object::String(
                vec![0u8; CONTENTS_RESERVED_BYTES],
                StringFormat::Hexadecimal,
            ),
        );
        inner.objects.insert(sig_id, Object::Dictionary(sig));

        let mut field = Dictionary::new();
        field.set("FT", Object::Name(b"Sig".to_vec()));
        field.set(
            "T",
            Object::String(b"Signature1".to_vec(), StringFormat::Literal),
        );
        field.set("V", Object::Reference(sig_id));
        inner.objects.insert(field_id, Object::Dictionary(field));

        register_signature_field(&mut inner, field_id)?;

        let mut bytes = Vec::new();
        inner.save_to(&mut bytes).map_err(crate::PdfError::Io)?;

        // Locate the reserved `<000...0>` Contents slot. Its zero digits are
        // unique in the file, so the first match is the placeholder.
        let mut sentinel = Vec::with_capacity(CONTENTS_RESERVED_BYTES * 2 + 2);
        sentinel.push(b'<');
        sentinel.extend(std::iter::repeat_n(b'0', CONTENTS_RESERVED_BYTES * 2));
        sentinel.push(b'>');
        let gap_start = find_subseq(&bytes, &sentinel).ok_or_else(|| {
            crate::PdfError::Generation("Contents placeholder not found in serialised PDF".into())
        })?;
        let gap_end = gap_start + sentinel.len();

        // Patch /ByteRange in place to `[0 gap_start gap_end tail_len]`,
        // padded with spaces to the placeholder width.
        let key = find_subseq(&bytes, b"/ByteRange")
            .ok_or_else(|| crate::PdfError::Generation("/ByteRange not found".into()))?;
        let open = key
            + bytes[key..]
                .iter()
                .position(|&b| b == b'[')
                .ok_or_else(|| crate::PdfError::Generation("/ByteRange has no '['".into()))?;
        let close = open
            + bytes[open..]
                .iter()
                .position(|&b| b == b']')
                .ok_or_else(|| crate::PdfError::Generation("/ByteRange has no ']'".into()))?;
        let tail_len = bytes.len() - gap_end;
        let text = format!("[0 {} {} {}", gap_start, gap_end, tail_len);
        let width = close - open + 1; // both brackets included
        if text.len() >= width {
            return Err(crate::PdfError::Generation(
                "/ByteRange placeholder too narrow for the byte offsets".into(),
            ));
        }
        let padded = format!("{}{}]", text, " ".repeat(width - 1 - text.len()));
        bytes[open..=close].copy_from_slice(padded.as_bytes());

        // Digest over everything outside the Contents gap, then sign it.
        let mut hasher = Sha256::new();
        hasher.update(&bytes[..gap_start]);
        hasher.update(&bytes[gap_end..]);
        let digest: [u8; 32] = hasher.finalize().into();

        let cms = build_cms_signed_data(&digest, now, &self.signing_key, &self.certificate.der)?;
        if cms.len() * 2 > CONTENTS_RESERVED_BYTES * 2 {
            return Err(crate::PdfError::Generation(format!(
                "CMS signature ({} bytes) exceeds the reserved /Contents slot",
                cms.len()
            )));
        }
        // Hex-encode into the slot. The remaining digits stay '0' padding.
        for (i, byte) in cms.iter().enumerate() {
            let pos = gap_start + 1 + i * 2;
            bytes[pos..pos + 2].copy_from_slice(format!("{:02x}", byte).as_bytes());
        }

        self.store_last(cms)?;
        *self
            .last_signed_pdf
            .lock()
            .map_err(|e| crate::PdfError::Generation(format!("lock: {}", e)))? =
            Some(bytes.clone());
        doc.inner = Some(
            lopdf::Document::load_mem(&bytes)
                .map_err(|e| crate::PdfError::Generation(format!("reload signed PDF: {e}")))?,
        );
        Ok(())
    }

    /// Verify the first signature in `doc` and report its status.
    ///
    /// `pdf_bytes` must be the exact bytes `doc` was loaded from. A signature
    /// made by this signer's certificate is preferred over others. `is_valid`
    /// is true when the signed bytes still match the signed `messageDigest`
    /// and the ECDSA signature verifies against the embedded certificate.
    /// No trust chain is checked: the certificate is not validated against
    /// any root, so self-signed signatures report valid when they are
    /// intact.
    pub fn verify_bytes(
        &self,
        pdf_bytes: &[u8],
        doc: &PdfDocument,
    ) -> crate::PdfResult<SignatureStatus> {
        let details = signatures::collect_signatures(pdf_bytes, doc)?;
        let chosen = details
            .iter()
            .find(|d| d.signer_cert.as_deref() == Some(self.certificate.der.as_slice()))
            .or_else(|| details.first());
        Ok(match chosen {
            Some(d) => SignatureStatus {
                is_valid: d.report.integrity_ok,
                signer: d.report.signer.clone(),
                timestamp: d.signing_time,
                certificate_chain: d
                    .certificates
                    .iter()
                    .map(|der| X509Certificate {
                        der: der.clone(),
                        subject: der::parse_certificate(der)
                            .and_then(|c| c.subject_cn)
                            .unwrap_or_default(),
                    })
                    .collect(),
            },
            None => SignatureStatus {
                is_valid: false,
                signer: self.certificate.subject.clone(),
                timestamp: None,
                certificate_chain: Vec::new(),
            },
        })
    }
}

/// Add `field_id` to `/AcroForm /Fields` and `/SigFields`, creating the
/// AcroForm if the catalog has none. Indirect AcroForm/Fields are updated in
/// place; direct ones are replaced.
fn register_signature_field(
    inner: &mut lopdf::Document,
    field_id: (u32, u16),
) -> crate::PdfResult<()> {
    let catalog_id = crate::compliance::find_catalog_id(inner)?;
    let acro_ref = match inner.get_object(catalog_id) {
        Ok(Object::Dictionary(d)) => d.get(b"AcroForm").ok().cloned(),
        _ => {
            return Err(crate::PdfError::Generation(
                "catalog not a dictionary".into(),
            ))
        }
    };

    let mut acro = match &acro_ref {
        Some(Object::Reference(id)) => match inner.get_object(*id) {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        },
        Some(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };

    let mut fields = array_of(inner, acro.get(b"Fields").ok());
    fields.push(Object::Reference(field_id));
    let mut sig_fields = array_of(inner, acro.get(b"SigFields").ok());
    sig_fields.push(Object::Reference(field_id));
    acro.set("Fields", Object::Array(fields));
    acro.set("SigFields", Object::Array(sig_fields));
    acro.set("SigFlags", Object::Integer(3));

    match acro_ref {
        Some(Object::Reference(id)) => {
            inner.objects.insert(id, Object::Dictionary(acro));
        }
        _ => {
            if let Some(Object::Dictionary(catalog)) = inner.objects.get_mut(&catalog_id) {
                catalog.set("AcroForm", Object::Dictionary(acro));
            }
        }
    }
    Ok(())
}

/// Clone the array `obj` (direct or indirect); empty when absent or not an array.
fn array_of(inner: &lopdf::Document, obj: Option<&Object>) -> Vec<Object> {
    match obj {
        Some(Object::Array(a)) => a.clone(),
        Some(Object::Reference(id)) => match inner.get_object(*id) {
            Ok(Object::Array(a)) => a.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// PDF date string `D:YYYYMMDDHHMMSSZ`.
fn pdf_date(dt: OffsetDateTime) -> String {
    format!(
        "D:{:04}{:02}{:02}{:02}{:02}{:02}Z",
        dt.year(),
        u8::from(dt.month()),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

/// Byte offset of the first occurrence of `needle` in `haystack`.
fn find_subseq(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Result of [`DigitalSigner::verify_bytes`] and related checks.
pub struct SignatureStatus {
    /// True when the covered bytes match the signed digest and the ECDSA
    /// signature verifies with the embedded certificate. Trust is not checked.
    pub is_valid: bool,
    pub signer: String,
    /// The `signingTime` attribute from the signed CMS attributes.
    pub timestamp: Option<OffsetDateTime>,
    pub certificate_chain: Vec<X509Certificate>,
}

#[derive(Clone)]
pub struct X509Certificate {
    pub der: Vec<u8>,
    pub subject: String,
}

#[derive(Clone)]
pub struct PrivateKey {
    pub der: Vec<u8>,
}

/// Build a DER CMS `ContentInfo` wrapping a detached `SignedData`.
///
/// `content_digest` is the SHA-256 of the signed bytes; it goes into the
/// `messageDigest` attribute. The signature is over the DER of the
/// `signedAttrs` SET (tag 0x31), hashed once by ECDSA.
fn build_cms_signed_data(
    content_digest: &[u8; 32],
    signing_time: OffsetDateTime,
    key: &SigningKey,
    certificate_der: &[u8],
) -> crate::PdfResult<Vec<u8>> {
    let cert = der::parse_certificate(certificate_der).ok_or_else(|| {
        crate::PdfError::Generation("signing certificate is not parseable".into())
    })?;

    let content_type_attr = der::sequence(&[
        &der::oid(oid::CONTENT_TYPE),
        &der::set(&[&der::oid(oid::DATA)]),
    ]);
    let signing_time_attr = der::sequence(&[
        &der::oid(oid::SIGNING_TIME),
        &der::set(&[&der::utc_time(signing_time)]),
    ]);
    let digest_attr = der::sequence(&[
        &der::oid(oid::MESSAGE_DIGEST),
        &der::set(&[&der::octet_string(content_digest)]),
    ]);
    // Attribute values, in the order they appear in the IMPLICIT [0] form.
    let attrs_content = der::concat(&[&content_type_attr, &signing_time_attr, &digest_attr]);

    // Signed bytes: the SET OF Attribute encoding (tag 0x31), not the [0] form.
    let signed_attrs_set = der::tlv(0x31, &attrs_content);
    let signature: ecdsa::Signature<p256::NistP256> = key.sign(&signed_attrs_set);
    let signature_der = signature.to_der();

    let digest_alg = der::sequence(&[&der::oid(oid::SHA256)]);
    let sid = der::sequence(&[&cert.issuer_raw, &cert.serial_raw]);
    let signer_info = der::sequence(&[
        &der::integer(1),
        &sid,
        &digest_alg,
        &der::tlv(0xA0, &attrs_content),
        &der::sequence(&[&der::oid(oid::ECDSA_SHA256)]),
        &der::octet_string(signature_der.as_bytes()),
    ]);

    let signed_data = der::sequence(&[
        &der::integer(1),
        &der::set(&[&digest_alg]),
        // encapContentInfo without eContent: detached.
        &der::sequence(&[&der::oid(oid::DATA)]),
        &der::tlv(0xA0, certificate_der),
        &der::set(&[&signer_info]),
    ]);

    Ok(der::sequence(&[
        &der::oid(oid::SIGNED_DATA),
        &der::tlv(0xA0, &signed_data),
    ]))
}

fn generate_p256_key() -> crate::PdfResult<SigningKey> {
    for _ in 0..16 {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|e| crate::PdfError::Generation(format!("rng failed: {e}")))?;
        // from_slice rejects zero and out-of-range scalars; retry in that case.
        if let Ok(key) = SigningKey::from_slice(&bytes) {
            return Ok(key);
        }
    }
    Err(crate::PdfError::Generation(
        "could not generate a valid P-256 key".into(),
    ))
}

/// Build a DER-encoded, self-signed X.509 v3 certificate for `key`.
/// Issuer equals subject; the certificate carries only a keyUsage
/// extension (digitalSignature), marked critical.
fn build_self_signed_cert(key: &SigningKey, common_name: &str) -> crate::PdfResult<Vec<u8>> {
    let point = key.verifying_key().to_sec1_point(false);

    let mut serial = [0u8; 16];
    getrandom::fill(&mut serial)
        .map_err(|e| crate::PdfError::Generation(format!("rng failed: {e}")))?;
    serial[0] &= 0x7F; // keep the INTEGER positive
    if serial.iter().all(|b| *b == 0) {
        serial[15] = 1;
    }

    let now = OffsetDateTime::now_utc();
    let not_after = now + time::Duration::days(3650);

    let name = der::sequence(&[&der::set(&[&der::sequence(&[
        &der::oid(oid::COMMON_NAME),
        &der::utf8_string(common_name),
    ])])]);

    let alg_id = der::sequence(&[&der::oid(oid::ECDSA_SHA256)]);

    let spki = der::sequence(&[
        &der::sequence(&[&der::oid(oid::EC_PUBLIC_KEY), &der::oid(oid::PRIME256V1)]),
        &der::bit_string(point.as_bytes()),
    ]);

    // keyUsage: digitalSignature (bit 0). BIT STRING `07 80`: 7 unused bits, 0x80.
    let key_usage_bits = der::tlv(0x03, &[0x07, 0x80]);
    let extensions = der::sequence(&[&der::sequence(&[
        &der::oid(oid::KEY_USAGE),
        &der::tlv(0x01, &[0xFF]),
        &der::octet_string(&key_usage_bits),
    ])]);

    let tbs = der::sequence(&[
        &der::tlv(0xA0, &der::integer(2)), // X.509 v3
        &der::integer_be(&serial),
        &alg_id,
        &name, // issuer (self-signed)
        &der::sequence(&[&der::utc_time(now), &der::utc_time(not_after)]),
        &name, // subject
        &spki,
        &der::tlv(0xA3, &extensions),
    ]);

    let signature: ecdsa::Signature<p256::NistP256> = key.sign(&tbs);
    let signature_der = signature.to_der();

    Ok(der::sequence(&[
        &tbs,
        &alg_id,
        &der::bit_string(signature_der.as_bytes()),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_signed_certificate_parses() {
        let signer = DigitalSigner::self_signed("CN=Test Signer").unwrap();
        let info = der::parse_certificate(&signer.certificate.der).expect("parse");
        assert_eq!(info.subject_cn.as_deref(), Some("Test Signer"));
        assert_eq!(info.public_point.len(), 65);
        assert_eq!(info.public_point[0], 0x04);
    }

    #[test]
    fn cms_has_signed_attributes_and_sha256_digest() {
        let signer = DigitalSigner::self_signed("CN=Cms Test").unwrap();
        let digest = [7u8; 32];
        let cms = build_cms_signed_data(
            &digest,
            OffsetDateTime::now_utc(),
            &signer.signing_key,
            &signer.certificate.der,
        )
        .unwrap();
        let (ci, _) = der::read_one(&cms).unwrap();
        assert_eq!(ci.tag, 0x30);
        let ci_parts = der::children(ci.content).unwrap();
        assert!(der::oid_matches(&ci_parts[0], oid::SIGNED_DATA));
        // The signed attributes must include the messageDigest value.
        let needle = der::octet_string(&digest);
        assert!(cms.windows(needle.len()).any(|w| w == needle.as_slice()));
    }
}
