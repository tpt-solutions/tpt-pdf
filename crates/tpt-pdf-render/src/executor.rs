use std::collections::HashMap;
use std::rc::Rc;

use tpt_pdf_intelligence::content_stream::{PdfOperator, PropertyList};

use crate::color::{Color, ColorSpace};
use crate::font::{Font, FontRenderer, HintingMode, SubpixelMode};
use crate::pipeline::BlendMode;
use crate::target::{PaintOptions, RenderTarget};

/// Fallback horizontal advance (as a fraction of font size) used when no font
/// program could be resolved at all, so text still advances in roughly the
/// right place for subsequent positioning operators even though it can't be drawn.
const NO_FONT_ADVANCE_EM: f64 = 0.5;

/// A 2D affine transform, `[a b c d e f]` in PDF's convention:
/// `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Matrix {
    pub const IDENTITY: Matrix = Matrix {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub fn translation(tx: f64, ty: f64) -> Self {
        Matrix {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: ty,
        }
    }

    pub fn scale(sx: f64, sy: f64) -> Self {
        Matrix {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Composes `self` applied first, then `other`.
    pub fn then(&self, other: &Matrix) -> Matrix {
        Matrix {
            a: other.a * self.a + other.c * self.b,
            b: other.b * self.a + other.d * self.b,
            c: other.a * self.c + other.c * self.d,
            d: other.b * self.c + other.d * self.d,
            e: other.a * self.e + other.c * self.f + other.e,
            f: other.b * self.e + other.d * self.f + other.f,
        }
    }

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    pub fn to_tiny_skia(self) -> tiny_skia::Transform {
        tiny_skia::Transform::from_row(
            self.a as f32,
            self.b as f32,
            self.c as f32,
            self.d as f32,
            self.e as f32,
            self.f as f32,
        )
    }
}

impl Default for Matrix {
    fn default() -> Self {
        Matrix::IDENTITY
    }
}

/// A device-space path, built by transforming each construction operator's
/// coordinates through the CTM in effect when it executed.
#[derive(Debug, Clone, Default)]
pub struct Path {
    pub segments: Vec<PathSegment>,
}

#[derive(Debug, Clone, Copy)]
pub enum PathSegment {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

impl Path {
    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    pub fn to_tiny_skia(&self) -> Option<tiny_skia::Path> {
        let mut pb = tiny_skia::PathBuilder::new();
        for seg in &self.segments {
            match *seg {
                PathSegment::MoveTo(x, y) => pb.move_to(x, y),
                PathSegment::LineTo(x, y) => pb.line_to(x, y),
                PathSegment::CubicTo(x1, y1, x2, y2, x3, y3) => pb.cubic_to(x1, y1, x2, y2, x3, y3),
                PathSegment::Close => pb.close(),
            }
        }
        pb.finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextRenderingMode {
    Fill,
    Stroke,
    FillStroke,
    Invisible,
}

impl TextRenderingMode {
    fn from_code(code: i64) -> Self {
        match code {
            1 => TextRenderingMode::Stroke,
            2 => TextRenderingMode::FillStroke,
            3 | 7 => TextRenderingMode::Invisible,
            _ => TextRenderingMode::Fill,
        }
    }
}

/// The subset of PDF graphics state saved/restored by `q`/`Q`.
#[derive(Debug, Clone)]
pub struct GraphicsState {
    pub ctm: Matrix,
    pub line_width: f64,
    pub line_cap: tiny_skia::LineCap,
    pub line_join: tiny_skia::LineJoin,
    pub miter_limit: f64,
    pub fill_color_space: Option<ColorSpace>,
    pub stroke_color_space: Option<ColorSpace>,
    pub fill_color: Color,
    pub stroke_color: Color,
    pub font_name: Option<String>,
    pub font_size: f64,
    pub character_spacing: f64,
    pub word_spacing: f64,
    pub horizontal_scaling: f64,
    pub text_leading: f64,
    pub text_rendering_mode: TextRenderingMode,
    pub text_rise: f64,
    /// Current paint blend mode (Phase 4). Drives transparency-group compositing.
    pub blend_mode: BlendMode,
    /// Fill / stroke alpha in `[0, 1]`. Modulates the color's alpha at composite
    /// time. Set by the `gs` operator's `/CA` (stroke) / `/ca` (fill) entries.
    pub fill_alpha: f32,
    pub stroke_alpha: f32,
}

impl Default for GraphicsState {
    fn default() -> Self {
        GraphicsState {
            ctm: Matrix::IDENTITY,
            line_width: 1.0,
            line_cap: tiny_skia::LineCap::Butt,
            line_join: tiny_skia::LineJoin::Miter,
            miter_limit: 10.0,
            fill_color_space: None,
            stroke_color_space: None,
            fill_color: Color::BLACK,
            stroke_color: Color::BLACK,
            font_name: None,
            font_size: 0.0,
            character_spacing: 0.0,
            word_spacing: 0.0,
            horizontal_scaling: 100.0,
            text_leading: 0.0,
            text_rendering_mode: TextRenderingMode::Fill,
            text_rise: 0.0,
            blend_mode: BlendMode::Normal,
            fill_alpha: 1.0,
            stroke_alpha: 1.0,
        }
    }
}

/// Per-content-stream state that is *not* part of the saved/restored graphics
/// state: the path under construction, and the text object's matrices (which
/// reset at `BT`, independent of `q`/`Q`).
#[derive(Debug, Default)]
pub struct RenderingContext {
    pub current_path: Path,
    pub current_point: (f64, f64),
    pub subpath_start: (f64, f64),
    pub text_matrix: Matrix,
    pub text_line_matrix: Matrix,
    /// When set, the current path is the active clip and the next
    /// `Stroke`/`Fill`/`FillAndStroke`/`EndPath` should consume (install) the
    /// clip rather than paint. Cleared after install. The flag is `None` for
    /// non-zero, `Some(true)` for even-odd — captures the rule from the
    /// `W`/`W*` operator so the subsequent `n` (end path) honours it.
    pub pending_clip: Option<bool>,
    /// Saved clip-stack depths corresponding to the entries in
    /// `OperatorExecutor::state_stack`. A `Q` restores the clip stack to the
    /// depth recorded at the matching `q`.
    pub clip_depths: Vec<usize>,
}

/// Read-only access to the raw document needed to resolve resources
/// (embedded font programs, image XObjects) that `tpt-pdf-core`'s
/// `ResourceDictionary` doesn't yet carry bytes for.
pub struct RenderResources<'a> {
    pub doc: &'a lopdf::Document,
    pub dict: Option<&'a lopdf::Dictionary>,
}

pub struct OperatorExecutor {
    pub state: GraphicsState,
    pub state_stack: Vec<GraphicsState>,
    pub context: RenderingContext,
    fonts: HashMap<String, Option<Rc<Font>>>,
    /// Phase 5: CMap + CFF resolver for Type 0 / CIDFont composite fonts.
    /// Populated lazily by `resolve_type0` when the active font is a Type 0
    /// whose descendant is a CFF-based CIDFont. Falls back to the TrueType
    /// path otherwise.
    type0: HashMap<String, Option<Rc<crate::cidfont::Type0Resolver>>>,
    /// Global hinting / subpixel defaults applied to every glyph unless a font
    /// cache entry has its own override. The font renderer re-parses the font
    /// data per glyph, so these settings are applied at construction.
    pub hinting: HintingMode,
    pub subpixel: SubpixelMode,
    /// Non-fatal problems hit while executing (for example an image that
    /// could not be decoded, which is drawn as a grey placeholder instead).
    /// Callers can inspect this after `execute` to report degraded output.
    pub warnings: Vec<String>,
    /// Open marked-content sequences; `true` marks an optional-content block
    /// whose layer is off. `hidden_marks` counts the `true` entries.
    marked_content: Vec<bool>,
    hidden_marks: usize,
    /// Default optional-content configuration, loaded on the first `/OC` block.
    optional_content: Option<crate::optional_content::OptionalContent>,
}

const MAX_XOBJECT_DEPTH: u32 = 12;

impl OperatorExecutor {
    pub fn new(initial_state: GraphicsState) -> Self {
        OperatorExecutor {
            state: initial_state,
            state_stack: Vec::new(),
            context: RenderingContext::default(),
            fonts: HashMap::new(),
            type0: HashMap::new(),
            hinting: HintingMode::None,
            subpixel: SubpixelMode::None,
            warnings: Vec::new(),
            marked_content: Vec::new(),
            hidden_marks: 0,
            optional_content: None,
        }
    }

    /// Builder-style setter for the default text rasterization config. Per-glyph
    /// settings can still be overridden through the `FontRenderer` constructor in
    /// `show_text`, but the dominant signal is the global one — a PDF with no
    /// explicit text-rendering intent and a viewer that wants ClearType just sets
    /// `with_text_rasterization` once.
    pub fn with_text_rasterization(mut self, hinting: HintingMode, subpixel: SubpixelMode) -> Self {
        self.hinting = hinting;
        self.subpixel = subpixel;
        self
    }

    pub fn execute(
        &mut self,
        operators: &[PdfOperator],
        resources: &RenderResources,
        target: &mut impl RenderTarget,
    ) -> crate::PdfResult<()> {
        self.execute_with_depth(operators, resources, target, 0)
    }

    fn execute_with_depth(
        &mut self,
        operators: &[PdfOperator],
        resources: &RenderResources,
        target: &mut impl RenderTarget,
        depth: u32,
    ) -> crate::PdfResult<()> {
        for op in operators {
            self.execute_one(op, resources, target, depth)?;
        }
        Ok(())
    }

    fn execute_one(
        &mut self,
        op: &PdfOperator,
        resources: &RenderResources,
        target: &mut impl RenderTarget,
        depth: u32,
    ) -> crate::PdfResult<()> {
        use PdfOperator::*;
        match op {
            BeginText => {
                self.context.text_matrix = Matrix::IDENTITY;
                self.context.text_line_matrix = Matrix::IDENTITY;
            }
            EndText => {}
            SetFontAndSize(font_ref, size) => {
                self.state.font_name = Some(font_ref.0.clone());
                self.state.font_size = *size;
            }
            SetTextLeading(leading) => self.state.text_leading = *leading,
            SetTextMatrix(a, b, c, d, e, f) => {
                let m = Matrix {
                    a: *a,
                    b: *b,
                    c: *c,
                    d: *d,
                    e: *e,
                    f: *f,
                };
                self.context.text_matrix = m;
                self.context.text_line_matrix = m;
            }
            MoveTextPosition(tx, ty) => {
                let m = Matrix::translation(*tx, *ty).then(&self.context.text_line_matrix);
                self.context.text_line_matrix = m;
                self.context.text_matrix = m;
            }
            ShowText(text) => self.show_text(&text.0, resources, target)?,
            ShowTextWithPositioning(elements) => {
                for element in elements {
                    if element.adjustment != 0.0 {
                        let tx = -element.adjustment / 1000.0
                            * self.state.font_size
                            * (self.state.horizontal_scaling / 100.0);
                        let m = Matrix::translation(tx, 0.0).then(&self.context.text_matrix);
                        self.context.text_matrix = m;
                    }
                    self.show_text(&element.text, resources, target)?;
                }
            }
            SetCharacterSpacing(v) => self.state.character_spacing = *v,
            SetWordSpacing(v) => self.state.word_spacing = *v,
            SetHorizontalScaling(v) => self.state.horizontal_scaling = *v,
            SetTextRise(v) => self.state.text_rise = *v,
            SetTextRenderingMode(mode) => {
                self.state.text_rendering_mode = TextRenderingMode::from_code(*mode)
            }
            SaveState => {
                self.state_stack.push(self.state.clone());
                self.context.clip_depths.push(target.clip_depth());
            }
            RestoreState => {
                if let Some(s) = self.state_stack.pop() {
                    self.state = s;
                    if let Some(depth) = self.context.clip_depths.pop() {
                        while target.clip_depth() > depth {
                            target.pop_clip();
                        }
                    }
                }
            }
            ConcatenateMatrix(a, b, c, d, e, f) => {
                let m = Matrix {
                    a: *a,
                    b: *b,
                    c: *c,
                    d: *d,
                    e: *e,
                    f: *f,
                };
                self.state.ctm = m.then(&self.state.ctm);
            }
            SetLineWidth(w) => self.state.line_width = *w,
            SetLineCap(cap) => {
                self.state.line_cap = match cap.0 {
                    1 => tiny_skia::LineCap::Round,
                    2 => tiny_skia::LineCap::Square,
                    _ => tiny_skia::LineCap::Butt,
                }
            }
            SetLineJoin(join) => {
                self.state.line_join = match join.0 {
                    1 => tiny_skia::LineJoin::Round,
                    2 => tiny_skia::LineJoin::Bevel,
                    _ => tiny_skia::LineJoin::Miter,
                }
            }
            SetMiterLimit(m) => self.state.miter_limit = *m,
            // Dash arrays aren't modeled by the content-stream parser yet, and
            // rendering intent has no effect without ICC-managed color (Phase 6).
            SetLineDashPattern(_) | SetRenderingIntent(_) | SetFlatness(_) => {}
            MoveTo(x, y) => self.move_to(*x, *y),
            LineTo(x, y) => self.line_to(*x, *y),
            CurveTo(x1, y1, x2, y2, x3, y3) => self.curve_to(*x1, *y1, *x2, *y2, *x3, *y3),
            CurveToV(x2, y2, x3, y3) => {
                let (x1, y1) = self.context.current_point;
                self.curve_to(x1, y1, *x2, *y2, *x3, *y3)
            }
            CurveToY(x1, y1, x3, y3) => self.curve_to(*x1, *y1, *x3, *y3, *x3, *y3),
            Rectangle(x, y, w, h) => {
                self.move_to(*x, *y);
                self.line_to(*x + *w, *y);
                self.line_to(*x + *w, *y + *h);
                self.line_to(*x, *y + *h);
                self.close_path();
            }
            ClosePath => self.close_path(),
            Stroke => {
                if let Some(eo) = self.context.pending_clip {
                    target.push_clip(&self.context.current_path, eo, self.fill_paint_options());
                } else {
                    self.paint_stroke(target);
                }
                self.finish_path(target);
            }
            Fill(rule) => {
                if let Some(eo) = self.context.pending_clip {
                    target.push_clip(
                        &self.context.current_path,
                        eo,
                        self.fill_paint_options(),
                    );
                } else {
                    self.paint_fill(target, rule.0 == "EvenOdd");
                }
                self.finish_path(target);
            }
            FillAndStroke(rule) => {
                if let Some(eo) = self.context.pending_clip {
                    target.push_clip(
                        &self.context.current_path,
                        eo,
                        self.fill_paint_options(),
                    );
                } else {
                    self.paint_fill(target, rule.0 == "EvenOdd");
                    self.paint_stroke(target);
                }
                self.finish_path(target);
            }
            EndPath => {
                if let Some(eo) = self.context.pending_clip {
                    target.push_clip(
                        &self.context.current_path,
                        eo,
                        self.fill_paint_options(),
                    );
                }
                self.finish_path(target);
            }
            Clip(rule) => self.context.pending_clip = Some(rule.0 == "EvenOdd"),
            EvenOddClip => self.context.pending_clip = Some(true),
            SetFillColorSpace(cs) => self.state.fill_color_space = ColorSpace::from_name(&cs.0),
            SetStrokeColorSpace(cs) => self.state.stroke_color_space = ColorSpace::from_name(&cs.0),
            SetFillGray(g) => {
                self.state.fill_color_space = Some(ColorSpace::DeviceGray);
                self.state.fill_color = Color::gray(*g);
            }
            SetStrokeGray(g) => {
                self.state.stroke_color_space = Some(ColorSpace::DeviceGray);
                self.state.stroke_color = Color::gray(*g);
            }
            SetFillRGB(r, g, b) => {
                self.state.fill_color_space = Some(ColorSpace::DeviceRGB);
                self.state.fill_color = Color::rgb(*r, *g, *b);
            }
            SetStrokeRGB(r, g, b) => {
                self.state.stroke_color_space = Some(ColorSpace::DeviceRGB);
                self.state.stroke_color = Color::rgb(*r, *g, *b);
            }
            SetFillCMYK(c, m, y, k) => {
                self.state.fill_color_space = Some(ColorSpace::DeviceCMYK);
                self.state.fill_color = Color::cmyk(*c, *m, *y, *k);
            }
            SetStrokeCMYK(c, m, y, k) => {
                self.state.stroke_color_space = Some(ColorSpace::DeviceCMYK);
                self.state.stroke_color = Color::cmyk(*c, *m, *y, *k);
            }
            SetFillColor(color) => {
                if !color.components.is_empty() {
                    self.state.fill_color =
                        Color::from_components(&color.components, self.state.fill_color_space);
                }
            }
            SetStrokeColor(color) => {
                if !color.components.is_empty() {
                    self.state.stroke_color =
                        Color::from_components(&color.components, self.state.stroke_color_space);
                }
            }
            SetFillColorAndStroke(fill, stroke) => {
                if !fill.components.is_empty() {
                    self.state.fill_color =
                        Color::from_components(&fill.components, self.state.fill_color_space);
                }
                if !stroke.components.is_empty() {
                    self.state.stroke_color =
                        Color::from_components(&stroke.components, self.state.stroke_color_space);
                }
            }
            // Shading patterns: sample the shading into a small image and
            // draw it through the CTM. Inline images and marked content are
            // not yet supported.
            Shade(s) => {
                if !self.painting_suppressed() {
                    crate::shading::paint_shading_by_ref(
                        resources.doc,
                        resources.dict,
                        s,
                        target,
                        &self.state.ctm,
                    );
                }
            }
            BeginInlineImage | InlineImageData(_) | EndInlineImage => {}
            BeginMarkedContent(_) => self.push_marked_content(false),
            BeginMarkedContentWithProperties(tag, props) => {
                let hidden = match props {
                    PropertyList::Name(name) if tag.0 == "OC" => {
                        self.oc_block_hidden(name, resources)
                    }
                    _ => false,
                };
                self.push_marked_content(hidden);
            }
            EndMarkedContent => self.pop_marked_content(),
            DrawXObject(xobject_ref) => {
                self.draw_xobject(&xobject_ref.0, resources, target, depth)?
            }
        }
        Ok(())
    }

    /// True while inside an optional-content block whose layer is off. State
    /// operators still run in such blocks; only painting is skipped.
    fn painting_suppressed(&self) -> bool {
        self.hidden_marks > 0
    }

    fn push_marked_content(&mut self, hidden: bool) {
        self.marked_content.push(hidden);
        if hidden {
            self.hidden_marks += 1;
        }
    }

    fn pop_marked_content(&mut self) {
        if self.marked_content.pop() == Some(true) {
            self.hidden_marks -= 1;
        }
    }

    /// Resolves an `/OC /name` operand through the current resources and
    /// reports whether the group it names is off.
    fn oc_block_hidden(&mut self, name: &str, resources: &RenderResources) -> bool {
        let Some(id) =
            crate::optional_content::properties_ref(resources.doc, resources.dict, name)
        else {
            return false;
        };
        let config = self
            .optional_content
            .get_or_insert_with(|| crate::optional_content::OptionalContent::load(resources.doc));
        !config.is_visible(resources.doc, id)
    }

    /// Decodes an image and paints it through the CTM; decode failures are
    /// drawn as placeholders.
    fn draw_decoded_image(
        &mut self,
        format: crate::image::ImageFormat,
        params: &crate::image::ImageParams,
        data: &[u8],
        target: &mut impl RenderTarget,
    ) {
        if self.painting_suppressed() {
            return;
        }
        let decoder = crate::image::ImageDecoder;
        match decoder.decode(data, format, params) {
            Ok(image) => target.draw_image(&image, &self.state.ctm, self.fill_paint_options()),
            Err(err) => self.draw_image_placeholder(&err.to_string(), target),
        }
    }

    /// Draws an inline image (`BI ... ID ... EI`) with the current CTM.
    pub(crate) fn execute_inline_image(
        &mut self,
        stream: &lopdf::Stream,
        target: &mut impl RenderTarget,
    ) {
        match image_from_stream(stream) {
            Some(XObjectData::Image { format, params, data }) => {
                self.draw_decoded_image(format, &params, &data, target)
            }
            _ => self.draw_image_placeholder("inline image could not be decoded", target),
        }
    }

    /// Records a decode failure and paints the image's unit square in mid-grey
    /// so the layout stays visible instead of silently disappearing.
    fn draw_image_placeholder(&mut self, reason: &str, target: &mut impl RenderTarget) {
        if self.painting_suppressed() {
            return;
        }
        self.warnings.push(format!("image not drawn: {reason}"));
        let ctm = self.state.ctm;
        let mut path = Path::default();
        for (i, (x, y)) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            .into_iter()
            .enumerate()
        {
            let (dx, dy) = ctm.apply(x, y);
            path.segments.push(if i == 0 {
                PathSegment::MoveTo(dx as f32, dy as f32)
            } else {
                PathSegment::LineTo(dx as f32, dy as f32)
            });
        }
        path.segments.push(PathSegment::Close);
        target.fill_path(&path, Color::gray(0.75), self.fill_paint_options());
    }

    fn move_to(&mut self, x: f64, y: f64) {
        self.context.current_point = (x, y);
        self.context.subpath_start = (x, y);
        let (dx, dy) = self.state.ctm.apply(x, y);
        self.context
            .current_path
            .segments
            .push(PathSegment::MoveTo(dx as f32, dy as f32));
    }

    fn line_to(&mut self, x: f64, y: f64) {
        self.context.current_point = (x, y);
        let (dx, dy) = self.state.ctm.apply(x, y);
        self.context
            .current_path
            .segments
            .push(PathSegment::LineTo(dx as f32, dy as f32));
    }

    fn curve_to(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, x3: f64, y3: f64) {
        self.context.current_point = (x3, y3);
        let (d1x, d1y) = self.state.ctm.apply(x1, y1);
        let (d2x, d2y) = self.state.ctm.apply(x2, y2);
        let (d3x, d3y) = self.state.ctm.apply(x3, y3);
        self.context
            .current_path
            .segments
            .push(PathSegment::CubicTo(
                d1x as f32, d1y as f32, d2x as f32, d2y as f32, d3x as f32, d3y as f32,
            ));
    }

    fn close_path(&mut self) {
        self.context.current_path.segments.push(PathSegment::Close);
        self.context.current_point = self.context.subpath_start;
    }

    fn fill_paint_options(&self) -> PaintOptions {
        PaintOptions {
            even_odd: false,
            blend_mode: self.state.blend_mode.to_tiny_skia(),
            opacity: self.state.fill_alpha,
            anti_alias: true,
        }
    }

    fn stroke_paint_options(&self) -> PaintOptions {
        PaintOptions {
            even_odd: false,
            blend_mode: self.state.blend_mode.to_tiny_skia(),
            opacity: self.state.stroke_alpha,
            anti_alias: true,
        }
    }

    fn paint_fill(&mut self, target: &mut impl RenderTarget, even_odd: bool) {
        if !self.context.current_path.is_empty() && !self.painting_suppressed() {
            let mut opts = self.fill_paint_options();
            opts.even_odd = even_odd;
            target.fill_path(&self.context.current_path, self.state.fill_color, opts);
        }
    }

    fn paint_stroke(&mut self, target: &mut impl RenderTarget) {
        if !self.context.current_path.is_empty() && !self.painting_suppressed() {
            // Line width is specified in user space; approximate its device-space
            // scale via the CTM's average axis scale (ignores skew/rotation magnitude
            // changes, adequate for basic, non-skewed page content).
            let (sx, sy) = (
                (self.state.ctm.a.powi(2) + self.state.ctm.b.powi(2)).sqrt(),
                (self.state.ctm.c.powi(2) + self.state.ctm.d.powi(2)).sqrt(),
            );
            let scale = ((sx + sy) / 2.0).max(1e-6);
            let device_width = (self.state.line_width * scale).max(1.0 / scale.max(1.0));
            let opts = self.stroke_paint_options();
            target.stroke_path(
                &self.context.current_path,
                self.state.stroke_color,
                device_width.max(0.1),
                self.state.line_cap,
                self.state.line_join,
                self.state.miter_limit,
                opts,
            );
        }
    }

    fn finish_path(&mut self, target: &mut impl RenderTarget) {
        if let Some(eo) = self.context.pending_clip.take() {
            let opts = self.fill_paint_options();
            target.push_clip(&self.context.current_path, eo, opts);
        }
        self.context.current_path = Path::default();
    }

    fn resolve_font(&mut self, resources: &RenderResources) -> Option<Rc<Font>> {
        let name = self.state.font_name.clone().unwrap_or_default();
        if let Some(cached) = self.fonts.get(&name) {
            return cached.clone();
        }
        let resolved = resources
            .dict
            .and_then(|dict| resolve_font_program(resources.doc, dict, &name));
        let font = resolved
            .and_then(|(kind, b)| Font::from_kind(b, kind).ok())
            .or_else(Font::load_system_fallback)
            .map(Rc::new);
        self.fonts.insert(name, font.clone());
        font
    }

    /// Phase 5: build / fetch a CMap + CFF resolver for a Type 0 composite
    /// font. Returns `None` if the active font is a simple TrueType / Type 1
    /// font, in which case the caller falls back to `resolve_font` /
    /// `show_text`'s default path.
    fn resolve_type0(
        &mut self,
        resources: &RenderResources,
    ) -> Option<Rc<crate::cidfont::Type0Resolver>> {
        let name = self.state.font_name.clone().unwrap_or_default();
        if let Some(cached) = self.type0.get(&name) {
            return cached.clone();
        }
        let resources_dict = resources.dict?;
        let font_dict = resolve_lopdf_dict(resources.doc, resources_dict.get(b"Font").ok()?)?
            .get(name.as_bytes())
            .ok()?;
        let top_dict = resolve_lopdf_dict(resources.doc, font_dict)?;
        let subtype = top_dict
            .get(b"Subtype")
            .ok()
            .and_then(|o| o.as_name().ok())
            .map(|n| n.to_vec());
        if subtype.as_deref() != Some(b"Type0") {
            self.type0.insert(name, None);
            return None;
        }
        let descendants = top_dict.get(b"DescendantFonts").ok()?;
        let arr = resolve_lopdf_object(resources.doc, descendants).as_array().ok()?;
        let first = arr.first()?;
        let desc = resolve_lopdf_dict(resources.doc, first)?;
        let desc_subtype = desc
            .get(b"Subtype")
            .ok()
            .and_then(|o| o.as_name().ok())
            .map(|n| n.to_vec());
        if desc_subtype.as_deref() != Some(b"CIDFontType0") {
            // CIDFontType2 (TrueType) has no CFF charstrings to drive through
            // the resolver; leave the cache as None so the TrueType fallback
            // path takes over.
            self.type0.insert(name, None);
            return None;
        }
        let cmap_bytes: Vec<u8> = match top_dict.get(b"Encoding").ok()? {
            o if o.as_name().is_ok() => Vec::new(),
            o => match resolve_lopdf_object(resources.doc, o) {
                lopdf::Object::Stream(s) => s.decompressed_content().unwrap_or_default(),
                _ => Vec::new(),
            },
        };
        let fd = desc.get(b"FontDescriptor").ok()?;
        let fd_dict = resolve_lopdf_dict(resources.doc, fd)?;
        let file_obj = fd_dict.get(b"FontFile3").ok()?;
        let cff_bytes = match resolve_lopdf_object(resources.doc, file_obj) {
            lopdf::Object::Stream(s) => s
                .decompressed_content()
                .unwrap_or_else(|_| s.content.clone()),
            _ => return None,
        };
        let gid_map: Vec<u8> = match desc.get(b"CIDToGIDMap").ok() {
            Some(o) if o.as_name().is_ok() => Vec::new(),
            Some(o) => match resolve_lopdf_object(resources.doc, o) {
                lopdf::Object::Stream(s) => s.decompressed_content().unwrap_or_default(),
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        let resolver = crate::cidfont::Type0Resolver::new(&cmap_bytes, cff_bytes, &gid_map)
            .map(Rc::new);
        if resolver.is_none() {
            self.type0.insert(name, None);
        } else {
            self.type0.insert(name, resolver.clone());
        }
        resolver
    }

    fn show_text(
        &mut self,
        bytes: &[u8],
        resources: &RenderResources,
        target: &mut impl RenderTarget,
    ) -> crate::PdfResult<()> {
        if self.state.font_size == 0.0 {
            return Ok(());
        }
        // Phase 5: composite Type 0 / CIDFontType0 (CFF) fonts go through
        // the CMap + CFF charstring resolver. Otherwise fall through to
        // the simple TrueType / Type 1 path.
        if let Some(resolver) = self.resolve_type0(resources) {
            return self.show_text_type0(bytes, &resolver, target);
        }
        let font = self.resolve_font(resources);
        let renderer = font.as_ref().map(|f| {
            FontRenderer::new((**f).clone())
                .with_hinting(self.hinting)
                .with_subpixel(self.subpixel)
        });
        let visible = self.state.text_rendering_mode != TextRenderingMode::Invisible
            && !self.painting_suppressed();
        let th = self.state.horizontal_scaling / 100.0;

        // Text bytes are decoded as Latin-1/UTF-8 best-effort; simple (single-byte)
        // fonts are assumed. CID/Type0 composite fonts take the path above.
        let text = String::from_utf8(bytes.to_vec())
            .unwrap_or_else(|_| bytes.iter().map(|&b| b as char).collect());

        for ch in text.chars() {
            let glyph_id = font.as_ref().and_then(|f| f.glyph_index(ch));
            let upm = font
                .as_ref()
                .map(|f| f.units_per_em().max(1.0))
                .unwrap_or(1.0);

            let mut raw_advance = 0.0;
            if let (Some(font), Some(renderer), Some(gid)) = (&font, &renderer, glyph_id) {
                raw_advance = font.advance_width(gid);
                if visible {
                    let glyph_scale = Matrix::scale(1.0 / upm, 1.0 / upm);
                    let text_params = Matrix {
                        a: self.state.font_size * th,
                        b: 0.0,
                        c: 0.0,
                        d: self.state.font_size,
                        e: 0.0,
                        f: self.state.text_rise,
                    };
                    let trm = text_params
                        .then(&self.context.text_matrix)
                        .then(&self.state.ctm);
                    let glyph_to_device = glyph_scale.then(&trm);
                    if let Some(bitmap) = renderer.render_glyph(gid, &glyph_to_device)? {
                        let color = match self.state.text_rendering_mode {
                            TextRenderingMode::Stroke => self.state.stroke_color,
                            _ => self.state.fill_color,
                        };
                        target.draw_glyph_bitmap(&bitmap, color, self.fill_paint_options());
                    }
                }
            }

            let word_spacing = if ch == ' ' {
                self.state.word_spacing
            } else {
                0.0
            };
            let advance_em = if font.is_some() {
                raw_advance / upm
            } else {
                NO_FONT_ADVANCE_EM
            };
            let tx =
                (advance_em * self.state.font_size + self.state.character_spacing + word_spacing)
                    * th;
            let m = Matrix::translation(tx, 0.0).then(&self.context.text_matrix);
            self.context.text_matrix = m;
        }
        Ok(())
    }

    /// Phase 5: render `Tj` text through a Type 0 / CIDFont resolver. Each
    /// pair of input bytes is treated as one code (the Identity-H default);
    /// odd trailing bytes are dropped on the floor (the spec's missing-char
    /// behaviour). CFF charstring outlines are obtained via the resolver and
    /// rasterised by `FontRenderer::render_outline`.
    fn show_text_type0(
        &mut self,
        bytes: &[u8],
        resolver: &crate::cidfont::Type0Resolver,
        target: &mut impl RenderTarget,
    ) -> crate::PdfResult<()> {
        let visible = self.state.text_rendering_mode != TextRenderingMode::Invisible
            && !self.painting_suppressed();
        let th = self.state.horizontal_scaling / 100.0;
        let upm: f64 = 1000.0; // CFF charstring programs use 1000 upem by convention
        let color = match self.state.text_rendering_mode {
            TextRenderingMode::Stroke => self.state.stroke_color,
            _ => self.state.fill_color,
        };
        for pair in bytes.as_chunks::<2>().0.iter() {
            let text_params = Matrix {
                a: self.state.font_size * th,
                b: 0.0,
                c: 0.0,
                d: self.state.font_size,
                e: 0.0,
                f: self.state.text_rise,
            };
            let trm = text_params
                .then(&self.context.text_matrix)
                .then(&self.state.ctm);
            let glyph_scale = Matrix::scale(1.0 / upm, 1.0 / upm);
            let glyph_to_device = glyph_scale.then(&trm);
            if visible {
                if let Some(outline) = resolver.render_code(pair, &glyph_to_device) {
                    // Build a glyph bitmap by running the same fill path the
                    // CFF charstring path uses elsewhere.
                    let mut pb = tiny_skia::PathBuilder::new();
                    for seg in outline.segments {
                        use crate::cff::OutlineSegment;
                        match seg {
                            OutlineSegment::MoveTo(x, y) => pb.move_to(x, y),
                            OutlineSegment::LineTo(x, y) => pb.line_to(x, y),
                            OutlineSegment::CubicTo(x1, y1, x2, y2, x3, y3) => {
                                pb.cubic_to(x1, y1, x2, y2, x3, y3)
                            }
                            OutlineSegment::Close => pb.close(),
                        }
                    }
                    if let Some(path) = pb.finish() {
                        let bounds = path.bounds();
                        let pad = 1.0f32;
                        let left = (bounds.left() - pad).floor();
                        let top = (bounds.top() - pad).floor();
                        let width =
                            ((bounds.right() + pad).ceil() - left).max(1.0) as u32;
                        let height =
                            ((bounds.bottom() + pad).ceil() - top).max(1.0) as u32;
                        if let (Some(shifted), Some(mut pixmap)) = (
                            path.transform(tiny_skia::Transform::from_translate(
                                -left, -top,
                            )),
                            tiny_skia::Pixmap::new(width, height),
                        ) {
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
                            let bitmap = crate::font::GlyphBitmap {
                                width,
                                height,
                                channels: 1,
                                data: pixmap.pixels().iter().map(|p| p.alpha()).collect(),
                                left: left as f64,
                                top: top as f64,
                            };
                            target.draw_glyph_bitmap(&bitmap, color, self.fill_paint_options());
                        }
                    }
                }
            }
            // Advance the text matrix by 1 em (no per-glyph advance data from
            // the CFF charstring interpreter in this phase). This is good
            // enough for fixed-width CJK; proportional CIDFonts would need
            // a CFF hmtx-style read, which is a future addition.
            let m = Matrix::translation(self.state.font_size, 0.0)
                .then(&self.context.text_matrix);
            self.context.text_matrix = m;
        }
        Ok(())
    }

    fn draw_xobject(
        &mut self,
        name: &str,
        resources: &RenderResources,
        target: &mut impl RenderTarget,
        depth: u32,
    ) -> crate::PdfResult<()> {
        if self.painting_suppressed() {
            return Ok(());
        }
        let Some(dict) = resources.dict else {
            return Ok(());
        };
        let Some(xobject) = resolve_xobject(resources.doc, dict, name) else {
            return Ok(());
        };
        match xobject {
            XObjectData::Image {
                format,
                params,
                data,
            } => self.draw_decoded_image(format, &params, &data, target),
            XObjectData::Undecodable => {
                self.draw_image_placeholder("image dictionary or data is invalid", target)
            }
            XObjectData::Form {
                content,
                matrix,
                form_resources,
            } => {
                if depth >= MAX_XOBJECT_DEPTH {
                    return Ok(());
                }
                let ops = tpt_pdf_intelligence::content_stream::parse_content_stream(&content)?;
                let saved_state = self.state.clone();
                self.state.ctm = matrix.then(&self.state.ctm);
                let nested_resources = RenderResources {
                    doc: resources.doc,
                    dict: form_resources.as_ref().or(resources.dict),
                };
                self.execute_with_depth(&ops.operators, &nested_resources, target, depth + 1)?;
                self.state = saved_state;
            }
        }
        Ok(())
    }
}

/// Builds the decodable description of an image stream (XObject or inline).
/// Codec filters (DCT, JPX, JBIG2, CCITT) are left encoded and handed to the
/// image decoder with their parameters; any other filters are decoded here.
/// Returns `None` when the dictionary lacks dimensions or the data cannot be
/// decoded, so the caller can draw a placeholder.
pub(crate) fn image_from_stream(stream: &lopdf::Stream) -> Option<XObjectData> {
    let dict = &stream.dict;
    let width = dict.get(b"Width").ok()?.as_i64().ok()? as u32;
    let height = dict.get(b"Height").ok()?.as_i64().ok()? as u32;
    let bpc = dict
        .get(b"BitsPerComponent")
        .ok()
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(8) as u8;
    let filters = filter_names(dict);
    let parms_for = |i: usize| codec_parms(dict, i);
    let codec_index = filters.len().checked_sub(1);
    let codec = codec_index.map(|i| filters[i].as_slice());
    let parms = codec_index.and_then(parms_for);
    let parm_bool = |key: &[u8]| {
        parms
            .and_then(|d| d.get(key).ok())
            .and_then(|o| o.as_bool().ok())
    };
    let parm_int = |key: &[u8], default: i64| {
        parms
            .and_then(|d| d.get(key).ok())
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(default)
    };
    let base_params = |color_space: ColorSpace, bits: u8| crate::image::ImageParams {
        width,
        height,
        bits_per_component: bits,
        color_space,
        black_is_one: false,
        ccitt_group_4: false,
    };
    // Bytes that precede the codec filter (if any) must still be decoded.
    let pre_codec = |raw: &[u8]| -> Option<Vec<u8>> {
        match codec_index {
            Some(i) => crate::inline_image::decode_filter_chain(&filters[..i], &parms_for, raw),
            None => Some(raw.to_vec()),
        }
    };
    let codec_format = match codec {
        Some(b"DCTDecode") => Some((crate::image::ImageFormat::Jpeg, base_params(ColorSpace::DeviceRGB, 8))),
        Some(b"JPXDecode") => Some((crate::image::ImageFormat::Jpeg2000, base_params(ColorSpace::DeviceRGB, 8))),
        Some(b"JBIG2Decode") => Some((crate::image::ImageFormat::Jbig2, base_params(ColorSpace::DeviceGray, 1))),
        Some(b"CCITTFaxDecode") => {
            let mut params = base_params(ColorSpace::DeviceGray, 1);
            // K < 0 is pure Group 4; K = 0 is Group 3 1-D. Mixed 1-D/2-D
            // Group 3 (K > 0) is decoded as 1-D, the common case in practice.
            params.ccitt_group_4 = parm_int(b"K", 0) < 0;
            params.black_is_one = parm_bool(b"BlackIs1").unwrap_or(false);
            Some((crate::image::ImageFormat::CcittFax, params))
        }
        _ => None,
    };
    if let Some((format, params)) = codec_format {
        let data = pre_codec(&stream.content)?;
        return Some(XObjectData::Image { format, params, data });
    }
    let cs_name = dict
        .get(b"ColorSpace")
        .ok()
        .and_then(|o| o.as_name().ok())
        .and_then(|n| std::str::from_utf8(n).ok())
        .and_then(ColorSpace::from_name)
        .unwrap_or(ColorSpace::DeviceGray);
    let data = crate::inline_image::decode_filter_chain(&filters, &parms_for, &stream.content)?;
    Some(XObjectData::Image {
        format: crate::image::ImageFormat::Raw,
        params: crate::image::ImageParams {
            width,
            height,
            bits_per_component: bpc,
            color_space: cs_name,
            black_is_one: false,
            ccitt_group_4: false,
        },
        data,
    })
}

/// Filter names from a stream dictionary, in application order.
fn filter_names(dict: &lopdf::Dictionary) -> Vec<Vec<u8>> {
    match dict.get(b"Filter").ok() {
        Some(lopdf::Object::Name(n)) => vec![n.clone()],
        Some(lopdf::Object::Array(arr)) => arr
            .iter()
            .filter_map(|o| o.as_name().ok().map(|n| n.to_vec()))
            .collect(),
        _ => Vec::new(),
    }
}

/// `DecodeParms` entry for the filter at `index` (a dictionary, or an array
/// parallel to `Filter`).
fn codec_parms(dict: &lopdf::Dictionary, index: usize) -> Option<&lopdf::Dictionary> {
    match dict.get(b"DecodeParms").ok()? {
        lopdf::Object::Dictionary(d) => (index == 0).then_some(d),
        lopdf::Object::Array(arr) => arr.get(index).and_then(|o| o.as_dict().ok()),
        _ => None,
    }
}

fn resolve_lopdf_object<'a>(doc: &'a lopdf::Document, obj: &'a lopdf::Object) -> &'a lopdf::Object {
    match obj {
        lopdf::Object::Reference(id) => doc.get_object(*id).unwrap_or(obj),
        _ => obj,
    }
}

fn resolve_lopdf_dict<'a>(
    doc: &'a lopdf::Document,
    obj: &'a lopdf::Object,
) -> Option<&'a lopdf::Dictionary> {
    resolve_lopdf_object(doc, obj).as_dict().ok()
}

fn resolve_font_program(
    doc: &lopdf::Document,
    resources_dict: &lopdf::Dictionary,
    name: &str,
) -> Option<(crate::font::FontKind, Vec<u8>)> {
    use crate::font::FontKind;
    let font_dict = resolve_lopdf_dict(doc, resources_dict.get(b"Font").ok()?)?;
    let font_obj = resolve_lopdf_object(doc, font_dict.get(name.as_bytes()).ok()?);
    let font_obj_dict = font_obj.as_dict().ok()?;

    // Determine the high-level font kind from the dictionary's /Subtype. PDFs
    // use several equivalent spellings, all of which map to the same on-disk
    // program type here.
    let subtype = font_obj_dict
        .get(b"Subtype")
        .ok()
        .and_then(|o| o.as_name().ok())
        .map(|n| n.to_vec());
    let is_type0 = matches!(subtype.as_deref(), Some(b"Type0"));
    let is_cid = matches!(subtype.as_deref(), Some(b"CIDFontType0" | b"CIDFontType2"));

    // Walk to the font descriptor — either directly on this dictionary or, for
    // Type0/CID composite fonts, on the first descendant font.
    let descriptor_dict = if let Ok(fd) = font_obj_dict.get(b"FontDescriptor") {
        resolve_lopdf_dict(doc, fd)
    } else if let Ok(descendants) = font_obj_dict.get(b"DescendantFonts") {
        let arr = resolve_lopdf_object(doc, descendants).as_array().ok()?;
        let first = arr.first()?;
        let desc_font_dict = resolve_lopdf_dict(doc, first)?;
        desc_font_dict
            .get(b"FontDescriptor")
            .ok()
            .and_then(|fd| resolve_lopdf_dict(doc, fd))
    } else {
        None
    }?;

    // Pick the embedded font file stream by its key. PDFs use:
    //   /FontFile  -> Type 1 (PFB or PFA bytes)
    //   /FontFile2 -> TrueType (.ttf)
    //   /FontFile3 -> CFF (.otf/CFF), CIDFont program (subset or full)
    // /FontFile3 with /Subtype /CIDFontType0 means CIDFontType0 (CFF-based),
    // /CIDFontType2 means CIDFontType2 (TrueType-based, so still FontFile2
    // in practice — fall back to FontFile2 below if we see a CIDFontType2).
    let (key, kind) = if is_cid && subtype.as_deref() == Some(b"CIDFontType2") {
        (b"FontFile2".as_slice(), FontKind::TrueType)
    } else if is_cid {
        (b"FontFile3".as_slice(), FontKind::CidFont)
    } else {
        match subtype.as_deref() {
            Some(b"TrueType") | Some(b"OpenType") => (b"FontFile2".as_slice(), FontKind::TrueType),
            Some(b"Type1") | Some(b"MMType1") => (b"FontFile".as_slice(), FontKind::Type1),
            Some(b"CIDFontType0") => (b"FontFile3".as_slice(), FontKind::CidFont),
            Some(b"Type0") => (b"FontFile3".as_slice(), FontKind::CidFont),
            _ => (b"FontFile2".as_slice(), FontKind::TrueType),
        }
    };
    let _ = is_type0; // suppress unused-variable if /Type0 paths already matched above

    let file_obj = descriptor_dict.get(key).ok()?;
    let bytes = match resolve_lopdf_object(doc, file_obj) {
        lopdf::Object::Stream(stream) => stream
            .decompressed_content()
            .ok()
            .or_else(|| Some(stream.content.clone())),
        _ => None,
    }?;
    Some((kind, bytes))
}

pub(crate) enum XObjectData {
    /// An image whose dictionary or data could not be interpreted; drawn as a
    /// placeholder.
    Undecodable,
    Image {
        format: crate::image::ImageFormat,
        params: crate::image::ImageParams,
        data: Vec<u8>,
    },
    Form {
        content: Vec<u8>,
        matrix: Matrix,
        form_resources: Option<lopdf::Dictionary>,
    },
}

fn resolve_xobject(
    doc: &lopdf::Document,
    resources_dict: &lopdf::Dictionary,
    name: &str,
) -> Option<XObjectData> {
    let xobject_dict = resolve_lopdf_dict(doc, resources_dict.get(b"XObject").ok()?)?;
    let resolved = resolve_lopdf_object(doc, xobject_dict.get(name.as_bytes()).ok()?);
    let stream = match resolved {
        lopdf::Object::Stream(s) => s,
        _ => return None,
    };
    let subtype = stream
        .dict
        .get(b"Subtype")
        .ok()
        .and_then(|o| o.as_name().ok())?;

    if subtype == b"Image" {
        return Some(image_from_stream(stream).unwrap_or(XObjectData::Undecodable));
    }

    if subtype == b"Form" {
        let content = stream
            .decompressed_content()
            .unwrap_or_else(|_| stream.content.clone());
        let matrix = stream
            .dict
            .get(b"Matrix")
            .ok()
            .and_then(|o| o.as_array().ok())
            .and_then(|arr| {
                if arr.len() < 6 {
                    return None;
                }
                let n = |o: &lopdf::Object| -> f64 {
                    o.as_f32()
                        .map(|v| v as f64)
                        .or_else(|_| o.as_i64().map(|v| v as f64))
                        .unwrap_or(0.0)
                };
                Some(Matrix {
                    a: n(&arr[0]),
                    b: n(&arr[1]),
                    c: n(&arr[2]),
                    d: n(&arr[3]),
                    e: n(&arr[4]),
                    f: n(&arr[5]),
                })
            })
            .unwrap_or(Matrix::IDENTITY);
        let form_resources = stream
            .dict
            .get(b"Resources")
            .ok()
            .and_then(|r| resolve_lopdf_dict(doc, r))
            .cloned();
        return Some(XObjectData::Form {
            content,
            matrix,
            form_resources,
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::Matrix;

    #[test]
    fn identity_matrix_leaves_points_unchanged() {
        let (x, y) = Matrix::IDENTITY.apply(3.0, -4.0);
        assert_eq!((x, y), (3.0, -4.0));
    }

    #[test]
    fn translation_moves_points() {
        let (x, y) = Matrix::translation(10.0, -5.0).apply(1.0, 1.0);
        assert_eq!((x, y), (11.0, -4.0));
    }

    #[test]
    fn scale_scales_points() {
        let (x, y) = Matrix::scale(2.0, 3.0).apply(4.0, 5.0);
        assert_eq!((x, y), (8.0, 15.0));
    }

    #[test]
    fn then_composes_in_apply_order() {
        // Translate first, then scale: (1,1) -> (11,1) -> (22,3).
        let combined = Matrix::translation(10.0, 0.0).then(&Matrix::scale(2.0, 3.0));
        let (x, y) = combined.apply(1.0, 1.0);
        assert_eq!((x, y), (22.0, 3.0));

        // Scale first, then translate: (1,1) -> (2,3) -> (12,3).
        let combined = Matrix::scale(2.0, 3.0).then(&Matrix::translation(10.0, 0.0));
        let (x, y) = combined.apply(1.0, 1.0);
        assert_eq!((x, y), (12.0, 3.0));
    }

    #[test]
    fn pdf_content_stream_flip_matches_hand_computed_expectation() {
        // A typical page-to-device flip: y-axis inverted, origin shifted to top.
        let flip = Matrix {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: -2.0,
            e: 0.0,
            f: 200.0,
        };
        assert_eq!(flip.apply(0.0, 0.0), (0.0, 200.0));
        assert_eq!(flip.apply(0.0, 100.0), (0.0, 0.0));
        assert_eq!(flip.apply(50.0, 50.0), (100.0, 100.0));
    }
}
