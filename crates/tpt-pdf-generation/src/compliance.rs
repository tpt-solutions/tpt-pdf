use lopdf::{Document, Object};
use tpt_pdf_core::PdfDocument;

pub struct PdfAValidator;

impl Default for PdfAValidator {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfAValidator {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self
    }

    pub fn validate(
        &self,
        doc: &PdfDocument,
        conformance: PdfAConformance,
    ) -> crate::PdfResult<ValidationReport> {
        let inner = doc
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Generation("no inner document".into()))?;
        let mut report = ValidationReport::default();
        check_pdf_a_basics(inner, &mut report);
        check_xmp_metadata(inner, &mut report);
        check_no_encryption(inner, &mut report);
        check_no_javascript(inner, &mut report);
        check_external_content(inner, &mut report);
        check_transparency(inner, &mut report, &conformance);
        Ok(report)
    }

    pub fn make_compliant(
        &self,
        doc: &mut PdfDocument,
        conformance: PdfAConformance,
    ) -> crate::PdfResult<()> {
        self.ensure_xmp_metadata(doc)?;
        self.set_pdf_a_version(doc, &conformance)?;
        Ok(())
    }

    fn ensure_xmp_metadata(&self, doc: &mut PdfDocument) -> crate::PdfResult<()> {
        let inner = doc
            .inner
            .as_mut()
            .ok_or_else(|| crate::PdfError::Generation("no inner document".into()))?;
        let catalog_obj_id = find_catalog_id(inner)?;
        let has_metadata = if let Some(Object::Dictionary(c)) = inner.objects.get(&catalog_obj_id) {
            c.get(b"Metadata")
                .ok()
                .and_then(|m| m.as_reference().ok())
                .is_some()
        } else {
            false
        };
        if !has_metadata {
            let xml = b"<?xpacket begin=\"\xef\xbb\xbf\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"></x:xmpmeta>\n<?xpacket end=\"w\"?>".to_vec();
            let id = (inner.max_id, 0);
            inner.max_id += 1;
            let mut dict = lopdf::Dictionary::new();
            dict.set(b"Type", Object::Name(b"Metadata".to_vec()));
            dict.set(b"Subtype", Object::Name(b"XML".to_vec()));
            inner
                .objects
                .insert(id, Object::Stream(lopdf::Stream::new(dict, xml)));
            if let Some(catalog_obj) = inner.objects.get_mut(&catalog_obj_id) {
                if let Object::Dictionary(d) = catalog_obj {
                    d.set(b"Metadata", Object::Reference(id));
                }
            }
        }
        Ok(())
    }

    fn set_pdf_a_version(
        &self,
        doc: &mut PdfDocument,
        conformance: &PdfAConformance,
    ) -> crate::PdfResult<()> {
        let part = match conformance {
            PdfAConformance::PdfA1B | PdfAConformance::PdfA1A => 1,
            PdfAConformance::PdfA2B | PdfAConformance::PdfA2A => 2,
            PdfAConformance::PdfA3B | PdfAConformance::PdfA3A => 3,
        };
        let level = match conformance {
            PdfAConformance::PdfA1B | PdfAConformance::PdfA2B | PdfAConformance::PdfA3B => "B",
            _ => "A",
        };
        let inner = doc
            .inner
            .as_mut()
            .ok_or_else(|| crate::PdfError::Generation("no inner document".into()))?;
        let catalog_obj_id = find_catalog_id(inner)?;
        // Inject (or replace) the `pdfaid` XMP identifier in the Metadata
        // stream. PDF/A verifiers look for these fields verbatim in the
        // XMP packet: `pdfaid:part` and `pdfaid:conformance`.
        let meta_ref = inner
            .objects
            .get(&catalog_obj_id)
            .and_then(|o| {
                if let Object::Dictionary(d) = o {
                    d.get(b"Metadata").ok().and_then(|m| m.as_reference().ok())
                } else {
                    None
                }
            })
            .ok_or_else(|| crate::PdfError::Generation("Metadata stream not registered".into()))?;
        if let Some(Object::Stream(s)) = inner.objects.get_mut(&meta_ref) {
            let xml = std::str::from_utf8(&s.content).unwrap_or("").to_string();
            let updated = inject_pdfaid_xmp(&xml, part, level);
            s.content = updated.into_bytes();
        }
        Ok(())
    }
}

/// Inject (or replace) `<pdfaid:part>` and `<pdfaid:conformance>` elements
/// inside an XMP packet. Adds the `pdfaid` namespace if absent.
fn inject_pdfaid_xmp(xml: &str, part: u32, conformance: &str) -> String {
    let pdfaid_ns = r#" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/""#;
    let mut out = xml.to_string();
    if !out.contains("xmlns:pdfaid=") {
        // Insert the namespace declaration on the root <x:xmpmeta> tag.
        if let Some(idx) = out.find("<x:xmpmeta") {
            if let Some(close) = out[idx..].find('>') {
                let insert_pos = idx + close;
                out.insert_str(insert_pos, pdfaid_ns);
            }
        }
    }
    let part_tag = format!(r#"<pdfaid:part>{}</pdfaid:part>"#, part);
    let conf_tag = format!(r#"<pdfaid:conformance>{}</pdfaid:conformance>"#, conformance);
    // Replace existing tags if present; otherwise insert before </x:xmpmeta>.
    out = replace_or_insert_tag(&out, "pdfaid:part", &part_tag);
    out = replace_or_insert_tag(&out, "pdfaid:conformance", &conf_tag);
    out
}

/// Inject (or replace) `<pdfuaid:part>` element inside an XMP packet for
/// PDF/UA tagging. Adds the `pdfuaid` namespace if absent.
fn inject_pdfuaid_xmp(xml: &str) -> String {
    let pdfuaid_ns = r#" xmlns:pdfuaid="http://www.aiim.org/pdfua/ns/id/""#;
    let mut out = xml.to_string();
    if !out.contains("xmlns:pdfuaid=") {
        if let Some(idx) = out.find("<x:xmpmeta") {
            if let Some(close) = out[idx..].find('>') {
                let insert_pos = idx + close;
                out.insert_str(insert_pos, pdfuaid_ns);
            }
        }
    }
    out = replace_or_insert_tag(&out, "pdfuaid:part", "<pdfuaid:part>1</pdfuaid:part>");
    out
}

fn replace_or_insert_tag(xml: &str, name: &str, replacement: &str) -> String {
    let open = format!("<{}>", name);
    let close = format!("</{}>", name);
    if let Some(start) = xml.find(&open) {
        if let Some(end_rel) = xml[start..].find(&close) {
            let end = start + end_rel + close.len();
            let mut out = String::with_capacity(xml.len());
            out.push_str(&xml[..start]);
            out.push_str(replacement);
            out.push_str(&xml[end..]);
            return out;
        }
    }
    // Insert before </x:xmpmeta> if not present.
    if let Some(idx) = xml.find("</x:xmpmeta>") {
        let mut out = String::with_capacity(xml.len() + replacement.len() + 1);
        out.push_str(&xml[..idx]);
        out.push_str(replacement);
        out.push('\n');
        out.push_str(&xml[idx..]);
        return out;
    }
    format!("{}{}", xml, replacement)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfAConformance {
    PdfA1B,
    PdfA2B,
    PdfA3B,
    PdfA1A,
    PdfA2A,
    PdfA3A,
}

#[derive(Default, Debug)]
pub struct ValidationReport {
    pub is_valid: bool,
    pub errors: Vec<ValidationError>,
    pub warnings: Vec<ValidationWarning>,
}

impl ValidationReport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_error(&mut self, code: &str, message: &str) {
        self.errors.push(ValidationError {
            code: code.to_string(),
            message: message.to_string(),
        });
        self.is_valid = false;
    }

    pub fn add_warning(&mut self, code: &str, message: &str) {
        self.warnings.push(ValidationWarning {
            code: code.to_string(),
            message: message.to_string(),
        });
    }
}

#[derive(Debug, Clone)]
pub struct ValidationError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ValidationWarning {
    pub code: String,
    pub message: String,
}

pub struct PdfUAValidator;

impl Default for PdfUAValidator {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfUAValidator {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self
    }

    pub fn validate(&self, doc: &PdfDocument) -> crate::PdfResult<ValidationReport> {
        let inner = doc
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Generation("no inner document".into()))?;
        let mut report = ValidationReport::default();
        report.is_valid = true;
        check_pdf_ua_marked(inner, &mut report);
        check_struct_tree_root(inner, &mut report);
        check_xmp_ua(inner, &mut report);
        Ok(report)
    }

    pub fn make_accessible(&self, doc: &mut PdfDocument) -> crate::PdfResult<()> {
        // Ensure an XMP metadata stream exists; reuse the PdfA helper which
        // creates the same minimal xpacket + x:xmpmeta shell.
        PdfAValidator::new().ensure_xmp_metadata(doc)?;
        let inner = doc
            .inner
            .as_mut()
            .ok_or_else(|| crate::PdfError::Generation("no inner document".into()))?;
        let catalog_obj_id = find_catalog_id(inner)?;
        // Add MarkInfo /Marked true to the catalog.
        if let Some(Object::Dictionary(d)) = inner.objects.get_mut(&catalog_obj_id) {
            if !d.has(b"MarkInfo") {
                let mut mi = lopdf::Dictionary::new();
                mi.set(b"Marked", Object::Boolean(true));
                d.set(b"MarkInfo", Object::Dictionary(mi));
            }
        }
        // Inject pdfuaid:part into the metadata stream so verifiers can see
        // the UA identifier.
        let meta_ref = inner
            .objects
            .get(&catalog_obj_id)
            .and_then(|o| {
                if let Object::Dictionary(d) = o {
                    d.get(b"Metadata").ok().and_then(|m| m.as_reference().ok())
                } else {
                    None
                }
            });
        if let Some(meta_ref) = meta_ref {
            if let Some(Object::Stream(s)) = inner.objects.get_mut(&meta_ref) {
                let xml = std::str::from_utf8(&s.content).unwrap_or("").to_string();
                let updated = inject_pdfuaid_xmp(&xml);
                s.content = updated.into_bytes();
            }
        }
        Ok(())
    }
}

fn check_pdf_a_basics(inner: &Document, report: &mut ValidationReport) {
    report.is_valid = true;
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => {
            report.add_error("E_PDFA_CATALOG", "document is missing catalog");
            return;
        }
    };
    if !catalog.has(b"Pages") {
        report.add_error("E_PDFA_PAGES", "catalog missing /Pages");
    }
}

fn check_xmp_metadata(inner: &Document, report: &mut ValidationReport) {
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => return,
    };
    if !catalog.has(b"Metadata") {
        report.add_warning(
            "W_PDFA_NO_XMP",
            "document has no XMP metadata stream (PDF/A requires one)",
        );
        return;
    }
    // Inspect the metadata stream for pdfaid part/conformance.
    let meta_ref = match catalog.get(b"Metadata") {
        Ok(m) => m,
        Err(_) => return,
    };
    let meta_id = match meta_ref.as_reference() {
        Ok(r) => r,
        Err(_) => return,
    };
    let meta_obj = match inner.objects.get(&meta_id) {
        Some(o) => o,
        None => return,
    };
    if let Object::Stream(s) = meta_obj {
        if !s.content.windows(7).any(|w| w == b"pdfaid") {
            report.add_warning(
                "W_PDFA_NO_PDFAID",
                "XMP metadata lacks pdfaid part/conformance (run `make_compliant`)",
            );
        }
    }
}

fn check_no_encryption(inner: &Document, report: &mut ValidationReport) {
    if inner.trailer.has(b"Encrypt") {
        report.add_error(
            "E_PDFA_ENCRYPTION",
            "encrypted PDFs are not PDF/A compliant",
        );
    }
}

fn check_no_javascript(inner: &Document, report: &mut ValidationReport) {
    for (_id, obj) in inner.objects.iter() {
        if let Object::Dictionary(d) = obj {
            if let Ok(s) = d.get(b"S") {
                if let Object::Name(n) = s {
                    if n == b"JavaScript" {
                        report.add_error("E_PDFA_JAVASCRIPT", "JavaScript actions violate PDF/A");
                    }
                }
            }
        }
    }
}

fn check_external_content(inner: &Document, report: &mut ValidationReport) {
    for (_id, obj) in inner.objects.iter() {
        if let Object::Dictionary(d) = obj {
            if let Ok(f) = d.get(b"F") {
                if let Object::String(_, _) = f {
                    report.add_warning(
                        "W_PDFA_EXTERNAL",
                        "external file reference found (/F entry)",
                    );
                }
            }
        }
    }
}

fn check_transparency(
    inner: &Document,
    report: &mut ValidationReport,
    conformance: &PdfAConformance,
) {
    let needs_caution = matches!(
        conformance,
        PdfAConformance::PdfA1B | PdfAConformance::PdfA1A
    );
    if !needs_caution {
        return;
    }
    let mut has_transparency = false;
    for (_id, obj) in inner.objects.iter() {
        if let Object::Dictionary(d) = obj {
            if let Ok(g) = d.get(b"Group") {
                if let Object::Dictionary(gd) = g {
                    if let Ok(s) = gd.get(b"S") {
                        if let Object::Name(n) = s {
                            if n == b"Transparency" {
                                has_transparency = true;
                            }
                        }
                    }
                }
            }
        }
    }
    if has_transparency {
        report.add_warning(
            "W_PDFA1_TRANSPARENCY",
            "PDF/A-1 requires special handling for transparency groups",
        );
    }
}

fn check_pdf_ua_marked(inner: &Document, report: &mut ValidationReport) {
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => {
            report.add_error("E_UA_CATALOG", "missing catalog");
            return;
        }
    };
    if !catalog.has(b"MarkInfo") {
        report.add_warning(
            "W_UA_MARKED",
            "document is not marked as Tagged (/MarkInfo missing)",
        );
    }
}

fn check_struct_tree_root(inner: &Document, report: &mut ValidationReport) {
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => return,
    };
    if !catalog.has(b"StructTreeRoot") {
        report.add_warning("W_UA_STRUCTURE", "document has no structure tree root");
    }
}

fn check_xmp_ua(inner: &Document, report: &mut ValidationReport) {
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => return,
    };
    let meta_ref = match catalog.get(b"Metadata") {
        Ok(m) => m,
        Err(_) => {
            report.add_warning(
                "W_UA_NO_XMP",
                "PDF/UA requires XMP metadata with pdfuaid part",
            );
            return;
        }
    };
    let meta_id = match meta_ref.as_reference() {
        Ok(r) => r,
        Err(_) => {
            report.add_warning("W_UA_META_FORMAT", "metadata not a reference");
            return;
        }
    };
    let meta_obj = match inner.objects.get(&meta_id) {
        Some(o) => o,
        None => return,
    };
    if let Object::Stream(s) = meta_obj {
        let needle = b"pdfuaid";
        if !s.content.windows(needle.len()).any(|w| w == needle) {
            report.add_warning("W_UA_PDFUAID", "XMP metadata missing pdfuaid identifier");
        }
    }
}

fn find_catalog_id(inner: &Document) -> crate::PdfResult<(u32, u16)> {
    let root_ref = inner
        .trailer
        .get(b"Root")
        .map_err(|e| crate::PdfError::Generation(format!("trailer Root: {}", e)))?;
    root_ref
        .as_reference()
        .map_err(|e| crate::PdfError::Generation(format!("Root not a ref: {}", e)))
}
