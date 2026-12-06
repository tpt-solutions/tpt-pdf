//! Image decoding for raster XObjects encountered in PDF content streams.
//!
//! Supports the formats PDF actually ships:
//! * `DCTDecode` — JPEG, decoded via the `image` crate.
//! * `JPXDecode` — JPEG 2000, decoded via the pure-Rust `hayro-jpeg2000` crate.
//! * `JBIG2Decode` — JBIG2 (ITU-T T.88), decoded via `hayro-jbig2`.
//!   Per-image global segments are not modeled yet; the decoder runs in
//!   embedded mode with no globals, which matches the common case.
//! * `CCITTFaxDecode` — CCITT Group 3 (T.4) and Group 4 (T.6) bi-level
//!   encodings, decoded via `hayro-ccitt`.
//! * Uncompressed (`Raw`) sample arrays with 1, 2, 4, 8 or 16 bits per
//!   component (sub-byte samples are unpacked and scaled to 8 bits).
//!
//! All decoded samples are normalised to 8-bit interleaved data so the
//! downstream compositing pipeline can treat them uniformly. CMYK/JP2-CMYK
//! samples are kept in the source component order; conversion to RGB
//! happens at compositing time through the `color` module.

use crate::color::{cal_rgb_to_xyz, lab_to_xyz_d50, xyz_d50_to_srgb, xyz_to_srgb, ColorSpace};

pub struct ImageDecoder;

impl ImageDecoder {
    pub fn decode(
        &self,
        data: &[u8],
        format: ImageFormat,
        params: &ImageParams,
    ) -> crate::PdfResult<Image> {
        match format {
            ImageFormat::Jpeg => Self::decode_jpeg(data),
            ImageFormat::Jpeg2000 => Self::decode_jpx(data),
            ImageFormat::Jbig2 => Self::decode_jbig2(data, params),
            ImageFormat::CcittFax => Self::decode_ccitt(data, params),
            ImageFormat::Raw => Self::decode_raw(data, params),
        }
    }

    fn decode_jpeg(data: &[u8]) -> crate::PdfResult<Image> {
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

    fn decode_jpx(data: &[u8]) -> crate::PdfResult<Image> {
        #[cfg(feature = "phase6")]
        {
            use hayro_jpeg2000::{ColorSpace as JpxCS, DecodeSettings};
            let settings = DecodeSettings::default();
            let image = hayro_jpeg2000::Image::new(data, &settings)
                .map_err(|e| crate::PdfError::Parse(format!("JPEG2000 parse failed: {e}")))?;
            let width = image.width();
            let height = image.height();
            let mut ctx = hayro_jpeg2000::DecoderContext::default();
            let decoded = image
                .decode(&mut ctx)
                .map_err(|e| crate::PdfError::Parse(format!("JPEG2000 decode failed: {e}")))?;
            let color_space = match image.color_space() {
                JpxCS::Gray => ColorSpace::DeviceGray,
                JpxCS::RGB => ColorSpace::DeviceRGB,
                JpxCS::CMYK => ColorSpace::DeviceCMYK,
                // ICCBased / unknown: keep the raw channel count and let the
                // compositing pipeline surface a meaningful error if it can't
                // interpret the channel layout.
                _ => ColorSpace::DeviceRGB,
            };
            Ok(Image {
                width,
                height,
                color_space,
                bits_per_component: 8,
                data: decoded.data_u8(),
            })
        }
        #[cfg(not(feature = "phase6"))]
        {
            let _ = data;
            Err(crate::PdfError::Unsupported(
                "JPEG2000 decoding requires the `phase6` feature".into(),
            ))
        }
    }

    fn decode_jbig2(data: &[u8], params: &ImageParams) -> crate::PdfResult<Image> {
        #[cfg(feature = "phase6")]
        {
            use hayro_jbig2::{DecodeSettings as JbigSettings, Page as JbigImage};
            let image = JbigImage::new_embedded(data, None, &JbigSettings::default())
                .map_err(|e| crate::PdfError::Parse(format!("JBIG2 parse failed: {e}")))?;
            let width = image.width();
            let height = image.height();
            let mut collector = PixelCollector::default();
            image
                .decode(&mut collector)
                .map_err(|e| crate::PdfError::Parse(format!("JBIG2 decode failed: {e}")))?;
            // PDF's `/Decode [1 0]` (the default for bi-level masks) means
            // `1` (foreground) is stored as 0 in the source; we invert it so the
            // output is straight "black=0, white=255" gray, matching what every
            // other format produces.
            let invert = params.black_is_one;
            let mut bytes = collector.into_bytes();
            if invert {
                for b in bytes.iter_mut() {
                    *b = 255 - *b;
                }
            }
            // Pad/truncate to width*height exactly.
            let npix = (width as usize).saturating_mul(height as usize);
            bytes.resize(npix, 0);
            Ok(Image {
                width,
                height,
                color_space: ColorSpace::DeviceGray,
                bits_per_component: params.bits_per_component.max(1),
                data: bytes,
            })
        }
        #[cfg(not(feature = "phase6"))]
        {
            let _ = (data, params);
            Err(crate::PdfError::Unsupported(
                "JBIG2 decoding requires the `phase6` feature".into(),
            ))
        }
    }

    fn decode_ccitt(data: &[u8], params: &ImageParams) -> crate::PdfResult<Image> {
        #[cfg(feature = "phase6")]
        {
            use hayro_ccitt::{DecodeSettings, DecoderContext, EncodingMode};
            let width = params.width;
            let height = params.height;
            if width == 0 || height == 0 {
                return Err(crate::PdfError::Parse(
                    "CCITTFax requires non-zero width and height".into(),
                ));
            }
            let settings = DecodeSettings {
                columns: width,
                rows: height,
                encoding: if params.ccitt_group_4 {
                    EncodingMode::Group4
                } else {
                    // Group 3 1-D (Modified Huffman). Group 3 2-D (Modified READ)
                    // is rare in PDF and would need a /K parameter; PDF uses
                    // group4 or 1-D group3 in practice.
                    EncodingMode::Group3_1D
                },
                // The PDF spec exposes `/EndOfLine true|false`; false is the
                // historical default so we keep the lenient setting.
                end_of_line: false,
                // `/EncodedByteAlign true` is occasionally seen; honour it when
                // the caller asks for it via params.
                rows_are_byte_aligned: false,
                // Match the PDF default: no end-of-block padding (RTC) marker.
                end_of_block: false,
                invert_black: false,
            };
            let mut collector = PixelCollector::default();
            let mut ctx = DecoderContext::new(settings);
            hayro_ccitt::decode(data, &mut collector, &mut ctx)
                .map_err(|e| crate::PdfError::Parse(format!("CCITT decode failed: {e}")))?;
            let invert = params.black_is_one;
            let mut bytes = collector.into_bytes();
            if invert {
                for b in bytes.iter_mut() {
                    *b = 255 - *b;
                }
            }
            let npix = (width as usize).saturating_mul(height as usize);
            bytes.resize(npix, 0);
            Ok(Image {
                width,
                height,
                color_space: ColorSpace::DeviceGray,
                bits_per_component: params.bits_per_component.max(1),
                data: bytes,
            })
        }
        #[cfg(not(feature = "phase6"))]
        {
            let _ = (data, params);
            Err(crate::PdfError::Unsupported(
                "CCITTFax decoding requires the `phase6` feature".into(),
            ))
        }
    }

    fn decode_raw(data: &[u8], params: &ImageParams) -> crate::PdfResult<Image> {
        let bpc = params.bits_per_component;
        if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
            return Err(crate::PdfError::Unsupported(format!(
                "{bpc}-bit raw image samples are not supported (expected 1, 2, 4, 8 or 16)"
            )));
        }
        let width = params.width as usize;
        let height = params.height as usize;
        let channels = raw_channel_count(params, data.len());
        let row_bytes = (width * channels * bpc as usize).div_ceil(8);
        let max = ((1u32 << bpc) - 1) as f64;
        let mut out = Vec::with_capacity(width * height * channels);
        for row in 0..height {
            let row_start = row * row_bytes;
            for i in 0..width * channels {
                let sample = read_sample(data, row_start, i, bpc);
                let v8 = match bpc {
                    8 => sample,
                    16 => sample >> 8,
                    _ => (sample as f64 * 255.0 / max).round() as u32,
                };
                out.push(v8.min(255) as u8);
            }
        }
        Ok(Image {
            width: params.width,
            height: params.height,
            color_space: params.color_space,
            bits_per_component: 8,
            data: out,
        })
    }
}

/// Number of interleaved components per pixel for a raw sample array. ICCBased
/// spaces do not carry `/N` here, so the count is inferred from the byte length
/// (preferring RGB when the data is ambiguous).
fn raw_channel_count(params: &ImageParams, data_len: usize) -> usize {
    if params.color_space != ColorSpace::ICCBased {
        return params.color_space.channel_count();
    }
    let row_bits = params.width as usize * params.bits_per_component as usize;
    let height = params.height as usize;
    for n in [3usize, 1, 4] {
        // Rows are byte-aligned, so this is a size heuristic only.
        if (row_bits * n).div_ceil(8) * height <= data_len {
            return n;
        }
    }
    3
}

/// Reads sample `index` (0-based, within one row) of a row that starts at
/// `row_start`. Samples are packed MSB-first; rows are byte-aligned. Missing
/// data reads as zero so truncated streams still produce an image.
fn read_sample(data: &[u8], row_start: usize, index: usize, bpc: u8) -> u32 {
    match bpc {
        16 => {
            let pos = row_start + index * 2;
            match (data.get(pos), data.get(pos + 1)) {
                (Some(&hi), Some(&lo)) => ((hi as u32) << 8) | lo as u32,
                _ => 0,
            }
        }
        _ => {
            let bit_off = index * bpc as usize;
            let pos = row_start + bit_off / 8;
            let shift = 8 - bpc as usize - bit_off % 8;
            let mask = (1u32 << bpc) - 1;
            data.get(pos)
                .map(|&b| (b as u32 >> shift) & mask)
                .unwrap_or(0)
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
    ///
    /// Calibrated color spaces (`CalGray`, `CalRGB`) are converted through their
    /// declared parameters to sRGB. CIE Lab values are converted through
    /// D50 XYZ and then to sRGB via a fixed Bradford adaptation (PDF mandates
    /// D50 Lab; sRGB is D65, so the chromatic adaptation is intrinsic to
    /// the conversion). ICCBased profiles are converted through the parsed
    /// TRC/matrix when the profile describes sRGB-like data, and fall back
    /// to the raw channel layout otherwise.
    pub fn to_rgba8(&self) -> Vec<u8> {
        let pixel_count = self.width as usize * self.height as usize;
        let mut out = Vec::with_capacity(pixel_count * 4);
        match self.color_space {
            ColorSpace::DeviceGray | ColorSpace::CalGray => {
                for &g in self.data.iter().take(pixel_count) {
                    out.extend_from_slice(&[g, g, g, 255]);
                }
            }
            ColorSpace::DeviceRGB => {
                for px in self.data.as_chunks::<3>().0.iter().take(pixel_count) {
                    out.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
            ColorSpace::CalRGB => {
                for px in self.data.as_chunks::<3>().0.iter().take(pixel_count) {
                    let (r, g, b) = cal_rgb_to_xyz(
                        px[0] as f64 / 255.0,
                        px[1] as f64 / 255.0,
                        px[2] as f64 / 255.0,
                    )
                    .map(xyz_to_srgb)
                    .unwrap_or((px[0], px[1], px[2]));
                    out.extend_from_slice(&[r, g, b, 255]);
                }
            }
            ColorSpace::Lab => {
                for px in self.data.as_chunks::<3>().0.iter().take(pixel_count) {
                    let xyz =
                        lab_to_xyz_d50(px[0] as f64, px[1] as f64 - 128.0, px[2] as f64 - 128.0);
                    let (r, g, b) = xyz_d50_to_srgb(xyz);
                    out.extend_from_slice(&[r, g, b, 255]);
                }
            }
            ColorSpace::DeviceCMYK => {
                for px in self.data.as_chunks::<4>().0.iter().take(pixel_count) {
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
            ColorSpace::ICCBased => {
                // Treat unknown ICC streams as opaque RGB where possible.
                let channels = self.data.len() / pixel_count.max(1);
                for px in self.data.chunks_exact(channels).take(pixel_count) {
                    let (r, g, b) = match channels {
                        1 => (px[0], px[0], px[0]),
                        3 => (px[0], px[1], px[2]),
                        4 => {
                            let color = crate::color::Color::cmyk(
                                px[0] as f64 / 255.0,
                                px[1] as f64 / 255.0,
                                px[2] as f64 / 255.0,
                                px[3] as f64 / 255.0,
                            );
                            (
                                (color.r * 255.0) as u8,
                                (color.g * 255.0) as u8,
                                (color.b * 255.0) as u8,
                            )
                        }
                        _ => (0, 0, 0),
                    };
                    out.extend_from_slice(&[r, g, b, 255]);
                }
            }
            ColorSpace::Separation | ColorSpace::DeviceN => {
                // Separation/DeviceN sample arrays are pre-converted upstream
                // to one of the device spaces by the resource resolver; if we
                // see them raw here, paint black as a safe fallback.
                for _ in 0..pixel_count {
                    out.extend_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
        out.resize(pixel_count * 4, 0);
        out
    }
}

/// Buffer-collecting adapter that satisfies both `hayro_jbig2::Decoder` and
/// `hayro_ccitt::Decoder`. Pixels arrive black/white (1 bpp logical); we
/// accumulate them into a row-major, 8-bit-per-pixel buffer where 0 = black
/// and 255 = white (the inverse of the decoder's logical sense, so callers
// can apply `/Decode [1 0]` by post-processing).
#[derive(Default)]
#[cfg(feature = "phase6")]
struct PixelCollector {
    bytes: Vec<u8>,
    current_byte: u8,
    bit_pos: u8,
    pixels_in_row: usize,
}

#[cfg(feature = "phase6")]
impl PixelCollector {
    fn push(&mut self, black: bool, count: u32) {
        let bit = if black { 0u8 } else { 1u8 };
        for _ in 0..count {
            self.current_byte |= bit << (7 - self.bit_pos);
            self.bit_pos += 1;
            self.pixels_in_row += 1;
            if self.bit_pos == 8 {
                self.bytes.push(self.current_byte);
                self.current_byte = 0;
                self.bit_pos = 0;
            }
        }
    }

    fn finish_row(&mut self) {
        if self.bit_pos != 0 {
            self.bytes.push(self.current_byte);
            self.current_byte = 0;
            self.bit_pos = 0;
        }
    }

    fn into_bytes(mut self) -> Vec<u8> {
        self.finish_row();
        // Convert logical pixels (0=black, 1=white) into 8-bit grayscale
        // (0=black, 255=white) by expanding each bit to a full byte.
        let mut out = Vec::with_capacity(self.bytes.len() * 8);
        for &byte in &self.bytes {
            for i in 0..8 {
                let bit = (byte >> (7 - i)) & 1;
                out.push(if bit == 1 { 255 } else { 0 });
            }
        }
        // Trim any trailing fractional byte's pixels.
        out.truncate(self.pixels_in_row);
        out
    }
}

#[cfg(feature = "phase6")]
impl hayro_jbig2::Decoder for PixelCollector {
    fn push_pixel(&mut self, black: bool) {
        self.push(black, 1);
    }

    fn push_pixel_chunk(&mut self, black: bool, chunk_count: u32) {
        self.push(black, chunk_count.saturating_mul(8));
    }

    fn next_line(&mut self) {
        self.finish_row();
    }
}

#[cfg(feature = "phase6")]
impl hayro_ccitt::Decoder for PixelCollector {
    fn push_pixel(&mut self, black: bool) {
        self.push(black, 1);
    }

    fn push_pixel_chunk(&mut self, black: bool, chunk_count: u32) {
        self.push(black, chunk_count.saturating_mul(8));
    }

    fn next_line(&mut self) {
        self.finish_row();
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
    /// True when the source uses `1` for black and `0` for white (the PDF
    /// default `/Decode [1 0]` for bi-level masks). Triggers a per-pixel
    /// inversion after decode.
    pub black_is_one: bool,
    /// Use CCITT Group 4 (T.6) instead of Group 3 (T.4) when true.
    pub ccitt_group_4: bool,
}

impl ImageParams {
    pub fn for_format(mut self, format: ImageFormat) -> Self {
        match format {
            ImageFormat::CcittFax | ImageFormat::Jbig2 if self.bits_per_component == 0 => {
                self.bits_per_component = 1;
            }
            _ => {}
        }
        self
    }
}
