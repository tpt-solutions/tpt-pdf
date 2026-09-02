use lopdf::{Dictionary, Object, Stream};
use std::io::Write;
use tpt_pdf_core::object::Rect;
use tpt_pdf_core::PdfDocument;

pub struct PdfBuilder {
    document: lopdf::Document,
    pages: Vec<PageBuilder>,
    metadata: DocumentMetadata,
    next_id: u32,
}

impl PdfBuilder {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let doc = lopdf::Document::with_version("1.4");
        Self {
            document: doc,
            pages: Vec::new(),
            metadata: DocumentMetadata::default(),
            next_id: 1,
        }
    }

    pub fn add_page(&mut self, page: PageBuilder) -> &mut Self {
        self.pages.push(page);
        self
    }

    pub fn set_metadata(&mut self, metadata: DocumentMetadata) -> &mut Self {
        self.metadata = metadata;
        self
    }

    pub fn build(mut self) -> crate::PdfResult<PdfDocument> {
        if self.pages.is_empty() {
            return Err(crate::PdfError::Parse(
                "Document must have at least one page".into(),
            ));
        }

        let pages_id = self.next_object_id();
        let catalog_id = self.next_object_id();

        let pages = std::mem::take(&mut self.pages);
        let mut kids = Vec::new();
        for page_builder in pages {
            let page_id = self.next_object_id();
            let content_id = self.next_object_id();
            let content_data = serialize_content(&page_builder.content)?;
            let content_stream = Stream::new(Dictionary::new(), content_data);
            self.document
                .objects
                .insert(content_id, Object::Stream(content_stream));

            let (w, h) = page_dimension_to_size(&page_builder.size);
            let page_dict = vec![
                (b"Type".to_vec(), Object::Name(b"Page".to_vec())),
                (b"Parent".to_vec(), Object::Reference(pages_id)),
                (b"Contents".to_vec(), Object::Reference(content_id)),
                (
                    b"MediaBox".to_vec(),
                    Object::Array(vec![
                        Object::Real(0.0),
                        Object::Real(0.0),
                        Object::Real(w as f32),
                        Object::Real(h as f32),
                    ]),
                ),
            ]
            .into_iter()
            .collect::<Dictionary>();
            self.document
                .objects
                .insert(page_id, Object::Dictionary(page_dict));
            kids.push(Object::Reference(page_id));
        }

        let pages_dict = vec![
            (b"Type".to_vec(), Object::Name(b"Pages".to_vec())),
            (b"Kids".to_vec(), Object::Array(kids)),
            (b"Count".to_vec(), Object::Integer(self.pages.len() as i64)),
        ]
        .into_iter()
        .collect::<Dictionary>();
        self.document
            .objects
            .insert(pages_id, Object::Dictionary(pages_dict));

        let catalog_dict = vec![
            (b"Type".to_vec(), Object::Name(b"Catalog".to_vec())),
            (b"Pages".to_vec(), Object::Reference(pages_id)),
        ]
        .into_iter()
        .collect::<Dictionary>();
        self.document
            .objects
            .insert(catalog_id, Object::Dictionary(catalog_dict));

        if self.metadata.title.is_some()
            || self.metadata.author.is_some()
            || self.metadata.subject.is_some()
        {
            let info_id = self.next_object_id();
            let mut entries = vec![];
            if let Some(ref title) = self.metadata.title {
                entries.push((
                    b"Title".to_vec(),
                    Object::String(title.clone().into(), lopdf::StringFormat::Literal),
                ));
            }
            if let Some(ref author) = self.metadata.author {
                entries.push((
                    b"Author".to_vec(),
                    Object::String(author.clone().into(), lopdf::StringFormat::Literal),
                ));
            }
            if let Some(ref subject) = self.metadata.subject {
                entries.push((
                    b"Subject".to_vec(),
                    Object::String(subject.clone().into(), lopdf::StringFormat::Literal),
                ));
            }
            if let Some(ref keywords) = self.metadata.keywords {
                entries.push((
                    b"Keywords".to_vec(),
                    Object::String(keywords.clone().into(), lopdf::StringFormat::Literal),
                ));
            }
            if let Some(ref creator) = self.metadata.creator {
                entries.push((
                    b"Creator".to_vec(),
                    Object::String(creator.clone().into(), lopdf::StringFormat::Literal),
                ));
            }
            if let Some(ref producer) = self.metadata.producer {
                entries.push((
                    b"Producer".to_vec(),
                    Object::String(producer.clone().into(), lopdf::StringFormat::Literal),
                ));
            }
            let info = entries.into_iter().collect::<Dictionary>();
            self.document
                .objects
                .insert(info_id, Object::Dictionary(info));
            self.document
                .trailer
                .set("Info", Object::Reference(info_id));
        }

        self.document
            .trailer
            .set("Root", Object::Reference(catalog_id));
        self.document.max_id = self.next_id;

        let inner = self.document;
        PdfDocument::from_lopdf(inner)
    }

    fn next_object_id(&mut self) -> (u32, u16) {
        let id = self.next_id;
        self.next_id += 1;
        (id, 0)
    }
}

pub struct PageBuilder {
    pub size: PageDimension,
    pub content: Vec<ContentElement>,
}

impl PageBuilder {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            size: PageDimension::A4,
            content: Vec::new(),
        }
    }

    pub fn size(mut self, size: PageDimension) -> Self {
        self.size = size;
        self
    }

    pub fn text(mut self, text: &str, style: TextStyle) -> Self {
        self.content.push(ContentElement::Text {
            text: text.to_string(),
            style,
        });
        self
    }

    pub fn image(mut self, image: ImageData, position: Point) -> Self {
        self.content.push(ContentElement::Image { image, position });
        self
    }

    pub fn line(mut self, start: Point, end: Point, style: LineStyle) -> Self {
        self.content
            .push(ContentElement::Line { start, end, style });
        self
    }

    pub fn rectangle(mut self, rect: Rect, style: ShapeStyle) -> Self {
        self.content.push(ContentElement::Rectangle { rect, style });
        self
    }

    pub fn table(mut self, table: TableBuilder) -> Self {
        self.content.push(ContentElement::Table { table });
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
pub struct Point {
    pub x: f64,
    pub y: f64,
}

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

impl Default for DocumentMetadata {
    fn default() -> Self {
        Self {
            title: None,
            author: None,
            subject: None,
            keywords: None,
            creator: Some("tpt-pdf-generation".to_string()),
            producer: Some("tpt-pdf".to_string()),
        }
    }
}

fn page_dimension_to_size(dim: &PageDimension) -> (f64, f64) {
    match dim {
        PageDimension::A4 => (595.0, 842.0),
        PageDimension::Letter => (612.0, 792.0),
        PageDimension::Legal => (612.0, 1008.0),
        PageDimension::Custom(w, h) => (*w, *h),
    }
}

fn serialize_content(elements: &[ContentElement]) -> crate::PdfResult<Vec<u8>> {
    let mut buf = Vec::new();
    for element in elements {
        match element {
            ContentElement::Text { text, style } => {
                writeln!(
                    buf,
                    "BT /{} {} Tf 100 700 Td ({}) Tj ET",
                    style.font,
                    style.size,
                    escape_pdf_string(text)
                )?;
            }
            ContentElement::Line { start, end, .. } => {
                writeln!(buf, "{} {} m {} {} l S", start.x, start.y, end.x, end.y)?;
            }
            ContentElement::Rectangle { rect, .. } => {
                writeln!(
                    buf,
                    "{} {} {} {} re S",
                    rect.x1,
                    rect.y1,
                    rect.x2 - rect.x1,
                    rect.y2 - rect.y1
                )?;
            }
            ContentElement::Image { position, .. } => {
                writeln!(buf, "{} {} cm", position.x, position.y)?;
            }
            ContentElement::Table { .. } => {
                writeln!(buf, "% Table rendering not yet implemented")?;
            }
        }
    }
    Ok(buf)
}

fn escape_pdf_string(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}
