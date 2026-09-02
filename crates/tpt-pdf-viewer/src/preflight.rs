use tpt_pdf_core::PdfDocument;

use crate::PdfResult;

#[derive(Debug, Clone)]
pub struct PreflightIssue {
    pub severity: Severity,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Default)]
pub struct PreflightReport {
    pub issues: Vec<PreflightIssue>,
}

impl PreflightReport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, severity: Severity, code: impl Into<String>, message: impl Into<String>) {
        self.issues.push(PreflightIssue {
            severity,
            code: code.into(),
            message: message.into(),
        });
    }

    pub fn errors(&self) -> impl Iterator<Item = &PreflightIssue> {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &PreflightIssue> {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Warning)
    }
}

pub fn check(doc: &PdfDocument, opts: PreflightOptions) -> PdfResult<PreflightReport> {
    let mut report = PreflightReport::new();
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("no inner".into()))?;
    let fonts = match crate::font_identifier::identify(doc) {
        Ok(f) => f,
        Err(_) => Vec::new(),
    };
    let unembedded: Vec<_> = fonts
        .iter()
        .filter(|f| !f.embedded && !f.is_standard_14)
        .collect();
    for f in &unembedded {
        report.add(
            Severity::Warning,
            "PREFLIGHT_MISSING_FONT",
            format!("font {:?} is referenced but not embedded", f.name),
        );
    }

    let page_objs: Vec<_> = inner.page_iter().collect();
    for page_id in page_objs {
        let images = inner.get_page_images(page_id).unwrap_or_default();
        for img in &images {
            let w = img.width as f64;
            let h = img.height as f64;
            if let Ok((mx, my, mx2, my2)) = read_media_box(inner, page_id) {
                let page_w = (mx2 - mx).abs();
                let page_h = (my2 - my).abs();
                let coverage = (w * h) / (page_w * page_h).max(1.0);
                if opts.print_resolution && (w < 300.0 || h < 300.0) && coverage > 0.05 {
                    report.add(
                        Severity::Warning,
                        "PREFLIGHT_LOW_RES_IMAGE",
                        format!(
                            "image on page {} is {w}x{h} pts (expected >= 300 for print)",
                            page_id.0
                        ),
                    );
                }
            }
        }

        let resources = inner
            .get_dictionary(page_id)
            .ok()
            .and_then(|d| d.get(b"Resources").ok())
            .and_then(|r| r.as_dict().ok());
        if let Some(res) = resources {
            if let Ok(cs) = res.get(b"ColorSpace") {
                if let lopdf::Object::Dictionary(d) = cs {
                    for (_, v) in d.iter() {
                        let name = match v {
                            lopdf::Object::Name(n) => String::from_utf8_lossy(n).into_owned(),
                            _ => continue,
                        };
                        if opts.print_color && !name.contains("CMYK") && !name.contains("CalRGB")
                            && !name.contains("CalGray") && !name.contains("ICCBased")
                            && !name.contains("Separation")
                            && !name.contains("DeviceN")
                            && !name.contains("Lab")
                        {
                            report.add(
                                Severity::Warning,
                                "PREFLIGHT_NON_CMYK",
                                format!("page {} uses color space {:?}", page_id.0, name),
                            );
                        }
                    }
                }
            }
        }
    }

    Ok(report)
}

#[derive(Debug, Clone, Default)]
pub struct PreflightOptions {
    pub print_resolution: bool,
    pub print_color: bool,
}

fn read_media_box(
    doc: &lopdf::Document,
    page_id: lopdf::ObjectId,
) -> PdfResult<(f64, f64, f64, f64)> {
    let dict = doc
        .get_dictionary(page_id)
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("page dict: {e}")))?;
    let arr = match dict.get(b"MediaBox") {
        Ok(o) => o,
        Err(_) => return Err(tpt_pdf_core::PdfError::Parse("MediaBox missing".into())),
    };
    let arr = arr
        .as_array()
        .map_err(|e| tpt_pdf_core::PdfError::Parse(format!("MediaBox: {e}")))?;
    if arr.len() != 4 {
        return Err(tpt_pdf_core::PdfError::Parse("MediaBox arity".into()));
    }
    let mut nums = [0.0_f64; 4];
    for (i, v) in arr.iter().enumerate() {
        nums[i] = match v {
            lopdf::Object::Real(r) => *r as f64,
            lopdf::Object::Integer(i) => *i as f64,
            _ => return Err(tpt_pdf_core::PdfError::Parse("non-numeric".into())),
        };
    }
    Ok((nums[0], nums[1], nums[2], nums[3]))
}
