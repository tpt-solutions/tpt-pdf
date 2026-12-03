use std::io::Write;

use tpt_pdf_core::{Page, PdfDocument};

use crate::executor::{GraphicsState, OperatorExecutor, RenderResources};
use crate::geometry::{collect_page_geometry, PageGeometry};
use crate::postscript::PostScriptWriter;
use crate::print::page_device_matrix;
use crate::target::{Bitmap, BitmapRenderTarget, RenderTarget};
use image::ImageEncoder;

/// Output formats for [`PageRenderer::render_to_image`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RasterFormat {
    Png,
    Jpeg { quality: u8 },
}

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

    /// Renders `page` at `dpi` into a new RGBA bitmap.
    pub fn render_to_bitmap(
        &self,
        doc: &PdfDocument,
        page: &Page,
        dpi: f64,
    ) -> crate::PdfResult<Bitmap> {
        self.render_to_bitmap_with_warnings(doc, page, dpi)
            .map(|(bitmap, _)| bitmap)
    }

    /// As [`PageRenderer::render_to_bitmap`], also returning the non-fatal
    /// warnings collected during execution (for example images that could not
    /// be decoded and were drawn as placeholders).
    pub fn render_to_bitmap_with_warnings(
        &self,
        doc: &PdfDocument,
        page: &Page,
        dpi: f64,
    ) -> crate::PdfResult<(Bitmap, Vec<String>)> {
        let (page_w, page_h) = page_size_pt(page);
        let scale = (dpi / 72.0).max(0.01);
        let pixel_w = (page_w * scale).ceil().max(1.0) as u32;
        let pixel_h = (page_h * scale).ceil().max(1.0) as u32;
        let mut target = BitmapRenderTarget::new(pixel_w, pixel_h, dpi)?;
        let warnings = self.render_page_into(doc, page, &mut target, scale)?;
        Ok((target.into_bitmap(), warnings))
    }

    /// Render only `region` = `(x, y, width, height)` of the page at `dpi`,
    /// where the coordinates are device pixels of the full page. The result
    /// is a `width x height` bitmap, and drawing is clipped to it, so the cost
    /// is proportional to the region rather than to the whole page. Pixels
    /// match the same area of [`PageRenderer::render_to_bitmap`].
    pub fn render_region(
        &self,
        doc: &PdfDocument,
        page: &Page,
        dpi: f64,
        region: (u32, u32, u32, u32),
    ) -> crate::PdfResult<Bitmap> {
        let (ox, oy, w, h) = region;
        let scale = (dpi / 72.0).max(0.01);
        let mut target = BitmapRenderTarget::new(w.max(1), h.max(1), dpi)?;
        self.render_page_into_offset(
            doc,
            page,
            &mut target,
            scale,
            (f64::from(ox), f64::from(oy)),
        )?;
        Ok(target.into_bitmap())
    }

    /// Executes the page's content into `target`. `scale` is device units per
    /// point: `dpi / 72` for a raster target, `1.0` for PostScript (points).
    /// The MediaBox origin maps to the device origin with y pointing down,
    /// and the target must already be sized for `scale`.
    pub fn render_page_into(
        &self,
        doc: &PdfDocument,
        page: &Page,
        target: &mut impl RenderTarget,
        scale: f64,
    ) -> crate::PdfResult<Vec<String>> {
        self.render_page_into_offset(doc, page, target, scale, (0.0, 0.0))
    }

    /// As [`PageRenderer::render_page_into`], with the device origin moved to
    /// `origin` (in device units of `scale`). Used for tile rendering.
    fn render_page_into_offset(
        &self,
        doc: &PdfDocument,
        page: &Page,
        target: &mut impl RenderTarget,
        scale: f64,
        origin: (f64, f64),
    ) -> crate::PdfResult<Vec<String>> {
        let inner = doc
            .inner
            .as_ref()
            .ok_or_else(|| crate::PdfError::Parse("Document has no underlying data".into()))?;

        let media_box = page.media_box();
        let x1 = media_box.x1.min(media_box.x2);
        let y2 = media_box.y1.max(media_box.y2);

        // PDF user space has its origin at the MediaBox's lower-left corner,
        // y-up; device space is top-left, y-down, scaled by `scale`.
        let mut ctm = page_device_matrix(x1, y2, scale);
        ctm.e -= origin.0;
        ctm.f -= origin.1;
        let state = GraphicsState {
            ctm,
            ..Default::default()
        };
        let mut executor = OperatorExecutor::new(state);

        // Content streams are concatenated with a separator, as the spec
        // requires, then split so that inline images (binary data) bypass the
        // text-based operator parser.
        let streams = page.extract_content_streams(inner)?;
        let mut content = Vec::new();
        for stream in &streams {
            content.extend_from_slice(&tpt_pdf_core::decode_stream(stream)?);
            content.push(b'\n');
        }

        let resources_dict = page_resources_dict(inner, page);
        let resources = RenderResources {
            doc: inner,
            dict: resources_dict.as_ref(),
        };

        for segment in crate::inline_image::split_content(&content) {
            match segment {
                crate::inline_image::Segment::Text(text) => {
                    let parsed = tpt_pdf_intelligence::content_stream::parse_content_stream(text)?;
                    executor.execute(&parsed.operators, &resources, target)?;
                }
                crate::inline_image::Segment::Image(stream) => {
                    executor.execute_inline_image(&stream, target);
                }
            }
        }
        Ok(std::mem::take(&mut executor.warnings))
    }

    /// Writes `page` as a single-page PostScript Level 2 program. The page is
    /// emitted at 1 device unit per point, so the PostScript page size equals
    /// the MediaBox size. See [`crate::postscript`] for what is and is not
    /// represented.
    pub fn render_to_postscript(
        &self,
        doc: &PdfDocument,
        page: &Page,
        writer: &mut impl Write,
    ) -> crate::PdfResult<()> {
        let (page_w, page_h) = page_size_pt(page);
        let mut ps = PostScriptWriter::new(writer, page_w, page_h)?;
        self.render_page_into(doc, page, &mut ps, 1.0)?;
        ps.finish()?;
        Ok(())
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

    /// Renders `page` at `dpi` and encodes it as PNG or JPEG.
    pub fn render_to_image(
        &self,
        doc: &PdfDocument,
        page: &Page,
        dpi: f64,
        format: RasterFormat,
    ) -> crate::PdfResult<Vec<u8>> {
        let bitmap = self.render_to_bitmap(doc, page, dpi)?;
        let img = image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.data)
            .ok_or_else(|| crate::PdfError::Render("invalid bitmap dimensions".into()))?;
        let mut buf = Vec::new();
        match format {
            RasterFormat::Png => {
                let encoder = image::codecs::png::PngEncoder::new(&mut buf);
                encoder
                    .write_image(
                        img.as_raw(),
                        bitmap.width,
                        bitmap.height,
                        image::ColorType::Rgba8,
                    )
                    .map_err(|e| crate::PdfError::Render(format!("PNG encode failed: {e}")))?;
            }
            RasterFormat::Jpeg { quality } => {
                let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
                let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
                encoder
                    .write_image(
                        rgb.as_raw(),
                        bitmap.width,
                        bitmap.height,
                        image::ColorType::Rgb8,
                    )
                    .map_err(|e| crate::PdfError::Render(format!("JPEG encode failed: {e}")))?;
            }
        }
        Ok(buf)
    }
}

/// MediaBox width and height in points.
/// Full-page size in device pixels at `dpi`, as the renderer computes it.
pub fn page_pixel_size(page: &Page, dpi: f64) -> (u32, u32) {
    let (page_w, page_h) = page_size_pt(page);
    let scale = (dpi / 72.0).max(0.01);
    let w = (page_w * scale).ceil().max(1.0) as u32;
    let h = (page_h * scale).ceil().max(1.0) as u32;
    (w, h)
}

fn page_size_pt(page: &Page) -> (f64, f64) {
    let mb = page.media_box();
    ((mb.x2 - mb.x1).abs(), (mb.y2 - mb.y1).abs())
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
