pub struct GraphicsPipeline {
    pub path_tessellator: PathTessellator,
    pub rasterizer: Rasterizer,
    pub blender: Blender,
}

pub struct PathTessellator;

impl PathTessellator {
    pub fn tessellate_fill(
        &self,
        _path: &crate::executor::Path,
        _fill_rule: FillRule,
    ) -> Vec<Triangle> {
        todo!("Implement path tessellation for fill")
    }

    pub fn tessellate_stroke(
        &self,
        _path: &crate::executor::Path,
        _stroke_style: &StrokeStyle,
    ) -> Vec<Triangle> {
        todo!("Implement path tessellation for stroke")
    }
}

pub struct Rasterizer;

impl Rasterizer {
    pub fn rasterize(
        &self,
        _triangles: &[Triangle],
        _bounds: tpt_pdf_core::document::Rect,
    ) -> crate::target::Bitmap {
        todo!("Implement rasterization")
    }

    pub fn anti_alias(&self, _bitmap: &mut crate::target::Bitmap) {
        todo!("Implement anti-aliasing")
    }
}

pub struct Blender;

impl Blender {
    pub fn blend(
        &self,
        _src: &crate::target::Bitmap,
        _dst: &mut crate::target::Bitmap,
        _mode: BlendMode,
        _opacity: f64,
    ) {
        todo!("Implement blending")
    }
}

pub enum BlendMode {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

pub struct Triangle;
pub struct StrokeStyle;
pub struct FillRule;
