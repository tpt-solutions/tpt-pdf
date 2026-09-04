use tpt_pdf_core::{Page, PdfDocument};

use crate::executor::{GraphicsState, Matrix, OperatorExecutor, RenderResources};
use crate::geometry::{collect_page_geometry, PageGeometry};
use crate::target::{Bitmap, BitmapRenderTarget};
use image::ImageEncoder;

/// Renders a single PDF page to raster output. Content streams and resources
/// (fonts, images) are resolved fresh on each call against the document's
/// underlying `lopdf::Document`, since `tpt-pdf-core`'s `ResourceDictionary`
/// only tracks resource *names*, not the raw object data needed to decode them.
#[derive(Default)]
pub struct PageRenderer;

impl PageRenderer {
    pub fn new() -> Self {
        PageRenderer
    }

    pub fn render_to_bitmap(
        &self,
        doc: &PdfDocument,
        page: &Page,
        dpi: f64,
    ) -> crate::PdfResult<Bitmap> {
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

        let mut target = BitmapRenderTarget::new(pixel_w, pixel_h, dpi)?;

        // PDF user space has its origin at the MediaBox's lower-left corner,
        // y-up; device space is top-left, y-down, scaled to the requested DPI.
        let state = GraphicsState {
            ctm: Matrix {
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

        executor.execute(&operators, &resources, &mut target)?;

        Ok(target.into_bitmap())
    }

    pub fn render_to_postscript(
        &self,
        _doc: &PdfDocument,
        _page: &Page,
        _writer: &mut impl std::io::Write,
    ) -> crate::PdfResult<()> {
        Err(crate::PdfError::Unsupported(
            "PostScript output is implemented in Phase 9".into(),
        ))
    }

    /// Phase 10.6: collect every vector path a page emits without
    /// rasterising. Used by the viewer's auto-snap measurement tool.
    pub fn collect_geometry(
        &self,
        doc: &PdfDocument,
        page: &Page,
        dpi: f64,
    ) -> crate::PdfResult<PageGeometry> {
        collect_page_geometry(doc, page, dpi)
    }

    pub fn render_to_image(
        &self,
        doc: &PdfDocument,
        page: &Page,
        dpi: f64,
        format: crate::image::ImageFormat,
    ) -> crate::PdfResult<Vec<u8>> {
        let bitmap = self.render_to_bitmap(doc, page, dpi)?;
        match format {
            crate::image::ImageFormat::Jpeg => {
                let img = image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.data)
                    .ok_or_else(|| crate::PdfError::Render("invalid bitmap dimensions".into()))?;
                let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
                let mut buf = Vec::new();
                let encoder = image::codecs::jpeg::JpegEncoder::new(&mut buf);
                encoder
                    .write_image(
                        rgb.as_raw(),
                        bitmap.width,
                        bitmap.height,
                        image::ColorType::Rgb8,
                    )
                    .map_err(|e| crate::PdfError::Render(format!("JPEG encode failed: {e}")))?;
                Ok(buf)
            }
            other => Err(crate::PdfError::Unsupported(format!(
                "{other:?} output is not implemented until a later phase"
            ))),
        }
    }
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
