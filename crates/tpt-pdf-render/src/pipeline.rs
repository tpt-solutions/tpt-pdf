//! Graphics pipeline.
//!
//! Phase 4 introduces an explicit `GraphicsPipeline` that owns
//! tessellation (`PathTessellator`), rasterization (`Rasterizer`), and
//! per-pixel blending (`Blender`). The bitmap-target rendering path used by
//! `PageRenderer` already paints through `tiny-skia`'s built-in
//! `Painter::fill_path`/`stroke_path`, which is the production path. The
//! pipeline here is exposed as a public, testable API for callers that want
//! triangle-level access (e.g. for analysis, custom shaders, or feeding
//! geometry into an external GPU pipeline) and to keep the lyon dependency
//! actively used.
//!
//! Triangles are stored as `Triangle`s with three vertex positions in
//! device-pixel space and a single solid `Color`. Per-vertex attributes and
//! non-sRGB shaders are out of scope for the functional subset.
//!
//! Blending supports the Phase 4 functional subset of PDF blend modes
//! (`Normal`, `Multiply`, `Screen`, `Overlay`, `Darken`, `Lighten`). All
//! blending is done in straight RGBA space on the destination pixmap.

use crate::color::Color;
use crate::executor::Path;
use crate::target::Bitmap;
use tpt_pdf_core::object::Rect;

/// Triangle in device-pixel space, painted with a single solid color.
#[derive(Debug, Clone, Copy)]
pub struct Triangle {
    pub p0: [f32; 2],
    pub p1: [f32; 2],
    pub p2: [f32; 2],
    pub color: Color,
}

/// Fill rule for tessellation. Maps to the corresponding `lyon` rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRule {
    Winding,
    EvenOdd,
}

impl From<FillRule> for lyon_tessellation::FillRule {
    fn from(r: FillRule) -> Self {
        match r {
            FillRule::Winding => lyon_tessellation::FillRule::NonZero,
            FillRule::EvenOdd => lyon_tessellation::FillRule::EvenOdd,
        }
    }
}

/// Stroking parameters for `PathTessellator::tessellate_stroke`. Specified in
/// device-pixel space (caller is responsible for transforming to device
/// space ahead of time).
#[derive(Debug, Clone, Copy)]
pub struct StrokeStyle {
    pub width: f32,
    pub line_cap: lyon_tessellation::LineCap,
    pub line_join: lyon_tessellation::LineJoin,
    pub miter_limit: f32,
}

/// Aggregate graphics pipeline. The component types are stateless by default;
/// `GraphicsPipeline` is a convenience handle so callers can name all three
/// parts at once.
pub struct GraphicsPipeline {
    pub path_tessellator: PathTessellator,
    pub rasterizer: Rasterizer,
    pub blender: Blender,
}

impl Default for GraphicsPipeline {
    fn default() -> Self {
        Self {
            path_tessellator: PathTessellator,
            rasterizer: Rasterizer,
            blender: Blender,
        }
    }
}

/// Tessellates PDF paths into triangles using `lyon`. Each PDF path is first
/// converted to a `lyon::path::Path` and then walked by
/// `lyon_tessellation::FillTessellator` / `StrokeTessellator`.
#[derive(Default)]
pub struct PathTessellator;

impl PathTessellator {
    pub fn tessellate_fill(&self, path: &Path, fill_rule: FillRule) -> Vec<Triangle> {
        let Some(lyon_path) = pdf_path_to_lyon(path) else {
            return Vec::new();
        };
        let opts = lyon_tessellation::FillOptions::default().with_fill_rule(fill_rule.into());
        let mut tess = lyon_tessellation::FillTessellator::new();
        let mut buffers: lyon_tessellation::VertexBuffers<[f32; 2], u32> =
            lyon_tessellation::VertexBuffers::new();
        {
            let mut builder = lyon_tessellation::BuffersBuilder::new(
                &mut buffers,
                FillCtor,
            );
            if tess.tessellate_path(&lyon_path, &opts, &mut builder).is_err() {
                return Vec::new();
            }
        }
        collect_triangles(&buffers)
    }

    pub fn tessellate_stroke(&self, path: &Path, stroke_style: &StrokeStyle) -> Vec<Triangle> {
        let Some(lyon_path) = pdf_path_to_lyon(path) else {
            return Vec::new();
        };
        let opts = lyon_tessellation::StrokeOptions::default()
            .with_line_width(stroke_style.width)
            .with_line_cap(stroke_style.line_cap)
            .with_line_join(stroke_style.line_join)
            .with_miter_limit(stroke_style.miter_limit);
        let mut tess = lyon_tessellation::StrokeTessellator::new();
        let mut buffers: lyon_tessellation::VertexBuffers<[f32; 2], u32> =
            lyon_tessellation::VertexBuffers::new();
        {
            let mut builder = lyon_tessellation::BuffersBuilder::new(
                &mut buffers,
                StrokeCtor,
            );
            if tess.tessellate_path(&lyon_path, &opts, &mut builder).is_err() {
                return Vec::new();
            }
        }
        collect_triangles(&buffers)
    }
}

struct FillCtor;
impl lyon_tessellation::FillVertexConstructor<[f32; 2]> for FillCtor {
    fn new_vertex(&mut self, vertex: lyon_tessellation::FillVertex) -> [f32; 2] {
        let p = vertex.position();
        [p.x, p.y]
    }
}

struct StrokeCtor;
impl lyon_tessellation::StrokeVertexConstructor<[f32; 2]> for StrokeCtor {
    fn new_vertex(&mut self, vertex: lyon_tessellation::StrokeVertex) -> [f32; 2] {
        let p = vertex.position();
        [p.x, p.y]
    }
}

fn collect_triangles(buffers: &lyon_tessellation::VertexBuffers<[f32; 2], u32>) -> Vec<Triangle> {
    let v = &buffers.vertices;
    let i = &buffers.indices;
    let mut out = Vec::with_capacity(i.len() / 3);
    for tri in i.chunks_exact(3) {
        out.push(Triangle {
            p0: v[tri[0] as usize],
            p1: v[tri[1] as usize],
            p2: v[tri[2] as usize],
            color: Color::BLACK,
        });
    }
    out
}

fn pdf_path_to_lyon(path: &Path) -> Option<lyon_path::Path> {
    use lyon_path::geom::point as lyon_point;
    let mut builder = lyon_path::Path::builder();
    let mut open = false;
    for seg in &path.segments {
        match *seg {
            crate::executor::PathSegment::MoveTo(x, y) => {
                if open {
                    builder.end(false);
                }
                builder.begin(lyon_point(x, y));
                open = true;
            }
            crate::executor::PathSegment::LineTo(x, y) => {
                builder.line_to(lyon_point(x, y));
            }
            crate::executor::PathSegment::CubicTo(x1, y1, x2, y2, x3, y3) => {
                builder.cubic_bezier_to(
                    lyon_point(x1, y1),
                    lyon_point(x2, y2),
                    lyon_point(x3, y3),
                );
            }
            crate::executor::PathSegment::Close => {
                if open {
                    builder.end(true);
                    open = false;
                }
            }
        }
    }
    if open {
        builder.end(false);
    }
    Some(builder.build())
}

/// A simple software rasterizer that scan-converts the output of
/// `PathTessellator` into a `Bitmap`. Coverage is computed using a barycentric
/// per-pixel test and the result is straight-alpha blended onto the
/// destination.
#[derive(Default)]
pub struct Rasterizer;

impl Rasterizer {
    pub fn rasterize(
        &self,
        triangles: &[Triangle],
        bounds: Rect,
        target: &mut Bitmap,
    ) -> crate::PdfResult<()> {
        if target.width == 0 || target.height == 0 {
            return Ok(());
        }
        let x0 = bounds.x1.min(bounds.x2).floor() as i32;
        let y0 = bounds.y1.min(bounds.y2).floor() as i32;
        let x1 = bounds.x1.max(bounds.x2).ceil() as i32;
        let y1 = bounds.y1.max(bounds.y2).ceil() as i32;
        let w = target.width as i32;
        let h = target.height as i32;

        for tri in triangles {
            let (minx, maxx) = min_max3(tri.p0[0], tri.p1[0], tri.p2[0]);
            let (miny, maxy) = min_max3(tri.p0[1], tri.p1[1], tri.p2[1]);
            let sx = (minx.floor() as i32).max(x0).max(0);
            let sy = (miny.floor() as i32).max(y0).max(0);
            let ex = (maxx.ceil() as i32).min(x1).min(w);
            let ey = (maxy.ceil() as i32).min(y1).min(h);
            if sx >= ex || sy >= ey {
                continue;
            }
            let inv_area = 1.0 / edge_function(tri.p0, tri.p1, tri.p2).max(f32::MIN_POSITIVE);

            for py in sy..ey {
                let pyf = py as f32 + 0.5;
                for px in sx..ex {
                    let pxf = px as f32 + 0.5;
                    let coverage = (edge_function(tri.p0, tri.p1, [pxf, pyf])
                        * edge_function(tri.p1, tri.p2, [pxf, pyf])
                        * edge_function(tri.p2, tri.p0, [pxf, pyf]))
                        * inv_area;
                    let c = coverage.clamp(0.0, 1.0);
                    if c <= 0.0 {
                        continue;
                    }
                    blend_pixel(target, px as u32, py as u32, tri.color, c, BlendMode::Normal);
                }
            }
        }
        Ok(())
    }

    /// Anti-aliasing is baked into the rasterizer's per-pixel coverage
    /// computation. Calling this is a no-op kept for API symmetry with the
    /// Phase 4 plan; future work (e.g. FXAA-style post-filter) can hang off
    /// here.
    pub fn anti_alias(&self, _bitmap: &mut Bitmap) {}
}

/// Functional subset of PDF blend modes per Phase 4 scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendMode {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
}

impl BlendMode {
    /// Parse a PDF blend mode name. Returns `None` for unsupported modes so
    /// callers can fall back to `Normal`.
    pub fn from_pdf_name(name: &str) -> Option<Self> {
        match name {
            "Normal" | "Compatible" => Some(BlendMode::Normal),
            "Multiply" => Some(BlendMode::Multiply),
            "Screen" => Some(BlendMode::Screen),
            "Overlay" => Some(BlendMode::Overlay),
            "Darken" => Some(BlendMode::Darken),
            "Lighten" => Some(BlendMode::Lighten),
            _ => None,
        }
    }

    pub fn to_tiny_skia(self) -> tiny_skia::BlendMode {
        match self {
            BlendMode::Normal => tiny_skia::BlendMode::SourceOver,
            BlendMode::Multiply => tiny_skia::BlendMode::Multiply,
            BlendMode::Screen => tiny_skia::BlendMode::Screen,
            BlendMode::Overlay => tiny_skia::BlendMode::Overlay,
            BlendMode::Darken => tiny_skia::BlendMode::Darken,
            BlendMode::Lighten => tiny_skia::BlendMode::Lighten,
        }
    }
}

/// Per-pixel blender used by both the rasterizer (above) and the high-level
/// compositing path used for transparency/blend-mode support.
#[derive(Default)]
pub struct Blender;

impl Blender {
    /// Composites `src` (in straight RGBA) onto `dst` (in straight RGBA) with
    /// the given mode and opacity, returning the new straight-RGBA pixel.
    pub fn blend(
        &self,
        dst: [f32; 4],
        src: [f32; 4],
        mode: BlendMode,
        opacity: f64,
    ) -> [f32; 4] {
        let sa = (src[3] as f64 * opacity).clamp(0.0, 1.0);
        if sa <= 0.0 {
            return dst;
        }
        let blended_rgb = match mode {
            BlendMode::Normal => [src[0], src[1], src[2]],
            BlendMode::Multiply => [
                dst[0] * src[0],
                dst[1] * src[1],
                dst[2] * src[2],
            ],
            BlendMode::Screen => [
                1.0 - (1.0 - dst[0]) * (1.0 - src[0]),
                1.0 - (1.0 - dst[1]) * (1.0 - src[1]),
                1.0 - (1.0 - dst[2]) * (1.0 - src[2]),
            ],
            BlendMode::Overlay => [
                overlay_channel(dst[0], src[0]),
                overlay_channel(dst[1], src[1]),
                overlay_channel(dst[2], src[2]),
            ],
            BlendMode::Darken => [
                dst[0].min(src[0]),
                dst[1].min(src[1]),
                dst[2].min(src[2]),
            ],
            BlendMode::Lighten => [
                dst[0].max(src[0]),
                dst[1].max(src[1]),
                dst[2].max(src[2]),
            ],
        };
        let inv = 1.0 - sa;
        [
            (blended_rgb[0] as f64 * sa + dst[0] as f64 * inv).clamp(0.0, 1.0) as f32,
            (blended_rgb[1] as f64 * sa + dst[1] as f64 * inv).clamp(0.0, 1.0) as f32,
            (blended_rgb[2] as f64 * sa + dst[2] as f64 * inv).clamp(0.0, 1.0) as f32,
            (sa + dst[3] as f64 * inv).clamp(0.0, 1.0) as f32,
        ]
    }
}

fn overlay_channel(dst: f32, src: f32) -> f32 {
    if dst <= 0.5 {
        2.0 * dst * src
    } else {
        1.0 - 2.0 * (1.0 - dst) * (1.0 - src)
    }
}

fn edge_function(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn min_max3(a: f32, b: f32, c: f32) -> (f32, f32) {
    let mn = a.min(b).min(c);
    let mx = a.max(b).max(c);
    (mn, mx)
}

fn blend_pixel(target: &mut Bitmap, px: u32, py: u32, color: Color, coverage: f32, mode: BlendMode) {
    let idx = ((py * target.width + px) * 4) as usize;
    let dst = [
        target.data[idx] as f32 / 255.0,
        target.data[idx + 1] as f32 / 255.0,
        target.data[idx + 2] as f32 / 255.0,
        target.data[idx + 3] as f32 / 255.0,
    ];
    let src = [color.r, color.g, color.b, color.a];
    let blended = Blender.blend(dst, src, mode, coverage as f64);
    target.data[idx] = (blended[0] * 255.0).round() as u8;
    target.data[idx + 1] = (blended[1] * 255.0).round() as u8;
    target.data[idx + 2] = (blended[2] * 255.0).round() as u8;
    target.data[idx + 3] = (blended[3] * 255.0).round() as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_normal_over_white_is_source() {
        let blender = Blender;
        let out = blender.blend(
            [1.0, 1.0, 1.0, 1.0],
            [0.5, 0.0, 0.0, 1.0],
            BlendMode::Normal,
            1.0,
        );
        assert!((out[0] - 0.5).abs() < 1e-6);
        assert!((out[1] - 0.0).abs() < 1e-6);
        assert!((out[2] - 0.0).abs() < 1e-6);
    }

    #[test]
    fn blend_multiply_darkens() {
        let blender = Blender;
        let out = blender.blend(
            [1.0, 1.0, 1.0, 1.0],
            [0.5, 0.5, 0.5, 1.0],
            BlendMode::Multiply,
            1.0,
        );
        assert!((out[0] - 0.5).abs() < 1e-6);
        let out2 = blender.blend(
            [0.5, 0.5, 0.5, 1.0],
            [0.5, 0.5, 0.5, 1.0],
            BlendMode::Multiply,
            1.0,
        );
        assert!(out2[0] < 0.5);
    }

    #[test]
    fn overlay_at_half_is_two_times_multiply() {
        assert!((overlay_channel(0.5, 0.7) - 0.7).abs() < 1e-6);
    }

    #[test]
    fn tessellate_a_triangle_path_produces_one_triangle() {
        let path = Path {
            segments: vec![
                crate::executor::PathSegment::MoveTo(0.0, 0.0),
                crate::executor::PathSegment::LineTo(10.0, 0.0),
                crate::executor::PathSegment::LineTo(5.0, 10.0),
                crate::executor::PathSegment::Close,
            ],
        };
        let tris = PathTessellator.tessellate_fill(&path, FillRule::Winding);
        assert!(!tris.is_empty());
    }

    #[test]
    fn rasterize_a_known_triangle_paints_expected_pixels() {
        let mut bmp = Bitmap {
            width: 20,
            height: 20,
            data: vec![255; 20 * 20 * 4],
        };
        let tris = vec![Triangle {
            p0: [0.0, 0.0],
            p1: [20.0, 0.0],
            p2: [0.0, 20.0],
            color: Color::rgb(1.0, 0.0, 0.0),
        }];
        let bounds = Rect {
            x1: 0.0,
            y1: 0.0,
            x2: 20.0,
            y2: 20.0,
        };
        Rasterizer
            .rasterize(&tris, bounds, &mut bmp)
            .expect("rasterize");
        let idx = ((1 * 20 + 1) * 4) as usize;
        assert!(bmp.data[idx] > 200, "got {:?}", &bmp.data[idx..idx + 4]);
        let idx2 = ((19 * 20 + 19) * 4) as usize;
        assert!(bmp.data[idx2] > 240 && bmp.data[idx2 + 1] > 240 && bmp.data[idx2 + 2] > 240);
    }

    #[test]
    fn blend_mode_name_round_trip() {
        for name in [
            "Normal", "Multiply", "Screen", "Overlay", "Darken", "Lighten",
        ] {
            assert!(BlendMode::from_pdf_name(name).is_some(), "{name}");
        }
        assert!(BlendMode::from_pdf_name("Hue").is_none());
    }
}