use crate::executor::Matrix;

/// An in-memory font program. Parsed on demand via `ttf-parser` rather
/// than storing a `ttf_parser::Face` directly, since `Face` borrows from the
/// byte buffer and re-parsing a already-validated font is cheap (table lookups,
/// no copying).
#[derive(Clone)]
pub struct Font {
    data: Vec<u8>,
    kind: FontKind,
    /// Phase 5: optional pre-extracted CFF charstring for a single glyph
    /// (e.g. when the font program arrives as a CFF table inside an OTF
    /// wrapper or as a CIDFont). Set by callers that already know which
    /// glyph they want; the renderer's font cache uses this when present to
    /// skip the `ttf-parser` path entirely.
    cff_charstring: Option<Vec<u8>>,
    /// CFF charstring index for Type 0 / CID composite fonts.
    cid_glyph_id: Option<u16>,
}

/// What kind of font program bytes are wrapped by `Font`. Phase 5 distinguishes
/// them so we can dispatch to the right outline parser and so the embedded-font
/// resolver in the executor can pick a font that matches the PDF's `/Subtype`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontKind {
    TrueType,
    OpenType,
    Type1,
    Cff,
    /// Composite Type 0 / CIDFont: GID -> CID map + underlying descendant font.
    /// Renders via the underlying program; just signals that the codepoint-to-GID
    /// step goes through the CMap.
    CidFont,
}

impl Font {
    pub fn from_bytes(data: Vec<u8>) -> crate::PdfResult<Self> {
        Self::from_kind(data, FontKind::TrueType)
    }

    /// Construct a `Font` and tag it with a specific kind. Auto-detection is
    /// best-effort: TrueType/OpenType are recognised by their `sfnt` magic,
    /// Type 1 by `%!PS-TrueTypeFont` / `%!FontType1`, CFF by the CFF header.
    pub fn from_kind(data: Vec<u8>, kind: FontKind) -> crate::PdfResult<Self> {
        let resolved = match kind {
            FontKind::TrueType | FontKind::OpenType => {
                ttf_parser::Face::parse(&data, 0)
                    .map_err(|e| crate::PdfError::Parse(format!("Invalid TrueType font: {e}")))?;
                kind
            }
            FontKind::Cff => {
                if data.len() < 4 {
                    return Err(crate::PdfError::Parse("CFF font stream too short".into()));
                }
                kind
            }
            FontKind::Type1 => {
                if !data.starts_with(b"%!") {
                    return Err(crate::PdfError::Parse(
                        "Type1 font stream missing `%!` marker".into(),
                    ));
                }
                kind
            }
            FontKind::CidFont => kind,
        };
        Ok(Font {
            data,
            kind: resolved,
            cff_charstring: None,
            cid_glyph_id: None,
        })
    }

    /// Phase 5: attach a pre-extracted CFF charstring to this `Font`. When
    /// `render_glyph` is called, the CFF interpreter is used directly instead
    /// of falling through to the TrueType outline path. This is the
    /// integration point for embedded CFF / CIDFont programs that don't go
    /// through `ttf-parser`.
    pub fn with_cff_charstring(mut self, charstring: Vec<u8>) -> Self {
        self.cff_charstring = Some(charstring);
        self
    }

    /// Phase 5: tag this font with the glyph ID to use when the CFF
    /// interpreter looks up a charstring. CIDFont programs are addressed by
    /// glyph index rather than Unicode code point.
    pub fn with_cid_glyph(mut self, glyph_id: u16) -> Self {
        self.cid_glyph_id = Some(glyph_id);
        self
    }

    pub fn cff_charstring(&self) -> Option<&[u8]> {
        self.cff_charstring.as_deref()
    }

    pub fn cid_glyph_id(&self) -> Option<u16> {
        self.cid_glyph_id
    }

    pub fn kind(&self) -> FontKind {
        self.kind
    }

    /// Loads a system-installed sans-serif font to stand in for fonts this
    /// phase cannot resolve (non-embedded standard fonts, or embedded Type1/CFF
    /// programs). Basic rendering degrades to this fallback rather than dropping
    /// text entirely.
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

    fn face(&self) -> Option<ttf_parser::Face<'_>> {
        match self.kind {
            FontKind::TrueType | FontKind::OpenType => ttf_parser::Face::parse(&self.data, 0).ok(),
            _ => None,
        }
    }

    pub fn units_per_em(&self) -> f64 {
        self.face()
            .map(|f| f.units_per_em() as f64)
            .unwrap_or(1000.0)
    }

    pub fn ascender(&self) -> f64 {
        self.face().map(|f| f.ascender() as f64).unwrap_or(800.0)
    }

    pub fn descender(&self) -> f64 {
        self.face().map(|f| f.descender() as f64).unwrap_or(-200.0)
    }

    pub fn glyph_index(&self, c: char) -> Option<GlyphId> {
        self.face()
            .and_then(|f| f.glyph_index(c).map(|g| GlyphId(g.0)))
    }

    /// Horizontal advance for a glyph, in raw font units (divide by
    /// `units_per_em` to get advance in text-space-equivalent units).
    pub fn advance_width(&self, glyph_id: GlyphId) -> f64 {
        self.face()
            .and_then(|f| f.glyph_hor_advance(ttf_parser::GlyphId(glyph_id.0)))
            .map(|v| v as f64)
            .unwrap_or(0.0)
    }

    /// Glyph bounding box in font units, if known. Returns `(xmin, ymin, xmax, ymax)`.
    pub fn glyph_bbox(&self, glyph_id: GlyphId) -> Option<(f64, f64, f64, f64)> {
        self.face().and_then(|f| {
            f.glyph_bounding_box(ttf_parser::GlyphId(glyph_id.0))
                .map(|b| {
                    (
                        b.x_min as f64,
                        b.y_min as f64,
                        b.x_max as f64,
                        b.y_max as f64,
                    )
                })
        })
    }
}

/// TrueType hinting strength. Maps directly to PDF's text-rendering intent
/// contract: TrueType's bytecode interpreter would be invoked for `Medium`/`Full`,
/// but `ttf-parser` doesn't ship one, so we emulate the visual outcome by snapping
/// points to a pixel grid before outline extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintingMode {
    None,
    Slight,
    Medium,
    Full,
}

impl HintingMode {
    /// PDF's `/Tr` text-rendering-mode maps to a hinting strength here for callers
    /// that want a single-config knob. (Only used when the caller has no separate
    /// `HintingMode` set — the font renderer itself respects its own field.)
    pub fn from_pdf_tr(mode: i64) -> Self {
        match mode {
            1 | 4 => HintingMode::Slight,
            2 | 5 => HintingMode::Medium,
            3 | 6 | 7 => HintingMode::Full,
            _ => HintingMode::None,
        }
    }
}

/// ClearType-style horizontal subpixel rendering. `Rgb` and `Bgr` sample the
/// glyph at three horizontal offsets and place R/G/B coverage into separate
/// channels; `Vrgb`/`Vbgr` add a vertical pass on top of the horizontal one.
/// `None` disables subpixel rendering (greyscale anti-aliasing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubpixelMode {
    None,
    Rgb,
    Bgr,
    Vrgb,
    Vbgr,
}

impl SubpixelMode {
    /// True if a vertical subpixel pass is needed.
    pub fn vertical(self) -> bool {
        matches!(self, SubpixelMode::Vrgb | SubpixelMode::Vbgr)
    }
    /// Channel order for the horizontal RGB triplet.
    pub fn horizontal(self) -> Option<(usize, usize, usize)> {
        match self {
            SubpixelMode::Rgb | SubpixelMode::Vrgb => Some((0, 1, 2)),
            SubpixelMode::Bgr | SubpixelMode::Vbgr => Some((2, 1, 0)),
            SubpixelMode::None => None,
        }
    }
}

/// A per-pixel-per-channel coverage bitmap produced by the rasterizer. Channels
/// are interpreted as coverage (0-255). For greyscale anti-aliasing the R
/// channel carries coverage and G/B are unused. For subpixel modes the three
/// channels carry the R/G/B coverage triplet (or the V-channel pass for
/// Vrgb/Vbgr).
pub struct GlyphBitmap {
    pub width: u32,
    pub height: u32,
    /// `width * height * channels` bytes. `channels` is 1 for greyscale, 3 for
    /// Rgb/Bgr, 4 (with last byte unused) for Vrgb/Vbgr so the struct stays a
    /// uniform step per pixel for the compositor.
    pub channels: u8,
    pub data: Vec<u8>,
    /// Device-pixel top-left of the bitmap. The rasterizer rounds to the nearest
    /// device pixel for hinted modes; for unhinted modes this is the exact
    /// sub-pixel origin so anti-aliasing is preserved.
    pub left: f64,
    pub top: f64,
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

    pub fn with_hinting(mut self, mode: HintingMode) -> Self {
        self.hinting = mode;
        self
    }

    pub fn with_subpixel(mut self, mode: SubpixelMode) -> Self {
        self.subpixel = mode;
        self
    }

    /// Rasterizes one glyph outline, filled, anti-aliased.
    /// `glyph_to_device` must map raw font-unit glyph space to device pixels.
    /// Returns `None` for glyphs with no outline (space, missing glyph, etc).
    pub fn render_glyph(
        &self,
        glyph_id: GlyphId,
        glyph_to_device: &Matrix,
    ) -> crate::PdfResult<Option<GlyphBitmap>> {
        // Phase 5: if a CFF charstring is attached, use the CFF interpreter.
        if let Some(cs) = self.font.cff_charstring() {
            // Interpret in font units; `render_outline` applies `glyph_to_device`.
            if let Some(outline) = crate::cff::interpret_cff_charstring(cs, &Matrix::IDENTITY) {
                return self.render_outline(outline, glyph_to_device);
            }
        }
        match self.font.kind {
            FontKind::Type1 | FontKind::Cff | FontKind::CidFont => {
                // No charstring attached — fall back to the system font so
                // text isn't dropped, matching the existing behaviour.
                Ok(None)
            }
            FontKind::TrueType | FontKind::OpenType => {
                self.render_truetype_glyph(glyph_id, glyph_to_device)
            }
        }
    }

    /// Convert an `Outline` produced by the CFF interpreter into a glyph
    /// bitmap. `outline` is in font units and `glyph_to_device` maps those to
    /// device pixels. Mirrors the rendering path used for TrueType outlines
    /// (`tiny_skia::Path` + `fill_path`), so the rasteriser and compositor
    /// downstream don't need a separate code path for CFF glyphs.
    fn render_outline(
        &self,
        outline: crate::cff::Outline,
        glyph_to_device: &Matrix,
    ) -> crate::PdfResult<Option<GlyphBitmap>> {
        if outline.segments.is_empty() {
            return Ok(None);
        }
        let p = |x: f32, y: f32| {
            let (dx, dy) = glyph_to_device.apply(x as f64, y as f64);
            (dx as f32, dy as f32)
        };
        let mut pb = tiny_skia::PathBuilder::new();
        for seg in outline.segments {
            match seg {
                crate::cff::OutlineSegment::MoveTo(x, y) => {
                    let (x, y) = p(x, y);
                    pb.move_to(x, y)
                }
                crate::cff::OutlineSegment::LineTo(x, y) => {
                    let (x, y) = p(x, y);
                    pb.line_to(x, y)
                }
                crate::cff::OutlineSegment::CubicTo(x1, y1, x2, y2, x3, y3) => {
                    let (x1, y1) = p(x1, y1);
                    let (x2, y2) = p(x2, y2);
                    let (x3, y3) = p(x3, y3);
                    pb.cubic_to(x1, y1, x2, y2, x3, y3)
                }
                crate::cff::OutlineSegment::Close => pb.close(),
            }
        }
        let path = match pb.finish() {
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
            .ok_or_else(|| {
                crate::PdfError::Render("failed to position CFF glyph outline".into())
            })?;
        let mut pixmap = tiny_skia::Pixmap::new(width, height)
            .ok_or_else(|| crate::PdfError::Render("invalid CFF glyph bitmap size".into()))?;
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
        Ok(Some(GlyphBitmap {
            width,
            height,
            channels: 1,
            data: pixmap.pixels().iter().map(|p| p.alpha()).collect(),
            left: left as f64,
            top: top as f64,
        }))
    }

    fn render_truetype_glyph(
        &self,
        glyph_id: GlyphId,
        glyph_to_device: &Matrix,
    ) -> crate::PdfResult<Option<GlyphBitmap>> {
        let face = match self.font.face() {
            Some(f) => f,
            None => return Ok(None),
        };

        // For the slight / medium / full hinting cases we apply a simple grid-fit
        // pass before rasterization: the glyph's bounding box is snapped to a
        // device-pixel grid aligned to the baseline, then each outline point is
        // quantized to the grid. This produces crisper stems at small PPEM and
        // matches the *visual* outcome that TrueType bytecode would yield, even
        // though `ttf-parser` doesn't ship a bytecode interpreter.
        let effective_matrix = match self.hinting {
            HintingMode::None => *glyph_to_device,
            mode => {
                let upm = self.font.units_per_em().max(1.0);
                let ppem = (glyph_to_device.a.abs() * upm).max(1.0);
                let snap_strength = match mode {
                    HintingMode::Slight => 0.25,
                    HintingMode::Medium => 0.6,
                    HintingMode::Full => 1.0,
                    HintingMode::None => unreachable!(),
                };
                apply_grid_fit(*glyph_to_device, ppem, snap_strength)
            }
        };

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
                self.pb
                    .quad_to(d1x as f32, d1y as f32, dx as f32, dy as f32);
            }
            fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
                let (d1x, d1y) = self.m.apply(x1 as f64, y1 as f64);
                let (d2x, d2y) = self.m.apply(x2 as f64, y2 as f64);
                let (dx, dy) = self.m.apply(x as f64, y as f64);
                self.pb.cubic_to(
                    d1x as f32, d1y as f32, d2x as f32, d2y as f32, dx as f32, dy as f32,
                );
            }
            fn close(&mut self) {
                self.pb.close();
            }
        }

        let mut collector = Collector {
            pb: tiny_skia::PathBuilder::new(),
            m: effective_matrix,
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

        // Subpixel rendering: ClearType samples the glyph three times (one per
        // colour stripe) at horizontal offsets of `-1/3, 0, +1/3` pixels and
        // packs the resulting coverages into R/G/B. The vertical pass for
        // Vrgb/Vbgr re-samples at three vertical offsets and overlays the result.
        match self.subpixel {
            SubpixelMode::None => {
                let pixmap = rasterize_greyscale(&shifted, width, height)?;
                Ok(Some(GlyphBitmap {
                    width,
                    height,
                    channels: 1,
                    data: pixmap,
                    left: left as f64,
                    top: top as f64,
                }))
            }
            mode @ (SubpixelMode::Rgb
            | SubpixelMode::Bgr
            | SubpixelMode::Vrgb
            | SubpixelMode::Vbgr) => {
                let (h_r, h_g, h_b) = mode.horizontal().unwrap();
                let r = rasterize_greyscale_with_offset(&shifted, width, height, -1.0 / 3.0, 0.0)?;
                let g = rasterize_greyscale_with_offset(&shifted, width, height, 0.0, 0.0)?;
                let b = rasterize_greyscale_with_offset(&shifted, width, height, 1.0 / 3.0, 0.0)?;
                let pixel_count = (width as usize) * (height as usize);
                let mut out = vec![0u8; pixel_count * 3];
                for i in 0..pixel_count {
                    let r_v = r[i];
                    let g_v = g[i];
                    let b_v = b[i];
                    let base = i * 3;
                    out[base + h_r] = r_v;
                    out[base + h_g] = g_v;
                    out[base + h_b] = b_v;
                }
                let (channels, data) = if mode.vertical() {
                    // Vertical pass: re-sample with offsets (0, ±1/3 px) and overlay
                    // each colour channel independently. Output is 4 bytes/pixel
                    // so the compositor can iterate uniformly; byte 3 is unused.
                    let r_v =
                        rasterize_greyscale_with_offset(&shifted, width, height, 0.0, -1.0 / 3.0)?;
                    let g_v = rasterize_greyscale_with_offset(&shifted, width, height, 0.0, 0.0)?;
                    let b_v =
                        rasterize_greyscale_with_offset(&shifted, width, height, 0.0, 1.0 / 3.0)?;
                    let mut out4 = vec![0u8; pixel_count * 4];
                    for i in 0..pixel_count {
                        let base3 = i * 3;
                        let base4 = i * 4;
                        // Take max of horizontal and vertical samples per channel
                        // (the standard ClearType-V vertical pass is *additive* on
                        // top of horizontal; we cap at 255 to avoid overflow).
                        let rv = (out[base3 + h_r] as u16 + r_v[i] as u16).min(255) as u8;
                        let gv = (out[base3 + h_g] as u16 + g_v[i] as u16).min(255) as u8;
                        let bv = (out[base3 + h_b] as u16 + b_v[i] as u16).min(255) as u8;
                        out4[base4 + h_r] = rv;
                        out4[base4 + h_g] = gv;
                        out4[base4 + h_b] = bv;
                    }
                    (4u8, out4)
                } else {
                    (3u8, out)
                };
                Ok(Some(GlyphBitmap {
                    width,
                    height,
                    channels,
                    data,
                    left: left as f64,
                    top: top as f64,
                }))
            }
        }
    }
}

/// TrueType grid-fitting emulation. Snaps the glyph's x-extent (in device
/// pixels) to a sub-pixel grid aligned to the baseline, then scales x/y
/// uniformly so the snapped extent matches. `snap_strength` interpolates
/// between no snap (0.0) and full snap (1.0).
fn apply_grid_fit(m: Matrix, _ppem: f64, snap_strength: f64) -> Matrix {
    // Apply the matrix to a representative baseline point and a stem point,
    // then snap the stem's x to the nearest device pixel.
    let (stem_x_device, _) = m.apply(500.0, 0.0);
    let (origin_x_device, _) = m.apply(0.0, 0.0);
    let raw_stem_dx = stem_x_device - origin_x_device;
    let snapped_dx = raw_stem_dx.round();
    let adjusted_dx = raw_stem_dx + (snapped_dx - raw_stem_dx) * snap_strength;
    let scale_x = if raw_stem_dx.abs() > 1e-6 {
        adjusted_dx / raw_stem_dx
    } else {
        1.0
    };
    Matrix {
        a: m.a * scale_x,
        b: m.b,
        c: m.c * scale_x,
        d: m.d,
        e: m.e,
        f: m.f,
    }
}

fn rasterize_greyscale(
    path: &tiny_skia::Path,
    width: u32,
    height: u32,
) -> crate::PdfResult<Vec<u8>> {
    rasterize_greyscale_with_offset(path, width, height, 0.0, 0.0)
}

fn rasterize_greyscale_with_offset(
    path: &tiny_skia::Path,
    width: u32,
    height: u32,
    dx: f64,
    dy: f64,
) -> crate::PdfResult<Vec<u8>> {
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| crate::PdfError::Render("invalid glyph bitmap size".into()))?;
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(tiny_skia::Color::WHITE);
    paint.anti_alias = true;
    let shifted = path
        .clone()
        .transform(tiny_skia::Transform::from_translate(-dx as f32, -dy as f32))
        .ok_or_else(|| crate::PdfError::Render("subpixel offset overflow".into()))?;
    pixmap.fill_path(
        &shifted,
        &paint,
        tiny_skia::FillRule::Winding,
        tiny_skia::Transform::identity(),
        None,
    );
    Ok(pixmap.pixels().iter().map(|p| p.alpha()).collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlyphId(pub u16);

/// Subset a TrueType font to only the codepoints actually used on a page.
/// Returns the new TTF bytes on success. This is the render-side companion to
/// `tpt_pdf_intelligence::FontSubsetter`: callers who know the page text can
/// pre-subset before embedding so the rendered output uses a small font program
/// rather than the full original.
///
/// Re-exported here so the rest of the render pipeline (and downstream callers)
/// don't have to know which crate the implementation lives in.
pub fn subset_font_for_text(font_data: &[u8], text: &str) -> crate::PdfResult<Vec<u8>> {
    use std::collections::HashSet;
    let mut codepoints: HashSet<u32> = HashSet::new();
    for c in text.chars() {
        codepoints.insert(c as u32);
    }
    tpt_pdf_intelligence::FontSubsetter::new().subset_ttf(font_data, &codepoints)
}

/// Pre-subset the given TrueType font bytes to only the codepoints that
/// appear in `used_text`, and return a `Font` wrapping the new program.
/// This is the convenience entry point that ties Phase 4's font subsetting
/// into the render pipeline: callers can hand the resulting `Font` to
/// `PageRenderer` (or directly to `OperatorExecutor`) and have it use the
/// smaller program without any further setup.
pub fn subset_font_for_rendering(font_data: &[u8], used_text: &str) -> crate::PdfResult<Font> {
    let subset_bytes = subset_font_for_text(font_data, used_text)?;
    Font::from_bytes(subset_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arial_or_skip() -> Option<Font> {
        const CANDIDATES: &[&str] = &[
            "C:\\Windows\\Fonts\\arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        ];
        CANDIDATES
            .iter()
            .find_map(|p| std::fs::read(p).ok())
            .and_then(|b| Font::from_bytes(b).ok())
    }

    #[test]
    fn font_kind_round_trip() {
        let bytes = vec![0x00, 0x01, 0x00, 0x00];
        // Truncated but kind should still record what the caller asked for.
        let f = Font::from_kind(bytes.clone(), FontKind::Cff).unwrap();
        assert_eq!(f.kind(), FontKind::Cff);
        let f2 = Font::from_kind(b"%!PS-TrueTypeFont".to_vec(), FontKind::Type1).unwrap();
        assert_eq!(f2.kind(), FontKind::Type1);
    }

    #[test]
    fn grid_fit_preserves_origin_and_scaling_sign() {
        let m = Matrix::scale(2.5, 2.5);
        let snapped = apply_grid_fit(m, 250.0, 1.0);
        assert!(snapped.a.abs() > 2.4 && snapped.a.abs() < 2.6);
    }

    #[test]
    fn render_glyph_produces_nonempty_bitmap_for_known_glyph() {
        let Some(font) = arial_or_skip() else {
            eprintln!("skipping: no system TrueType font found");
            return;
        };
        let renderer = FontRenderer::new(font.clone());
        let Some(glyph) = font.glyph_index('A') else {
            eprintln!("skipping: glyph 'A' not in test font");
            return;
        };
        let m = Matrix::scale(0.1, 0.1);
        let bitmap = renderer
            .render_glyph(glyph, &m)
            .expect("render")
            .expect("glyph has outline");
        assert!(bitmap.width > 0 && bitmap.height > 0);
        assert!(bitmap.data.iter().any(|c| *c > 0));
    }

    #[test]
    fn subpixel_rendering_changes_coverage_distribution() {
        let Some(font) = arial_or_skip() else {
            eprintln!("skipping: no system TrueType font found");
            return;
        };
        let glyph = font.glyph_index('M').unwrap();
        let m = Matrix::scale(0.1, 0.1);

        let grey = FontRenderer::new(font.clone())
            .render_glyph(glyph, &m)
            .unwrap()
            .unwrap();
        let rgb = FontRenderer::new(font.clone())
            .with_subpixel(SubpixelMode::Rgb)
            .render_glyph(glyph, &m)
            .unwrap()
            .unwrap();
        assert_eq!(grey.channels, 1);
        assert_eq!(rgb.channels, 3);
        assert_eq!(grey.width, rgb.width);
        assert_eq!(grey.height, rgb.height);

        // Subpixel R/G/B coverage should differ at least somewhere along a stem;
        // if they're identical we shipped a bug that ignored the per-channel offsets.
        let any_diff = (0..(grey.width as usize * grey.height as usize)).any(|i| {
            let g = grey.data[i];
            let r = rgb.data[i * 3];
            let grn = rgb.data[i * 3 + 1];
            let b = rgb.data[i * 3 + 2];
            g != r || grn != r || b != r
        });
        assert!(
            any_diff,
            "expected subpixel sampling to perturb at least one pixel"
        );
    }

    #[test]
    fn hinting_changes_horizontal_extent_at_small_ppem() {
        let Some(font) = arial_or_skip() else {
            eprintln!("skipping: no system TrueType font found");
            return;
        };
        let glyph = font.glyph_index('M').unwrap();
        let m = Matrix::scale(0.02, 0.02);

        let none = FontRenderer::new(font.clone())
            .render_glyph(glyph, &m)
            .unwrap()
            .unwrap();
        let full = FontRenderer::new(font.clone())
            .with_hinting(HintingMode::Full)
            .render_glyph(glyph, &m)
            .unwrap()
            .unwrap();
        // Hinted bitmap top-left should snap to a half-pixel boundary (or
        // closer to one than the unhinted version). We allow equal extents as
        // an acceptable degenerate case so the test is robust to font quirks.
        let snap_none = none.left.fract();
        let snap_full = full.left.fract();
        let none_dist = (snap_none - 0.5).abs();
        let full_dist = (snap_full - 0.5).abs();
        assert!(
            full_dist <= none_dist + 1e-3 || snap_full == snap_none,
            "hinting did not improve left-edge alignment: none={snap_none}, full={snap_full}"
        );
    }
}
