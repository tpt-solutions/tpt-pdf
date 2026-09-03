//! Eyedropper — identify the color at a point in a rendered page.
//!
//! The viewer is a rasterizer; the natural eyedropper reads the
//! already-rendered RGBA8 bitmap and reports the pixel underneath the
//! user's click. This gives a faithful "what you see is what you get"
//! answer, including the effect of blend modes, anti-aliasing, and
//! dark-mode inversion. A second mode previews what the color *would
//! be* in CMYK so the embedder can offer print-shop eyedropper
//! readouts without re-rendering.
//!
//! Coordinate spaces: the eyedropper takes a point in **device pixels
//! at the current render DPI** (origin top-left, matching the bitmap
//! the viewer hands to its `GpuRenderer`). Embedders convert from
//! PDF user-space clicks using their existing zoom / DPI math.

use serde::{Deserialize, Serialize};

/// RGBA8 pixel as sampled from the rendered bitmap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    /// Hex string, e.g. `#ff8800` (8 digits if `with_alpha`).
    pub fn to_hex(&self, with_alpha: bool) -> String {
        if with_alpha {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        } else {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        }
    }

    /// Float RGB / RGBA in `[0, 1]`.
    pub fn to_floats(&self) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        ]
    }
}

/// One eyedropper read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorSample {
    /// Page the sample was taken from (1-indexed).
    pub page_1_indexed: usize,
    /// Device-pixel coordinates the user clicked on.
    pub x: u32,
    pub y: u32,
    /// RGBA8 sample.
    pub pixel: Rgba8,
}

impl ColorSample {
    /// Naive CMYK equivalent of the sRGB pixel. This is the
    /// standard "rgb to cmyk" inversion used by the rest of the
    /// codebase (see `tpt_pdf_render::color::rgb_to_cmyk`); it's a
    /// *display preview*, not a colour-managed conversion. Embedders
    /// needing ICC-aware CMYK should feed the float RGB through a
    /// real conversion pipeline.
    pub fn naive_cmyk(&self) -> [f32; 4] {
        let [r, g, b, _] = self.pixel.to_floats();
        let k = 1.0 - r.max(g).max(b);
        if k >= 1.0 {
            return [0.0, 0.0, 0.0, 1.0];
        }
        let denom = 1.0 - k;
        [
            (1.0 - r - k) / denom,
            (1.0 - g - k) / denom,
            (1.0 - b - k) / denom,
            k,
        ]
    }
}

/// Sample the rendered bitmap at `(x, y)` in device pixels. The
/// bitmap is expected to be a top-to-bottom RGBA8 buffer of width
/// `width`. Returns `None` if the point is outside the bitmap or the
/// buffer length doesn't match `width * height * 4`.
pub fn sample_bitmap(
    bitmap: &[u8],
    width: u32,
    height: u32,
    page_1_indexed: usize,
    x: u32,
    y: u32,
) -> Option<ColorSample> {
    if width == 0 || height == 0 {
        return None;
    }
    if x >= width || y >= height {
        return None;
    }
    let expected = (width as usize) * (height as usize) * 4;
    if bitmap.len() < expected {
        return None;
    }
    let idx = (y as usize) * (width as usize) * 4 + (x as usize) * 4;
    Some(ColorSample {
        page_1_indexed,
        x,
        y,
        pixel: Rgba8 {
            r: bitmap[idx],
            g: bitmap[idx + 1],
            b: bitmap[idx + 2],
            a: bitmap[idx + 3],
        },
    })
}

/// Sample a `3x3` patch around the click point (clamped to the
/// bitmap bounds) and average the pixels. Useful for an
/// "anti-aliased" eyedropper that's less twitchy on text edges.
pub fn sample_bitmap_3x3(
    bitmap: &[u8],
    width: u32,
    height: u32,
    page_1_indexed: usize,
    x: u32,
    y: u32,
) -> Option<ColorSample> {
    let mut rs = 0u32;
    let mut gs = 0u32;
    let mut bs = 0u32;
    let mut aas = 0u32;
    let mut count = 0u32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let xx = (x as i32 + dx).clamp(0, width as i32 - 1) as u32;
            let yy = (y as i32 + dy).clamp(0, height as i32 - 1) as u32;
            if let Some(s) = sample_bitmap(bitmap, width, height, page_1_indexed, xx, yy) {
                rs += s.pixel.r as u32;
                gs += s.pixel.g as u32;
                bs += s.pixel.b as u32;
                aas += s.pixel.a as u32;
                count += 1;
            }
        }
    }
    if count == 0 {
        return None;
    }
    Some(ColorSample {
        page_1_indexed,
        x,
        y,
        pixel: Rgba8 {
            r: (rs / count) as u8,
            g: (gs / count) as u8,
            b: (bs / count) as u8,
            a: (aas / count) as u8,
        },
    })
}

/// Convert a click in PDF user space (origin bottom-left, points) to
/// device pixels at the given render DPI and zoom. Helper for
/// embedders that store clicks in PDF coords; pure function, no
/// document state.
pub fn pdf_point_to_device(
    pdf_x: f64,
    pdf_y: f64,
    page_height_pt: f64,
    dpi: f64,
    zoom: f32,
) -> (u32, u32) {
    let scale = dpi * zoom as f64 / 72.0;
    let dx = (pdf_x * scale).round().max(0.0) as u32;
    // Flip y: PDF origin is bottom-left, bitmap origin is top-left.
    let dy = ((page_height_pt - pdf_y) * scale).round().max(0.0) as u32;
    (dx, dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        let mut buf = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            buf.extend_from_slice(&color);
        }
        buf
    }

    #[test]
    fn sample_picks_center_pixel() {
        let buf = flat(4, 4, [10, 20, 30, 255]);
        let s = sample_bitmap(&buf, 4, 4, 1, 2, 2).unwrap();
        assert_eq!(s.pixel.r, 10);
        assert_eq!(s.pixel.g, 20);
        assert_eq!(s.pixel.b, 30);
        assert_eq!(s.pixel.a, 255);
    }

    #[test]
    fn sample_rejects_out_of_bounds() {
        let buf = flat(4, 4, [0, 0, 0, 255]);
        assert!(sample_bitmap(&buf, 4, 4, 1, 4, 0).is_none());
        assert!(sample_bitmap(&buf, 4, 4, 1, 0, 4).is_none());
    }

    #[test]
    fn sample_rejects_short_buffer() {
        assert!(sample_bitmap(&[0u8; 5], 4, 4, 1, 0, 0).is_none());
    }

    #[test]
    fn sample_3x3_averages() {
        let buf = flat(3, 3, [100, 100, 100, 255]);
        let s = sample_bitmap_3x3(&buf, 3, 3, 1, 1, 1).unwrap();
        assert_eq!(s.pixel.r, 100);
    }

    #[test]
    fn hex_string_round_trip() {
        let p = Rgba8 {
            r: 0xff,
            g: 0x88,
            b: 0x00,
            a: 0xff,
        };
        assert_eq!(p.to_hex(false), "#ff8800");
        assert_eq!(p.to_hex(true), "#ff8800ff");
    }

    #[test]
    fn naive_cmyk_handles_white_and_black() {
        let white = ColorSample {
            page_1_indexed: 1,
            x: 0,
            y: 0,
            pixel: Rgba8 {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
        };
        let cmyk = white.naive_cmyk();
        // K is the maximum channel inversion; for white, k=0.
        assert!(cmyk[3] < 0.01);

        let black = ColorSample {
            page_1_indexed: 1,
            x: 0,
            y: 0,
            pixel: Rgba8 {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
        };
        let cmyk = black.naive_cmyk();
        assert!(cmyk[3] > 0.99);
    }

    #[test]
    fn pdf_point_to_device_flips_y() {
        // 96 DPI, 1.0 zoom, 792-pt page. A click at the bottom-left
        // (0, 0 in PDF) should map to device y = page_height_px.
        let (x, y) = pdf_point_to_device(0.0, 0.0, 792.0, 96.0, 1.0);
        assert_eq!(x, 0);
        assert_eq!(y, 1056);
    }
}
