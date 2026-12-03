//! Read-side signature status.
//!
//! Walks the catalog's `/AcroForm` `Fields` (and `SigFields`) looking for
//! signature fields. For each `Sig` value dictionary it reports:
//!
//! - the signed ranges (`/ByteRange [a b c d]` covers `[a, a+b)` and
//!   `[c, c+d)`; the gap between them holds `/Contents`),
//! - the SHA-256 of the covered bytes, computed from the original file,
//! - the signer's common name from the embedded certificate,
//! - the `signingTime` from the signed attributes and the `/M` date,
//! - whether the CMS `messageDigest` matches the covered bytes
//!   (`digest_matches`), and whether the ECDSA signature over the signed
//!   attributes verifies with the embedded certificate (`integrity_ok`).
//!
//! No trust chain is built: certificates are not validated against any root.
//! A PDF with no AcroForm or no signature fields returns an empty Vec.

use std::collections::HashSet;

use lopdf::{Dictionary, Object};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;

use tpt_pdf_core::{PdfDocument, PdfError, PdfResult};

use crate::der::{self, oid, Tlv};

/// Per-signature status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureReport {
    /// Signer common name from the embedded certificate when available,
    /// otherwise the `/Name` entry, otherwise `"Signature #<index>"`.
    pub signer: String,
    /// 0-based index of the signature within the document.
    pub index: usize,
    /// `/ByteRange [a b c d]`, as stored in the dictionary.
    pub byte_range: Option<[usize; 4]>,
    /// SHA-256 of the bytes covered by `/ByteRange`.
    pub signed_digest: Option<[u8; 32]>,
    /// `/M` date string from the Sig dictionary (PDF "D:YYYYMMDDHHmmSS").
    pub signing_time: Option<String>,
    /// True when the CMS `messageDigest` attribute equals the SHA-256 of the
    /// covered bytes, i.e. the signed content is unchanged.
    pub digest_matches: bool,
    /// True when `digest_matches` holds and the ECDSA signature over the
    /// signed attributes verifies with the certificate embedded in the CMS.
    /// Trust (chain validation to a root) is NOT checked.
    pub integrity_ok: bool,
    /// Reason for any failure. `None` when both flags are true.
    pub reason: Option<String>,
}

/// Find every signature in `doc` and produce a report for each.
///
/// `pdf_bytes` must be the exact byte buffer `doc` was loaded from;
/// computing digests over the original bytes is the only way to verify
/// what the signature covers.
pub fn signature_status(pdf_bytes: &[u8], doc: &PdfDocument) -> PdfResult<Vec<SignatureReport>> {
    Ok(collect_signatures(pdf_bytes, doc)?
        .into_iter()
        .map(|d| d.report)
        .collect())
}

/// Everything known about one signature: the public report plus the parsed
/// CMS details that `DigitalSigner::verify_bytes` needs.
#[derive(Debug, Clone)]
pub(crate) struct SignatureDetails {
    pub report: SignatureReport,
    /// `signingTime` from the CMS signed attributes.
    pub signing_time: Option<OffsetDateTime>,
    /// DER of every certificate embedded in the CMS.
    pub certificates: Vec<Vec<u8>>,
    /// DER of the certificate that issued the signature (matched by sid).
    pub signer_cert: Option<Vec<u8>>,
}

/// Collect and check every signature field reachable from the AcroForm.
pub(crate) fn collect_signatures(
    pdf_bytes: &[u8],
    doc: &PdfDocument,
) -> PdfResult<Vec<SignatureDetails>> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;

    let catalog = match inner.trailer.get(b"Root") {
        Ok(root) => match deref(inner, root) {
            Some(Object::Dictionary(d)) => d,
            _ => return Ok(Vec::new()),
        },
        Err(_) => return Ok(Vec::new()),
    };
    let acroform = match catalog
        .get(b"AcroForm")
        .ok()
        .and_then(|o| deref_dict(inner, o))
    {
        Some(d) => d,
        None => return Ok(Vec::new()),
    };

    let mut sig_dicts: Vec<Dictionary> = Vec::new();
    let mut seen_fields: HashSet<(u32, u16)> = HashSet::new();
    for key in [b"Fields".as_slice(), b"SigFields".as_slice()] {
        let Some(list) = acroform.get(key).ok().and_then(|o| deref(inner, o)) else {
            continue;
        };
        let Object::Array(items) = list else { continue };
        for item in items {
            if let Object::Reference(id) = item {
                collect_field(inner, *id, &mut sig_dicts, &mut seen_fields, 0);
            }
        }
    }

    Ok(sig_dicts
        .iter()
        .enumerate()
        .map(|(index, dict)| inspect_signature(dict, index, pdf_bytes))
        .collect())
}

/// Depth-limited walk of a field tree. A signature field's `/V` points at
/// the Sig dictionary; a field that is itself a Sig dictionary is accepted too.
fn collect_field(
    inner: &lopdf::Document,
    id: (u32, u16),
    out: &mut Vec<Dictionary>,
    seen: &mut HashSet<(u32, u16)>,
    depth: usize,
) {
    if depth > 32 || !seen.insert(id) {
        return;
    }
    let Ok(Object::Dictionary(field)) = inner.get_object(id) else {
        return;
    };
    if matches!(field.get(b"FT"), Ok(Object::Name(n)) if n == b"Sig") {
        match field.get(b"V").ok().and_then(|v| deref_dict(inner, v)) {
            Some(sig) => out.push(sig.clone()),
            None if field.has(b"ByteRange") => out.push(field.clone()),
            None => {}
        }
    }
    if let Ok(Object::Array(kids)) = field.get(b"Kids") {
        for kid in kids {
            if let Object::Reference(kid_id) = kid {
                collect_field(inner, *kid_id, out, seen, depth + 1);
            }
        }
    }
}

fn deref<'a>(inner: &'a lopdf::Document, obj: &'a Object) -> Option<&'a Object> {
    match obj {
        Object::Reference(id) => inner.get_object(*id).ok(),
        other => Some(other),
    }
}

fn deref_dict<'a>(inner: &'a lopdf::Document, obj: &'a Object) -> Option<&'a Dictionary> {
    match deref(inner, obj)? {
        Object::Dictionary(d) => Some(d),
        _ => None,
    }
}

fn inspect_signature(dict: &Dictionary, index: usize, pdf_bytes: &[u8]) -> SignatureDetails {
    let byte_range = parse_byte_range(dict);
    let mut report = SignatureReport {
        signer: String::new(),
        index,
        byte_range,
        signed_digest: None,
        signing_time: get_optional_string(dict, b"M"),
        digest_matches: false,
        integrity_ok: false,
        reason: None,
    };
    let mut details = SignatureDetails {
        report: report.clone(),
        signing_time: None,
        certificates: Vec::new(),
        signer_cert: None,
    };
    let mut cn: Option<String> = None;

    match byte_range {
        None => report.reason = Some("/ByteRange missing or malformed".into()),
        Some([a, b, c, d]) => {
            let len = pdf_bytes.len();
            let in_order = a.saturating_add(b) <= c;
            let in_bounds = c.saturating_add(d) <= len;
            if !in_order || !in_bounds {
                report.reason = Some("/ByteRange out of bounds or overlapping".into());
            } else {
                let covered = [&pdf_bytes[a..a + b], &pdf_bytes[c..c + d]].concat();
                let digest: [u8; 32] = Sha256::digest(&covered).into();
                report.signed_digest = Some(digest);

                let contents = match dict.get(b"Contents") {
                    Ok(Object::String(bytes, _)) => bytes.as_slice(),
                    _ => &[],
                };
                if contents.is_empty() {
                    report.reason = Some("no /Contents present".into());
                } else {
                    match check_cms(contents, &digest) {
                        Ok(check) => {
                            report.digest_matches = check.message_digest_ok;
                            report.integrity_ok = check.message_digest_ok && check.signature_ok;
                            report.reason = check.problem.clone();
                            details.signing_time = check.signing_time;
                            details.certificates = check.certificates;
                            details.signer_cert = check.signer_cert;
                            cn = check.signer_cn;
                        }
                        Err(e) => report.reason = Some(e),
                    }
                }
            }
        }
    }

    if report.integrity_ok {
        report.reason = None;
    }
    report.signer = cn
        .or_else(|| get_optional_string(dict, b"Name"))
        .unwrap_or_else(|| format!("Signature #{index}"));
    details.report = report;
    details
}

/// Result of checking one CMS `SignedData` blob against a content digest.
#[derive(Debug, Clone)]
pub(crate) struct CmsCheck {
    pub message_digest_ok: bool,
    pub signature_ok: bool,
    pub signing_time: Option<OffsetDateTime>,
    pub signer_cn: Option<String>,
    pub signer_cert: Option<Vec<u8>>,
    pub certificates: Vec<Vec<u8>>,
    pub problem: Option<String>,
}

/// Check a detached CMS `SignedData` produced by [`crate::DigitalSigner`]
/// (or any signer that uses signedAttrs with SHA-256 and ECDSA P-256).
///
/// `content_digest` is the SHA-256 of the signed bytes. Trailing zero
/// padding in `/Contents` is ignored because the DER reader stops after the
/// outer ContentInfo.
pub(crate) fn check_cms(cms: &[u8], content_digest: &[u8; 32]) -> Result<CmsCheck, String> {
    let malformed = || "CMS structure is malformed".to_string();
    let (content_info, _) = der::read_one(cms).ok_or_else(malformed)?;
    let ci_parts = der::children(content_info.content).ok_or_else(malformed)?;
    if ci_parts.len() < 2 || !der::oid_matches(&ci_parts[0], oid::SIGNED_DATA) {
        return Err("CMS is not a SignedData".into());
    }
    let (signed_data, _) = der::read_one(ci_parts[1].content).ok_or_else(malformed)?;
    let sd = der::children(signed_data.content).ok_or_else(malformed)?;

    let certificates: Vec<Vec<u8>> = match sd.iter().find(|t| t.tag == 0xA0) {
        Some(tag) => der::children(tag.content)
            .ok_or_else(malformed)?
            .iter()
            .map(|c| c.raw.to_vec())
            .collect(),
        None => Vec::new(),
    };
    let signer_infos = sd
        .iter()
        .rev()
        .find(|t| t.tag == 0x31)
        .ok_or_else(|| "CMS has no signerInfos".to_string())?;
    let signer_info = der::children(signer_infos.content)
        .ok_or_else(malformed)?
        .into_iter()
        .next()
        .ok_or_else(|| "CMS has no SignerInfo".to_string())?;
    let si = der::children(signer_info.content).ok_or_else(malformed)?;

    // version, sid, digestAlgorithm, [0] signedAttrs?, signatureAlgorithm, signature
    let sid = si.get(1).ok_or_else(malformed)?;
    let sid_parts = der::children(sid.content).ok_or_else(malformed)?;
    if sid_parts.len() != 2 {
        return Err("signer identifier is not IssuerAndSerialNumber".into());
    }
    let (issuer_raw, serial_raw) = (sid_parts[0].raw, sid_parts[1].raw);
    let (attrs, sig_index) = match si.get(3) {
        Some(t) if t.tag == 0xA0 => (Some(*t), 4),
        _ => (None, 3),
    };
    let signature_octets = si
        .get(sig_index + 1)
        .filter(|t| t.tag == 0x04)
        .ok_or_else(malformed)?;

    let signer_cert = certificates
        .iter()
        .find(|c| {
            der::parse_certificate(c)
                .is_some_and(|info| info.issuer_raw == issuer_raw && info.serial_raw == serial_raw)
        })
        .cloned();
    let cert_info = signer_cert.as_deref().and_then(der::parse_certificate);
    let signer_cn = cert_info.as_ref().and_then(|c| c.subject_cn.clone());

    let mut message_digest_ok = false;
    let mut signing_time = None;
    let mut problem = None;
    if let Some(attrs) = attrs {
        for attr in der::children(attrs.content).ok_or_else(malformed)? {
            let parts = der::children(attr.content).ok_or_else(malformed)?;
            if parts.len() != 2 {
                continue;
            }
            let Some(value) = der::children(parts[1].content).and_then(|v| v.first().copied())
            else {
                continue;
            };
            if der::oid_matches(&parts[0], oid::MESSAGE_DIGEST) {
                message_digest_ok = value.tag == 0x04 && value.content == content_digest.as_slice();
            } else if der::oid_matches(&parts[0], oid::SIGNING_TIME) {
                signing_time = der::parse_utc_time(value.content);
            }
        }
    } else {
        problem = Some("CMS has no signed attributes".into());
    }

    let signature_ok = match (attrs, cert_info.as_ref()) {
        (Some(attrs), Some(info)) => verify_ecdsa(attrs, &info.public_point, signature_octets),
        _ => false,
    };

    if signer_cert.is_none() {
        problem = Some("signer certificate is not embedded in the CMS".into());
    } else if !message_digest_ok {
        problem = Some("digest mismatch: bytes were modified after signing".into());
    } else if !signature_ok {
        problem = Some("signature does not verify against the signer certificate".into());
    }

    Ok(CmsCheck {
        message_digest_ok,
        signature_ok,
        signing_time,
        signer_cn,
        signer_cert,
        certificates,
        problem,
    })
}

/// Verify an ECDSA P-256 / SHA-256 signature over the signedAttrs. The signed
/// bytes are the DER of the SET OF Attribute, so the `[0]` tag is replaced by
/// the SET tag before hashing.
fn verify_ecdsa(attrs: Tlv<'_>, public_point: &[u8], signature_octets: &Tlv<'_>) -> bool {
    use signature::Verifier;

    let mut signed = attrs.raw.to_vec();
    signed[0] = 0x31;
    let Ok(key) = ecdsa::VerifyingKey::<p256::NistP256>::from_sec1_bytes(public_point) else {
        return false;
    };
    let Ok(sig) = ecdsa::Signature::<p256::NistP256>::from_der(signature_octets.content) else {
        return false;
    };
    key.verify(&signed, &sig).is_ok()
}

fn parse_byte_range(dict: &Dictionary) -> Option<[usize; 4]> {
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
            Object::Integer(n) if *n >= 0 => *n as usize,
            Object::Real(n) if *n >= 0.0 => *n as usize,
            _ => return None,
        };
    }
    Some(out)
}

fn get_optional_string(dict: &Dictionary, key: &[u8]) -> Option<String> {
    match dict.get(key) {
        Ok(Object::String(b, _)) => Some(String::from_utf8_lossy(b).into_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsigned_pdf_returns_empty_reports() {
        let mut doc = lopdf::Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let page_id = doc.new_object_id();
        let content_id = doc.new_object_id();
        doc.objects.insert(
            content_id,
            Object::Stream(lopdf::Stream::new(
                lopdf::Dictionary::new(),
                b"BT ET".to_vec(),
            )),
        );
        let mut p = lopdf::Dictionary::new();
        p.set("Type", Object::Name(b"Page".to_vec()));
        p.set("Parent", Object::Reference(pages_id));
        p.set(
            "MediaBox",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(612),
                Object::Integer(792),
            ]),
        );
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
    fn parse_byte_range_handles_integer_array() {
        let mut d = Dictionary::new();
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

    #[test]
    fn parse_byte_range_rejects_negative_values() {
        let mut d = Dictionary::new();
        d.set(
            b"ByteRange",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(-1),
                Object::Integer(3),
                Object::Integer(4),
            ]),
        );
        assert_eq!(parse_byte_range(&d), None);
    }

    #[test]
    fn check_cms_rejects_non_cms_input() {
        assert!(check_cms(b"random data", &[0u8; 32]).is_err());
        assert!(check_cms(&[], &[0u8; 32]).is_err());
    }
}
