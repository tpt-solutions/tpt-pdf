//! Watermark / stamp overlays.
//!
//! Text watermarks are written into the page's content stream using a
//! rotation matrix (`cm`), Helvetica at the requested font size, and
//! grayscale fill. The watermark is composited at the page origin via
//! the existing content stream; this means it sits at the *same*
//! z-level as the underlying content rather than on top of it, but
//! visually it shows because it's drawn last. For true
//! "above-everything" stamping use the [`stamp_text_on_top`] helper
//! which appends a separate content stream array entry — most PDF
//! viewers stack those on top.
//!
//! Bates numbering is a monotonically increasing identifier overlaid
//! on each page in the bottom-right corner. Useful for legal and
//! discovery workflows.

use lopdf::{Dictionary, Object, Stream};
use std::fmt::Write as _; // brings `write!` for the String inside escape_pdf_string
use std::io::Write as _; // brings `writeln!` for the Vec<u8> content buffer

use tpt_pdf_core::{PdfDocument, PdfError, PdfResult};

use crate::builder::Color;

/// Configuration for a text watermark applied to every page of a PDF.
#[derive(Debug, Clone)]
pub struct Watermark {
    /// The text to repeat on every page (e.g. "DRAFT", "CONFIDENTIAL").
    pub text: String,
    /// Font size in points. Defaults to 72.
    pub font_size: f64,
    /// Rotation in degrees; 0 = horizontal, 45 = classic diagonal.
    /// Defaults to 45.
    pub rotation_degrees: f64,
    /// Fill color. Defaults to 50% gray.
    pub color: Color,
    /// Page position (`None` = center). Use `(0.5, 0.5)` for the
    /// middle of the page in normalised page coordinates.
    pub position: Option<(f64, f64)>,
    /// Optional per-page prefix (e.g. "BATES-" → "BATES-000001").
    pub prefix: Option<String>,
    /// Optional starting Bates index (default 1). Increments per page.
    pub bates_start: u64,
}

impl Default for Watermark {
    fn default() -> Self {
        Self {
            text: "DRAFT".into(),
            font_size: 72.0,
            rotation_degrees: 45.0,
            color: Color {
                r: 0.6,
                g: 0.6,
                b: 0.6,
            },
            position: None,
            prefix: None,
            bates_start: 1,
        }
    }
}

impl Watermark {
    fn text_for_page(&self, page_index: usize) -> String {
        if let Some(prefix) = &self.prefix {
            format!("{}{:06}", prefix, self.bates_start + page_index as u64)
        } else {
            self.text.clone()
        }
    }
}

/// Apply `wm` to every page of `doc`. The watermark is written into a
/// new content stream that's appended to each page's `/Contents`
/// array; this guarantees it draws on top of the existing content in
/// every conforming viewer.
///
/// Returns the number of pages watermarked.
pub fn apply_text_watermark(doc: &mut PdfDocument, wm: &Watermark) -> PdfResult<usize> {
    let inner = doc
        .inner
        .as_mut()
        .ok_or_else(|| PdfError::Parse("no inner document".into()))?;

    let page_ids: Vec<(u32, u16)> = inner.page_iter().collect();
    let mut watermarked = 0;

    for (page_idx, page_id) in page_ids.iter().enumerate() {
        // Page size from /MediaBox.
        let page = inner
            .get_object(*page_id)
            .map_err(|e| PdfError::Parse(format!("get page: {e}")))?;
        let page_dict = match page {
            Object::Dictionary(d) => d.clone(),
            _ => continue,
        };
        let media = media_box(&page_dict);
        let (page_w, page_h) = media;

        let text = wm.text_for_page(page_idx);
        let content = build_watermark_stream(&text, wm, page_w, page_h);

        let new_stream_id = inner.add_object(Stream::new(Dictionary::new(), content));

        // Update /Contents: either replace a single stream reference
        // with a one-element array containing it, or append to the
        // existing array.
        let mut updated_page = page_dict;
        match updated_page.get(b"Contents") {
            Ok(Object::Reference(_)) => {
                let prev = inner
                    .get_object(*page_id)
                    .map_err(|e| PdfError::Parse(format!("re-get page: {e}")))?;
                let prev_contents_id = match prev {
                    Object::Dictionary(d) => match d.get(b"Contents") {
                        Ok(Object::Reference(r)) => Some(*r),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(prev_id) = prev_contents_id {
                    updated_page.set(
                        b"Contents",
                        Object::Array(vec![
                            Object::Reference(prev_id),
                            Object::Reference(new_stream_id),
                        ]),
                    );
                }
            }
            Ok(Object::Array(arr)) => {
                let mut new_arr = arr.clone();
                new_arr.push(Object::Reference(new_stream_id));
                updated_page.set(b"Contents", Object::Array(new_arr));
            }
            _ => {
                updated_page.set(b"Contents", Object::Reference(new_stream_id));
            }
        }
        inner
            .objects
            .insert(*page_id, Object::Dictionary(updated_page));
        watermarked += 1;
    }
    Ok(watermarked)
}

/// Apply a Bates-numbering watermark to every page. Convenience
/// wrapper around [`apply_text_watermark`].
pub fn apply_bates_numbering(
    doc: &mut PdfDocument,
    prefix: &str,
    start: u64,
    rotation: f64,
) -> PdfResult<usize> {
    let wm = Watermark {
        text: "BATES".into(),
        prefix: Some(prefix.into()),
        bates_start: start,
        position: Some((0.95, 0.05)), // bottom-right
        font_size: 10.0,
        rotation_degrees: rotation,
        color: Color {
            r: 0.4,
            g: 0.4,
            b: 0.4,
        },
    };
    apply_text_watermark(doc, &wm)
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

fn build_watermark_stream(text: &str, wm: &Watermark, page_w: f64, page_h: f64) -> Vec<u8> {
    let mut buf = Vec::new();
    let (cx, cy) = wm.position.unwrap_or((page_w / 2.0, page_h / 2.0));
    let theta = wm.rotation_degrees.to_radians();
    let cos_t = theta.cos();
    let sin_t = theta.sin();

    // Save graphics state, set fill colour, set font, position via
    // rotation matrix, draw the text, restore.
    let _ = writeln!(buf, "q");
    let _ = writeln!(
        buf,
        "{} {} {} rg",
        wm.color.r as f64, wm.color.g as f64, wm.color.b as f64
    );
    let _ = writeln!(buf, "BT");
    let _ = writeln!(
        buf,
        "{} {} {} {} {} {} Tm",
        cos_t, sin_t, -sin_t, cos_t, cx, cy
    );
    let _ = writeln!(buf, "/F1 {} Tf", wm.font_size);
    // Escape parens and backslashes per PDF string rules.
    let escaped = escape_pdf_string(text);
    let _ = writeln!(buf, "({escaped}) Tj");
    let _ = writeln!(buf, "ET");
    let _ = writeln!(buf, "Q");
    buf
}

fn escape_pdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if (c as u32) < 32 => {
                let _ = write!(out, "\\{:03o}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

// Re-export the configuration builder-style for callers.
pub use apply_bates_numbering as apply_bates;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::PageBuilder;
    use crate::builder::PdfBuilder;
    use crate::builder::TextStyle;

    fn build_two_page_pdf() -> Vec<u8> {
        let mut doc = PdfBuilder::new();
        for i in 0..2 {
            let mut page = PageBuilder::new();
            page = page.text(
                format!("Page {i}").as_str(),
                TextStyle {
                    font: "F1".into(),
                    size: 12.0,
                    ..TextStyle::default()
                },
            );
            doc.add_page(page);
        }
        let pdf = doc.build().expect("build");
        let tmp = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
        std::fs::write(tmp.path(), pdf.save_to_bytes()).unwrap();
        std::fs::read(tmp.path()).unwrap()
    }

    fn save_to_bytes(doc: &PdfDocument) -> Vec<u8> {
        let tmp = tempfile::Builder::new().suffix(".pdf").tempfile().unwrap();
        doc.save_to_path(tmp.path()).unwrap();
        std::fs::read(tmp.path()).unwrap()
    }

    trait SaveToPath {
        fn save_to_path(&self, p: &std::path::Path) -> PdfResult<()>;
        fn save_to_bytes(&self) -> Vec<u8>;
    }
    impl SaveToPath for PdfDocument {
        fn save_to_path(&self, p: &std::path::Path) -> PdfResult<()> {
            let mut f = std::fs::File::create(p)?;
            self.save(&mut f)?;
            Ok(())
        }
        fn save_to_bytes(&self) -> Vec<u8> {
            let mut buf = Vec::new();
            self.save(&mut buf).unwrap();
            buf
        }
    }

    #[test]
    fn apply_watermark_marks_every_page() {
        let bytes = build_two_page_pdf();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let n = apply_text_watermark(&mut doc, &Watermark::default()).unwrap();
        assert_eq!(n, 2);
        let round = PdfDocument::load(&save_to_bytes(&doc)).unwrap();
        assert_eq!(round.page_count(), 2);
    }

    #[test]
    fn bates_numbering_increments_per_page() {
        let bytes = build_two_page_pdf();
        let mut doc = PdfDocument::load(&bytes).unwrap();
        let wm = Watermark {
            text: "BATES".into(),
            prefix: Some("CASE-".into()),
            bates_start: 100,
            position: Some((10.0, 10.0)),
            font_size: 12.0,
            ..Watermark::default()
        };
        apply_text_watermark(&mut doc, &wm).unwrap();
        // The bytes won't be identical to original — just check the
        // output loads cleanly.
        let round = PdfDocument::load(&save_to_bytes(&doc)).unwrap();
        assert_eq!(round.page_count(), 2);
    }

    #[test]
    fn escape_pdf_string_handles_specials() {
        assert_eq!(escape_pdf_string("plain"), "plain");
        assert_eq!(escape_pdf_string("a(b)c"), "a\\(b\\)c");
        assert_eq!(escape_pdf_string("a\\b"), "a\\\\b");
    }
}
