use crate::color::ColorSpace;

pub struct ImageDecoder;

impl ImageDecoder {
    pub fn decode(&self, data: &[u8], format: ImageFormat, params: &ImageParams) -> crate::PdfResult<Image> {
        match format {
            ImageFormat::Jpeg => {
                let decoded = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg)
                    .map_err(|e| crate::PdfError::Parse(format!("JPEG decode failed: {e}")))?;
                let rgb = decoded.to_rgb8();
                let (width, height) = rgb.dimensions();
                Ok(Image {
                    width,
                    height,
                    color_space: ColorSpace::DeviceRGB,
                    bits_per_component: 8,
                    data: rgb.into_raw(),
                })
            }
            ImageFormat::Raw => {
                if params.bits_per_component != 8 {
                    return Err(crate::PdfError::Unsupported(format!(
                        "{}-bit raw image samples are not implemented until a later phase",
                        params.bits_per_component
                    )));
                }
                Ok(Image {
                    width: params.width,
                    height: params.height,
                    color_space: params.color_space,
                    bits_per_component: params.bits_per_component,
                    data: data.to_vec(),
                })
            }
            other => Err(crate::PdfError::Unsupported(format!(
                "{other:?} image decoding is not implemented until a later phase"
            ))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub color_space: ColorSpace,
    pub bits_per_component: u8,
    pub data: Vec<u8>,
}

impl Image {
    /// Expands sample data to straight (non-premultiplied), opaque RGBA8 for compositing.
    /// Only 8-bit samples are supported so far; image transparency (SMask) is not modeled.
    pub fn to_rgba8(&self) -> Vec<u8> {
        let pixel_count = self.width as usize * self.height as usize;
        let mut out = Vec::with_capacity(pixel_count * 4);
        match self.color_space {
            ColorSpace::DeviceGray | ColorSpace::CalGray => {
                for &g in self.data.iter().take(pixel_count) {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
            }
            ColorSpace::DeviceRGB | ColorSpace::CalRGB => {
                for px in self.data.chunks_exact(3).take(pixel_count) {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
            ColorSpace::DeviceCMYK => {
                for px in self.data.chunks_exact(4).take(pixel_count) {
                    let color = crate::color::Color::cmyk(
                        px[0] as f64 / 255.0,
                        px[1] as f64 / 255.0,
                        px[2] as f64 / 255.0,
                        px[3] as f64 / 255.0,
                    );
                    out.extend_from_slice(&[
                        (color.r * 255.0) as u8,
                        (color.g * 255.0) as u8,
                        (color.b * 255.0) as u8,
                        255,
                    ]);
                }
            }
        }
        // Pad with black if the sample data was short (shouldn't normally happen).
        out.resize(pixel_count * 4, 0);
        out
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ImageFormat {
    Jpeg,
    Jpeg2000,
    Jbig2,
    CcittFax,
    Raw,
}

#[derive(Debug, Clone, Default)]
pub struct ImageParams {
    pub width: u32,
    pub height: u32,
    pub color_space: ColorSpace,
    pub bits_per_component: u8,
}
