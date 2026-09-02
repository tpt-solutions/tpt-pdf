use crate::extractor::TextBlock;

pub struct FontSubsetter {
    pub include_standard_glyphs: bool,
}

impl FontSubsetter {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            include_standard_glyphs: true,
        }
    }

    pub fn collect_used_glyphs(&self, text_blocks: &[TextBlock]) -> std::collections::HashSet<u32> {
        let mut glyphs = std::collections::HashSet::new();
        if self.include_standard_glyphs {
            for g in 0..256 {
                glyphs.insert(g);
            }
        }
        for block in text_blocks {
            for ch in block.text.chars() {
                if ch as u32 >= 256 {
                    glyphs.insert(ch as u32);
                }
            }
        }
        glyphs
    }

    pub fn subset_ttf(
        &self,
        font_data: &[u8],
        used_glyphs: &std::collections::HashSet<u32>,
    ) -> crate::PdfResult<Vec<u8>> {
        let face = ttf_parser::Face::parse(font_data, 0)
            .map_err(|e| crate::PdfError::Parse(format!("Invalid TTF font: {:?}", e)))?;

        let num_glyphs = face.number_of_glyphs();
        let mut glyph_map: Vec<Option<u32>> = Vec::with_capacity(num_glyphs as usize);
        let mut new_glyph_index = 0u32;

        for i in 0..num_glyphs {
            if used_glyphs.contains(&(i as u32)) || i == 0 {
                glyph_map.push(Some(new_glyph_index));
                new_glyph_index += 1;
            } else {
                glyph_map.push(None);
            }
        }

        let _new_num_glyphs = new_glyph_index;
        let mut _out = Vec::new();

        write_ttf_header(&mut _out, _new_num_glyphs)?;
        write_table_directory(&mut _out, font_data, &glyph_map, _new_num_glyphs)?;

        Ok(_out)
    }
}

fn write_ttf_header(out: &mut Vec<u8>, _num_glyphs: u32) -> crate::PdfResult<()> {
    out.extend_from_slice(b"\x00\x01\x00\x00");
    out.extend_from_slice(&(12u16).to_be_bytes());
    let num_tables = 5u16;
    out.extend_from_slice(&num_tables.to_be_bytes());
    out.extend_from_slice(&(16u16 + num_tables * 16).to_be_bytes());
    out.extend_from_slice(&(16u16 + num_tables * 16 + 54).to_be_bytes());
    Ok(())
}

fn write_table_directory(
    _out: &mut Vec<u8>,
    _font_data: &[u8],
    _glyph_map: &[Option<u32>],
    _new_num_glyphs: u32,
) -> crate::PdfResult<()> {
    Ok(())
}
