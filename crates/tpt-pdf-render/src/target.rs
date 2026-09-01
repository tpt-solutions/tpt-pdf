pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Bitmap {
    pub fn save_as_png(&self, _path: &std::path::Path) -> crate::PdfResult<()> {
        todo!("Implement PNG save")
    }

    pub fn save_as_jpeg(&self, _path: &std::path::Path, _quality: u8) -> crate::PdfResult<()> {
        todo!("Implement JPEG save")
    }
}

pub trait RenderTarget {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn draw_image(&mut self, _image: &crate::image::Image, _transform: &crate::executor::Matrix);
    fn draw_path(
        &mut self,
        _path: &crate::executor::Path,
        _fill: Option<&crate::color::Color>,
        _stroke: Option<&crate::color::Color>,
    );
    fn draw_text(
        &mut self,
        _text: &str,
        _font: &crate::font::Font,
        _size: f64,
        _transform: &crate::executor::Matrix,
        _color: &crate::color::Color,
    );
    fn set_clip(&mut self, _path: &crate::executor::Path);
    fn clear_clip(&mut self);
}

pub struct BitmapRenderTarget {
    pub bitmap: Bitmap,
    pub dpi: f64,
}

pub struct PostScriptRenderTarget {
    pub writer: std::boxed::Box<dyn std::io::Write>,
}

pub struct HighDpiRenderTarget {
    pub bitmap: Bitmap,
    pub scale_factor: f64,
}
