use crate::executor::Matrix;

pub struct FontRenderer {
    pub font: Font,
    pub hinting: HintingMode,
    pub subpixel: SubpixelMode,
}

pub enum HintingMode {
    None,
    Slight,
    Medium,
    Full,
}

pub enum SubpixelMode {
    None,
    Rgb,
    Bgr,
    Vrgb,
    Vbgr,
}

impl FontRenderer {
    pub fn render_glyph(
        &self,
        _glyph_id: GlyphId,
        _size: f64,
        _transform: &Matrix,
    ) -> crate::PdfResult<GlyphBitmap> {
        todo!("Implement glyph rendering")
    }

    pub fn render_text(
        &self,
        _text: &str,
        _size: f64,
        _transform: &Matrix,
    ) -> crate::PdfResult<TextBitmap> {
        todo!("Implement text rendering")
    }
}

pub struct GlyphBitmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    pub origin: Point,
}

pub struct TextBitmap {
    pub glyphs: Vec<GlyphBitmap>,
    pub width: f64,
    pub height: f64,
}

pub struct Font;
pub struct GlyphId;
pub struct Point;
