use image::ImageEncoder;

pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    /// Straight (non-premultiplied) RGBA8, row-major, top-to-bottom.
    pub data: Vec<u8>,
}

impl Bitmap {
    /// Encode the bitmap as PNG bytes in memory (no file system needed).
    pub fn to_png_bytes(&self) -> crate::PdfResult<Vec<u8>> {
        let expected = (self.width as usize) * (self.height as usize) * 4;
        if self.data.len() != expected {
            return Err(crate::PdfError::Render("invalid bitmap dimensions".into()));
        }
        let mut out = Vec::new();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(&self.data, self.width, self.height, image::ColorType::Rgba8)
            .map_err(|e| crate::PdfError::Render(format!("PNG encode failed: {e}")))?;
        Ok(out)
    }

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

/// Phase 4 render-style controls passed alongside the geometry for each
/// paint operation. Kept as a small bag of options rather than changing the
/// `RenderTarget` signature so we don't churn every existing call site.
#[derive(Debug, Clone, Copy)]
pub struct PaintOptions {
    pub even_odd: bool,
    pub blend_mode: tiny_skia::BlendMode,
    /// `[0.0, 1.0]`. Combined with the color's alpha at composite time.
    pub opacity: f32,
    /// Anti-aliased outline (passed through to `tiny-skia`).
    pub anti_alias: bool,
}

impl Default for PaintOptions {
    fn default() -> Self {
        PaintOptions {
            even_odd: false,
            blend_mode: tiny_skia::BlendMode::SourceOver,
            opacity: 1.0,
            anti_alias: true,
        }
    }
}

/// A rendering surface that operator execution paints onto. Paths are always
/// supplied already in this target's device space (the executor bakes the CTM
/// into path coordinates as it builds them).
pub trait RenderTarget {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    /// Number of currently-active clip paths. Used by the executor to
    /// unwind the clip stack to the depth recorded at a matching `q`.
    fn clip_depth(&self) -> usize;
    /// Replace the current clipping path. Subsequent paints are masked to
    /// this path (intersection with any outer clip) until the next
    /// `pop_clip` or `reset_clip`.
    fn push_clip(
        &mut self,
        path: &crate::executor::Path,
        even_odd: bool,
        options: PaintOptions,
    );
    /// Pop the most recently pushed clip. The previous clip (if any) is
    /// restored.
    fn pop_clip(&mut self);
    /// Drop all clip paths; everything is visible again.
    fn reset_clip(&mut self);
    /// Fill a path with `color`, honouring the current clip and `options`.
    fn fill_path(
        &mut self,
        path: &crate::executor::Path,
        color: crate::color::Color,
        options: PaintOptions,
    );
    /// Stroke a path with `color`, honouring the current clip and `options`.
    #[allow(clippy::too_many_arguments)]
    fn stroke_path(
        &mut self,
        path: &crate::executor::Path,
        color: crate::color::Color,
        line_width: f64,
        cap: tiny_skia::LineCap,
        join: tiny_skia::LineJoin,
        miter_limit: f64,
        options: PaintOptions,
    );
    fn draw_image(
        &mut self,
        image: &crate::image::Image,
        transform: &crate::executor::Matrix,
        options: PaintOptions,
    );
    fn draw_glyph_bitmap(
        &mut self,
        bitmap: &crate::font::GlyphBitmap,
        color: crate::color::Color,
        options: PaintOptions,
    );
}

pub struct BitmapRenderTarget {
    pixmap: tiny_skia::Pixmap,
    pub dpi: f64,
    /// Per-pixel 8-bit coverage masks produced by `push_clip`. Pixels with
    /// `mask == 0` are outside the current clip and skipped on paint.
    clip_stack: Vec<Vec<u8>>,
}

impl BitmapRenderTarget {
    pub fn new(width: u32, height: u32, dpi: f64) -> crate::PdfResult<Self> {
        let mut pixmap = tiny_skia::Pixmap::new(width.max(1), height.max(1))
            .ok_or_else(|| crate::PdfError::Render("invalid render target dimensions".into()))?;
        pixmap.fill(tiny_skia::Color::WHITE);
        Ok(BitmapRenderTarget {
            pixmap,
            dpi,
            clip_stack: Vec::new(),
        })
    }

    pub fn into_bitmap(self) -> Bitmap {
        Bitmap {
            width: self.pixmap.width(),
            height: self.pixmap.height(),
            data: self.pixmap.data().to_vec(),
        }
    }

    fn current_clip(&self) -> Option<&[u8]> {
        self.clip_stack.last().map(|v| v.as_slice())
    }
}

impl RenderTarget for BitmapRenderTarget {
    fn width(&self) -> u32 {
        self.pixmap.width()
    }

    fn height(&self) -> u32 {
        self.pixmap.height()
    }

    fn clip_depth(&self) -> usize {
        self.clip_stack.len()
    }

    fn push_clip(
        &mut self,
        path: &crate::executor::Path,
        even_odd: bool,
        options: PaintOptions,
    ) {
        let w = self.pixmap.width();
        let h = self.pixmap.height();
        let mut mask = render_path_to_mask(path, w, h, even_odd, options.anti_alias);
        if let Some(outer) = self.current_clip() {
            for (a, b) in mask.iter_mut().zip(outer.iter()) {
                let v = (*a as u16) * (*b as u16) / 255;
                *a = v as u8;
            }
        }
        self.clip_stack.push(mask);
    }

    fn pop_clip(&mut self) {
        self.clip_stack.pop();
    }

    fn reset_clip(&mut self) {
        self.clip_stack.clear();
    }

    fn fill_path(
        &mut self,
        path: &crate::executor::Path,
        color: crate::color::Color,
        options: PaintOptions,
    ) {
        let Some(p) = path.to_tiny_skia() else {
            return;
        };
        let effective = apply_opacity(color, options.opacity);
        let rule = if options.even_odd {
            tiny_skia::FillRule::EvenOdd
        } else {
            tiny_skia::FillRule::Winding
        };
        let clip_owned: Option<Vec<u8>> = self.clip_stack.last().cloned();
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(effective.to_tiny_skia());
        paint.anti_alias = options.anti_alias;
        paint.blend_mode = options.blend_mode;
        self.pixmap.fill_path(
            &p,
            &paint,
            rule,
            tiny_skia::Transform::identity(),
            clip_owned
                .as_ref()
                .and_then(|m| {
                    let size = tiny_skia::IntSize::from_wh(
                        self.pixmap.width(),
                        self.pixmap.height(),
                    )
                    .unwrap_or(tiny_skia::IntSize::from_wh(1, 1).unwrap());
                    tiny_skia::Mask::from_vec(m.clone(), size)
                })
                .as_ref(),
        );
    }

    fn stroke_path(
        &mut self,
        path: &crate::executor::Path,
        color: crate::color::Color,
        line_width: f64,
        cap: tiny_skia::LineCap,
        join: tiny_skia::LineJoin,
        miter_limit: f64,
        options: PaintOptions,
    ) {
        let Some(p) = path.to_tiny_skia() else {
            return;
        };
        let effective = apply_opacity(color, options.opacity);
        let stroke = tiny_skia::Stroke {
            width: line_width.max(0.01) as f32,
            line_cap: cap,
            line_join: join,
            miter_limit: miter_limit.max(1.0) as f32,
            dash: None,
        };
        let clip_owned: Option<Vec<u8>> = self.clip_stack.last().cloned();
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(effective.to_tiny_skia());
        paint.anti_alias = options.anti_alias;
        paint.blend_mode = options.blend_mode;
        self.pixmap.stroke_path(
            &p,
            &paint,
            &stroke,
            tiny_skia::Transform::identity(),
            clip_owned
                .as_ref()
                .and_then(|m| {
                    let size = tiny_skia::IntSize::from_wh(
                        self.pixmap.width(),
                        self.pixmap.height(),
                    )
                    .unwrap_or(tiny_skia::IntSize::from_wh(1, 1).unwrap());
                    tiny_skia::Mask::from_vec(m.clone(), size)
                })
                .as_ref(),
        );
    }

    fn draw_image(
        &mut self,
        image: &crate::image::Image,
        transform: &crate::executor::Matrix,
        options: PaintOptions,
    ) {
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
        let paint = tiny_skia::PixmapPaint {
            opacity: options.opacity,
            blend_mode: options.blend_mode,
            ..Default::default()
        };
        let mask_opt: Option<Vec<u8>> = self.clip_stack.last().cloned();
        let mask_ref = mask_opt.as_ref().and_then(|m| {
            let size = tiny_skia::IntSize::from_wh(self.pixmap.width(), self.pixmap.height())
                .unwrap_or(tiny_skia::IntSize::from_wh(1, 1).unwrap());
            tiny_skia::Mask::from_vec(m.clone(), size)
        });
        self.pixmap.draw_pixmap(
            0,
            0,
            img_pixmap.as_ref(),
            &paint,
            full.to_tiny_skia(),
            mask_ref.as_ref(),
        );
    }

    fn draw_glyph_bitmap(
        &mut self,
        bitmap: &crate::font::GlyphBitmap,
        color: crate::color::Color,
        options: PaintOptions,
    ) {
        let x0 = bitmap.left.round() as i64;
        let y0 = bitmap.top.round() as i64;
        let width = self.pixmap.width();
        let height = self.pixmap.height();
        let clip_owned: Option<Vec<u8>> = self.clip_stack.last().cloned();
        let clip_slice = clip_owned.as_deref();
        let pixels = self.pixmap.pixels_mut();
        let channels = bitmap.channels as usize;
        let eff_alpha = color.a * options.opacity;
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
                let pixel_idx = (py as u32 * width + px_x as u32) as usize;
                if let Some(mask) = clip_slice {
                    if mask[pixel_idx] == 0 {
                        continue;
                    }
                }
                let idx = pixel_idx;
                let p_idx = (gy * bitmap.width + gx) as usize * channels;
                if channels == 1 {
                    let coverage = bitmap.data[p_idx];
                    if coverage == 0 {
                        continue;
                    }
                    let cov_alpha = eff_alpha * (coverage as f32 / 255.0);
                    let mut eff = color;
                    eff.a = cov_alpha;
                    pixels[idx] = blend_over(pixels[idx], eff, options.blend_mode);
                } else {
                    let r = bitmap.data[p_idx];
                    let g = bitmap.data[p_idx + 1];
                    let b = bitmap.data[p_idx + 2];
                    if r == 0 && g == 0 && b == 0 {
                        continue;
                    }
                    let mut eff = color;
                    eff.a = eff_alpha;
                    pixels[idx] =
                        blend_over_rgb(pixels[idx], eff, r, g, b, options.blend_mode);
                }
            }
        }
    }
}

/// Render a path into an 8-bit coverage mask. Each pixel's byte is its
/// alpha coverage at the centre. Reused by `push_clip` and (for shading
/// fills) the executor.
fn render_path_to_mask(
    path: &crate::executor::Path,
    width: u32,
    height: u32,
    even_odd: bool,
    anti_alias: bool,
) -> Vec<u8> {
    let Some(sk_path) = path.to_tiny_skia() else {
        return vec![0u8; (width as usize) * (height as usize)];
    };
    let mut mask_pixmap = tiny_skia::Pixmap::new(width, height)
        .unwrap_or_else(|| tiny_skia::Pixmap::new(1, 1).unwrap());
    mask_pixmap.fill(tiny_skia::Color::TRANSPARENT);
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(tiny_skia::Color::WHITE);
    paint.anti_alias = anti_alias;
    let rule = if even_odd {
        tiny_skia::FillRule::EvenOdd
    } else {
        tiny_skia::FillRule::Winding
    };
    mask_pixmap.fill_path(
        &sk_path,
        &paint,
        rule,
        tiny_skia::Transform::identity(),
        None,
    );
    mask_pixmap.pixels().iter().map(|p| p.alpha()).collect()
}

fn apply_opacity(color: crate::color::Color, opacity: f32) -> crate::color::Color {
    crate::color::Color {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a * opacity,
    }
}

/// Subpixel over-compositing with arbitrary blend mode. Each colour channel
/// is scaled by its own coverage byte before blending onto the destination.
fn blend_over_rgb(
    dst: tiny_skia::PremultipliedColorU8,
    color: crate::color::Color,
    r_cov: u8,
    g_cov: u8,
    b_cov: u8,
    blend_mode: tiny_skia::BlendMode,
) -> tiny_skia::PremultipliedColorU8 {
    let r_a = color.r * (r_cov as f32 / 255.0);
    let g_a = color.g * (g_cov as f32 / 255.0);
    let b_a = color.b * (b_cov as f32 / 255.0);
    let src_a = (r_a + g_a + b_a).min(color.a).max(r_a.max(g_a).max(b_a));
    if src_a <= 0.0 {
        return dst;
    }
    blend_premultiplied(dst, r_a, g_a, b_a, src_a, blend_mode)
}

/// Standard "over" compositing in premultiplied space. `color.a` is the
/// source's effective coverage.
fn blend_over(
    dst: tiny_skia::PremultipliedColorU8,
    color: crate::color::Color,
    blend_mode: tiny_skia::BlendMode,
) -> tiny_skia::PremultipliedColorU8 {
    if color.a <= 0.0 {
        return dst;
    }
    blend_premultiplied(
        dst,
        color.r * color.a,
        color.g * color.a,
        color.b * color.a,
        color.a,
        blend_mode,
    )
}

/// Final composite step. We already have a premultiplied source colour;
/// apply the per-mode blend formula in straight-RGB space then re-premultiply
/// using the source alpha so alpha output is `src_a + dst_a * (1 - src_a)`.
fn blend_premultiplied(
    dst: tiny_skia::PremultipliedColorU8,
    src_r: f32,
    src_g: f32,
    src_b: f32,
    src_a: f32,
    blend_mode: tiny_skia::BlendMode,
) -> tiny_skia::PremultipliedColorU8 {
    let dst_a = dst.alpha() as f32 / 255.0;
    let dst_r = dst.red() as f32 / 255.0;
    let dst_g = dst.green() as f32 / 255.0;
    let dst_b = dst.blue() as f32 / 255.0;
    let sa = src_a;
    let inv = 1.0 - sa;
    let (br, bg, bb) = match blend_mode {
        tiny_skia::BlendMode::SourceOver => {
            let r = src_r + dst_r * inv;
            let g = src_g + dst_g * inv;
            let b = src_b + dst_b * inv;
            (r, g, b)
        }
        tiny_skia::BlendMode::Multiply => {
            let r = (src_r * dst_r) + dst_r * inv;
            let g = (src_g * dst_g) + dst_g * inv;
            let b = (src_b * dst_b) + dst_b * inv;
            (r, g, b)
        }
        tiny_skia::BlendMode::Screen => {
            let s_r = 1.0 - (1.0 - src_r).max(0.0) * (1.0 - dst_r).max(0.0);
            let s_g = 1.0 - (1.0 - src_g).max(0.0) * (1.0 - dst_g).max(0.0);
            let s_b = 1.0 - (1.0 - src_b).max(0.0) * (1.0 - dst_b).max(0.0);
            let r = s_r * sa + dst_r * inv;
            let g = s_g * sa + dst_g * inv;
            let b = s_b * sa + dst_b * inv;
            (r, g, b)
        }
        tiny_skia::BlendMode::Overlay => {
            let r = overlay_channel(dst_r, src_r) * sa + dst_r * inv;
            let g = overlay_channel(dst_g, src_g) * sa + dst_g * inv;
            let b = overlay_channel(dst_b, src_b) * sa + dst_b * inv;
            (r, g, b)
        }
        tiny_skia::BlendMode::Darken => {
            let r = src_r.min(dst_r) * sa + dst_r * inv;
            let g = src_g.min(dst_g) * sa + dst_g * inv;
            let b = src_b.min(dst_b) * sa + dst_b * inv;
            (r, g, b)
        }
        tiny_skia::BlendMode::Lighten => {
            let r = src_r.max(dst_r) * sa + dst_r * inv;
            let g = src_g.max(dst_g) * sa + dst_g * inv;
            let b = src_b.max(dst_b) * sa + dst_b * inv;
            (r, g, b)
        }
        _ => {
            let r = src_r + dst_r * inv;
            let g = src_g + dst_g * inv;
            let b = src_b + dst_b * inv;
            (r, g, b)
        }
    };
    let out_a = (sa + dst_a * inv).clamp(0.0, 1.0);
    let out_r = br.clamp(0.0, 1.0);
    let out_g = bg.clamp(0.0, 1.0);
    let out_b = bb.clamp(0.0, 1.0);
    tiny_skia::PremultipliedColorU8::from_rgba(
        (out_r * 255.0).round() as u8,
        (out_g * 255.0).round() as u8,
        (out_b * 255.0).round() as u8,
        (out_a * 255.0).round() as u8,
    )
    .unwrap_or(dst)
}

fn overlay_channel(dst: f32, src: f32) -> f32 {
    if dst <= 0.5 {
        2.0 * dst * src
    } else {
        1.0 - 2.0 * (1.0 - dst) * (1.0 - src)
    }
}

/// Print-quality resolution presets, in dots per inch.
pub const DRAFT_DPI: f64 = 72.0;
pub const SCREEN_DPI: f64 = 150.0;
pub const PRESS_DPI: f64 = 300.0;
pub const PREMIUM_DPI: f64 = 600.0;

/// A bitmap target sized from a page size in points and a resolution.
///
/// Wraps a [`BitmapRenderTarget`], so it behaves like one; the difference is
/// that the caller specifies points and DPI and the pixel size is derived
/// (`px = pt * dpi / 72`, rounded up). Use [`HighDpiRenderTarget::scale`] as
/// the scale argument to `PageRenderer::render_page_into`.
pub struct HighDpiRenderTarget {
    inner: BitmapRenderTarget,
    dpi: f64,
}

impl HighDpiRenderTarget {
    /// Target for a page of `width_pt` x `height_pt` points at `dpi`.
    pub fn new(width_pt: f64, height_pt: f64, dpi: f64) -> crate::PdfResult<Self> {
        let dpi = dpi.max(1.0);
        let (w, h) = crate::print::px_size(width_pt, height_pt, dpi);
        Ok(HighDpiRenderTarget {
            inner: BitmapRenderTarget::new(w, h, dpi)?,
            dpi,
        })
    }

    /// 72 dpi: one pixel per point.
    pub fn draft(width_pt: f64, height_pt: f64) -> crate::PdfResult<Self> {
        Self::new(width_pt, height_pt, DRAFT_DPI)
    }

    /// 150 dpi, suitable for on-screen previews.
    pub fn screen(width_pt: f64, height_pt: f64) -> crate::PdfResult<Self> {
        Self::new(width_pt, height_pt, SCREEN_DPI)
    }

    /// 300 dpi, the usual minimum for offset print.
    pub fn press(width_pt: f64, height_pt: f64) -> crate::PdfResult<Self> {
        Self::new(width_pt, height_pt, PRESS_DPI)
    }

    /// 600 dpi, for high-quality proofs and fine text.
    pub fn premium(width_pt: f64, height_pt: f64) -> crate::PdfResult<Self> {
        Self::new(width_pt, height_pt, PREMIUM_DPI)
    }

    /// Resolution this target was created at.
    pub fn dpi(&self) -> f64 {
        self.dpi
    }

    /// Device pixels per point, to pass as the page scale.
    pub fn scale(&self) -> f64 {
        self.dpi / 72.0
    }

    pub fn into_bitmap(self) -> Bitmap {
        self.inner.into_bitmap()
    }
}

impl RenderTarget for HighDpiRenderTarget {
    fn width(&self) -> u32 {
        self.inner.width()
    }

    fn height(&self) -> u32 {
        self.inner.height()
    }

    fn clip_depth(&self) -> usize {
        self.inner.clip_depth()
    }

    fn push_clip(&mut self, path: &crate::executor::Path, even_odd: bool, options: PaintOptions) {
        self.inner.push_clip(path, even_odd, options)
    }

    fn pop_clip(&mut self) {
        self.inner.pop_clip()
    }

    fn reset_clip(&mut self) {
        self.inner.reset_clip()
    }

    fn fill_path(&mut self, path: &crate::executor::Path, color: crate::color::Color, options: PaintOptions) {
        self.inner.fill_path(path, color, options)
    }

    fn stroke_path(
        &mut self,
        path: &crate::executor::Path,
        color: crate::color::Color,
        line_width: f64,
        cap: tiny_skia::LineCap,
        join: tiny_skia::LineJoin,
        miter_limit: f64,
        options: PaintOptions,
    ) {
        self.inner
            .stroke_path(path, color, line_width, cap, join, miter_limit, options)
    }

    fn draw_image(&mut self, image: &crate::image::Image, transform: &crate::executor::Matrix, options: PaintOptions) {
        self.inner.draw_image(image, transform, options)
    }

    fn draw_glyph_bitmap(&mut self, bitmap: &crate::font::GlyphBitmap, color: crate::color::Color, options: PaintOptions) {
        self.inner.draw_glyph_bitmap(bitmap, color, options)
    }
}
