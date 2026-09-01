use tpt_pdf_core::document::Rect;
use tpt_pdf_core::PdfDocument;

pub struct PdfBuilder {
    pub document: PdfDocument,
}

impl PdfBuilder {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        todo!("Initialize PdfBuilder")
    }

    pub fn add_page(&mut self, _page: PageBuilder) -> &mut Self {
        todo!("Add page to document")
    }

    pub fn set_metadata(&mut self, _metadata: DocumentMetadata) -> &mut Self {
        todo!("Set document metadata")
    }

    pub fn build(self) -> crate::PdfResult<PdfDocument> {
        todo!("Build final PDF document")
    }
}

pub struct PageBuilder {
    pub size: PageDimension,
    pub content: Vec<ContentElement>,
}

impl PageBuilder {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        todo!("Initialize PageBuilder")
    }

    pub fn size(mut self, _size: PageDimension) -> Self {
        self.size = _size;
        self
    }

    pub fn text(mut self, _text: &str, _style: TextStyle) -> Self {
        self.content.push(ContentElement::Text {
            text: _text.to_string(),
            style: _style,
        });
        self
    }

    pub fn image(mut self, _image: ImageData, _position: Point) -> Self {
        self.content.push(ContentElement::Image {
            image: _image,
            position: _position,
        });
        self
    }

    pub fn line(mut self, _start: Point, _end: Point, _style: LineStyle) -> Self {
        self.content.push(ContentElement::Line {
            start: _start,
            end: _end,
            style: _style,
        });
        self
    }

    pub fn rectangle(mut self, _rect: Rect, _style: ShapeStyle) -> Self {
        self.content.push(ContentElement::Rectangle {
            rect: _rect,
            style: _style,
        });
        self
    }

    pub fn table(mut self, _table: TableBuilder) -> Self {
        self.content.push(ContentElement::Table { table: _table });
        self
    }
}

pub enum PageDimension {
    A4,
    Letter,
    Legal,
    Custom(f64, f64),
}

pub struct TextStyle {
    pub font: String,
    pub size: f64,
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

pub struct LineStyle;
pub struct ShapeStyle;
pub struct Color;
pub struct ImageData;
pub struct Point;

pub struct TableBuilder {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub style: TableStyle,
}

pub struct TableStyle;

pub enum ContentElement {
    Text {
        text: String,
        style: TextStyle,
    },
    Image {
        image: ImageData,
        position: Point,
    },
    Line {
        start: Point,
        end: Point,
        style: LineStyle,
    },
    Rectangle {
        rect: Rect,
        style: ShapeStyle,
    },
    Table {
        table: TableBuilder,
    },
}

pub struct DocumentMetadata {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
}
