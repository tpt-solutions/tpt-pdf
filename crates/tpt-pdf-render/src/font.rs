use crate::executor::Matrix;

/// An in-memory TrueType font program. Parsed on demand via `ttf-parser` rather
/// than storing a `ttf_parser::Face` directly, since `Face` borrows from the
/// byte buffer and re-parsing a already-validated font is cheap (table lookups,
/// no copying).
#[derive(Clone)]
pub struct Font {
    data: Vec<u8>,
}

impl Font {
    pub fn from_bytes(data: Vec<u8>) -> crate::PdfResult<Self> {
        ttf_parser::Face::parse(&data, 0)
            .map_err(|e| crate::PdfError::Parse(format!("Invalid TrueType font: {e}")))?;
        Ok(Font { data })
    }

    /// Loads a system-installed sans-serif font to stand in for fonts this
    /// phase cannot resolve (non-embedded standard fonts, or embedded Type1/CFF
    /// programs — CIDFont/Type1 support is Phase 5 scope). Basic rendering degrades
    /// to this fallback rather than dropping text entirely.
    pub fn load_system_fallback() -> Option<Self> {
        const CANDIDATES: &[&str] = &[
            "C:\\Windows\\Fonts\\arial.ttf",
            "C:\\Windows\\Fonts\\segoeui.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/Library/Fonts/Arial.ttf",
        ];
        for path in CANDIDATES {
            if let Ok(data) = std::fs::read(path) {
                if let Ok(font) = Font::from_bytes(data) {
                    return Some(font);
                }
            }
        }
        None
    }

    fn face(&self) -> ttf_parser::Face<'_> {
        ttf_parser::Face::parse(&self.data, 0).expect("validated in Font::from_bytes")
    }

    pub fn units_per_em(&self) -> f64 {
        self.face().units_per_em() as f64
    }

    pub fn glyph_index(&self, c: char) -> Option<GlyphId> {
        self.face().glyph_index(c).map(|g| GlyphId(g.0))
    }

    /// Horizontal advance for a glyph, in raw font units (divide by
    /// `units_per_em` to get advance in text-space-equivalent units).
    pub fn advance_width(&self, glyph_id: GlyphId) -> f64 {
        self.face()
            .glyph_hor_advance(ttf_parser::GlyphId(glyph_id.0))
            .unwrap_or(0) as f64
    }
}

pub enum HintingMode {
    None,
    Slight,
    Medium,
    Full,
}

pub enum SubpixelMode {
    None,
    Rgb,
    Bgr,
    Vrgb,
    Vbgr,
}

pub struct FontRenderer {
    pub font: Font,
    pub hinting: HintingMode,
    pub subpixel: SubpixelMode,
}

impl FontRenderer {
    pub fn new(font: Font) -> Self {
        FontRenderer {
            font,
            // Phase 3 targets unhinted TrueType rendering; hinting is Phase 5 scope.
            hinting: HintingMode::None,
            subpixel: SubpixelMode::None,
        }
    }

    /// Rasterizes one glyph outline, filled, anti-aliased, no hinting.
    /// `glyph_to_device` must map raw font-unit glyph space directly to device pixels.
    /// Returns `None` for glyphs with no outline (space, missing glyph, etc).
    pub fn render_glyph(
        &self,
        glyph_id: GlyphId,
        glyph_to_device: &Matrix,
    ) -> crate::PdfResult<Option<GlyphBitmap>> {
        let face = self.font.face();

        struct Collector {
            pb: tiny_skia::PathBuilder,
            m: Matrix,
        }
        impl ttf_parser::OutlineBuilder for Collector {
            fn move_to(&mut self, x: f32, y: f32) {
                let (dx, dy) = self.m.apply(x as f64, y as f64);
                self.pb.move_to(dx as f32, dy as f32);
            }
            fn line_to(&mut self, x: f32, y: f32) {
                let (dx, dy) = self.m.apply(x as f64, y as f64);
                self.pb.line_to(dx as f32, dy as f32);
            }
            fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
                let (d1x, d1y) = self.m.apply(x1 as f64, y1 as f64);
                let (dx, dy) = self.m.apply(x as f64, y as f64);
                self.pb.quad_to(d1x as f32, d1y as f32, dx as f32, dy as f32);
            }
            fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
                let (d1x, d1y) = self.m.apply(x1 as f64, y1 as f64);
                let (d2x, d2y) = self.m.apply(x2 as f64, y2 as f64);
                let (dx, dy) = self.m.apply(x as f64, y as f64);
                self.pb
                    .cubic_to(d1x as f32, d1y as f32, d2x as f32, d2y as f32, dx as f32, dy as f32);
            }
            fn close(&mut self) {
                self.pb.close();
            }
        }

        let mut collector = Collector {
            pb: tiny_skia::PathBuilder::new(),
            m: *glyph_to_device,
        };
        if face
            .outline_glyph(ttf_parser::GlyphId(glyph_id.0), &mut collector)
            .is_none()
        {
            return Ok(None);
        }
        let path = match collector.pb.finish() {
            Some(p) => p,
            None => return Ok(None),
        };

        let bounds = path.bounds();
        let pad = 1.0f32;
        let left = (bounds.left() - pad).floor();
        let top = (bounds.top() - pad).floor();
        let width = ((bounds.right() + pad).ceil() - left).max(1.0) as u32;
        let height = ((bounds.bottom() + pad).ceil() - top).max(1.0) as u32;

        let shifted = path
            .transform(tiny_skia::Transform::from_translate(-left, -top))
            .ok_or_else(|| crate::PdfError::Render("failed to position glyph outline".into()))?;

        let mut pixmap = tiny_skia::Pixmap::new(width, height)
            .ok_or_else(|| crate::PdfError::Render("invalid glyph bitmap size".into()))?;
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(tiny_skia::Color::WHITE);
        paint.anti_alias = true;
        pixmap.fill_path(
            &shifted,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );

        let data = pixmap.pixels().iter().map(|p| p.alpha()).collect::<Vec<u8>>();
        Ok(Some(GlyphBitmap {
            width,
            height,
            data,
            left: left as f64,
            top: top as f64,
        }))
    }
}

/// A single rasterized, filled glyph, positioned in absolute device-pixel
/// coordinates (`left`/`top` are the bitmap's top-left corner in device space).
pub struct GlyphBitmap {
    pub width: u32,
    pub height: u32,
    /// Single-channel coverage (0-255), row-major, top-to-bottom.
    pub data: Vec<u8>,
    pub left: f64,
    pub top: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlyphId(pub u16);
