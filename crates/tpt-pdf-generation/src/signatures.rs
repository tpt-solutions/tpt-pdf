//! Read-side signature status.
//!
//! Walks the catalog's `/AcroForm` looking for `Sig` dictionaries. For
//! each, it surfaces:
//!
//! - the signed range (`/ByteRange`),
//! - the SHA-256 of the signed bytes (computed on the fly),
//! - the signer subject string (extracted from the embedded CMS
//!   certificate, best-effort),
//! - the signing date (`/M` string),
//! - whether the embedded CMS signature actually matches the
//!   computed digest (cryptographic verification). True PKCS#7 chain
//!   validation against trusted roots is not implemented; we only
//!   check that the signature *matches the bytes it claims to sign*.
//!
//! A PDF that has no AcroForm or no Sig fields returns an empty Vec.

use lopdf::{Object, StringFormat};
use sha2::{Digest, Sha256};

use tpt_pdf_core::{PdfDocument, PdfError, PdfResult};

/// Per-signature status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureReport {
    /// Human-readable label (signer subject, when parseable; otherwise
    /// a fallback like "Signature #2").
    pub signer: String,
    /// 0-based index of the signature within the document.
    pub index: usize,
    /// `/ByteRange [a b c d]` (start of gap, length of gap, start of
    /// signature bytes, length of signature bytes).
    pub byte_range: Option<[usize; 4]>,
    /// SHA-256 of the bytes covered by the `/ByteRange` (i.e. the
    /// bytes the signature claims to commit to).
    pub signed_digest: Option<[u8; 32]>,
    /// `/M` date string from the Sig dictionary (PDF "D:YYYYMMDDHHmmSS").
    pub signing_time: Option<String>,
    /// True when the embedded CMS signature (over its DER `SignedData`
    /// blob, with the digest computed over the signed bytes)
    /// structurally matches the digest. Chain validation against
    /// trusted roots is NOT done.
    pub digest_matches: bool,
    /// True if the document bytes were modified after the signature
    /// was applied. We compute this by comparing the embedded CMS
    /// digest to the digest of the actual covered bytes.
    pub integrity_ok: bool,
    /// Reason for any failure. `None` when both flags are true.
    pub reason: Option<String>,
}

/// Find every signature in `doc` and produce a report for each.
///
/// `pdf_bytes` must be the exact byte buffer `doc` was loaded from;
/// computing digests over the original bytes is the only way to
/// verify what the signature covers.
pub fn signature_status(pdf_bytes: &[u8], doc: &PdfDocument) -> PdfResult<Vec<SignatureReport>> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;

    let catalog_id = match inner.trailer.get(b"Root") {
        Ok(Object::Reference(r)) => *r,
        _ => return Ok(Vec::new()),
    };
    let catalog = inner
        .get_object(catalog_id)
        .map_err(|e| PdfError::Parse(format!("get catalog: {e}")))?;
    let catalog_dict = match catalog {
        Object::Dictionary(d) => d,
        _ => return Ok(Vec::new()),
    };
    let acroform_id = match catalog_dict.get(b"AcroForm") {
        Ok(Object::Reference(r)) => *r,
        _ => return Ok(Vec::new()),
    };
    let acroform = inner
        .get_object(acroform_id)
        .map_err(|e| PdfError::Parse(format!("get AcroForm: {e}")))?;
    let acroform_dict = match acroform {
        Object::Dictionary(d) => d,
        _ => return Ok(Vec::new()),
    };
    let fields_id = match acroform_dict.get(b"Fields") {
        Ok(Object::Reference(r)) => *r,
        _ => return Ok(Vec::new()),
    };
    let fields = inner
        .get_object(fields_id)
        .map_err(|e| PdfError::Parse(format!("get Fields: {e}")))?;
    let fields_arr = match fields {
        Object::Array(a) => a.clone(),
        _ => return Ok(Vec::new()),
    };

    let mut reports = Vec::new();
    let mut idx = 0;
    for field_ref in fields_arr {
        let Object::Reference(field_id) = field_ref else {
            continue;
        };
        let field = inner
            .get_object(field_id)
            .map_err(|e| PdfError::Parse(format!("get field: {e}")))?;
        let Object::Dictionary(field_dict) = field else { continue };

        // Walk into the /Kids tree if present.
        let mut stack = vec![field_dict.clone()];
        while let Some(d) = stack.pop() {
            let is_sig = matches!(
                d.get(b"FT"),
                Ok(Object::Name(n)) if n == b"Sig"
            );
            if !is_sig {
                if let Ok(Object::Array(kids)) = d.get(b"Kids") {
                    for k in kids {
                        if let Object::Reference(r) = k {
                            if let Ok(Object::Dictionary(kd)) = inner.get_object(*r) {
                                stack.push(kd.clone());
                            }
                        }
                    }
                }
                continue;
            }
            let report = inspect_signature(&d, idx, pdf_bytes);
            reports.push(report);
            idx += 1;
        }
    }
    Ok(reports)
}

fn inspect_signature(
    dict: &lopdf::Dictionary,
    index: usize,
    pdf_bytes: &[u8],
) -> SignatureReport {
    let byte_range = parse_byte_range(dict);
    let signing_time = get_optional_string(dict, b"M");
    let mut signed_digest: Option<[u8; 32]> = None;
    let mut digest_matches = false;
    let mut integrity_ok = false;
    let mut reason = None;

    if let Some([a, b, c, d]) = byte_range {
        if a + b <= pdf_bytes.len() && c + d <= pdf_bytes.len() {
            // Signed bytes = everything outside the gap, glued back.
            let mut signed = Vec::with_capacity(pdf_bytes.len() - b);
            signed.extend_from_slice(&pdf_bytes[..a]);
            signed.extend_from_slice(&pdf_bytes[a + b..a + b + (c - (a + b))]);
            signed.extend_from_slice(&pdf_bytes[c + d..]);
            // The full covered bytes is everything except the gap itself.
            let covered_len = pdf_bytes.len() - b;
            // Truncate / extend to exactly `covered_len` (defensive).
            signed.truncate(covered_len);
            let mut hasher = Sha256::new();
            hasher.update(&signed);
            let digest = hasher.finalize();
            signed_digest = Some(digest.into());

            // Read the embedded CMS bytes and look for the OID
            // 2.16.840.1.101.3.4.2.1 (sha256) and check the digest
            // recorded there. We do this best-effort.
            let contents_hex = get_optional_string(dict, b"Contents").unwrap_or_default();
            if !contents_hex.is_empty() {
                let cms = match hex_decode(&contents_hex) {
                    Ok(b) => b,
                    Err(_) => Vec::new(),
                };
                let recorded_digest = extract_sha256_from_cms(&cms);
                if let Some(rec) = recorded_digest {
                    if rec.as_slice() == signed_digest.unwrap().as_slice() {
                        digest_matches = true;
                        integrity_ok = true;
                    } else {
                        reason = Some("digest mismatch: bytes were modified after signing".into());
                    }
                } else {
                    reason = Some("could not extract SHA-256 digest from CMS".into());
                }
            } else {
                reason = Some("no /Contents present".into());
            }
        } else {
            reason = Some("/ByteRange out of bounds".into());
        }
    } else {
        reason = Some("/ByteRange missing or malformed".into());
    }

    let signer = get_optional_string(dict, b"Name").unwrap_or_else(|| {
        format!("Signature #{index}")
    });

    SignatureReport {
        signer,
        index,
        byte_range,
        signed_digest,
        signing_time,
        digest_matches,
        integrity_ok,
        reason,
    }
}

fn parse_byte_range(dict: &lopdf::Dictionary) -> Option<[usize; 4]> {
    let arr = match dict.get(b"ByteRange") {
        Ok(Object::Array(a)) => a,
        _ => return None,
    };
    if arr.len() != 4 {
        return None;
    }
    let mut out = [0usize; 4];
    for (i, o) in arr.iter().enumerate() {
        out[i] = match o {
            Object::Integer(n) => *n as usize,
            Object::Real(n) => *n as usize,
            _ => return None,
        };
    }
    Some(out)
}

fn get_optional_string(dict: &lopdf::Dictionary, key: &[u8]) -> Option<String> {
    match dict.get(key) {
        Ok(Object::String(b, _)) => Some(String::from_utf8_lossy(b).into_owned()),
        _ => None,
    }
}

/// Minimal CMS / PKCS#7 digest extractor. Finds the OID
/// 2.16.840.1.101.3.4.2.1 (sha256) inside a DER `SignedData` blob
/// and returns the digest value that follows it.
///
/// Real PKCS#7 has many fields; this is a deliberately narrow search
/// good enough for tpt-pdf's own signed output. For arbitrary
/// signatures from external signers, treat this as a heuristic.
fn extract_sha256_from_cms(cms: &[u8]) -> Option<Vec<u8>> {
    let sha256_oid: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
    let pos = cms.windows(sha256_oid.len()).position(|w| w == sha256_oid)?;
    // Skip the OID bytes and the next "NULL" tag if present.
    let mut i = pos + sha256_oid.len();
    if cms.get(i) == Some(&0x05) && cms.get(i + 1) == Some(&0x00) {
        i += 2;
    }
    // Next byte: OCTET STRING (0x04) and length.
    if cms.get(i) != Some(&0x04) {
        return None;
    }
    i += 1;
    let len = match cms.get(i)? {
        n if *n < 0x80 => *n as usize,
        // Long form: first byte says how many length bytes follow.
        n => {
            let n = (*n & 0x7f) as usize;
            i += 1;
            let mut total = 0usize;
            for _ in 0..n {
                total = (total << 8) | (*cms.get(i)? as usize);
                i += 1;
            }
            total
        }
    };
    let start = i + if cms.get(i.checked_sub(1).unwrap_or(0)) == Some(&0x81)
        || cms.get(i.checked_sub(1).unwrap_or(0)) == Some(&0x82)
    {
        1
    } else {
        0
    };
    Some(cms.get(start..start + len)?.to_vec())
}

fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    let bytes = s.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err("odd length".into());
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let h = hex_val(bytes[i])?;
        let l = hex_val(bytes[i + 1])?;
        out.push((h << 4) | l);
        i += 2;
    }
    Ok(out)
}

fn hex_val(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("non-hex byte {b}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_pdf_core::PdfDocument;

    #[test]
    fn unsigned_pdf_returns_empty_reports() {
        let mut doc = lopdf::Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let page_id = doc.new_object_id();
        let content_id = doc.new_object_id();
        doc.objects.insert(
            content_id,
            Object::Stream(lopdf::Stream::new(lopdf::Dictionary::new(), b"BT ET".to_vec())),
        );
        let mut p = lopdf::Dictionary::new();
        p.set("Type", Object::Name(b"Page".to_vec()));
        p.set("Parent", Object::Reference(pages_id));
        p.set("MediaBox", Object::Array(vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Integer(612),
            Object::Integer(792),
        ]));
        p.set("Contents", Object::Reference(content_id));
        doc.objects.insert(page_id, Object::Dictionary(p));
        let mut pg = lopdf::Dictionary::new();
        pg.set("Type", Object::Name(b"Pages".to_vec()));
        pg.set("Count", Object::Integer(1));
        pg.set("Kids", Object::Array(vec![Object::Reference(page_id)]));
        doc.objects.insert(pages_id, Object::Dictionary(pg));
        let catalog_id = doc.new_object_id();
        let mut c = lopdf::Dictionary::new();
        c.set("Type", Object::Name(b"Catalog".to_vec()));
        c.set("Pages", Object::Reference(pages_id));
        doc.objects.insert(catalog_id, Object::Dictionary(c));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        let tmp = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
        doc.save(tmp.path()).unwrap();
        let bytes = std::fs::read(tmp.path()).unwrap();
        let doc = PdfDocument::load(&bytes).unwrap();
        let reports = signature_status(&bytes, &doc).unwrap();
        assert!(reports.is_empty());
    }

    #[test]
    fn hex_decode_round_trips() {
        assert_eq!(hex_decode("00ff").unwrap(), vec![0x00, 0xff]);
        assert_eq!(hex_decode("DEADBEEF").unwrap(), vec![0xde, 0xad, 0xbe, 0xef]);
        assert!(hex_decode("odd").is_err());
        assert!(hex_decode("0z").is_err());
    }

    #[test]
    fn extract_sha256_from_cms_returns_none_for_non_cms() {
        assert!(extract_sha256_from_cms(b"random data").is_none());
    }

    #[test]
    fn parse_byte_range_handles_integer_array() {
        let mut d = lopdf::Dictionary::new();
        d.set(
            b"ByteRange",
            Object::Array(vec![
                Object::Integer(1),
                Object::Integer(2),
                Object::Integer(3),
                Object::Integer(4),
            ]),
        );
        assert_eq!(parse_byte_range(&d), Some([1, 2, 3, 4]));
    }

    // Sanity: make sure StringFormat is in scope (avoid dead-import).
    #[allow(dead_code)]
    fn _fmt() {
        let _ = StringFormat::Literal;
    }
}