//! Phase 10.6 — vector geometry extraction.
//!
//! Wraps the existing `RenderTarget` trait so callers can capture every
//! fill / stroke path a page emits without rasterising anything. The
//! captured paths are in the same device-space coordinate frame the
//! paint pipeline sees (the executor has already baked the CTM into
//! the path coordinates), so callers that need PDF user-space
//! coordinates should use [`PageGeometry::to_user_space`] (or pass
//! their own inverse transform).
//!
//! Use case: the viewer's measurement tool snap-to-edge pass. After
//! rendering a page, the embedder runs
//! [`PageRenderer::collect_geometry`] to get the underlying strokes,
//! then asks [`AutoSnapper`] (in `tpt-pdf-viewer::measurement`) for the
//! nearest endpoint / on-line point within a tolerance.
//!
//! ```ignore
//! use tpt_pdf_render::PageRenderer;
//! let r = PageRenderer::new();
//! let geom = r.collect_geometry(&doc, &page, 72.0).unwrap();
//! for path in &geom.paths {
//!     println!("{:?} path with {} segments", path.kind, path.segments.len());
//! }
//! ```

use crate::color::Color;
use crate::executor::{GraphicsState, OperatorExecutor, Path, PathSegment, RenderResources};
use crate::target::{PaintOptions, RenderTarget};
use tpt_pdf_core::{Page, PdfDocument};

/// What paint operation emitted a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryKind {
    Fill,
    Stroke,
    Clip,
}

/// A path captured from page execution, in device-space coordinates
/// (i.e. what the render target sees — the executor bakes the CTM
/// before the path reaches a target).
#[derive(Debug, Clone)]
pub struct GeometryPath {
    pub segments: Vec<PathSegment>,
    pub kind: GeometryKind,
    pub even_odd: bool,
    /// RGBA colour (alpha-premultiplied) when `kind` is Fill / Stroke.
    /// `None` for clip paths or when the source colour is the executor
    /// default (uninitialised state).
    pub color: Option<Color>,
}

/// All geometry captured for a single page, plus the device-space
/// transform that was applied. Holds enough context for callers to
/// convert back to PDF user space.
#[derive(Debug, Clone)]
pub struct PageGeometry {
    pub paths: Vec<GeometryPath>,
    pub pixel_width: u32,
    pub pixel_height: u32,
    /// The page's MediaBox in PDF user space
    /// `[x1, y1, x2, y2]`.
    pub media_box: [f64; 4],
    /// DPI the geometry was collected at. Coordinate scale between
    /// PDF points and device pixels is `dpi / 72.0`.
    pub dpi: f64,
}

impl PageGeometry {
    /// Inverse-transform a device-space point back into PDF user space
    /// using the page's MediaBox. Coordinates are mapped continuously:
    /// device (0, 0) → user (x1, y2), device (w, h) → user (x2, y1).
    /// Callers that treat device coordinates as pixel centres rather
    /// than edges should add `±0.5` as appropriate.
    pub fn device_to_user_space(&self, dx: f64, dy: f64) -> (f64, f64) {
        let [x1, y1, x2, y2] = self.media_box;
        let w = self.pixel_width.max(1) as f64;
        let h = self.pixel_height.max(1) as f64;
        let user_x = x1 + (dx / w) * (x2 - x1);
        let user_y = y2 - (dy / h) * (y2 - y1);
        (user_x, user_y)
    }

    /// Returns a copy of `self` with every captured path's segments
    /// rewritten into PDF user space. Use this when the caller needs
    /// to work in user-space coordinates (e.g. for the measurement
    /// auto-snap tool); the original `paths` field stays in device
    /// space.
    pub fn to_user_space(&self) -> PageGeometry {
        let w = self.pixel_width.max(1) as f64;
        let h = self.pixel_height.max(1) as f64;
        let [x1, y1, x2, y2] = self.media_box;
        let remap = |dx: f32, dy: f32| -> (f32, f32) {
            let ux = x1 + (dx as f64 / w) * (x2 - x1);
            let uy = y2 - (dy as f64 / h) * (y2 - y1);
            (ux as f32, uy as f32)
        };
        let paths = self
            .paths
            .iter()
            .map(|p| GeometryPath {
                segments: p
                    .segments
                    .iter()
                    .map(|s| match *s {
                        PathSegment::MoveTo(dx, dy) => {
                            let (x, y) = remap(dx, dy);
                            PathSegment::MoveTo(x, y)
                        }
                        PathSegment::LineTo(dx, dy) => {
                            let (x, y) = remap(dx, dy);
                            PathSegment::LineTo(x, y)
                        }
                        PathSegment::CubicTo(dx1, dy1, dx2, dy2, dx3, dy3) => {
                            let (x1, y1) = remap(dx1, dy1);
                            let (x2, y2) = remap(dx2, dy2);
                            let (x3, y3) = remap(dx3, dy3);
                            PathSegment::CubicTo(x1, y1, x2, y2, x3, y3)
                        }
                        PathSegment::Close => PathSegment::Close,
                    })
                    .collect(),
                kind: p.kind,
                even_odd: p.even_odd,
                color: p.color,
            })
            .collect();
        PageGeometry {
            paths,
            pixel_width: self.pixel_width,
            pixel_height: self.pixel_height,
            media_box: self.media_box,
            dpi: self.dpi,
        }
    }
}

/// A `RenderTarget` that records every fill / stroke / clip path
/// instead of painting. The executor treats it as just another target;
/// paths arrive in device space already (CTM baked in).
pub struct GeometryCollector {
    paths: Vec<GeometryPath>,
    pixel_width: u32,
    pixel_height: u32,
    clip_depth: usize,
}

impl GeometryCollector {
    pub fn new(pixel_width: u32, pixel_height: u32) -> Self {
        Self {
            paths: Vec::new(),
            pixel_width,
            pixel_height,
            clip_depth: 0,
        }
    }

    pub fn into_paths(self) -> Vec<GeometryPath> {
        self.paths
    }

    pub fn paths(&self) -> &[GeometryPath] {
        &self.paths
    }
}

impl RenderTarget for GeometryCollector {
    fn width(&self) -> u32 {
        self.pixel_width
    }
    fn height(&self) -> u32 {
        self.pixel_height
    }
    fn clip_depth(&self) -> usize {
        self.clip_depth
    }
    fn push_clip(&mut self, path: &Path, even_odd: bool, _options: PaintOptions) {
        self.clip_depth += 1;
        self.paths.push(GeometryPath {
            segments: path.segments.clone(),
            kind: GeometryKind::Clip,
            even_odd,
            color: None,
        });
    }
    fn pop_clip(&mut self) {
        if self.clip_depth > 0 {
            self.clip_depth -= 1;
        }
    }
    fn reset_clip(&mut self) {
        self.clip_depth = 0;
    }
    fn fill_path(&mut self, path: &Path, color: Color, _options: PaintOptions) {
        self.paths.push(GeometryPath {
            segments: path.segments.clone(),
            kind: GeometryKind::Fill,
            even_odd: _options.even_odd,
            color: Some(color),
        });
    }
    fn stroke_path(
        &mut self,
        path: &Path,
        color: Color,
        _line_width: f64,
        _cap: tiny_skia::LineCap,
        _join: tiny_skia::LineJoin,
        _miter_limit: f64,
        _options: PaintOptions,
    ) {
        self.paths.push(GeometryPath {
            segments: path.segments.clone(),
            kind: GeometryKind::Stroke,
            even_odd: false,
            color: Some(color),
        });
    }
    fn draw_image(
        &mut self,
        _image: &crate::image::Image,
        _transform: &crate::executor::Matrix,
        _options: PaintOptions,
    ) {
        // Images are raster, not vector; intentionally not captured.
    }
    fn draw_glyph_bitmap(
        &mut self,
        _bitmap: &crate::font::GlyphBitmap,
        _color: Color,
        _options: PaintOptions,
    ) {
        // Glyph bitmaps are raster, not vector.
    }
}

/// `PageRenderer::collect_geometry` extension. Lives here so the
/// geometry module is self-contained and the renderer's `page.rs`
/// doesn't need to know about it.
pub fn collect_page_geometry(
    doc: &PdfDocument,
    page: &Page,
    dpi: f64,
) -> crate::PdfResult<PageGeometry> {
    let inner = doc
        .inner
        .as_ref()
        .ok_or_else(|| crate::PdfError::Parse("Document has no underlying data".into()))?;

    let media_box = page.media_box();
    let x1 = media_box.x1.min(media_box.x2);
    let y2 = media_box.y1.max(media_box.y2);
    let page_w = (media_box.x2 - media_box.x1).abs();
    let page_h = (media_box.y2 - media_box.y1).abs();

    let scale = (dpi / 72.0).max(0.01);
    let pixel_w = (page_w * scale).ceil().max(1.0) as u32;
    let pixel_h = (page_h * scale).ceil().max(1.0) as u32;

    let mut collector = GeometryCollector::new(pixel_w, pixel_h);

    let state = GraphicsState {
        ctm: crate::executor::Matrix {
            a: scale,
            b: 0.0,
            c: 0.0,
            d: -scale,
            e: -x1 * scale,
            f: y2 * scale,
        },
        ..Default::default()
    };

    let mut executor = OperatorExecutor::new(state);

    let streams = page.extract_content_streams(inner)?;
    let mut operators = Vec::new();
    for stream in &streams {
        let decoded = tpt_pdf_core::decode_stream(stream)?;
        let parsed = tpt_pdf_intelligence::content_stream::parse_content_stream(&decoded)?;
        operators.extend(parsed.operators);
    }

    let resources_dict = page_resources_dict(inner, page);
    let resources = RenderResources {
        doc: inner,
        dict: resources_dict.as_ref(),
    };

    executor.execute(&operators, &resources, &mut collector)?;

    Ok(PageGeometry {
        paths: collector.into_paths(),
        pixel_width: pixel_w,
        pixel_height: pixel_h,
        media_box: [media_box.x1, media_box.y1, media_box.x2, media_box.y2],
        dpi,
    })
}

fn page_resources_dict(doc: &lopdf::Document, page: &Page) -> Option<lopdf::Dictionary> {
    let page_obj = page.inner_page.as_ref()?;
    let page_dict = page_obj.as_dict().ok()?;
    let resources_obj = page_dict.get(b"Resources").ok()?;
    let resolved = match resources_obj {
        lopdf::Object::Reference(id) => doc.get_object(*id).ok()?,
        other => other,
    };
    resolved.as_dict().ok().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::{Path, PathSegment};

    #[test]
    fn collector_records_fill_and_stroke() {
        let mut c = GeometryCollector::new(100, 100);
        let path = Path {
            segments: vec![PathSegment::MoveTo(1.0, 2.0), PathSegment::LineTo(3.0, 4.0)],
        };
        c.fill_path(&path, crate::color::Color::BLACK, PaintOptions::default());
        c.stroke_path(
            &path,
            crate::color::Color::BLACK,
            1.0,
            tiny_skia::LineCap::Butt,
            tiny_skia::LineJoin::Miter,
            10.0,
            PaintOptions::default(),
        );
        assert_eq!(c.paths().len(), 2);
        assert_eq!(c.paths()[0].kind, GeometryKind::Fill);
        assert_eq!(c.paths()[1].kind, GeometryKind::Stroke);
    }

    #[test]
    fn collector_tracks_clip_depth() {
        let mut c = GeometryCollector::new(10, 10);
        let path = Path {
            segments: vec![PathSegment::MoveTo(0.0, 0.0)],
        };
        assert_eq!(c.clip_depth(), 0);
        c.push_clip(&path, false, PaintOptions::default());
        assert_eq!(c.clip_depth(), 1);
        c.push_clip(&path, false, PaintOptions::default());
        assert_eq!(c.clip_depth(), 2);
        c.pop_clip();
        assert_eq!(c.clip_depth(), 1);
        c.reset_clip();
        assert_eq!(c.clip_depth(), 0);
    }

    #[test]
    fn user_space_round_trip() {
        let g = PageGeometry {
            paths: vec![],
            pixel_width: 612,
            pixel_height: 792,
            media_box: [0.0, 0.0, 612.0, 792.0],
            dpi: 72.0,
        };
        // Continuous mapping: device (0, 0) → user (x1, y2), device (w, h)
        // → user (x2, y1).
        let (x, y) = g.device_to_user_space(0.0, 0.0);
        assert!((x - 0.0).abs() < 1e-6);
        assert!((y - 792.0).abs() < 1e-6);
        let (x, y) = g.device_to_user_space(612.0, 792.0);
        assert!((x - 612.0).abs() < 1e-6);
        assert!((y - 0.0).abs() < 1e-6);
        // Midpoint sanity check.
        let (x, y) = g.device_to_user_space(306.0, 396.0);
        assert!((x - 306.0).abs() < 1e-6);
        assert!((y - 396.0).abs() < 1e-6);
    }
}
