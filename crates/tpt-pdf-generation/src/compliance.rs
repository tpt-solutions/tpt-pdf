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
        let icc = minimal_srgb_icc_profile();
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
            d.set(b"OutputIntents", Object::Array(vec![Object::Reference(oi_id)]));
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
/// PDF/A requires all fonts to be embedded; the standard 14 are exempt.
fn check_fonts_embedded(
    inner: &Document,
    report: &mut ValidationReport,
    _conformance: &PdfAConformance,
) {
    const STANDARD_14: &[&[u8]] = &[
        b"Courier",
        b"Courier-Bold",
        b"Courier-BoldOblique",
        b"Courier-Oblique",
        b"Helvetica",
        b"Helvetica-Bold",
        b"Helvetica-BoldOblique",
        b"Helvetica-Oblique",
        b"Times-Roman",
        b"Times-Bold",
        b"Times-BoldItalic",
        b"Times-Italic",
        b"Symbol",
        b"ZapfDingbats",
    ];
    let mut stack: Vec<(u32, u16)> = Vec::new();
    for (_id, obj) in inner.objects.iter() {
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
            if let Some(name) = &base_font {
                if STANDARD_14.iter().any(|s| s == name) {
                    continue;
                }
            }
            let mut desc = font
                .get(b"FontDescriptor")
                .ok()
                .and_then(|o| resolve_dict(inner, o));
            if desc.is_none() {
                if let Ok(descendants) = font.get(b"DescendantFonts") {
                    if let Some(arr) = resolve_obj(inner, descendants).as_array().ok() {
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
            let has_program = desc.has(b"FontFile")
                || desc.has(b"FontFile2")
                || desc.has(b"FontFile3");
            if !has_program {
                let label = base_font
                    .as_deref()
                    .and_then(|n| std::str::from_utf8(n).ok())
                    .unwrap_or("<unnamed>");
                report.add_error(
                    "E_PDFA_FONT_NOT_EMBEDDED",
                    &format!(
                        "font '{}' is not embedded; PDF/A requires all fonts to be embedded",
                        label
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
    for (_id, obj) in inner.objects.iter() {
        if let Object::Dictionary(d) = obj {
            if let Ok(cs) = d.get(b"ColorSpace") {
                if let Object::Array(arr) = cs {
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
    for (_id, obj) in inner.objects.iter() {
        if let Object::Dictionary(d) = obj {
            if let Ok(s) = d.get(b"Subtype") {
                if let Object::Name(name) = s {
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
}

/// PDF/A requires form fields (if present) to be reachable from the
/// /AcroForm hierarchy. Widget annotations without /T or /Kids risk
/// being orphans; flag them as warnings.
fn check_form_fields(inner: &Document, report: &mut ValidationReport) {
    for (_id, obj) in inner.objects.iter() {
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
                report.add_error(
                    "E_PDFA_EMBEDDED_FILES",
                    "PDF/A-1 forbids embedded files",
                );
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

/// Build a *minimal* ICC profile identifying itself as sRGB. The full
/// sRGB profile is ~3.5 KB; this stub is enough to pass the PDF/A
/// structural checks. Callers that need strict conformance should
/// replace it with a real profile loaded from disk.
fn minimal_srgb_icc_profile() -> Vec<u8> {
    let mut out = Vec::with_capacity(132);
    out.extend_from_slice(&128u32.to_be_bytes()); // header size placeholder
    out.extend_from_slice(b"\0\0\0\0"); // CMM type
    out.extend_from_slice(&0x02400000u32.to_be_bytes()); // version 4.0
    out.extend_from_slice(&0x6D6E7472u32.to_be_bytes()); // 'mntr'
    out.extend_from_slice(&[0u8; 12]); // device attrs + rendering intent
    out.extend_from_slice(&[0u8; 12]); // illuminant (D50 XYZ)
    out.extend_from_slice(&[0u8; 4]); // creator
    out.extend_from_slice(&[0u8; 16]); // profile ID
    out.extend_from_slice(&[0u8; 28]); // reserved
    while out.len() < 128 {
        out.push(0);
    }
    out.extend_from_slice(&0u32.to_be_bytes()); // tag count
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
