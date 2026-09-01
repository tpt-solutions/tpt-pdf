use crate::color::ColorManager;
use crate::executor::OperatorExecutor;
use crate::font::FontRenderer;
use crate::image::ImageDecoder;
use crate::pipeline::GraphicsPipeline;
use crate::Bitmap;

pub struct PageRenderer {
    pub executor: OperatorExecutor,
    pub font_renderer: FontRenderer,
    pub color_manager: ColorManager,
    pub image_decoder: ImageDecoder,
    pub graphics_pipeline: GraphicsPipeline,
}

impl PageRenderer {
    pub fn render_to_bitmap(
        &self,
        _page: &tpt_pdf_core::Page,
        _dpi: f64,
    ) -> crate::PdfResult<Bitmap> {
        todo!("Implement page rendering to bitmap")
    }

    pub fn render_to_postscript(
        &self,
        _page: &tpt_pdf_core::Page,
        _writer: &mut impl std::io::Write,
    ) -> crate::PdfResult<()> {
        todo!("Implement page rendering to PostScript")
    }

    pub fn render_to_image(
        &self,
        _page: &tpt_pdf_core::Page,
        _format: crate::image::ImageFormat,
    ) -> crate::PdfResult<Vec<u8>> {
        todo!("Implement page rendering to image format")
    }
}
