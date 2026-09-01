use tpt_pdf_core::PdfDocument;

pub struct PdfViewer {
    pub window: Window,
    pub renderer: GpuRenderer,
    pub document: PdfDocument,
    pub current_page: usize,
    pub zoom_level: f64,
    pub scroll_offset: Point,
}

impl PdfViewer {
    pub fn new(_document: PdfDocument) -> crate::PdfResult<Self> {
        todo!("Initialize PDF viewer")
    }

    pub fn run(&mut self) -> crate::PdfResult<()> {
        todo!("Run viewer event loop")
    }
}

pub struct Window;
pub struct GpuRenderer;
pub struct Point;
