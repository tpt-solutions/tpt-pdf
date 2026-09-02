pub struct FontEmbedder;

impl FontEmbedder {
    pub fn embed_ttf(&self, _font_data: &[u8], _subset: bool) -> crate::PdfResult<String> {
        todo!("Implement TTF embedding")
    }

    pub fn embed_type1(&self, _font_data: &[u8]) -> crate::PdfResult<String> {
        todo!("Implement Type1 embedding")
    }

    pub fn embed_cid_font(&self, _font_data: &[u8]) -> crate::PdfResult<String> {
        todo!("Implement CID font embedding")
    }

    pub fn subset_ttf(
        &self,
        _font_data: &[u8],
        _used_glyphs: &std::collections::HashSet<u32>,
    ) -> crate::PdfResult<Vec<u8>> {
        todo!("Implement TTF subsetting using fonttools or ttf-parser")
    }
}
