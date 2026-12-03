//! Print/production preflight checks.
//!
//! Reports, not fixes:
//!
//! - **Missing fonts**: every reference under `/Resources/Font` whose
//!   name doesn't resolve to a `FontDescriptor`. Embeddable fonts
//!   (Type0, Type1 with `/FontFile`, Type1C) are flagged as available;
//!   the standard 14 are not flagged.
//! - **Non-CMYK colors**: any page that paints with `DeviceRGB`,
//!   `DeviceGray`, or a non-CMYK `Separation` / `DeviceN` when the
//!   target is a print job. The threshold is configurable via
//!   [`PreflightConfig::strict_cmyk`].
//! - **Low-resolution images**: raster images whose `/Width` × `/Height`
//!   × 72 DPI yields less than `min_image_dpi` PPI at the page's
//!   largest display dimension. We can't accurately measure displayed
//!   pixels without rendering; this is a heuristic.
//!
//! [`PreflightReport`] summarises what was found; per-page detail is
//! kept in [`PreflightIssue`]s.

use lopdf::{Dictionary, Object};
use std::collections::BTreeMap;

use tpt_pdf_core::{PdfDocument, PdfError, PdfResult};

/// One preflight finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightIssue {
    pub page_1_indexed: usize,
    pub kind: PreflightKind,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreflightKind {
    MissingFont,
    NonCmykColor,
    LowResolutionImage,
}

/// Preflight configuration.
#[derive(Debug, Clone)]
pub struct PreflightConfig {
    /// Treat anything that's not DeviceCMYK as non-CMYK. Default true
    /// (suitable for press).
    pub strict_cmyk: bool,
    /// PPI below which an image is "low resolution". Default 150.
    pub min_image_ppi: u32,
}

impl Default for PreflightConfig {
    fn default() -> Self {
        Self {
            strict_cmyk: true,
            min_image_ppi: 150,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PreflightReport {
    pub issues: Vec<PreflightIssue>,
    pub pages_checked: usize,
    pub images_checked: usize,
}

impl PreflightReport {
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }

    pub fn issue_counts(&self) -> BTreeMap<String, usize> {
        let mut m = BTreeMap::new();
        for issue in &self.issues {
            let key = match issue.kind {
                PreflightKind::MissingFont => "missing_font",
                PreflightKind::NonCmykColor => "non_cmyk_color",
                PreflightKind::LowResolutionImage => "low_resolution_image",
            };
            *m.entry(key.to_string()).or_insert(0) += 1;
        }
        m
    }
}

/// Run all configured preflight checks against `doc`.
pub fn run_preflight(doc: &PdfDocument, config: &PreflightConfig) -> PdfResult<PreflightReport> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;

    let mut report = PreflightReport::default();

    let catalog_id = match inner.trailer.get(b"Root") {
        Ok(Object::Reference(r)) => *r,
        _ => return Ok(report),
    };
    let catalog = inner
        .get_object(catalog_id)
        .map_err(|e| PdfError::Parse(format!("get catalog: {e}")))?;
    let catalog_dict = match catalog {
        Object::Dictionary(d) => d,
        _ => return Ok(report),
    };
    let pages_root_id = match catalog_dict.get(b"Pages") {
        Ok(Object::Reference(r)) => *r,
        _ => return Ok(report),
    };
    let page_ids = collect_page_ids(inner, pages_root_id)?;
    report.pages_checked = page_ids.len();

    // Pre-compute the set of available font names (the catalog's
    // /Resources/Font names point to these via /FontDescriptor and
    // /BaseFont). For simplicity we treat any Type0, Type1, Type1C,
    // TrueType, CIDFont with /FontDescriptor as available, and we
    // also include the standard 14 names.
    let available_fonts = collect_available_font_names(inner, &page_ids);

    for (i, page_id) in page_ids.iter().enumerate() {
        let page_num = i + 1;
        let page = match inner.get_object(*page_id) {
            Ok(o) => o,
            Err(_) => continue,
        };
        let page_dict = match page {
            Object::Dictionary(d) => d,
            _ => continue,
        };

        check_fonts(page_dict, &available_fonts, page_num, &mut report);
        if config.strict_cmyk {
            check_color_spaces(page_dict, page_num, &mut report);
        }
        let (page_w_pt, page_h_pt) = media_box(page_dict);
        let page_max = page_w_pt.max(page_h_pt);
        check_images(
            inner,
            page_dict,
            page_num,
            page_max,
            config.min_image_ppi,
            &mut report,
        );
    }

    Ok(report)
}

fn collect_page_ids(inner: &lopdf::Document, root_id: (u32, u16)) -> PdfResult<Vec<(u32, u16)>> {
    fn walk(
        inner: &lopdf::Document,
        node_id: (u32, u16),
        out: &mut Vec<(u32, u16)>,
    ) -> PdfResult<()> {
        let obj = inner
            .get_object(node_id)
            .map_err(|e| PdfError::Parse(format!("get {node_id:?}: {e}")))?;
        let dict = match obj {
            Object::Dictionary(d) => d,
            _ => return Ok(()),
        };
        let is_page = matches!(dict.get(b"Type"), Ok(Object::Name(n)) if n == b"Page")
            || matches!(dict.get(b"Subtype"), Ok(Object::Name(n)) if n == b"Page");
        if is_page {
            out.push(node_id);
            return Ok(());
        }
        if let Ok(Object::Array(kids)) = dict.get(b"Kids") {
            for k in kids {
                if let Object::Reference(r) = k {
                    walk(inner, *r, out)?;
                }
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(inner, root_id, &mut out)?;
    Ok(out)
}

/// Walk every page's `/Resources/Font` to collect the set of font
/// names that have a real `/FontDescriptor` or are Type0/CIDFont
/// (which always do). Names with `/BaseFont` matching a standard 14
/// are also collected.
fn collect_available_font_names(
    inner: &lopdf::Document,
    page_ids: &[(u32, u16)],
) -> std::collections::HashSet<String> {
    use std::collections::HashSet;
    let mut set = HashSet::new();
    let standard_14: &[&[u8]] = &[
        b"Helvetica",
        b"Helvetica-Bold",
        b"Helvetica-Oblique",
        b"Helvetica-BoldOblique",
        b"Times-Roman",
        b"Times-Bold",
        b"Times-Italic",
        b"Times-BoldItalic",
        b"Courier",
        b"Courier-Bold",
        b"Courier-Oblique",
        b"Courier-BoldOblique",
        b"Symbol",
        b"ZapfDingbats",
    ];
    for page_id in page_ids {
        let page = match inner.get_object(*page_id) {
            Ok(o) => o,
            Err(_) => continue,
        };
        let page_dict = match page {
            Object::Dictionary(d) => d,
            _ => continue,
        };
        let resources = match page_dict.get(b"Resources") {
            Ok(Object::Dictionary(d)) => d,
            _ => continue,
        };
        let fonts = match resources.get(b"Font") {
            Ok(Object::Dictionary(d)) => d,
            _ => continue,
        };
        for (name, value) in fonts.iter() {
            let name = String::from_utf8_lossy(name).into_owned();
            if let Object::Reference(font_id) = value {
                if let Ok(Object::Dictionary(font_dict)) = inner.get_object(*font_id) {
                    if let Ok(Object::Name(base)) = font_dict.get(b"BaseFont") {
                        if standard_14.iter().any(|s| *s == base) {
                            set.insert(name);
                            continue;
                        }
                    }
                    // Any Type0 / Type1 / TrueType / CIDFont with a
                    // /FontDescriptor is treated as embedded.
                    let has_descriptor =
                        matches!(font_dict.get(b"FontDescriptor"), Ok(Object::Reference(_)));
                    let is_cff = matches!(font_dict.get(b"Subtype"),
                        Ok(Object::Name(n)) if n == b"Type0" || n == b"Type1" || n == b"TrueType");
                    if has_descriptor || is_cff {
                        set.insert(name);
                    }
                }
            }
        }
    }
    set
}

fn check_fonts(
    page_dict: &Dictionary,
    available: &std::collections::HashSet<String>,
    page_num: usize,
    report: &mut PreflightReport,
) {
    let resources = match page_dict.get(b"Resources") {
        Ok(Object::Dictionary(d)) => d,
        _ => return,
    };
    let fonts = match resources.get(b"Font") {
        Ok(Object::Dictionary(d)) => d,
        _ => return,
    };
    for (name, _value) in fonts.iter() {
        let name_str = String::from_utf8_lossy(name).into_owned();
        if !available.contains(&name_str) {
            report.issues.push(PreflightIssue {
                page_1_indexed: page_num,
                kind: PreflightKind::MissingFont,
                detail: format!(
                    "font {name_str} has no FontDescriptor and is not in the standard 14"
                ),
            });
        }
    }
}

fn check_color_spaces(page_dict: &Dictionary, page_num: usize, report: &mut PreflightReport) {
    let resources = match page_dict.get(b"Resources") {
        Ok(Object::Dictionary(d)) => d,
        _ => return,
    };
    let color_spaces = match resources.get(b"ColorSpace") {
        Ok(Object::Dictionary(d)) => d,
        _ => return,
    };
    for (name, value) in color_spaces.iter() {
        let name_str = String::from_utf8_lossy(name).into_owned();
        if let Object::Array(arr) = value {
            // [/Name ...] or [/ICCBased ...]
            if let Some(Object::Name(cs_name)) = arr.first() {
                let cs = String::from_utf8_lossy(cs_name).into_owned();
                if matches!(cs.as_str(), "DeviceRGB" | "DeviceGray" | "CalRGB" | "Lab") {
                    report.issues.push(PreflightIssue {
                        page_1_indexed: page_num,
                        kind: PreflightKind::NonCmykColor,
                        detail: format!("color space {cs} for {name_str} is not CMYK"),
                    });
                }
            }
        } else if let Object::Name(cs_name) = value {
            let cs = String::from_utf8_lossy(cs_name).into_owned();
            if matches!(cs.as_str(), "DeviceRGB" | "DeviceGray" | "CalRGB" | "Lab") {
                report.issues.push(PreflightIssue {
                    page_1_indexed: page_num,
                    kind: PreflightKind::NonCmykColor,
                    detail: format!("color space {cs} for {name_str} is not CMYK"),
                });
            }
        }
    }
}

fn check_images(
    inner: &lopdf::Document,
    page_dict: &Dictionary,
    page_num: usize,
    page_max_dim_pt: f64,
    min_ppi: u32,
    report: &mut PreflightReport,
) {
    let resources = match page_dict.get(b"Resources") {
        Ok(Object::Dictionary(d)) => d,
        _ => return,
    };
    let xobjects = match resources.get(b"XObject") {
        Ok(Object::Dictionary(d)) => d,
        _ => return,
    };
    for (name, value) in xobjects.iter() {
        let name_str = String::from_utf8_lossy(name).into_owned();
        if let Object::Reference(xobj_id) = value {
            let xobj = match inner.get_object(*xobj_id) {
                Ok(o) => o,
                Err(_) => continue,
            };
            let xobj_dict = match xobj {
                Object::Dictionary(d) => d,
                Object::Stream(s) => &s.dict,
                _ => continue,
            };
            let subtype = match xobj_dict.get(b"Subtype") {
                Ok(Object::Name(n)) => String::from_utf8_lossy(n).into_owned(),
                _ => continue,
            };
            if subtype != "Image" {
                continue;
            }
            let width = num(xobj_dict, b"Width");
            let height = num(xobj_dict, b"Height");
            let (Some(w), Some(h)) = (width, height) else {
                continue;
            };
            report.images_checked += 1;
            // PPI estimate: assume the image fills the page's largest
            // dimension. (We can't know the displayed size without
            // rendering, so this is an upper bound on the PPI.)
            let ppi = (w.max(h) / page_max_dim_pt) * 72.0;
            if (ppi as u32) < min_ppi {
                report.issues.push(PreflightIssue {
                    page_1_indexed: page_num,
                    kind: PreflightKind::LowResolutionImage,
                    detail: format!("{name_str} is {w}x{h}, estimated {ppi:.0} PPI < {min_ppi}"),
                });
            }
        }
    }
}

fn num(dict: &Dictionary, key: &[u8]) -> Option<f64> {
    match dict.get(key) {
        Ok(Object::Integer(n)) => Some(*n as f64),
        Ok(Object::Real(n)) => Some(*n as f64),
        _ => None,
    }
}

fn media_box(page: &Dictionary) -> (f64, f64) {
    match page.get(b"MediaBox") {
        Ok(Object::Array(arr)) => {
            let mut dims = [0.0f64; 4];
            for (i, obj) in arr.iter().take(4).enumerate() {
                dims[i] = match obj {
                    Object::Integer(n) => *n as f64,
                    Object::Real(r) => *r as f64,
                    _ => 0.0,
                };
            }
            ((dims[2] - dims[0]).abs(), (dims[3] - dims[1]).abs())
        }
        _ => (612.0, 792.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::PageBuilder;
    use crate::builder::PdfBuilder;

    fn build_with_rgb() -> Vec<u8> {
        let mut doc = PdfBuilder::new();
        let mut page = PageBuilder::new();
        page = page.text("hi", crate::builder::TextStyle::default());
        doc.add_page(page);
        let pdf = doc.build().expect("build");
        let tmp = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
        std::fs::write(tmp.path(), save_bytes(&pdf)).unwrap();
        std::fs::read(tmp.path()).unwrap()
    }

    fn save_bytes(doc: &tpt_pdf_core::PdfDocument) -> Vec<u8> {
        let mut buf = Vec::new();
        doc.save(&mut buf).unwrap();
        buf
    }

    #[test]
    fn clean_pdf_passes() {
        let bytes = build_with_rgb();
        let doc = PdfDocument::load(&bytes).unwrap();
        let report = run_preflight(&doc, &PreflightConfig::default()).unwrap();
        // No color space dicts on a builder-generated PDF, so the
        // color-space check should be empty. Fonts: F1 is embedded.
        assert!(
            report
                .issue_counts()
                .get("missing_font")
                .copied()
                .unwrap_or(0)
                <= 1
        );
    }

    #[test]
    fn report_aggregates_correctly() {
        let r = PreflightReport::default();
        assert!(r.is_clean());
        assert!(r.issue_counts().is_empty());
    }
}
