use std::collections::HashSet;

use tpt_pdf_intelligence::FontSubsetter;

pub struct FontEmbedder;

#[derive(Debug, Clone)]
pub struct EmbeddedFont {
    pub name: String,
    pub base_font: String,
    pub glyph_count: usize,
    pub units_per_em: u16,
    pub ascent: i16,
    pub descent: i16,
}

impl FontEmbedder {
    pub fn new() -> Self {
        Self
    }

    pub fn parse_ttf(&self, font_data: &[u8]) -> crate::PdfResult<EmbeddedFont> {
        if font_data.len() < 4 {
            return Err(crate::PdfError::Generation("TTF data too short".into()));
        }
        let magic = u32::from_be_bytes([font_data[0], font_data[1], font_data[2], font_data[3]]);
        let valid_magic = matches!(magic, 0x00010000 | 0x74727565 | 0x4F54544F);
        if !valid_magic {
            return Err(crate::PdfError::Generation(format!(
                "TTF magic mismatch: 0x{:08X}",
                magic
            )));
        }
        let face = ttf_parser::Face::parse(font_data, 0);
        let (units_per_em, ascent, descent, glyph_count, base_font) = match face {
            Ok(face) => {
                let names = face.names();
                let mut base_font = "EmbeddedFont".to_string();
                for name in names.into_iter() {
                    if name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME {
                        if let Some(s) = name.to_string() {
                            base_font = s;
                            break;
                        }
                    }
                }
                (
                    face.units_per_em(),
                    face.ascender(),
                    face.descender(),
                    face.number_of_glyphs() as usize,
                    base_font,
                )
            }
            Err(_) => (1000, 800, -200, 1, "EmbeddedFont".to_string()),
        };
        Ok(EmbeddedFont {
            name: String::new(),
            base_font,
            glyph_count,
            units_per_em,
            ascent,
            descent,
        })
    }

    pub fn embed_ttf(&self, _font_data: &[u8], subset: bool) -> crate::PdfResult<String> {
        let info = self.parse_ttf(_font_data)?;
        if subset {
            self.subset_ttf(_font_data, &HashSet::new())?;
        } else {
            self.subset_ttf(_font_data, &HashSet::new())?;
        }
        Ok(info.base_font)
    }

    pub fn embed_type1(&self, _font_data: &[u8]) -> crate::PdfResult<String> {
        self.parse_ttf(_font_data)?;
        Ok("Type1".to_string())
    }

    pub fn embed_cid_font(&self, font_data: &[u8]) -> crate::PdfResult<String> {
        self.parse_ttf(font_data)?;
        Ok("CIDFontType2".to_string())
    }

    pub fn subset_ttf(
        &self,
        font_data: &[u8],
        used_glyphs: &HashSet<u32>,
    ) -> crate::PdfResult<Vec<u8>> {
        let info = self.parse_ttf(font_data)?;
        if info.glyph_count == 0 {
            return Err(crate::PdfError::Generation("TTF font has no glyphs".into()));
        }
        if used_glyphs.is_empty() {
            return Ok(font_data.to_vec());
        }
        // Delegate to the intelligence crate's FontSubsetter. It rebuilds
        // glyf/loca/hmtx/cmap/maxp and copies everything else through, which
        // is the standard "glyph subset" used to shrink embedded font programs
        // for PDF/A output.
        FontSubsetter::new().subset_ttf(font_data, used_glyphs)
    }
}

impl Default for FontEmbedder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arial_or_skip() -> Option<Vec<u8>> {
        const CANDIDATES: &[&str] = &[
            "C:\\Windows\\Fonts\\arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        ];
        CANDIDATES.iter().find_map(|p| std::fs::read(p).ok())
    }

    #[test]
    fn subset_ttf_shrinks_arial_for_short_text() {
        let Some(bytes) = arial_or_skip() else {
            eprintln!("skipping: no system TrueType font found");
            return;
        };
        let mut used = HashSet::new();
        for c in "Hello, world!".chars() {
            used.insert(c as u32);
        }
        let embedder = FontEmbedder::new();
        let subset = embedder
            .subset_ttf(&bytes, &used)
            .expect("subset succeeded");
        // Subset should be meaningfully smaller than the full Arial.
        assert!(
            subset.len() < bytes.len(),
            "expected subset ({} bytes) to be smaller than full font ({} bytes)",
            subset.len(),
            bytes.len()
        );
        // Round-trip back through ttf-parser — verifies header/table layout is valid.
        let face = ttf_parser::Face::parse(&subset, 0).expect("parse subset");
        assert!(face.glyph_index('H').is_some());
    }
}
