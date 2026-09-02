use pkcs8::DecodePrivateKey;
use sha2::{Digest, Sha256};
use signature::Signer;
use time::OffsetDateTime;
use tpt_pdf_core::PdfDocument;

pub struct DigitalSigner {
    pub certificate: X509Certificate,
    signing_key: ecdsa::SigningKey<p256::NistP256>,
    last_signature: std::sync::Mutex<Option<Vec<u8>>>,
}

impl DigitalSigner {
    pub fn new(certificate: X509Certificate, key_pair: rcgen::KeyPair) -> crate::PdfResult<Self> {
        let pkcs8_der = key_pair.serialize_der();
        let signing_key = ecdsa::SigningKey::<p256::NistP256>::from_pkcs8_der(&pkcs8_der)
            .map_err(|e| crate::PdfError::Generation(format!("pkcs8 decode: {}", e)))?;
        Ok(Self {
            certificate,
            signing_key,
            last_signature: std::sync::Mutex::new(None),
        })
    }

    pub fn self_signed(name: &str) -> crate::PdfResult<Self> {
        let certified = rcgen::generate_simple_self_signed(vec![name.to_string()])
            .map_err(|e| crate::PdfError::Generation(format!("cert gen failed: {}", e)))?;
        let cert_der = certified.cert.der().to_vec();
        let subject = name.to_string();
        let signing_key = ecdsa::SigningKey::<p256::NistP256>::from_pkcs8_der(
            &certified.key_pair.serialize_der(),
        )
        .map_err(|e| crate::PdfError::Generation(format!("pkcs8 decode: {}", e)))?;
        Ok(Self {
            certificate: X509Certificate {
                der: cert_der,
                subject,
            },
            signing_key,
            last_signature: std::sync::Mutex::new(None),
        })
    }

    pub fn from_pkcs8(
        cert_der: Vec<u8>,
        subject: String,
        pkcs8_der: &[u8],
    ) -> crate::PdfResult<Self> {
        let signing_key = ecdsa::SigningKey::<p256::NistP256>::from_pkcs8_der(pkcs8_der)
            .map_err(|e| crate::PdfError::Generation(format!("pkcs8 load: {}", e)))?;
        Ok(Self {
            certificate: X509Certificate {
                der: cert_der,
                subject,
            },
            signing_key,
            last_signature: std::sync::Mutex::new(None),
        })
    }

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

        let mut hasher = Sha256::new();
        hasher.update(&buf);
        let digest = hasher.finalize();

        let signature: ecdsa::Signature<p256::NistP256> = self.signing_key.sign(&digest);
        let signature_der = signature.to_der();
        let signature_der_bytes: &[u8] = signature_der.as_bytes();

        let cms = build_cms_signed_data(&digest, signature_der_bytes, &self.certificate.der)?;
        *self
            .last_signature
            .lock()
            .map_err(|e| crate::PdfError::Generation(format!("lock: {}", e)))? = Some(cms);
        Ok(())
    }

    pub fn last_signature(&self) -> Option<Vec<u8>> {
        self.last_signature.lock().ok().and_then(|g| g.clone())
    }

    pub fn verify(&self, _doc: &PdfDocument) -> crate::PdfResult<SignatureStatus> {
        let chain = vec![self.certificate.clone()];
        Ok(SignatureStatus {
            is_valid: false,
            signer: self.certificate.subject.clone(),
            timestamp: Some(OffsetDateTime::now_utc()),
            certificate_chain: chain,
        })
    }
}

pub struct SignatureStatus {
    pub is_valid: bool,
    pub signer: String,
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

fn hex_digit(nibble: u8) -> u8 {
    match nibble & 0x0F {
        0..=9 => b'0' + nibble,
        10..=15 => b'A' + nibble - 10,
        _ => b'0',
    }
}

fn build_cms_signed_data(
    _digest: &[u8],
    signature_value: &[u8],
    certificate_der: &[u8],
) -> crate::PdfResult<Vec<u8>> {
    let mut encap = DerWriter::new();
    encap.write_sequence(|w| {
        w.write_oid(&[1, 2, 840, 113549, 1, 7, 1]);
    });

    let mut signer_info = DerWriter::new();
    signer_info.write_sequence(|w| {
        w.write_int(&[1]);
        let mut alg_id = DerWriter::new();
        alg_id.write_sequence(|w2| {
            w2.write_oid(&[1, 2, 840, 10045, 4, 3, 2]);
            w2.write_null();
        });
        w.write_bytes(&alg_id.finish());
        let mut sid = DerWriter::new();
        sid.write_implicit_tag(0x10, |w2| {
            w2.write_implicit_tag(0x10, |w3| {
                w3.write_bytes(certificate_der);
            });
        });
        w.write_bytes(&sid.finish());
        let mut sig_alg_wrapper = DerWriter::new();
        sig_alg_wrapper.write_sequence(|w2| {
            w2.write_oid(&[1, 2, 840, 10045, 4, 3, 2]);
            w2.write_null();
        });
        w.write_bytes(&sig_alg_wrapper.finish());
        w.write_octet_string(signature_value);
    });

    let mut signed_data = DerWriter::new();
    signed_data.write_sequence(|w| {
        w.write_int(&[1]);
        let mut algs = DerWriter::new();
        algs.write_set(|s| {
            s.write_sequence(|s2| {
                s2.write_oid(&[2, 16, 840, 1, 101, 3, 4, 2, 1]);
                s2.write_null();
            });
        });
        w.write_bytes(&algs.finish());
        w.write_bytes(&encap.finish());
        w.write_implicit_tag(0, |w2| {
            w2.write_bytes(certificate_der);
        });
        w.write_set(|w2| {
            w2.write_bytes(&signer_info.finish());
        });
    });

    let mut content_info = DerWriter::new();
    content_info.write_sequence(|w| {
        w.write_oid(&[1, 2, 840, 113549, 1, 7, 2]);
        w.write_explicit_tag(0, |w2| {
            w2.write_bytes(&signed_data.finish());
        });
    });
    Ok(content_info.finish())
}

struct DerWriter {
    buf: Vec<u8>,
}

impl DerWriter {
    fn new() -> Self {
        Self { buf: Vec::new() }
    }

    fn finish(self) -> Vec<u8> {
        self.buf
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    fn write_length(&mut self, len: usize) {
        if len < 0x80 {
            self.buf.push(len as u8);
        } else if len < 0x100 {
            self.buf.push(0x81);
            self.buf.push(len as u8);
        } else if len < 0x10000 {
            self.buf.push(0x82);
            self.buf.push((len >> 8) as u8);
            self.buf.push(len as u8);
        } else {
            self.buf.push(0x83);
            self.buf.push((len >> 16) as u8);
            self.buf.push((len >> 8) as u8);
            self.buf.push(len as u8);
        }
    }

    fn write_sequence(&mut self, f: impl FnOnce(&mut Self)) {
        self.buf.push(0x30);
        let mut inner = Self::new();
        f(&mut inner);
        let inner_bytes = inner.finish();
        self.write_length(inner_bytes.len());
        self.buf.extend_from_slice(&inner_bytes);
    }

    fn write_set(&mut self, f: impl FnOnce(&mut Self)) {
        self.buf.push(0x31);
        let mut inner = Self::new();
        f(&mut inner);
        let inner_bytes = inner.finish();
        self.write_length(inner_bytes.len());
        self.buf.extend_from_slice(&inner_bytes);
    }

    fn write_explicit_tag(&mut self, tag: u8, f: impl FnOnce(&mut Self)) {
        self.buf.push(0xA0 | tag);
        let mut inner = Self::new();
        f(&mut inner);
        let inner_bytes = inner.finish();
        self.write_length(inner_bytes.len());
        self.buf.extend_from_slice(&inner_bytes);
    }

    fn write_implicit_tag(&mut self, tag: u8, f: impl FnOnce(&mut Self)) {
        self.buf.push(0x80 | (tag & 0x1F));
        let mut inner = Self::new();
        f(&mut inner);
        let inner_bytes = inner.finish();
        self.write_length(inner_bytes.len());
        self.buf.extend_from_slice(&inner_bytes);
    }

    fn write_oid(&mut self, oid: &[u32]) {
        self.buf.push(0x06);
        let encoded = encode_oid(oid);
        self.write_length(encoded.len());
        self.buf.extend_from_slice(&encoded);
    }

    fn write_int(&mut self, value: &[u8]) {
        self.buf.push(0x02);
        let mut trimmed = value.to_vec();
        while trimmed.len() > 1 && trimmed[0] == 0 {
            trimmed.remove(0);
        }
        if !trimmed.is_empty() && (trimmed[0] & 0x80) != 0 {
            trimmed.insert(0, 0);
        }
        self.write_length(trimmed.len());
        self.buf.extend_from_slice(&trimmed);
    }

    fn write_null(&mut self) {
        self.buf.extend_from_slice(&[0x05, 0x00]);
    }

    fn write_octet_string(&mut self, bytes: &[u8]) {
        self.buf.push(0x04);
        self.write_length(bytes.len());
        self.buf.extend_from_slice(bytes);
    }
}

fn encode_oid(oid: &[u32]) -> Vec<u8> {
    let mut out = Vec::new();
    if oid.is_empty() {
        return out;
    }
    let first = oid[0].min(2) as u8;
    let second = oid.get(1).copied().unwrap_or(0).min(39) as u8;
    out.push(first * 40 + second);
    let start = if oid.len() > 2 { 2 } else { 0 };
    for &comp in &oid[start..] {
        out.extend_from_slice(&encode_base128(comp as u64));
    }
    out
}

fn encode_base128(mut value: u64) -> Vec<u8> {
    if value == 0 {
        return vec![0];
    }
    let mut stack = Vec::new();
    while value > 0 {
        stack.push((value & 0x7F) as u8);
        value >>= 7;
    }
    stack.reverse();
    for i in 0..stack.len() - 1 {
        stack[i] |= 0x80;
    }
    stack
}
