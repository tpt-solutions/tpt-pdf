//! Digital signature inspection and visual (non-cryptographic) signature
//! storage.
//!
//! - [`SignatureStatus`] inspects the underlying `lopdf::Document` for
//!   the standard `/Sig` dictionary in an AcroForm signature field and
//!   reports whether the signature is present, missing, or unknown.
//!   Actual PKCS#7 verification is delegated to
//!   `tpt-pdf-generation::DigitalSigner` (already wired in Phase 7).
//! - [`VisualSignatureStore`] is the in-memory collection of "stamp"
//!   signatures — drawn, typed, or image. These are persisted by
//!   [`crate::annotation::AnnotationStore`] as PDF Stamp annotations.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use tpt_pdf_core::PdfDocument;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SignatureStatus {
    /// Document has no signature field at all.
    Unsigned,
    /// Signature field is present and the `/ByteRange` covers the
    /// entire file (a structurally intact signature, but the contents
    /// have not been PKCS#7-verified here).
    Signed,
    /// Signature field exists but `/ByteRange` is missing or zero,
    /// meaning the signature is malformed.
    Invalid,
    /// We could not parse the signature dictionary; the file may be
    /// encrypted or use a non-standard handler.
    Unknown,
}

impl SignatureStatus {
    pub fn is_signed(self) -> bool {
        matches!(self, SignatureStatus::Signed)
    }
}

#[derive(Debug, Default, Clone)]
pub struct SignatureInspector;

impl SignatureInspector {
    pub fn new() -> Self {
        Self
    }

    /// Determine the signature status of a document.
    pub fn inspect(&self, doc: &PdfDocument) -> SignatureStatus {
        let Some(inner) = doc.inner.as_ref() else {
            return SignatureStatus::Unknown;
        };
        let catalog = match inner.catalog() {
            Ok(c) => c,
            Err(_) => return SignatureStatus::Unknown,
        };
        let acroform = match catalog.get(b"AcroForm").and_then(|a| a.as_dict()) {
            Ok(a) => a,
            Err(_) => return SignatureStatus::Unsigned,
        };
        let fields = match acroform.get(b"Fields").and_then(|f| f.as_array()) {
            Ok(f) => f,
            Err(_) => return SignatureStatus::Unsigned,
        };
        for entry in fields {
            if let Ok(id) = entry.as_reference() {
                if let Some(status) = walk_for_signature(inner, id) {
                    return status;
                }
            }
        }
        SignatureStatus::Unsigned
    }

    /// Return every signature entry, in document order. Each entry
    /// records the (page, field-name) location and the raw
    /// signature-dictionary contents (for the UI to show details).
    pub fn list_signatures(&self, doc: &PdfDocument) -> Vec<SignatureEntry> {
        let mut out = Vec::new();
        let Some(inner) = doc.inner.as_ref() else {
            return out;
        };
        let catalog = match inner.catalog() {
            Ok(c) => c,
            Err(_) => return out,
        };
        let acroform = match catalog.get(b"AcroForm").and_then(|a| a.as_dict()) {
            Ok(a) => a,
            Err(_) => return out,
        };
        let fields = match acroform.get(b"Fields").and_then(|f| f.as_array()) {
            Ok(f) => f,
            Err(_) => return out,
        };
        for entry in fields {
            if let Ok(id) = entry.as_reference() {
                collect_signatures(inner, id, &mut out);
            }
        }
        out
    }
}

fn walk_for_signature(doc: &lopdf::Document, id: (u32, u16)) -> Option<SignatureStatus> {
    let obj = doc.get_object(id).ok()?;
    let dict = obj.as_dict().ok()?;
    if let Some(ft) = dict.get(b"FT").ok().and_then(|s| s.as_name().ok()) {
        if ft == b"Sig" {
            return Some(inspect_sig_dict(dict));
        }
    }
    if let Ok(kids) = dict.get(b"Kids").and_then(|k| k.as_array()) {
        for k in kids {
            if let Ok(kid) = k.as_reference() {
                if let Some(status) = walk_for_signature(doc, kid) {
                    return Some(status);
                }
            }
        }
    }
    None
}

fn inspect_sig_dict(dict: &lopdf::Dictionary) -> SignatureStatus {
    let byte_range = match dict.get(b"ByteRange").ok().and_then(|b| b.as_array().ok()) {
        Some(arr) => arr,
        None => return SignatureStatus::Invalid,
    };
    if byte_range.len() != 4 {
        return SignatureStatus::Invalid;
    }
    let mut values = [0i64; 4];
    for (i, v) in byte_range.iter().enumerate() {
        match v {
            lopdf::Object::Integer(n) => values[i] = *n,
            lopdf::Object::Real(r) => values[i] = *r as i64,
            _ => return SignatureStatus::Invalid,
        }
    }
    // A structurally valid signature covers the whole file: the
    // offsets must be non-decreasing and the second half must
    // start after the first half ends.
    if values[0] != 0 || values[1] < 0 || values[2] < values[0] + values[1] || values[3] <= 0 {
        return SignatureStatus::Invalid;
    }
    SignatureStatus::Signed
}

fn collect_signatures(
    doc: &lopdf::Document,
    id: (u32, u16),
    out: &mut Vec<SignatureEntry>,
) {
    let obj = match doc.get_object(id) {
        Ok(o) => o,
        Err(_) => return,
    };
    let dict = match obj.as_dict() {
        Ok(d) => d,
        Err(_) => return,
    };
    if let Some(ft) = dict.get(b"FT").ok().and_then(|s| s.as_name().ok()) {
        if ft == b"Sig" {
            let name = dict
                .get(b"T")
                .ok()
                .and_then(|t| t.as_str().ok())
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
            let reason = dict
                .get(b"Reason")
                .ok()
                .and_then(|t| t.as_str().ok())
                .map(|b| String::from_utf8_lossy(b).into_owned());
            let location = dict
                .get(b"Location")
                .ok()
                .and_then(|t| t.as_str().ok())
                .map(|b| String::from_utf8_lossy(b).into_owned());
            let contact = dict
                .get(b"ContactInfo")
                .ok()
                .and_then(|t| t.as_str().ok())
                .map(|b| String::from_utf8_lossy(b).into_owned());
            let signed_at = dict
                .get(b"M")
                .ok()
                .and_then(|t| t.as_str().ok())
                .map(|b| String::from_utf8_lossy(b).into_owned());
            let status = inspect_sig_dict(dict);
            out.push(SignatureEntry {
                field_name: name,
                reason,
                location,
                contact,
                signed_at,
                status,
            });
            return;
        }
    }
    if let Ok(kids) = dict.get(b"Kids").and_then(|k| k.as_array()) {
        for k in kids {
            if let Ok(kid) = k.as_reference() {
                collect_signatures(doc, kid, out);
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignatureEntry {
    pub field_name: String,
    pub reason: Option<String>,
    pub location: Option<String>,
    pub contact: Option<String>,
    pub signed_at: Option<String>,
    pub status: SignatureStatus,
}

/// In-memory collection of visual (non-cryptographic) signatures.
/// The viewer's signature tool writes here; persistence is via
/// `AnnotationStore::save_to_document` (each entry is a Stamp
/// annotation under the hood).
#[derive(Debug, Default, Clone)]
pub struct VisualSignatureStore {
    entries: BTreeMap<u64, crate::annotation::PdfAnnotation>,
    next_id: u64,
}

impl VisualSignatureStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, mut sig: crate::annotation::PdfAnnotation) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        sig.id = crate::annotation::AnnotationId(id);
        self.entries.insert(id, sig);
        id
    }

    pub fn get(&self, id: u64) -> Option<&crate::annotation::PdfAnnotation> {
        self.entries.get(&id)
    }

    pub fn remove(&mut self, id: u64) -> Option<crate::annotation::PdfAnnotation> {
        self.entries.remove(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &crate::annotation::PdfAnnotation> {
        self.entries.values()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
