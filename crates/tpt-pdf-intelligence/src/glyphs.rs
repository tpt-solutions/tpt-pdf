//! Per-glyph positions for a page.
//!
//! The block extractor in [`crate::extractor`] estimates text widths. This
//! module runs the text state (`Tm`, `Tc`, `Tw`, `Tz`, `Ts`, `TL`, `Tf`, `cm`,
//! `q`/`Q`) and takes each glyph's advance from the font's `/Widths` array, so
//! a glyph's box is where it is drawn in page user space.
//!
//! Scope:
//! * Simple (single-byte) fonts use `/FirstChar` and `/Widths`. A font without
//!   widths falls back to 600 units for Courier-named fonts and 500 otherwise.
//! * Type0 (two-byte) fonts are positioned by the fallback width. Their glyphs
//!   are reported as U+FFFD, since mapping CIDs to text needs a ToUnicode map.
//! * Glyph boxes are the advance box from baseline to one font size. They are
//!   not the font's real ascent and descent.

use std::collections::HashMap;

use tpt_pdf_core::lopdf::{self, Dictionary, Object};
use tpt_pdf_core::{Page, PdfDocument, PdfResult};

use crate::content_stream::PdfOperator;

/// One glyph as drawn: the character and its box `[x1, y1, x2, y2]` in page
/// user space (PDF points, origin bottom-left).
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    pub ch: char,
    pub bbox: [f64; 4],
}

/// Affine matrix `[a b c d e f]` in the PDF convention (row vectors).
#[derive(Debug, Clone, Copy, PartialEq)]
struct M([f64; 6]);

impl M {
    const IDENTITY: M = M([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// `self` followed by `other`: the product `self × other`.
    fn then(self, other: M) -> M {
        let a = self.0;
        let b = other.0;
        M([
            a[0] * b[0] + a[1] * b[2],
            a[0] * b[1] + a[1] * b[3],
            a[2] * b[0] + a[3] * b[2],
            a[2] * b[1] + a[3] * b[3],
            a[4] * b[0] + a[5] * b[2] + b[4],
            a[4] * b[1] + a[5] * b[3] + b[5],
        ])
    }

    fn translate(tx: f64, ty: f64) -> M {
        M([1.0, 0.0, 0.0, 1.0, tx, ty])
    }

    fn apply(self, x: f64, y: f64) -> (f64, f64) {
        let m = self.0;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }
}

/// Text and graphics state that `q`/`Q` save and restore.
#[derive(Debug, Clone)]
struct State {
    ctm: M,
    font_size: f64,
    char_spacing: f64,
    word_spacing: f64,
    horiz_scale: f64,
    rise: f64,
    leading: f64,
    font: Option<String>,
}

/// Widths for one font, in 1/1000 em.
#[derive(Debug, Clone)]
struct FontWidths {
    two_byte: bool,
    first_char: u32,
    widths: Vec<f64>,
    fallback: f64,
}

impl FontWidths {
    fn width(&self, code: u32) -> f64 {
        if self.two_byte {
            return self.fallback;
        }
        code.checked_sub(self.first_char)
            .and_then(|i| self.widths.get(i as usize).copied())
            .unwrap_or(self.fallback)
    }
}

/// Glyphs of one page, in drawing order.
pub fn page_glyphs(doc: &PdfDocument, page: &Page) -> PdfResult<Vec<Glyph>> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| tpt_pdf_core::PdfError::Parse("No inner document".into()))?;
    let fonts = page_fonts(inner, page);
    let streams = page.extract_content_streams(inner)?;
    let mut content = Vec::new();
    for stream in &streams {
        content.extend_from_slice(&tpt_pdf_core::decode_stream(stream)?);
        content.push(b'\n');
    }
    let parsed = crate::content_stream::parse_content_stream(&content)?;

    let mut state = State {
        ctm: M::IDENTITY,
        font_size: 1.0,
        char_spacing: 0.0,
        word_spacing: 0.0,
        horiz_scale: 1.0,
        rise: 0.0,
        leading: 0.0,
        font: None,
    };
    let mut stack: Vec<State> = Vec::new();
    let mut tm = M::IDENTITY;
    let mut tlm = M::IDENTITY;
    let mut glyphs = Vec::new();

    for op in &parsed.operators {
        match op {
            PdfOperator::SaveState => stack.push(state.clone()),
            PdfOperator::RestoreState => {
                if let Some(s) = stack.pop() {
                    state = s;
                }
            }
            PdfOperator::ConcatenateMatrix(a, b, c, d, e, f) => {
                state.ctm = M([*a, *b, *c, *d, *e, *f]).then(state.ctm);
            }
            PdfOperator::BeginText => {
                tm = M::IDENTITY;
                tlm = M::IDENTITY;
            }
            PdfOperator::SetFontAndSize(name, size) => {
                state.font_size = *size;
                state.font = Some(name.0.clone());
            }
            PdfOperator::SetTextMatrix(a, b, c, d, e, f) => {
                tm = M([*a, *b, *c, *d, *e, *f]);
                tlm = tm;
            }
            PdfOperator::MoveTextPosition(tx, ty) => {
                tlm = M::translate(*tx, *ty).then(tlm);
                tm = tlm;
            }
            PdfOperator::SetTextLeading(tl) => state.leading = *tl,
            PdfOperator::SetCharacterSpacing(v) => state.char_spacing = *v,
            PdfOperator::SetWordSpacing(v) => state.word_spacing = *v,
            PdfOperator::SetHorizontalScaling(v) => state.horiz_scale = *v / 100.0,
            PdfOperator::SetTextRise(v) => state.rise = *v,
            PdfOperator::ShowText(text) => {
                show(&text.0, &mut state, &mut tm, &fonts, &mut glyphs);
            }
            PdfOperator::ShowTextWithPositioning(elements) => {
                for el in elements {
                    show(&el.text, &mut state, &mut tm, &fonts, &mut glyphs);
                    // TJ numbers move left by thousandths of an em.
                    let tx = -el.adjustment / 1000.0 * state.font_size * state.horiz_scale;
                    tm = M::translate(tx, 0.0).then(tm);
                }
            }
            _ => {}
        }
    }
    Ok(glyphs)
}

/// Draw one string: append a glyph per code and advance the text matrix.
fn show(
    bytes: &[u8],
    state: &mut State,
    tm: &mut M,
    fonts: &HashMap<String, Option<FontWidths>>,
    glyphs: &mut Vec<Glyph>,
) {
    let font = state
        .font
        .as_ref()
        .and_then(|name| fonts.get(name))
        .and_then(|f| f.clone());
    let font = font.unwrap_or(FontWidths {
        two_byte: false,
        first_char: 0,
        widths: Vec::new(),
        fallback: 500.0,
    });
    let step = if font.two_byte { 2 } else { 1 };
    let mut i = 0;
    while i < bytes.len() {
        let (code, ch) = if font.two_byte {
            let end = (i + 2).min(bytes.len());
            let code = bytes[i..end]
                .iter()
                .fold(0u32, |acc, b| (acc << 8) | u32::from(*b));
            (code, '\u{FFFD}')
        } else {
            let code = u32::from(bytes[i]);
            let ch = if code < 0x80 {
                char::from(bytes[i])
            } else {
                char::from_u32(code).unwrap_or('\u{FFFD}')
            };
            (code, ch)
        };
        let w0 = font.width(code) / 1000.0;
        let fs = state.font_size;
        let th = state.horiz_scale;
        // Glyph box in text space: from the origin to the advance, one font
        // size tall, at the text rise. Mapped to user space through Tm and CTM.
        let advance = w0 * fs;
        let to_user = M([th, 0.0, 0.0, 1.0, 0.0, state.rise])
            .then(*tm)
            .then(state.ctm);
        let corners = [
            to_user.apply(0.0, 0.0),
            to_user.apply(advance, 0.0),
            to_user.apply(0.0, fs),
            to_user.apply(advance, fs),
        ];
        let x1 = corners.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
        let x2 = corners
            .iter()
            .map(|c| c.0)
            .fold(f64::NEG_INFINITY, f64::max);
        let y1 = corners.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
        let y2 = corners
            .iter()
            .map(|c| c.1)
            .fold(f64::NEG_INFINITY, f64::max);
        glyphs.push(Glyph {
            ch,
            bbox: [x1, y1, x2, y2],
        });

        // Advance: glyph width, character spacing, and word spacing for the
        // single-byte space code, all scaled by Th.
        let word = if !font.two_byte && code == 32 {
            state.word_spacing
        } else {
            0.0
        };
        let tx = (advance + state.char_spacing + word) * th;
        *tm = M::translate(tx, 0.0).then(*tm);
        i += step;
    }
}

/// Font widths for every font in the page's resources, keyed by resource name.
fn page_fonts(doc: &lopdf::Document, page: &Page) -> HashMap<String, Option<FontWidths>> {
    let mut out = HashMap::new();
    let Some(resources) = resources_of(doc, page) else {
        return out;
    };
    let Some(font_dict) = resources
        .get(b"Font")
        .ok()
        .and_then(|f| resolve(doc, f).as_dict().ok())
    else {
        return out;
    };
    for (name, font_obj) in font_dict.iter() {
        let name = String::from_utf8_lossy(name).into_owned();
        out.insert(
            name,
            font_widths(doc, resolve(doc, font_obj).as_dict().ok()),
        );
    }
    out
}

fn font_widths(doc: &lopdf::Document, font: Option<&Dictionary>) -> Option<FontWidths> {
    let font = font?;
    let subtype = font.get(b"Subtype").ok().and_then(|s| s.as_name().ok());
    let two_byte = subtype == Some(b"Type0");
    let base = font
        .get(b"BaseFont")
        .ok()
        .and_then(|b| b.as_name().ok())
        .map(|n| String::from_utf8_lossy(n).into_owned())
        .unwrap_or_default();
    let fallback = if base.contains("Courier") {
        600.0
    } else {
        500.0
    };
    let first_char = font
        .get(b"FirstChar")
        .ok()
        .and_then(|v| resolve(doc, v).as_i64().ok())
        .unwrap_or(0)
        .max(0) as u32;
    let widths = font
        .get(b"Widths")
        .ok()
        .and_then(|w| resolve(doc, w).as_array().ok())
        .map(|arr| {
            arr.iter()
                .map(|v| number(resolve(doc, v)).unwrap_or(0.0))
                .collect()
        })
        .unwrap_or_default();
    Some(FontWidths {
        two_byte,
        first_char,
        widths,
        fallback,
    })
}

/// The page's Resources dictionary, following `/Parent` for inherited values.
fn resources_of<'a>(doc: &'a lopdf::Document, page: &'a Page) -> Option<&'a Dictionary> {
    let mut node = page.inner_page.as_ref().and_then(|o| dict_of(doc, o))?;
    for _ in 0..32 {
        if let Ok(res) = node.get(b"Resources") {
            return dict_of(doc, res);
        }
        let parent = node.get(b"Parent").ok()?;
        node = dict_of(doc, parent)?;
    }
    None
}

fn dict_of<'a>(doc: &'a lopdf::Document, obj: &'a Object) -> Option<&'a Dictionary> {
    resolve(doc, obj).as_dict().ok()
}

/// A PDF number as f64, whether it is written as an integer or a real.
fn number(obj: &Object) -> Option<f64> {
    match obj {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(f64::from(*r)),
        _ => None,
    }
}

fn resolve<'a>(doc: &'a lopdf::Document, obj: &'a Object) -> &'a Object {
    match obj {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(obj),
        _ => obj,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrix_product_matches_manual_translate_then_scale() {
        let t = M::translate(10.0, 5.0);
        let s = M([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
        // Scale then translate: (1,1) -> (2,2) -> (12,7)
        assert_eq!(s.then(t).apply(1.0, 1.0), (12.0, 7.0));
        // Translate then scale: (1,1) -> (11,6) -> (22,12)
        assert_eq!(t.then(s).apply(1.0, 1.0), (22.0, 12.0));
    }

    #[test]
    fn courier_fallback_is_monospaced() {
        let f = FontWidths {
            two_byte: false,
            first_char: 0,
            widths: Vec::new(),
            fallback: 600.0,
        };
        assert_eq!(f.width(65), 600.0);
    }

    #[test]
    fn widths_are_indexed_from_first_char() {
        let f = FontWidths {
            two_byte: false,
            first_char: 65,
            widths: vec![722.0, 667.0],
            fallback: 500.0,
        };
        assert_eq!(f.width(65), 722.0);
        assert_eq!(f.width(66), 667.0);
        assert_eq!(f.width(64), 500.0, "below FirstChar uses the fallback");
        assert_eq!(f.width(70), 500.0, "past the array uses the fallback");
    }
}
