//! PostScript Level 2 output for rendered pages.
//!
//! [`PostScriptWriter`] implements [`RenderTarget`], so the same operator
//! executor that drives the bitmap renderer can emit a PostScript program
//! instead. Coordinates are in PDF points with the origin at the top-left of
//! the MediaBox (the device space the executor produces); a
//! `0 H translate 1 -1 scale` prelude converts them to PostScript's y-up space.
//!
//! Output structure: a DSC header (`%!PS-Adobe-3.0`, `%%BoundingBox`,
//! `%%EndComments`), an empty prolog, one page, and a trailer with `showpage`.
//!
//! Mapping of render operations:
//! * paths: `newpath` / `moveto` / `lineto` / `curveto` / `closepath`, painted
//!   with `fill` / `eofill` / `stroke`.
//! * clips: `gsave` + path + `clip` / `eoclip`, undone with `grestore`.
//! * images: Level 2 `colorimage` (ImageType 1, 8-bit RGB, ASCIIHex data).
//! * glyph coverage: Level 2 `imagemask` stencils, thresholded at 50% coverage.
//!
//! Limitations: PostScript Level 2 has no alpha or blend modes, so colours
//! with opacity below 1 and images with alpha are composited over white, and
//! blend modes other than normal are ignored. Glyphs are 1-bit stencils, so
//! text edges are not anti-aliased. ICC profiles are not applied; all colour
//! is written as RGB.

use std::io::{self, Write};

use crate::color::Color;
use crate::executor::{Matrix, Path, PathSegment};
use crate::font::GlyphBitmap;
use crate::image::Image;
use crate::target::{PaintOptions, RenderTarget};

/// A `RenderTarget` that writes a single PostScript page to `W`.
///
/// Construct with [`PostScriptWriter::new`] (which writes the header),
/// paint through the trait or via `PageRenderer::render_to_postscript`, then
/// call [`PostScriptWriter::finish`] to write the trailer. The trait methods
/// cannot fail, so I/O errors are recorded and returned from `finish`.
pub struct PostScriptWriter<W: Write> {
    out: W,
    width_pt: f64,
    height_pt: f64,
    /// Number of `gsave`s opened by `push_clip` that are still open.
    clip_depth: usize,
    error: Option<io::Error>,
}

impl<W: Write> PostScriptWriter<W> {
    /// Writes the DSC header and prolog and opens the page. `width_pt` and
    /// `height_pt` are the page size in points.
    pub fn new(out: W, width_pt: f64, height_pt: f64) -> io::Result<Self> {
        let mut writer = PostScriptWriter {
            out,
            width_pt: width_pt.max(1.0),
            height_pt: height_pt.max(1.0),
            clip_depth: 0,
            error: None,
        };
        let bbox_w = writer.width_pt.ceil() as i64;
        let bbox_h = writer.height_pt.ceil() as i64;
        let (w, h) = (writer.width_pt, writer.height_pt);
        writeln!(writer.out, "%!PS-Adobe-3.0")?;
        writeln!(writer.out, "%%Creator: tpt-pdf-render")?;
        writeln!(writer.out, "%%Pages: 1")?;
        writeln!(writer.out, "%%PageOrder: Ascend")?;
        writeln!(writer.out, "%%BoundingBox: 0 0 {bbox_w} {bbox_h}")?;
        writeln!(writer.out, "%%HiResBoundingBox: 0 0 {} {}", num(w), num(h))?;
        writeln!(writer.out, "%%EndComments")?;
        writeln!(writer.out, "%%BeginProlog")?;
        writeln!(writer.out, "%%EndProlog")?;
        writeln!(writer.out, "%%Page: 1 1")?;
        writeln!(writer.out, "gsave")?;
        writeln!(writer.out, "0 {} translate 1 -1 scale", num(h))?;
        Ok(writer)
    }

    /// Page width in points.
    pub fn page_width_pt(&self) -> f64 {
        self.width_pt
    }

    /// Page height in points.
    pub fn page_height_pt(&self) -> f64 {
        self.height_pt
    }

    /// Closes any open clips, writes the trailer, and returns the underlying
    /// writer. Returns the first I/O error hit while painting, if there was one.
    pub fn finish(mut self) -> io::Result<W> {
        while self.clip_depth > 0 {
            self.clip_depth -= 1;
            self.emit(|o| writeln!(o, "grestore"));
        }
        self.emit(|o| writeln!(o, "grestore"));
        self.emit(|o| writeln!(o, "showpage"));
        self.emit(|o| writeln!(o, "%%Trailer"));
        self.emit(|o| writeln!(o, "%%EOF"));
        if let Some(err) = self.error.take() {
            return Err(err);
        }
        self.out.flush()?;
        Ok(self.out)
    }

    /// Runs one write, recording the first error and skipping later output.
    fn emit(&mut self, f: impl FnOnce(&mut W) -> io::Result<()>) {
        if self.error.is_none() {
            if let Err(e) = f(&mut self.out) {
                self.error = Some(e);
            }
        }
    }

    fn write_path(&mut self, path: &Path) {
        self.emit(|o| writeln!(o, "newpath"));
        for seg in &path.segments {
            match *seg {
                PathSegment::MoveTo(x, y) => {
                    self.emit(|o| writeln!(o, "{} {} moveto", num(x as f64), num(y as f64)))
                }
                PathSegment::LineTo(x, y) => {
                    self.emit(|o| writeln!(o, "{} {} lineto", num(x as f64), num(y as f64)))
                }
                PathSegment::CubicTo(x1, y1, x2, y2, x3, y3) => self.emit(|o| {
                    writeln!(
                        o,
                        "{} {} {} {} {} {} curveto",
                        num(x1 as f64),
                        num(y1 as f64),
                        num(x2 as f64),
                        num(y2 as f64),
                        num(x3 as f64),
                        num(y3 as f64)
                    )
                }),
                PathSegment::Close => self.emit(|o| writeln!(o, "closepath")),
            }
        }
    }

    fn set_color(&mut self, color: Color, opacity: f32) {
        let [r, g, b] = composite_over_white(color, opacity);
        self.emit(|o| writeln!(o, "{} {} {} setrgbcolor", num(r), num(g), num(b)));
    }
}

impl<W: Write> RenderTarget for PostScriptWriter<W> {
    fn width(&self) -> u32 {
        self.width_pt.ceil() as u32
    }

    fn height(&self) -> u32 {
        self.height_pt.ceil() as u32
    }

    fn clip_depth(&self) -> usize {
        self.clip_depth
    }

    fn push_clip(&mut self, path: &Path, even_odd: bool, _options: PaintOptions) {
        self.emit(|o| writeln!(o, "gsave"));
        self.clip_depth += 1;
        self.write_path(path);
        let op = if even_odd { "eoclip" } else { "clip" };
        self.emit(|o| writeln!(o, "{op}"));
    }

    fn pop_clip(&mut self) {
        if self.clip_depth > 0 {
            self.clip_depth -= 1;
            self.emit(|o| writeln!(o, "grestore"));
        }
    }

    fn reset_clip(&mut self) {
        while self.clip_depth > 0 {
            self.pop_clip();
        }
    }

    fn fill_path(&mut self, path: &Path, color: Color, options: PaintOptions) {
        if path.is_empty() {
            return;
        }
        self.set_color(color, color.a * options.opacity);
        self.write_path(path);
        let op = if options.even_odd { "eofill" } else { "fill" };
        self.emit(|o| writeln!(o, "{op}"));
    }

    fn stroke_path(
        &mut self,
        path: &Path,
        color: Color,
        line_width: f64,
        cap: tiny_skia::LineCap,
        join: tiny_skia::LineJoin,
        miter_limit: f64,
        options: PaintOptions,
    ) {
        if path.is_empty() {
            return;
        }
        let cap_code = match cap {
            tiny_skia::LineCap::Butt => 0,
            tiny_skia::LineCap::Round => 1,
            tiny_skia::LineCap::Square => 2,
        };
        let join_code = match join {
            tiny_skia::LineJoin::Miter | tiny_skia::LineJoin::MiterClip => 0,
            tiny_skia::LineJoin::Round => 1,
            tiny_skia::LineJoin::Bevel => 2,
        };
        self.set_color(color, color.a * options.opacity);
        let (lw, ml) = (num(line_width.max(0.0)), num(miter_limit.max(1.0)));
        self.emit(|o| writeln!(o, "{lw} setlinewidth {cap_code} setlinecap {join_code} setlinejoin {ml} setmiterlimit"));
        self.write_path(path);
        self.emit(|o| writeln!(o, "stroke"));
    }

    fn draw_image(&mut self, image: &Image, transform: &Matrix, options: PaintOptions) {
        if image.width == 0 || image.height == 0 {
            return;
        }
        let rgba = image.to_rgba8();
        let (w, h) = (image.width as usize, image.height as usize);
        let mut rgb = Vec::with_capacity(w * h * 3);
        for px in rgba.as_chunks::<4>().0.iter() {
            let a = px[3] as f32 / 255.0 * options.opacity;
            for &c in &px[..3] {
                let v = c as f32 / 255.0 * a + (1.0 - a);
                rgb.push((v.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
        // `transform` maps the unit square to device space; compose it with the
        // pixel-to-unit-square map exactly as `BitmapRenderTarget::draw_image`
        // does, so the result maps pixel coordinates to device space.
        let pixel_to_unit = Matrix {
            a: 1.0 / w as f64,
            b: 0.0,
            c: 0.0,
            d: -1.0 / h as f64,
            e: 0.0,
            f: 1.0,
        };
        let full = pixel_to_unit.then(transform);
        let m = image_matrix(&full, w as f64, h as f64);
        let prelude = format!(
            "gsave {} concat\n{w} {h} 8 [{w} 0 0 -{h} 0 {h}] currentfile /ASCIIHexDecode filter false 3 colorimage\n",
            matrix_literal(&m)
        );
        self.emit(|o| o.write_all(prelude.as_bytes()));
        self.emit(|o| write_hex(o, &rgb));
        self.emit(|o| writeln!(o, ">\ngrestore"));
    }

    fn draw_glyph_bitmap(&mut self, bitmap: &GlyphBitmap, color: Color, options: PaintOptions) {
        if bitmap.width == 0 || bitmap.height == 0 {
            return;
        }
        let channels = bitmap.channels.max(1) as usize;
        let (w, h) = (bitmap.width as usize, bitmap.height as usize);
        // One stencil bit per pixel, rows padded to whole bytes. imagemask
        // with polarity true paints where the bit is 0, so covered pixels are 0.
        let row_bytes = w.div_ceil(8);
        let mut bits = vec![0xFFu8; row_bytes * h];
        for y in 0..h {
            for x in 0..w {
                let base = (y * w + x) * channels;
                let sum: u32 = (0..channels)
                    .map(|c| bitmap.data.get(base + c).copied().unwrap_or(0) as u32)
                    .sum();
                if sum / channels as u32 >= 128 {
                    bits[y * row_bytes + x / 8] &= !(0x80u8 >> (x % 8));
                }
            }
        }
        // The glyph bitmap's pixel grid sits at (left, top) in device space.
        let m = image_matrix(
            &Matrix {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e: bitmap.left,
                f: bitmap.top,
            },
            w as f64,
            h as f64,
        );
        self.set_color(color, color.a * options.opacity);
        let prelude = format!(
            "gsave {} concat\n{w} {h} true [{w} 0 0 -{h} 0 {h}] currentfile /ASCIIHexDecode filter imagemask\n",
            matrix_literal(&m)
        );
        self.emit(|o| o.write_all(prelude.as_bytes()));
        self.emit(|o| write_hex(o, &bits));
        self.emit(|o| writeln!(o, ">\ngrestore"));
    }
}

/// Matrix that maps the unit square onto the device rectangle an image
/// occupies. `transform` maps the image's pixel grid (`w x h`, origin at the
/// top-left sample) to device space, as the bitmap target does. The result is
/// a PostScript `[a b c d e f]` array to pass to `concat`, after which the
/// image's `ImageMatrix` `[w 0 0 -h 0 h]` lines samples up with the unit square.
fn image_matrix(transform: &Matrix, w: f64, h: f64) -> [f64; 6] {
    let t = transform;
    // Device point of unit-square coordinate (u, v) is the pixel point
    // (w*u, h*(1-v)) run through `transform`, which expands to:
    [
        t.a * w,
        t.b * w,
        -t.c * h,
        -t.d * h,
        t.c * h + t.e,
        t.d * h + t.f,
    ]
}

fn matrix_literal(m: &[f64; 6]) -> String {
    format!(
        "[{} {} {} {} {} {}]",
        num(m[0]),
        num(m[1]),
        num(m[2]),
        num(m[3]),
        num(m[4]),
        num(m[5])
    )
}

/// Composites a colour with the given opacity over white, returning RGB in
/// `[0, 1]`. PostScript Level 2 has no alpha, so this is the best available
/// approximation for paper output.
fn composite_over_white(color: Color, opacity: f32) -> [f64; 3] {
    let a = opacity.clamp(0.0, 1.0) as f64;
    [
        (color.r as f64 * a + (1.0 - a)).clamp(0.0, 1.0),
        (color.g as f64 * a + (1.0 - a)).clamp(0.0, 1.0),
        (color.b as f64 * a + (1.0 - a)).clamp(0.0, 1.0),
    ]
}

/// Writes bytes as ASCII hex, 32 bytes per line. The caller writes the `>`
/// end-of-data marker.
fn write_hex(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    for chunk in bytes.chunks(32) {
        let mut line = String::with_capacity(chunk.len() * 2 + 1);
        for b in chunk {
            line.push_str(&format!("{b:02x}"));
        }
        line.push('\n');
        out.write_all(line.as_bytes())?;
    }
    Ok(())
}

/// Formats a number for PostScript: up to 4 decimals with trailing zeros
/// removed. Non-finite values become 0.
fn num(v: f64) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let s = format!("{v:.4}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".into()
    } else {
        trimmed.into()
    }
}
