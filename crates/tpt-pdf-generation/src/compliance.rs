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
        check_output_intent(inner, &mut report);
        check_fonts_embedded(inner, &mut report, &conformance);
        check_color_spaces(inner, &mut report, &conformance);
        check_annotations(inner, &mut report);
        check_form_fields(inner, &mut report);
        check_embedded_files(inner, &mut report, &conformance);
        Ok(report)
    }

    pub fn make_compliant(
        &self,
        doc: &mut PdfDocument,
        conformance: PdfAConformance,
    ) -> crate::PdfResult<()> {
        self.ensure_xmp_metadata(doc)?;
        self.set_pdf_a_version(doc, &conformance)?;
        self.ensure_output_intent(doc)?;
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
            if let Some(Object::Dictionary(d)) = inner.objects.get_mut(&catalog_obj_id) {
                d.set(b"Metadata", Object::Reference(id));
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

    /// PDF/A requires the document catalog to carry an `/OutputIntents`
    /// array. Most validators accept a single entry pointing at an sRGB
    /// destination color space profile. When the catalog has no output
    /// intent we attach a minimal one and create an ICC profile stream
    /// that identifies itself as sRGB.
    fn ensure_output_intent(&self, doc: &mut PdfDocument) -> crate::PdfResult<()> {
        let inner = doc
            .inner
            .as_mut()
            .ok_or_else(|| crate::PdfError::Generation("no inner document".into()))?;
        let catalog_id = find_catalog_id(inner)?;
        let already = inner
            .objects
            .get(&catalog_id)
            .and_then(|o| o.as_dict().ok())
            .and_then(|d| d.get(b"OutputIntents").ok())
            .and_then(|o| o.as_array().ok())
            .map(|a| !a.is_empty())
            .unwrap_or(false);
        if already {
            return Ok(());
        }
        let icc = srgb_icc_profile();
        let icc_id = (inner.max_id, 0);
        inner.max_id += 1;
        let mut icc_dict = lopdf::Dictionary::new();
        icc_dict.set(b"N", Object::Integer(3));
        inner
            .objects
            .insert(icc_id, Object::Stream(lopdf::Stream::new(icc_dict, icc)));
        let mut oi = lopdf::Dictionary::new();
        oi.set(b"Type", Object::Name(b"OutputIntent".to_vec()));
        oi.set(b"S", Object::Name(b"GTS_PDFA1".to_vec()));
        oi.set(b"OutputConditionIdentifier", Object::string_literal("sRGB"));
        oi.set(b"Info", Object::string_literal("sRGB IEC61966-2.1"));
        oi.set(b"DestOutputProfile", Object::Reference(icc_id));
        let oi_id = (inner.max_id, 0);
        inner.max_id += 1;
        inner.objects.insert(oi_id, Object::Dictionary(oi));
        if let Some(Object::Dictionary(d)) = inner.objects.get_mut(&catalog_id) {
            d.set(
                b"OutputIntents",
                Object::Array(vec![Object::Reference(oi_id)]),
            );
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
    let conf_tag = format!(
        r#"<pdfaid:conformance>{}</pdfaid:conformance>"#,
        conformance
    );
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
        let mut report = ValidationReport {
            is_valid: true,
            ..Default::default()
        };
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
        let meta_ref = inner.objects.get(&catalog_obj_id).and_then(|o| {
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
        // Build (or rebuild) the structure tree so the catalog has a
        // /StructTreeRoot and each page has a /StructParents index.
        crate::structtree::build_structure_tree(doc)?;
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
    for obj in inner.objects.values() {
        if let Object::Dictionary(d) = obj {
            if let Ok(Object::Name(n)) = d.get(b"S") {
                if n == b"JavaScript" {
                    report.add_error("E_PDFA_JAVASCRIPT", "JavaScript actions violate PDF/A");
                }
            }
        }
    }
}

fn check_external_content(inner: &Document, report: &mut ValidationReport) {
    for obj in inner.objects.values() {
        if let Object::Dictionary(d) = obj {
            if let Ok(Object::String(_, _)) = d.get(b"F") {
                report.add_warning(
                    "W_PDFA_EXTERNAL",
                    "external file reference found (/F entry)",
                );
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
    for obj in inner.objects.values() {
        if let Object::Dictionary(d) = obj {
            if let Ok(Object::Dictionary(gd)) = d.get(b"Group") {
                if let Ok(Object::Name(n)) = gd.get(b"S") {
                    if n == b"Transparency" {
                        has_transparency = true;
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

/// PDF/A requires the catalog to carry an `/OutputIntents` array naming
/// the destination color space. Reports an error if the entry is missing
/// for any conformance level (PDF/A-1, 2, and 3 all require it).
fn check_output_intent(inner: &Document, report: &mut ValidationReport) {
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => return,
    };
    let ok = catalog
        .get(b"OutputIntents")
        .ok()
        .and_then(|o| o.as_array().ok())
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    if !ok {
        report.add_error(
            "E_PDFA_OUTPUT_INTENT",
            "PDF/A requires an /OutputIntents entry in the document catalog (run `make_compliant`)",
        );
    }
}

/// Walks every page's `/Resources /Font` dict and reports any font that
/// has no embedded program (no `/FontFile`, `/FontFile2`, or `/FontFile3`).
///
/// All PDF/A parts require every font to be embedded, the standard 14
/// included, so there is no exemption. The `A` (accessible) conformance
/// levels also require a `/ToUnicode` map on every font so text can be
/// extracted.
fn check_fonts_embedded(
    inner: &Document,
    report: &mut ValidationReport,
    conformance: &PdfAConformance,
) {
    let requires_unicode = matches!(
        conformance,
        PdfAConformance::PdfA1A | PdfAConformance::PdfA2A | PdfAConformance::PdfA3A
    );
    let mut stack: Vec<(u32, u16)> = Vec::new();
    for obj in inner.objects.values() {
        if let Object::Dictionary(d) = obj {
            if let Ok(pages) = d.get(b"Pages") {
                if let Ok(pages_id) = pages.as_reference() {
                    stack.push(pages_id);
                }
            }
        }
    }
    let mut seen: std::collections::HashSet<(u32, u16)> = std::collections::HashSet::new();
    while let Some(page_id) = stack.pop() {
        if !seen.insert(page_id) {
            continue;
        }
        let Some(Object::Dictionary(page)) = inner.objects.get(&page_id) else {
            continue;
        };
        if let Ok(pages_ref) = page.get(b"Pages") {
            if let Ok(pages_id) = pages_ref.as_reference() {
                stack.push(pages_id);
            }
        }
        let resources = match page.get(b"Resources") {
            Ok(r) => r,
            Err(_) => continue,
        };
        let resources_dict = match resolve_dict(inner, resources) {
            Some(d) => d,
            None => continue,
        };
        let font_dict = match resources_dict.get(b"Font") {
            Ok(f) => f,
            Err(_) => continue,
        };
        let font_dict = match resolve_dict(inner, font_dict) {
            Some(d) => d,
            None => continue,
        };
        for (_name, font_obj) in font_dict.iter() {
            let font = match resolve_dict(inner, font_obj) {
                Some(d) => d,
                None => continue,
            };
            let base_font = font
                .get(b"BaseFont")
                .ok()
                .and_then(|o| o.as_name().ok())
                .map(|n| n.to_vec());
            let mut desc = font
                .get(b"FontDescriptor")
                .ok()
                .and_then(|o| resolve_dict(inner, o));
            if desc.is_none() {
                if let Ok(descendants) = font.get(b"DescendantFonts") {
                    if let Ok(arr) = resolve_obj(inner, descendants).as_array() {
                        if let Some(first) = arr.first() {
                            if let Some(fd) = resolve_dict(inner, first) {
                                desc = fd
                                    .get(b"FontDescriptor")
                                    .ok()
                                    .and_then(|o| resolve_dict(inner, o));
                            }
                        }
                    }
                }
            }
            let Some(desc) = desc else { continue };
            let has_program =
                desc.has(b"FontFile") || desc.has(b"FontFile2") || desc.has(b"FontFile3");
            let label = base_font
                .as_deref()
                .and_then(|n| std::str::from_utf8(n).ok())
                .unwrap_or("<unnamed>");
            if !has_program {
                report.add_error(
                    "E_PDFA_FONT_NOT_EMBEDDED",
                    &format!(
                        "font '{}' is not embedded; PDF/A requires all fonts to be embedded",
                        label
                    ),
                );
            }
            if requires_unicode && !font.has(b"ToUnicode") {
                report.add_error(
                    "E_PDFA_FONT_NO_TOUNICODE",
                    &format!(
                        "font '{}' has no ToUnicode map; PDF/A-{:?} requires one",
                        label, conformance
                    ),
                );
            }
        }
    }
}

/// PDF/A-1 prohibits colorspaces other than DeviceGray, DeviceRGB,
/// DeviceCMYK, and ICCBased variants of those. PDF/A-2 and 3 also allow
/// CalRGB / CalGray / Lab. Flag the rest as warnings.
fn check_color_spaces(
    inner: &Document,
    report: &mut ValidationReport,
    conformance: &PdfAConformance,
) {
    let allowed_p1: &[&[u8]] = &[b"DeviceGray", b"DeviceRGB", b"DeviceCMYK", b"ICCBased"];
    let allowed_p2: &[&[u8]] = &[
        b"DeviceGray",
        b"DeviceRGB",
        b"DeviceCMYK",
        b"ICCBased",
        b"CalGray",
        b"CalRGB",
        b"Lab",
    ];
    let allowed = match conformance {
        PdfAConformance::PdfA1A | PdfAConformance::PdfA1B => allowed_p1,
        _ => allowed_p2,
    };
    for obj in inner.objects.values() {
        if let Object::Dictionary(d) = obj {
            if let Ok(Object::Array(arr)) = d.get(b"ColorSpace") {
                if let Some(Object::Name(name)) = arr.first() {
                    if !allowed.iter().any(|a| a == name) {
                        let allowed_names: Vec<String> = allowed
                            .iter()
                            .map(|a| String::from_utf8_lossy(a).into_owned())
                            .collect();
                        report.add_warning(
                            "W_PDFA_COLORSPACE",
                            &format!(
                                "non-PDF/A color space {:?} used; allowed: {:?}",
                                String::from_utf8_lossy(name),
                                allowed_names
                            ),
                        );
                    }
                }
            }
        }
    }
}

/// PDF/A-1 disallows annotations that don't have an explicit `/F` print
/// flag set. We surface a warning for any annotation that doesn't carry
/// the flag.
fn check_annotations(inner: &Document, report: &mut ValidationReport) {
    const ANNOT_TYPES: &[&[u8]] = &[
        b"Link",
        b"Text",
        b"FreeText",
        b"Line",
        b"Square",
        b"Circle",
        b"Polygon",
        b"PolyLine",
        b"Highlight",
        b"Underline",
        b"Squiggly",
        b"StrikeOut",
        b"Stamp",
        b"Ink",
        b"Popup",
        b"FileAttachment",
        b"Sound",
        b"Movie",
        b"Widget",
        b"Screen",
        b"PrinterMark",
        b"TrapNet",
        b"Watermark",
        b"3D",
        b"Redact",
    ];
    for obj in inner.objects.values() {
        if let Object::Dictionary(d) = obj {
            if let Ok(Object::Name(name)) = d.get(b"Subtype") {
                if ANNOT_TYPES.iter().any(|a| a == name) && !d.has(b"F") {
                    report.add_warning(
                        "W_PDFA_ANNOT_PRINT_FLAG",
                        &format!(
                            "annotation of subtype {:?} lacks /F print flag",
                            String::from_utf8_lossy(name)
                        ),
                    );
                }
            }
        }
    }
}

/// PDF/A requires form fields (if present) to be reachable from the
/// /AcroForm hierarchy. Widget annotations without /T or /Kids risk
/// being orphans; flag them as warnings.
fn check_form_fields(inner: &Document, report: &mut ValidationReport) {
    for obj in inner.objects.values() {
        if let Object::Dictionary(d) = obj {
            let is_widget = d
                .get(b"Subtype")
                .ok()
                .and_then(|o| o.as_name().ok())
                .map(|n| n == b"Widget")
                .unwrap_or(false);
            if is_widget && !d.has(b"T") && !d.has(b"Kids") {
                report.add_warning(
                    "W_PDFA_FORM_NO_T",
                    "form widget has neither /T nor /Kids — may be unreachable from /AcroForm",
                );
            }
        }
    }
}

/// PDF/A-1 forbids embedded files (no /EmbeddedFiles at all). PDF/A-2 and
/// 3 allow them, but only inside an /AF entry tied to an annotation.
fn check_embedded_files(
    inner: &Document,
    report: &mut ValidationReport,
    conformance: &PdfAConformance,
) {
    let catalog = match inner.catalog() {
        Ok(c) => c,
        Err(_) => return,
    };
    let has_embedded = catalog.has(b"EmbeddedFiles")
        || (catalog.has(b"Names")
            && inner
                .objects
                .iter()
                .any(|(_, o)| matches!(o, Object::Dictionary(d) if d.has(b"EmbeddedFiles"))));
    if has_embedded {
        match conformance {
            PdfAConformance::PdfA1A | PdfAConformance::PdfA1B => {
                report.add_error("E_PDFA_EMBEDDED_FILES", "PDF/A-1 forbids embedded files");
            }
            _ => {
                report.add_warning(
                    "W_PDFA_EMBEDDED_FILES",
                    "PDF/A-2/3: embedded files must be associated with an annotation /AF entry",
                );
            }
        }
    }
}

fn resolve_obj<'a>(inner: &'a Document, obj: &'a Object) -> &'a Object {
    if let Object::Reference(id) = obj {
        inner.objects.get(id).unwrap_or(obj)
    } else {
        obj
    }
}

fn resolve_dict<'a>(inner: &'a Document, obj: &'a Object) -> Option<&'a lopdf::Dictionary> {
    resolve_obj(inner, obj).as_dict().ok()
}

/// Build a valid ICC v2 display profile for sRGB (IEC 61966-2.1).
///
/// It is a matrix/TRC profile: the D50-adapted sRGB primaries (rXYZ, gXYZ,
/// bXYZ), the D50 media white point (wtpt), one gamma-2.2 curve per channel
/// (rTRC, gTRC, bTRC) and the textual tags desc and cprt. The header
/// carries the fixed PCS illuminant and a fixed creation date, so the
/// output is deterministic.
///
/// The TRC is a pure gamma of 2.2 rather than the piecewise sRGB curve.
/// That is the common approximation, and the profile is valid as an
/// OutputIntent DestOutputProfile.
pub(crate) fn srgb_icc_profile() -> Vec<u8> {
    // D50 PCS white point, s15Fixed16 as used in the header illuminant.
    const D50: [f64; 3] = [0.9642, 1.0, 0.8249];
    // sRGB primaries adapted to D50 (Bradford), as published in IEC 61966-2.1.
    const RED: [f64; 3] = [0.4360747, 0.2225045, 0.0139322];
    const GREEN: [f64; 3] = [0.3850649, 0.7168786, 0.0971045];
    const BLUE: [f64; 3] = [0.1430804, 0.0606169, 0.7141733];

    let s15 = |v: f64| ((v * 65536.0).round() as i32).to_be_bytes();
    let xyz_tag = |xyz: [f64; 3]| {
        let mut t = b"XYZ \0\0\0\0".to_vec();
        for v in xyz {
            t.extend_from_slice(&s15(v));
        }
        t
    };
    let curve_tag = || {
        // curveType with one entry is a gamma in u8Fixed8 (2.2 -> 0x0233).
        let mut t = b"curv\0\0\0\0".to_vec();
        t.extend_from_slice(&1u32.to_be_bytes());
        t.extend_from_slice(&((2.2f64 * 256.0).round() as u16).to_be_bytes());
        t
    };
    let ascii_text = |text: &str| {
        let mut t = b"text\0\0\0\0".to_vec();
        t.extend_from_slice(text.as_bytes());
        t.push(0);
        t
    };
    let desc_text = "sRGB IEC61966-2.1";
    let mut desc = b"desc\0\0\0\0".to_vec();
    desc.extend_from_slice(&((desc_text.len() + 1) as u32).to_be_bytes());
    desc.extend_from_slice(desc_text.as_bytes());
    desc.push(0);
    desc.extend_from_slice(&[0u8; 4 + 4 + 2 + 1 + 67]); // empty Unicode and ScriptCode parts

    let tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"desc", desc),
        (b"cprt", ascii_text("No copyright; sRGB reference profile")),
        (b"wtpt", xyz_tag(D50)),
        (b"rXYZ", xyz_tag(RED)),
        (b"gXYZ", xyz_tag(GREEN)),
        (b"bXYZ", xyz_tag(BLUE)),
        (b"rTRC", curve_tag()),
        (b"gTRC", curve_tag()),
        (b"bTRC", curve_tag()),
    ];

    let header_len = 128;
    let table_len = 4 + tags.len() * 12;
    let mut data_offset = header_len + table_len;
    let mut table = Vec::with_capacity(table_len);
    table.extend_from_slice(&(tags.len() as u32).to_be_bytes());
    let mut body = Vec::new();
    for (sig, data) in &tags {
        table.extend_from_slice(*sig);
        table.extend_from_slice(&(data_offset as u32).to_be_bytes());
        table.extend_from_slice(&(data.len() as u32).to_be_bytes());
        body.extend_from_slice(data);
        data_offset += data.len();
        while body.len() % 4 != 0 {
            body.push(0);
            data_offset += 1;
        }
    }
    let total = header_len + table.len() + body.len();

    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&(total as u32).to_be_bytes()); // profile size
    out.extend_from_slice(&[0u8; 4]); // preferred CMM
    out.extend_from_slice(&0x0210_0000u32.to_be_bytes()); // version 2.1.0
    out.extend_from_slice(b"mntr"); // device class: display
    out.extend_from_slice(b"RGB "); // colour space
    out.extend_from_slice(b"XYZ "); // profile connection space
                                    // Creation date 2000-01-01 00:00:00 (fixed for reproducible output).
    out.extend_from_slice(&[0x07, 0xD0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(b"acsp"); // file signature
    out.extend_from_slice(&[0u8; 4]); // primary platform
    out.extend_from_slice(&[0u8; 4]); // flags
    out.extend_from_slice(&[0u8; 4]); // device manufacturer
    out.extend_from_slice(&[0u8; 4]); // device model
    out.extend_from_slice(&[0u8; 8]); // device attributes
    out.extend_from_slice(&[0u8; 4]); // rendering intent: perceptual
    out.extend_from_slice(&s15(D50[0]));
    out.extend_from_slice(&s15(D50[1]));
    out.extend_from_slice(&s15(D50[2])); // PCS illuminant
    out.extend_from_slice(&[0u8; 4]); // profile creator
    out.extend_from_slice(&[0u8; 16]); // profile ID (optional in v2)
    out.extend_from_slice(&[0u8; 28]); // reserved
    debug_assert_eq!(out.len(), header_len);
    out.extend_from_slice(&table);
    out.extend_from_slice(&body);
    out
}

pub(crate) fn find_catalog_id(inner: &Document) -> crate::PdfResult<(u32, u16)> {
    let root_ref = inner
        .trailer
        .get(b"Root")
        .map_err(|e| crate::PdfError::Generation(format!("trailer Root: {}", e)))?;
    root_ref
        .as_reference()
        .map_err(|e| crate::PdfError::Generation(format!("Root not a ref: {}", e)))
}

#[cfg(test)]
mod icc_tests {
    use super::srgb_icc_profile;

    fn u32_at(data: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
    }

    #[test]
    fn srgb_profile_has_valid_header_and_tag_table() {
        let profile = srgb_icc_profile();
        assert!(profile.len() > 128);
        assert_eq!(
            u32_at(&profile, 0) as usize,
            profile.len(),
            "header size field"
        );
        assert_eq!(&profile[12..16], b"mntr", "device class");
        assert_eq!(&profile[16..20], b"RGB ", "colour space");
        assert_eq!(&profile[20..24], b"XYZ ", "PCS");
        assert_eq!(&profile[36..40], b"acsp", "file signature");

        let tag_count = u32_at(&profile, 128) as usize;
        assert_eq!(tag_count, 9);
        let mut sigs = Vec::new();
        for i in 0..tag_count {
            let entry = 132 + i * 12;
            let sig = &profile[entry..entry + 4];
            let offset = u32_at(&profile, entry + 4) as usize;
            let size = u32_at(&profile, entry + 8) as usize;
            assert_eq!(offset % 4, 0, "tag offset must be 4-byte aligned");
            assert!(offset + size <= profile.len(), "tag data in bounds");
            sigs.push(String::from_utf8_lossy(sig).into_owned());
        }
        for required in [
            "desc", "cprt", "wtpt", "rXYZ", "gXYZ", "bXYZ", "rTRC", "gTRC", "bTRC",
        ] {
            assert!(sigs.iter().any(|s| s == required), "missing tag {required}");
        }
    }

    #[test]
    fn srgb_profile_colorant_tags_hold_xyz_data() {
        let profile = srgb_icc_profile();
        let tag_count = u32_at(&profile, 128) as usize;
        for i in 0..tag_count {
            let entry = 132 + i * 12;
            if &profile[entry..entry + 4] == b"rXYZ" {
                let offset = u32_at(&profile, entry + 4) as usize;
                assert_eq!(&profile[offset..offset + 4], b"XYZ ");
                // Red colorant Y is about 0.2225 (s15Fixed16).
                let y = u32_at(&profile, offset + 12) as i32 as f64 / 65536.0;
                assert!((y - 0.2225045).abs() < 1e-4, "rXYZ Y = {y}");
            }
        }
    }
}
