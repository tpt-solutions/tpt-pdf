pub mod cff;
pub mod cidfont;
pub mod color;
pub mod executor;
pub mod font;
pub mod geometry;
pub mod image;
pub mod page;
pub mod pipeline;
pub mod shading;
pub mod target;

pub use color::{Color, ColorManager, ColorSpace};
pub use executor::{
    GraphicsState, Matrix, OperatorExecutor, Path, PathSegment, RenderResources, RenderingContext,
    TextRenderingMode,
};
pub use font::{
    subset_font_for_rendering, subset_font_for_text, Font, FontKind, FontRenderer, GlyphBitmap,
    GlyphId, HintingMode, SubpixelMode,
};
pub use geometry::{collect_page_geometry, GeometryCollector, GeometryKind, GeometryPath, PageGeometry};
pub use image::{Image, ImageDecoder, ImageFormat, ImageParams};
pub use page::PageRenderer;
pub use pipeline::{BlendMode, Blender, GraphicsPipeline, PathTessellator, Rasterizer};
pub use cff::{interpret_cff_charstring, Outline, OutlineSegment};
pub use cidfont::{parse_cmap, CidFont, CMap, Type0Resolver};
pub use shading::{
    paint_shading_by_ref, render_pattern, render_shading, render_shading_into_target, PatternCache,
};
pub use target::{
    Bitmap, BitmapRenderTarget, HighDpiRenderTarget, PaintOptions, PostScriptRenderTarget,
    RenderTarget,
};
pub use tpt_pdf_core::{PdfError, PdfResult};
