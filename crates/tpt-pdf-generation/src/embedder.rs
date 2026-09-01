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
}
