pub struct ImageDecoder;

impl ImageDecoder {
    pub fn decode(
        &self,
        _data: &[u8],
        _format: ImageFormat,
        _params: &ImageParams,
    ) -> crate::PdfResult<Image> {
        todo!("Implement image decoding")
    }
}

pub struct Image {
    pub width: u32,
    pub height: u32,
    pub color_space: crate::color::ColorSpace,
    pub bits_per_component: u8,
    pub data: Vec<u8>,
}

pub enum ImageFormat {
    Jpeg,
    Jpeg2000,
    Jbig2,
    CcittFax,
    Flate,
    Lzw,
    Raw,
}

pub struct ImageParams;
