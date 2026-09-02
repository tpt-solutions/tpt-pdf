use image::ImageEncoder;

pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    /// Straight (non-premultiplied) RGBA8, row-major, top-to-bottom.
    pub data: Vec<u8>,
}

impl Bitmap {
    pub fn save_as_png(&self, path: &std::path::Path) -> crate::PdfResult<()> {
        let img = image::RgbaImage::from_raw(self.width, self.height, self.data.clone())
            .ok_or_else(|| crate::PdfError::Render("invalid bitmap dimensions".into()))?;
        img.save_with_format(path, image::ImageFormat::Png)
            .map_err(|e| crate::PdfError::Render(format!("PNG save failed: {e}")))
    }

    pub fn save_as_jpeg(&self, path: &std::path::Path, quality: u8) -> crate::PdfResult<()> {
        let img = image::RgbaImage::from_raw(self.width, self.height, self.data.clone())
            .ok_or_else(|| crate::PdfError::Render("invalid bitmap dimensions".into()))?;
        let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
        let mut file = std::fs::File::create(path)?;
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, quality);
        encoder
            .write_image(
                rgb.as_raw(),
                self.width,
                self.height,
                image::ColorType::Rgb8,
            )
            .map_err(|e| crate::PdfError::Render(format!("JPEG save failed: {e}")))
    }
}

/// A rendering surface that operator execution paints onto. Paths are always
/// supplied already in this target's device space (the executor bakes the CTM
/// into path coordinates as it builds them).
pub trait RenderTarget {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn fill_path(
        &mut self,
        path: &crate::executor::Path,
        color: crate::color::Color,
        even_odd: bool,
    );
    #[allow(clippy::too_many_arguments)]
    fn stroke_path(
        &mut self,
        path: &crate::executor::Path,
        color: crate::color::Color,
        line_width: f64,
        cap: tiny_skia::LineCap,
        join: tiny_skia::LineJoin,
        miter_limit: f64,
    );
    fn draw_image(&mut self, image: &crate::image::Image, transform: &crate::executor::Matrix);
    fn draw_glyph_bitmap(&mut self, bitmap: &crate::font::GlyphBitmap, color: crate::color::Color);
}

pub struct BitmapRenderTarget {
    pixmap: tiny_skia::Pixmap,
    pub dpi: f64,
}

impl BitmapRenderTarget {
    pub fn new(width: u32, height: u32, dpi: f64) -> crate::PdfResult<Self> {
        let mut pixmap = tiny_skia::Pixmap::new(width.max(1), height.max(1))
            .ok_or_else(|| crate::PdfError::Render("invalid render target dimensions".into()))?;
        pixmap.fill(tiny_skia::Color::WHITE);
        Ok(BitmapRenderTarget { pixmap, dpi })
    }

    pub fn into_bitmap(self) -> Bitmap {
        Bitmap {
            width: self.pixmap.width(),
            height: self.pixmap.height(),
            data: self.pixmap.data().to_vec(),
        }
    }
}

impl RenderTarget for BitmapRenderTarget {
    fn width(&self) -> u32 {
        self.pixmap.width()
    }

    fn height(&self) -> u32 {
        self.pixmap.height()
    }

    fn fill_path(
        &mut self,
        path: &crate::executor::Path,
        color: crate::color::Color,
        even_odd: bool,
    ) {
        let Some(p) = path.to_tiny_skia() else {
            return;
        };
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(color.to_tiny_skia());
        paint.anti_alias = true;
        let rule = if even_odd {
            tiny_skia::FillRule::EvenOdd
        } else {
            tiny_skia::FillRule::Winding
        };
        self.pixmap
            .fill_path(&p, &paint, rule, tiny_skia::Transform::identity(), None);
    }

    fn stroke_path(
        &mut self,
        path: &crate::executor::Path,
        color: crate::color::Color,
        line_width: f64,
        cap: tiny_skia::LineCap,
        join: tiny_skia::LineJoin,
        miter_limit: f64,
    ) {
        let Some(p) = path.to_tiny_skia() else {
            return;
        };
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(color.to_tiny_skia());
        paint.anti_alias = true;
        let stroke = tiny_skia::Stroke {
            width: line_width.max(0.01) as f32,
            line_cap: cap,
            line_join: join,
            miter_limit: miter_limit.max(1.0) as f32,
            dash: None,
        };
        self.pixmap
            .stroke_path(&p, &paint, &stroke, tiny_skia::Transform::identity(), None);
    }

    fn draw_image(&mut self, image: &crate::image::Image, transform: &crate::executor::Matrix) {
        if image.width == 0 || image.height == 0 {
            return;
        }
        let rgba = image.to_rgba8();
        let Some(img_pixmap) = tiny_skia::Pixmap::from_vec(
            rgba,
            tiny_skia::IntSize::from_wh(image.width, image.height)
                .unwrap_or(tiny_skia::IntSize::from_wh(1, 1).unwrap()),
        ) else {
            return;
        };

        // PDF image space is the unit square, sampled with row 0 at the *top*
        // (v=1) and increasing downward; map pixel coordinates into that square
        // before applying the caller's (unit-square -> device) transform.
        let sx = 1.0 / image.width as f64;
        let sy = -1.0 / image.height as f64;
        let pixel_to_unit_square = crate::executor::Matrix {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 1.0,
        };
        let full = pixel_to_unit_square.then(transform);
        self.pixmap.draw_pixmap(
            0,
            0,
            img_pixmap.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            full.to_tiny_skia(),
            None,
        );
    }

    fn draw_glyph_bitmap(&mut self, bitmap: &crate::font::GlyphBitmap, color: crate::color::Color) {
        let x0 = bitmap.left.round() as i64;
        let y0 = bitmap.top.round() as i64;
        let width = self.pixmap.width();
        let height = self.pixmap.height();
        let pixels = self.pixmap.pixels_mut();
        let channels = bitmap.channels as usize;
        for gy in 0..bitmap.height {
            let py = y0 + gy as i64;
            if py < 0 || py as u32 >= height {
                continue;
            }
            for gx in 0..bitmap.width {
                let px_x = x0 + gx as i64;
                if px_x < 0 || px_x as u32 >= width {
                    continue;
                }
                let idx = (py as u32 * width + px_x as u32) as usize;
                let p_idx = (gy * bitmap.width + gx) as usize * channels;
                if channels == 1 {
                    let coverage = bitmap.data[p_idx];
                    if coverage != 0 {
                        pixels[idx] = blend_over(pixels[idx], color, coverage);
                    }
                } else {
                    // Subpixel: per-channel coverage modulates the source's R/G/B
                    // independently before standard over-blending. A non-fully-lit
                    // R-channel pixel pushes source red lower without affecting G/B.
                    let r = bitmap.data[p_idx];
                    let g = bitmap.data[p_idx + 1];
                    let b = bitmap.data[p_idx + 2];
                    if r == 0 && g == 0 && b == 0 {
                        continue;
                    }
                    pixels[idx] = blend_over_rgb(pixels[idx], color, r, g, b);
                }
            }
        }
    }
}

/// Subpixel over-compositing: each colour channel is scaled by its own coverage
/// byte before blending onto the destination. This is the ClearType compositing
/// model and produces the coloured fringes that give subpixel rendering its
/// horizontal resolution advantage on LCD panels.
fn blend_over_rgb(
    dst: tiny_skia::PremultipliedColorU8,
    color: crate::color::Color,
    r_cov: u8,
    g_cov: u8,
    b_cov: u8,
) -> tiny_skia::PremultipliedColorU8 {
    let r_a = color.r * (r_cov as f32 / 255.0);
    let g_a = color.g * (g_cov as f32 / 255.0);
    let b_a = color.b * (b_cov as f32 / 255.0);
    // Alpha is the union of the three channels (so the composite stays opaque
    // even when only one channel is lit) — clamp to source alpha otherwise we
    // would over-saturate low-coverage subpixel pixels.
    let src_a = (r_a + g_a + b_a).min(color.a).max(r_a.max(g_a).max(b_a));
    if src_a <= 0.0 {
        return dst;
    }
    let src_r = r_a;
    let src_g = g_a;
    let src_b = b_a;
    let inv = 1.0 - src_a;
    let dst_a = dst.alpha() as f32 / 255.0;
    let dst_r = dst.red() as f32 / 255.0;
    let dst_g = dst.green() as f32 / 255.0;
    let dst_b = dst.blue() as f32 / 255.0;
    let out_a = src_a + dst_a * inv;
    let out_r = src_r + dst_r * inv;
    let out_g = src_g + dst_g * inv;
    let out_b = src_b + dst_b * inv;
    tiny_skia::PremultipliedColorU8::from_rgba(
        (out_r * 255.0).round() as u8,
        (out_g * 255.0).round() as u8,
        (out_b * 255.0).round() as u8,
        (out_a * 255.0).round() as u8,
    )
    .unwrap_or(dst)
}

/// Standard "over" compositing in premultiplied space: `coverage` (0-255) scales
/// the source color's alpha before blending onto the existing premultiplied pixel.
fn blend_over(
    dst: tiny_skia::PremultipliedColorU8,
    color: crate::color::Color,
    coverage: u8,
) -> tiny_skia::PremultipliedColorU8 {
    let src_a = color.a * (coverage as f32 / 255.0);
    if src_a <= 0.0 {
        return dst;
    }
    let src_r = color.r * src_a;
    let src_g = color.g * src_a;
    let src_b = color.b * src_a;
    let inv = 1.0 - src_a;
    let dst_a = dst.alpha() as f32 / 255.0;
    let dst_r = dst.red() as f32 / 255.0;
    let dst_g = dst.green() as f32 / 255.0;
    let dst_b = dst.blue() as f32 / 255.0;
    let out_a = src_a + dst_a * inv;
    let out_r = src_r + dst_r * inv;
    let out_g = src_g + dst_g * inv;
    let out_b = src_b + dst_b * inv;
    tiny_skia::PremultipliedColorU8::from_rgba(
        (out_r * 255.0).round() as u8,
        (out_g * 255.0).round() as u8,
        (out_b * 255.0).round() as u8,
        (out_a * 255.0).round() as u8,
    )
    .unwrap_or(dst)
}

pub struct PostScriptRenderTarget {
    pub writer: Box<dyn std::io::Write>,
}

pub struct HighDpiRenderTarget {
    pub bitmap: Bitmap,
    pub scale_factor: f64,
}
