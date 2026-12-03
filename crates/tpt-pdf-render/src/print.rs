//! Print-production helpers: printer's marks, bleed geometry, and CMYK
//! colour separation.
//!
//! Sizes are in PDF points unless a name ends in `_px` (device pixels). The
//! DPI argument converts between the two as `px = pt * dpi / 72`.
//!
//! The CMYK conversion is the naive one from [`crate::color::rgb_to_cmyk`];
//! for press-accurate separations use an ICC profile through a colour-managed
//! workflow. These helpers do not apply one.

use crate::color::{rgb_to_cmyk, Color};
use crate::executor::{Matrix, Path, PathSegment};
use crate::target::{Bitmap, PaintOptions, RenderTarget};

/// Printer's marks drawn outside the trim box.
///
/// `offset_pt` is the gap between the trim edge and the start of a mark, and
/// `length_pt` is the mark's length. The defaults (9 pt offset, 18 pt length)
/// follow common practice; [`PrintMarks::none`] disables everything.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrintMarks {
    pub crop: bool,
    pub bleed: bool,
    pub registration: bool,
    pub offset_pt: f64,
    pub length_pt: f64,
}

impl Default for PrintMarks {
    fn default() -> Self {
        PrintMarks {
            crop: true,
            bleed: true,
            registration: true,
            offset_pt: 9.0,
            length_pt: 18.0,
        }
    }
}

impl PrintMarks {
    /// No marks at all.
    pub fn none() -> Self {
        PrintMarks {
            crop: false,
            bleed: false,
            registration: false,
            ..Self::default()
        }
    }

    /// Space in points that the marks need outside the bleed edge. Zero when
    /// no mark is enabled.
    pub fn margin_pt(&self) -> f64 {
        if self.crop || self.bleed || self.registration {
            self.offset_pt + self.length_pt
        } else {
            0.0
        }
    }

    /// Paints the enabled marks for a trim box at `trim_px` (device pixels),
    /// with a bleed of `bleed_px` beyond it, at resolution `dpi`.
    ///
    /// Crop marks are short lines at each trim corner, pointing outward.
    /// Bleed marks are short lines from each bleed-box corner pointing
    /// outward, drawn only when `bleed_px > 0`. Registration marks are a
    /// circle with a crosshair at the middle of each trim side. All marks are
    /// stroked in solid black, which is the registration colour.
    pub fn paint(&self, target: &mut impl RenderTarget, trim_px: PxRect, bleed_px: f64, dpi: f64) {
        let pt = dpi / 72.0;
        let off = self.offset_pt * pt;
        let len = self.length_pt * pt;
        let line_w = (0.25 * pt).max(1.0);
        let black = Color::BLACK;
        let opts = PaintOptions::default();
        let stroke = |target: &mut dyn RenderTarget, path: &Path| {
            target.stroke_path(
                path,
                black,
                line_w,
                tiny_skia::LineCap::Butt,
                tiny_skia::LineJoin::Miter,
                10.0,
                opts,
            );
        };

        let (l, t) = (trim_px.x, trim_px.y);
        let (r, b) = (trim_px.x + trim_px.width, trim_px.y + trim_px.height);

        if self.crop {
            // Each corner gets a horizontal and a vertical mark, both starting
            // `off` away from the trim corner and running `len` outward.
            for (cx, cy, dx, dy) in [
                (l, t, -1.0, -1.0),
                (r, t, 1.0, -1.0),
                (l, b, -1.0, 1.0),
                (r, b, 1.0, 1.0),
            ] {
                let mut path = Path::default();
                line(&mut path, cx + dx * off, cy, cx + dx * (off + len), cy);
                line(&mut path, cx, cy + dy * off, cx, cy + dy * (off + len));
                stroke(target, &path);
            }
        }

        if self.bleed && bleed_px > 0.0 {
            let (bl, bt) = (l - bleed_px, t - bleed_px);
            let (br, bb) = (r + bleed_px, b + bleed_px);
            for (cx, cy, dx, dy) in [
                (bl, bt, -1.0, -1.0),
                (br, bt, 1.0, -1.0),
                (bl, bb, -1.0, 1.0),
                (br, bb, 1.0, 1.0),
            ] {
                let mut path = Path::default();
                line(&mut path, cx, cy, cx + dx * len, cy);
                line(&mut path, cx, cy, cx, cy + dy * len);
                stroke(target, &path);
            }
        }

        if self.registration {
            let r_mark = len / 2.0;
            let centres = [
                ((l + r) / 2.0, t - off - r_mark),
                ((l + r) / 2.0, b + off + r_mark),
                (l - off - r_mark, (t + b) / 2.0),
                (r + off + r_mark, (t + b) / 2.0),
            ];
            for (cx, cy) in centres {
                let mut path = Path::default();
                circle(&mut path, cx, cy, r_mark);
                line(&mut path, cx - r_mark, cy, cx + r_mark, cy);
                line(&mut path, cx, cy - r_mark, cx, cy + r_mark);
                stroke(target, &path);
            }
        }
    }

    /// Full sheet size in device pixels for a trim box of `trim_w_pt` x
    /// `trim_h_pt`, with `bleed_pt` of bleed and these marks around it.
    pub fn sheet_pixel_size(
        &self,
        trim_w_pt: f64,
        trim_h_pt: f64,
        bleed_pt: f64,
        dpi: f64,
    ) -> (u32, u32) {
        let margin = 2.0 * (bleed_pt.max(0.0) + self.margin_pt());
        px_size(trim_w_pt + margin, trim_h_pt + margin, dpi)
    }
}

/// An axis-aligned rectangle in device pixels, origin at the top-left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PxRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

fn line(path: &mut Path, x0: f64, y0: f64, x1: f64, y1: f64) {
    path.segments
        .push(PathSegment::MoveTo(x0 as f32, y0 as f32));
    path.segments
        .push(PathSegment::LineTo(x1 as f32, y1 as f32));
}

/// Circle as four cubic Bézier arcs.
fn circle(path: &mut Path, cx: f64, cy: f64, r: f64) {
    // Control-point distance for a quarter-circle Bezier arc.
    const KAPPA: f64 = 0.552_284_75;
    let (cx, cy, r) = (cx as f32, cy as f32, r as f32);
    let k = (KAPPA * r as f64) as f32;
    path.segments.push(PathSegment::MoveTo(cx + r, cy));
    path.segments.push(PathSegment::CubicTo(
        cx + r,
        cy + k,
        cx + k,
        cy + r,
        cx,
        cy + r,
    ));
    path.segments.push(PathSegment::CubicTo(
        cx - k,
        cy + r,
        cx - r,
        cy + k,
        cx - r,
        cy,
    ));
    path.segments.push(PathSegment::CubicTo(
        cx - r,
        cy - k,
        cx - k,
        cy - r,
        cx,
        cy - r,
    ));
    path.segments.push(PathSegment::CubicTo(
        cx + k,
        cy - r,
        cx + r,
        cy - k,
        cx + r,
        cy,
    ));
    path.segments.push(PathSegment::Close);
}

/// Pixel size for a page of `width_pt` x `height_pt` at `dpi`, rounded up
/// and at least 1 in each direction.
pub fn px_size(width_pt: f64, height_pt: f64, dpi: f64) -> (u32, u32) {
    // The small epsilon stops exact results (e.g. 810 pt at 300 dpi = 3375 px)
    // being rounded up by floating-point noise.
    let to_px = |pt: f64| ((pt * dpi / 72.0) - 1e-9).ceil().max(1.0) as u32;
    (to_px(width_pt), to_px(height_pt))
}

/// Pixel size of a trim box extended by `bleed_pt` on every side (no marks).
pub fn bleed_extended_pixel_size(
    trim_w_pt: f64,
    trim_h_pt: f64,
    bleed_pt: f64,
    dpi: f64,
) -> (u32, u32) {
    let b = bleed_pt.max(0.0);
    px_size(trim_w_pt + 2.0 * b, trim_h_pt + 2.0 * b, dpi)
}

/// Device matrix that places a page whose MediaBox starts at `(x1, y2)`
/// (PDF user space, y up) into a raster `scale` pixels per point. Pass the
/// result as the executor's initial CTM.
pub fn page_device_matrix(x1: f64, y2: f64, scale: f64) -> Matrix {
    Matrix {
        a: scale,
        b: 0.0,
        c: 0.0,
        d: -scale,
        e: -x1 * scale,
        f: y2 * scale,
    }
}

/// One of the four process inks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmykChannel {
    Cyan,
    Magenta,
    Yellow,
    Black,
}

impl CmykChannel {
    /// All four channels in conventional plate order (C, M, Y, K).
    pub fn all() -> [CmykChannel; 4] {
        [
            CmykChannel::Cyan,
            CmykChannel::Magenta,
            CmykChannel::Yellow,
            CmykChannel::Black,
        ]
    }

    pub fn name(self) -> &'static str {
        match self {
            CmykChannel::Cyan => "Cyan",
            CmykChannel::Magenta => "Magenta",
            CmykChannel::Yellow => "Yellow",
            CmykChannel::Black => "Black",
        }
    }
}

/// One separation: an 8-bit ink-coverage image for a single channel, where
/// 255 is full ink and 0 is no ink. Row-major, top-to-bottom, one byte per
/// pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeparationPlate {
    pub channel: CmykChannel,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Splits an RGBA bitmap into four CMYK plates.
///
/// Each pixel is first composited over white using its alpha, so transparent
/// areas produce no ink. The result is then converted with
/// [`rgb_to_cmyk`]. Bitmaps from [`crate::target::BitmapRenderTarget`] are
/// opaque, so for those the alpha step is a no-op.
pub fn separate_cmyk(bitmap: &Bitmap) -> [SeparationPlate; 4] {
    let n = bitmap.width as usize * bitmap.height as usize;
    let mut planes = [
        Vec::with_capacity(n),
        Vec::with_capacity(n),
        Vec::with_capacity(n),
        Vec::with_capacity(n),
    ];
    for px in bitmap.data.as_chunks::<4>().0.iter().take(n) {
        let a = px[3] as f64 / 255.0;
        let comp = |c: u8| (c as f64 / 255.0) * a + (1.0 - a);
        let [c, m, y, k] = rgb_to_cmyk(comp(px[0]), comp(px[1]), comp(px[2]));
        for (plane, ink) in planes.iter_mut().zip([c, m, y, k]) {
            plane.push((ink.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    let plate = |channel, data| SeparationPlate {
        channel,
        width: bitmap.width,
        height: bitmap.height,
        data,
    };
    let [c, m, y, k] = planes;
    [
        plate(CmykChannel::Cyan, c),
        plate(CmykChannel::Magenta, m),
        plate(CmykChannel::Yellow, y),
        plate(CmykChannel::Black, k),
    ]
}
