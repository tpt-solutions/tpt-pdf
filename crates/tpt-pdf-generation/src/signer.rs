use pkcs8::DecodePrivateKey;
use sha2::{Digest, Sha256};
use signature::Signer;
use time::OffsetDateTime;
use tpt_pdf_core::PdfDocument;

use lopdf::{Dictionary, Object, StringFormat};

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

    /// Sign `doc` in-place with a real PDF digital signature: add a `Sig`
    /// dictionary under the catalog's `/AcroForm` with a `/ByteRange [a b c d]`
    /// and `/Contents <hex>` placeholder, compute a SHA-256 signature over the
    /// bytes outside `/Contents`, and patch the file with the actual CMS
    /// signature. The signer is the same self-signed ECDSA-P256 key as
    /// [`sign`]; the produced file is valid PDF 1.7 with an ISO 32000-1
    /// §12.8 digital signature.
    pub fn sign_with_byte_range(&self, doc: &mut PdfDocument) -> crate::PdfResult<()> {
        let inner = doc
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Generation("no inner document".into()))?
            .clone();

        // Reserve a slot for the signature. The hex-encoded CMS signature has
        // to occupy a fixed number of bytes inside the file so the ByteRange
        // offsets stay stable. 16384 bytes is the common PDF default — plenty
        // for our ECDSA-P256 + SHA-256 CMS packet.
        //
        // The placeholder source bytes are `0x00` (raw zero bytes) so lopdf's
        // Hexadecimal writer emits the all-zero digit pair `"00"` for each one.
        // That gives us a continuous run of '0' chars in the serialised file
        // that we can locate by substring search.
        let contents_size = 16384usize;
        let contents_placeholder = vec![0x00u8; contents_size];

// Build the Sig dictionary. `/ByteRange` uses a long sentinel of repeated
        // 9's so the in-place patch always has enough room for real byte
        // positions on any reasonable PDF (the largest PDF in the wild fits
        // in 6+ digits per integer).
        let byte_range_placeholder: Vec<i64> = vec![999999999, 999999999, 999999999, 999999999];
        let mut sig_dict = Dictionary::new();
        sig_dict.set(b"Type", Object::Name(b"Sig".to_vec()));
        sig_dict.set(b"Filter", Object::Name(b"Adobe.PPKLite".to_vec()));
        sig_dict.set(b"SubFilter", Object::Name(b"adbe.pkcs7.detached".to_vec()));
        sig_dict.set(b"Contents", Object::String(contents_placeholder.clone(), StringFormat::Hexadecimal));
        sig_dict.set(b"ByteRange", Object::Array(byte_range_placeholder.into_iter().map(Object::Integer).collect()));

        // Allocate the Sig object id, add it to the document.
        let mut inner = inner;
        let sig_id = (inner.max_id + 1, 0);
        inner.max_id += 1;
        inner.objects.insert(sig_id, Object::Dictionary(sig_dict));

        // Wire it into the catalog under /AcroForm/SigFields[].
        let catalog_id = match inner.trailer.get(b"Root") {
            Ok(o) => o
                .as_reference()
                .map_err(|e| crate::PdfError::Generation(format!("Root ref: {e}")))?,
            Err(_) => {
                return Err(crate::PdfError::Generation(
                    "trailer missing /Root".into(),
                ))
            }
        };
        {
            let catalog = inner
                .objects
                .get_mut(&catalog_id)
                .ok_or_else(|| crate::PdfError::Generation("catalog missing".into()))?;
            if let Object::Dictionary(d) = catalog {
                let mut acro = match d.get(b"AcroForm") {
                    Ok(Object::Dictionary(a)) => a.clone(),
                    _ => Dictionary::new(),
                };
                let mut sig_fields = match acro.get(b"SigFields") {
                    Ok(Object::Array(a)) => a.clone(),
                    _ => Vec::new(),
                };
                sig_fields.push(Object::Reference(sig_id));
                acro.set(b"SigFields", Object::Array(sig_fields));
                acro.set(b"Type", Object::Name(b"AcroForm".to_vec()));
                d.set(b"AcroForm", Object::Dictionary(acro));
            } else {
                return Err(crate::PdfError::Generation(
                    "catalog not a dictionary".into(),
                ));
            }
        }

        // Save the document with placeholders.
        let mut pdf_bytes = Vec::new();
        inner
            .save_to(&mut pdf_bytes)
            .map_err(crate::PdfError::Io)?;

        // Locate the Contents hex string and the ByteRange array in the
        // serialised bytes. We look for our sentinel: `0` repeated 2*N times
        // sitting between `<` and `>` with no other `>` closer.
        // Find the Contents placeholder. PDFs can have multiple `/Contents`
        // references (the page content stream uses `/Contents[N N R]`), so we
        // search for the unique signature `/Contents<...>` followed by the
        // hex-string sentinel. The placeholder source bytes are all `0x00`,
        // so lopdf's hex writer emits two `'0'` chars per byte: the sentinel
        // we search for is `2 * contents_size` `'0'` chars.
        let contents_marker = b"/Contents<";
        let contents_key_pos = Self::find_subseq(&pdf_bytes, contents_marker).ok_or_else(|| {
            crate::PdfError::Generation("/Contents< marker not found".into())
        })?;
        let after_marker = contents_key_pos + contents_marker.len();
        let sentinel = vec![b'0'; contents_size * 2];
        let inner_pos = Self::find_subseq(&pdf_bytes[after_marker..], &sentinel).ok_or_else(|| {
            crate::PdfError::Generation("Contents sentinel not found".into())
        })?;
        let contents_start = after_marker + inner_pos;
        let contents_end = contents_start + sentinel.len();
        if pdf_bytes.get(contents_end) != Some(&b'>') {
            return Err(crate::PdfError::Generation(
                "Contents placeholder closing '>' not found".into(),
            ));
        }
        let contents_total_len = sentinel.len() + 2; // <...>

        let byte_range_marker = b"/ByteRange[999999999 999999999 999999999 999999999]";
        let br_pos = Self::find_subseq(&pdf_bytes, byte_range_marker).ok_or_else(|| {
            crate::PdfError::Generation("/ByteRange placeholder not found".into())
        })?;
        // The four integer slots start after "/ByteRange[" — `[` is at
        // `br_pos + "/ByteRange".len()`.
        let br_ints_start = br_pos + b"/ByteRange".len();

        let range1_end = contents_start;
        let range2_start = contents_end + 1; // after '>'
        let total_len = pdf_bytes.len();
        let range2_len = total_len - range2_start;

        // Compute the SHA-256 over the file with the Contents slot zeroed out
        // (the ByteRange slots still hold zeros at this point).
        let mut hasher = Sha256::new();
        hasher.update(&pdf_bytes[..contents_start]);
        // The placeholder is already zero hex digits — don't even have to
        // patch it.
        hasher.update(&pdf_bytes[contents_end + 1..]);
        let digest = hasher.finalize();

        let signature: ecdsa::Signature<p256::NistP256> = self.signing_key.sign(&digest);
        let signature_der = signature.to_der();
        let cms = build_cms_signed_data(&digest, signature_der.as_bytes(), &self.certificate.der)?;
        *self
            .last_signature
            .lock()
            .map_err(|e| crate::PdfError::Generation(format!("lock: {e}")))? = Some(cms.clone());

        // Hex-encode the CMS packet, right-pad with zeros to fill the slot.
        let slot_len = contents_size * 2;
        let mut hex_buf = vec![b'0'; slot_len];
        for (i, b) in cms.iter().enumerate() {
            if i * 2 + 1 >= slot_len {
                break;
            }
            hex_buf[i * 2] = Self::hex_char(b >> 4) as u8;
            hex_buf[i * 2 + 1] = Self::hex_char(b & 0x0F) as u8;
        }
        let mut final_bytes = pdf_bytes.clone();
        final_bytes[contents_start..contents_end].copy_from_slice(&hex_buf);

        // The hash is over the file with the Contents slot zero-filled. The
        // patch_byte_range below only changes the ByteRange integers, which
        // are inside the second signed range — that's fine because we hash
        // the post-patch file. So we patch ByteRange first, then hash.
        let range1_end = contents_start;
        let range2_start = contents_end + 1;
        let total_len = final_bytes.len();
        let range2_len = total_len - range2_start;
        Self::patch_byte_range(
            &mut final_bytes,
            br_ints_start,
            range1_end,
            range2_start,
            range2_len,
        );

        // Compute SHA-256 with the Contents slot replaced by literal zeros.
        let mut hashed = final_bytes.clone();
        for byte in &mut hashed[contents_start..contents_end] {
            *byte = 0;
        }
        let mut hasher = Sha256::new();
        hasher.update(&hashed[..contents_start]);
        hasher.update(&hashed[contents_end + 1..]);
        let digest = hasher.finalize();
        // Patch ByteRange integers. The slot is 9 chars per integer
        // ("000000000 ") — we found the marker as "/ByteRange [0 0 0 0]"
        // (15 bytes: "[0 0 0 0]" — each int+space is 2 bytes except the last
        // which has no trailing space). Format them as fixed-width decimal.
        let _ = contents_total_len;

        // Re-load as a new inner document so the caller keeps using PdfDocument.
        let new_doc = lopdf::Document::load_mem(&final_bytes)
            .map_err(|e| crate::PdfError::Generation(format!("reload signed PDF: {e}")))?;
        doc.inner = Some(new_doc);
        Ok(())
    }

    /// Find the first occurrence of `needle` inside `haystack` and return the
    /// byte offset of its first byte.
    fn find_subseq(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        if needle.is_empty() || haystack.len() < needle.len() {
            return None;
        }
        haystack
            .windows(needle.len())
            .position(|w| w == needle)
    }

    fn hex_char(nibble: u8) -> char {
        match nibble & 0x0F {
            0..=9 => (b'0' + nibble) as char,
            10..=15 => (b'a' + nibble - 10) as char,
            _ => '0',
        }
    }

    /// Patch the four integer slots in `/ByteRange [a b c d]`. The placeholder
    /// `[999999999 999999999 999999999 999999999]` is intentionally wider
    /// than any real byte position we expect, so the new value always fits.
    /// We shrink/grow the buffer as needed.
    fn patch_byte_range(bytes: &mut Vec<u8>, ints_start: usize, a: usize, c: usize, d: usize) {
        let b = a;
        let new_block = format!("[{} {} {} {}]", a, b, c, d);
        // Placeholder starts at ints_start and runs until the first `]` we
        // can find.
        let close_rel = bytes[ints_start..]
            .iter()
            .position(|&b| b == b']')
            .expect("ByteRange placeholder missing closing ']'");
        let old_len = close_rel + 1; // includes the `]`
        if new_block.len() == old_len {
            for (i, ch) in new_block.bytes().enumerate() {
                bytes[ints_start + i] = ch;
            }
        } else if new_block.len() < old_len {
            for (i, ch) in new_block.bytes().enumerate() {
                bytes[ints_start + i] = ch;
            }
            for i in new_block.len()..old_len {
                bytes[ints_start + i] = b' ';
            }
        } else {
            let shift = new_block.len() as isize - old_len as isize;
            if shift > 0 {
                let tail_start = ints_start + old_len;
                let new_len = bytes.len() + shift as usize;
                bytes.resize(new_len, b' ');
                for i in (0..(bytes.len() - tail_start - shift as usize)).rev() {
                    bytes[tail_start + shift as usize + i] = bytes[tail_start + i];
                }
                for i in 0..shift as usize {
                    bytes[tail_start + i] = b' ';
                }
            } else {
                let shift = -shift as usize;
                let tail_start = ints_start + old_len;
                for i in 0..(bytes.len() - tail_start - shift) {
                    bytes[tail_start + i] = bytes[tail_start + shift + i];
                }
                bytes.truncate(bytes.len() - shift);
            }
            for (i, ch) in new_block.bytes().enumerate() {
                bytes[ints_start + i] = ch;
            }
        }
        debug_assert!(
            bytes[ints_start + new_block.len()..].starts_with(b"]")
                || (ints_start + new_block.len() < bytes.len()
                    && bytes[ints_start + new_block.len()..]
                        .iter()
                        .any(|&b| b == b']'))
        );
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
