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
        _font_data: &[u8],
        _used_glyphs: &std::collections::HashSet<u32>,
    ) -> crate::PdfResult<Vec<u8>> {
        todo!("Implement TTF subsetting using fonttools or ttf-parser")
    }
}
