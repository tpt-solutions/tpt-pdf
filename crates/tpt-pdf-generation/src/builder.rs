use lopdf::{Dictionary, Object, Stream};
use std::collections::HashMap;
use std::io::Write;
use tpt_pdf_core::object::Rect;
use tpt_pdf_core::PdfDocument;

use crate::font_program::{embed_true_type, FontProgram};

#[derive(Default, Clone, Copy, Debug)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Color {
    pub const fn black() -> Self {
        Self {
            r: 0.0,
            g: 0.0,
            b: 0.0,
        }
    }

    pub const fn white() -> Self {
        Self {
            r: 1.0,
            g: 1.0,
            b: 1.0,
        }
    }

    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }
}

pub struct Point {
    pub x: f64,
    pub y: f64,
}

pub struct TextStyle {
    pub font: String,
    pub size: f64,
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: "F1".to_string(),
            size: 12.0,
            color: Color::black(),
            bold: false,
            italic: false,
            underline: false,
        }
    }
}

pub struct LineStyle {
    pub width: f64,
    pub color: Color,
}

impl Default for LineStyle {
    fn default() -> Self {
        Self {
            width: 1.0,
            color: Color::black(),
        }
    }
}

pub struct ShapeStyle {
    pub fill: Option<Color>,
    pub stroke: Option<Color>,
    pub stroke_width: f64,
}

impl Default for ShapeStyle {
    fn default() -> Self {
        Self {
            fill: None,
            stroke: Some(Color::black()),
            stroke_width: 1.0,
        }
    }
}

#[derive(Clone)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub name: String,
}

impl ImageData {
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            rgba,
            name: String::new(),
        }
    }
}

pub struct TableStyle {
    pub border_color: Color,
    pub header_fill: Color,
    pub cell_padding: f64,
    pub font: String,
    pub font_size: f64,
}

impl Default for TableStyle {
    fn default() -> Self {
        Self {
            border_color: Color::black(),
            header_fill: Color {
                r: 0.85,
                g: 0.85,
                b: 0.85,
            },
            cell_padding: 4.0,
            font: "F1".to_string(),
            font_size: 10.0,
        }
    }
}

pub struct TableBuilder {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub style: TableStyle,
    pub position: Point,
    pub column_widths: Option<Vec<f64>>,
    pub row_height: f64,
}

impl TableBuilder {
    pub fn new(headers: Vec<String>, rows: Vec<Vec<String>>) -> Self {
        Self {
            headers,
            rows,
            style: TableStyle::default(),
            position: Point { x: 50.0, y: 750.0 },
            column_widths: None,
            row_height: 20.0,
        }
    }

    pub fn style(mut self, style: TableStyle) -> Self {
        self.style = style;
        self
    }

    pub fn position(mut self, position: Point) -> Self {
        self.position = position;
        self
    }

    pub fn column_widths(mut self, widths: Vec<f64>) -> Self {
        self.column_widths = Some(widths);
        self
    }

    pub fn row_height(mut self, height: f64) -> Self {
        self.row_height = height;
        self
    }
}

pub enum ContentElement {
    Text {
        text: String,
        style: TextStyle,
        position: Point,
    },
    Image {
        image: ImageData,
        position: Point,
        width: f64,
        height: f64,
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

pub struct PageBuilder {
    pub size: PageDimension,
    pub content: Vec<ContentElement>,
    pub default_font: String,
}

impl PageBuilder {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            size: PageDimension::A4,
            content: Vec::new(),
            default_font: "F1".to_string(),
        }
    }

    pub fn size(mut self, size: PageDimension) -> Self {
        self.size = size;
        self
    }

    pub fn default_font(mut self, font: impl Into<String>) -> Self {
        self.default_font = font.into();
        self
    }

    pub fn text_at(mut self, text: &str, style: TextStyle, position: Point) -> Self {
        self.content.push(ContentElement::Text {
            text: text.to_string(),
            style,
            position,
        });
        self
    }

    pub fn text(mut self, text: &str, style: TextStyle) -> Self {
        let mut style = style;
        if style.font.is_empty() {
            style.font = self.default_font.clone();
        }
        self.content.push(ContentElement::Text {
            text: text.to_string(),
            style,
            position: Point { x: 50.0, y: 750.0 },
        });
        self
    }

    pub fn image_at(mut self, image: ImageData, position: Point, width: f64, height: f64) -> Self {
        self.content.push(ContentElement::Image {
            image,
            position,
            width,
            height,
        });
        self
    }

    pub fn image(mut self, image: ImageData, position: Point) -> Self {
        self.content.push(ContentElement::Image {
            image,
            position,
            width: 100.0,
            height: 100.0,
        });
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

fn page_dimension_to_size(dim: &PageDimension) -> (f64, f64) {
    match dim {
        PageDimension::A4 => (595.0, 842.0),
        PageDimension::Letter => (612.0, 792.0),
        PageDimension::Legal => (612.0, 1008.0),
        PageDimension::Custom(w, h) => (*w, *h),
    }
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

pub struct PdfBuilder {
    document: lopdf::Document,
    pages: Vec<PageBuilder>,
    metadata: DocumentMetadata,
    next_id: u32,
    image_counter: u32,
    fonts: Vec<FontDescriptor>,
    /// TrueType fonts to be embedded via the Type0 / CIDFontType2 hierarchy.
    tt_fonts: Vec<(String, FontProgram)>,
}

#[derive(Clone)]
struct FontDescriptor {
    name: String,
    base_font: String,
}

impl PdfBuilder {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let doc = lopdf::Document::with_version("1.7");
        let fonts = vec![FontDescriptor {
            name: "F1".to_string(),
            base_font: "Helvetica".to_string(),
        }];
        Self {
            document: doc,
            pages: Vec::new(),
            metadata: DocumentMetadata::default(),
            next_id: 1,
            image_counter: 0,
            fonts,
            tt_fonts: Vec::new(),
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

    pub fn add_embedded_font(&mut self, name: &str, base_font: &str) {
        if !self.fonts.iter().any(|f| f.name == name) {
            self.fonts.push(FontDescriptor {
                name: name.to_string(),
                base_font: base_font.to_string(),
            });
        }
    }

    /// Register a TrueType font program to be embedded as Type0/CIDFontType2.
    /// The font object graph (Type0 / CIDFont / FontDescriptor / FontFile2 /
    /// ToUnicode CMap) is built by [`crate::embed_true_type`] during `build`.
    /// `name` is the resource key under `/Resources/Font/<name>`.
    pub fn add_embedded_ttf(&mut self, name: impl Into<String>, program: FontProgram) -> &mut Self {
        self.tt_fonts.push((name.into(), program));
        self
    }

    pub fn build(mut self) -> crate::PdfResult<PdfDocument> {
        if self.pages.is_empty() {
            return Err(crate::PdfError::Parse(
                "Document must have at least one page".into(),
            ));
        }

        let fonts = std::mem::take(&mut self.fonts);
        let tt_fonts = std::mem::take(&mut self.tt_fonts);
        // Width sources for text estimates: base-14 AFM tables first, then
        // registered TrueType programs (which take precedence on name clashes).
        let mut text_metrics: HashMap<String, FontWidths> = fonts
            .iter()
            .filter_map(|font| {
                crate::afm::base14_widths(&font.base_font)
                    .map(|table| (font.name.clone(), FontWidths::Standard(table)))
            })
            .collect();
        for (name, program) in &tt_fonts {
            text_metrics.insert(
                name.clone(),
                FontWidths::TrueType(TtMetrics {
                    font_bytes: program.font_bytes.clone(),
                }),
            );
        }
        let mut font_objects = Vec::new();
        for font in &fonts {
            let font_obj_id = self.next_object_id();
            let font_dict = vec![
                (b"Type".to_vec(), Object::Name(b"Font".to_vec())),
                (b"Subtype".to_vec(), Object::Name(b"Type1".to_vec())),
                (
                    b"BaseFont".to_vec(),
                    Object::Name(font.base_font.as_bytes().to_vec()),
                ),
                (
                    b"Encoding".to_vec(),
                    Object::Name(b"WinAnsiEncoding".to_vec()),
                ),
            ]
            .into_iter()
            .collect::<Dictionary>();
            self.document
                .objects
                .insert(font_obj_id, Object::Dictionary(font_dict));
            font_objects.push((font.name.clone(), font_obj_id));
        }

        for (name, program) in &tt_fonts {
            let objs = embed_true_type(&mut self.document, &mut self.next_id, program)?;
            font_objects.push((name.clone(), objs.type0));
        }

        let pages_id = self.next_object_id();
        let catalog_id = self.next_object_id();

        let pages = std::mem::take(&mut self.pages);
        let mut kids = Vec::new();
        for page_builder in pages {
            let page_id = self.next_object_id();
            let content_id = self.next_object_id();

            let mut xobject_dict = Dictionary::new();
            let mut used_fonts: Vec<(String, (u32, u16))> = Vec::new();
            for (name, fid) in &font_objects {
                used_fonts.push((name.clone(), *fid));
            }
            used_fonts.sort_by(|a, b| a.0.cmp(&b.0));

            let page_content_refs = vec![content_id];
            let content_data = serialize_content(
                &page_builder.content,
                &mut xobject_dict,
                &mut self.document,
                &mut self.next_id,
                &mut self.image_counter,
                &text_metrics,
            )?;
            let content_stream = Stream::new(Dictionary::new(), content_data);
            self.document
                .objects
                .insert(content_id, Object::Stream(content_stream));

            let (w, h) = page_dimension_to_size(&page_builder.size);

            let mut font_res_dict = Dictionary::new();
            for (name, fid) in &used_fonts {
                font_res_dict.set(name.as_bytes(), Object::Reference(*fid));
            }

            let mut resources_dict = Dictionary::new();
            resources_dict.set(b"Font", Object::Dictionary(font_res_dict));
            if !xobject_dict.is_empty() {
                resources_dict.set(b"XObject", Object::Dictionary(xobject_dict));
            }

            let mut page_dict = Dictionary::new();
            page_dict.set(b"Type", Object::Name(b"Page".to_vec()));
            page_dict.set(b"Parent", Object::Reference(pages_id));
            page_dict.set(
                b"Contents",
                Object::Array(
                    page_content_refs
                        .into_iter()
                        .map(Object::Reference)
                        .collect(),
                ),
            );
            page_dict.set(
                b"MediaBox",
                Object::Array(vec![
                    Object::Real(0.0),
                    Object::Real(0.0),
                    Object::Real(w as f32),
                    Object::Real(h as f32),
                ]),
            );
            page_dict.set(b"Resources", Object::Dictionary(resources_dict));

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
            || self.metadata.keywords.is_some()
            || self.metadata.creator.is_some()
            || self.metadata.producer.is_some()
        {
            let info_id = self.next_object_id();
            let mut entries: Vec<(Vec<u8>, Object)> = Vec::new();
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

fn escape_pdf_string(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

fn write_color_operator(buf: &mut Vec<u8>, color: &Color) {
    writeln!(buf, "{} {} {} rg", color.r, color.g, color.b).unwrap();
}

fn write_stroke_color_operator(buf: &mut Vec<u8>, color: &Color) {
    writeln!(buf, "{} {} {} RG", color.r, color.g, color.b).unwrap();
}

/// Advance-width source for a font resource, used only to estimate text width.
enum FontWidths {
    /// A registered TrueType font; widths are read from its `hmtx` table.
    TrueType(TtMetrics),
    /// A base-14 font; widths are the AFM table for codes 32..=126.
    Standard(&'static [u16; 95]),
}

impl FontWidths {
    /// Width of `text` at `size` points, or `None` when no table applies.
    fn text_width(&self, text: &str, size: f64) -> Option<f64> {
        match self {
            FontWidths::TrueType(metrics) => metrics.text_width(text, size),
            FontWidths::Standard(table) => {
                // Characters outside 32..=126 use 500 units (0.5 em).
                let total: f64 = text
                    .chars()
                    .map(|c| match u32::from(c) {
                        code @ 32..=126 => f64::from(table[(code - 32) as usize]),
                        _ => 500.0,
                    })
                    .sum();
                Some(total * size / 1000.0)
            }
        }
    }
}

/// Advance-width source for a registered TrueType font. Widths are read
/// from the font's `hmtx` table through ttf-parser.
struct TtMetrics {
    font_bytes: Vec<u8>,
}

impl TtMetrics {
    /// Width of `text` at `size` points, or `None` if the font cannot be parsed.
    fn text_width(&self, text: &str, size: f64) -> Option<f64> {
        let face = ttf_parser::Face::parse(&self.font_bytes, 0).ok()?;
        let units_per_em = f64::from(face.units_per_em());
        if units_per_em <= 0.0 {
            return None;
        }
        let total: f64 = text
            .chars()
            .map(|c| {
                let glyph = face.glyph_index(c).unwrap_or(ttf_parser::GlyphId(0));
                f64::from(face.glyph_hor_advance(glyph).unwrap_or(0))
            })
            .sum();
        Some(total * size / units_per_em)
    }
}

fn serialize_content(
    elements: &[ContentElement],
    xobjects: &mut Dictionary,
    doc: &mut lopdf::Document,
    next_id: &mut u32,
    image_counter: &mut u32,
    text_metrics: &HashMap<String, FontWidths>,
) -> crate::PdfResult<Vec<u8>> {
    let mut buf = Vec::new();
    for element in elements {
        match element {
            ContentElement::Text {
                text,
                style,
                position,
            } => {
                write_color_operator(&mut buf, &style.color);
                writeln!(
                    buf,
                    "BT /{} {} Tf {} {} Td ({}) Tj ET",
                    style.font,
                    style.size,
                    position.x,
                    position.y,
                    escape_pdf_string(text)
                )?;
                if style.underline {
                    let metrics = text_metrics.get(&style.font);
                    let w = approximate_text_width(text, style.size, metrics);
                    let y = position.y - 2.0;
                    writeln!(buf, "{} {} m {} {} l S", position.x, y, position.x + w, y)?;
                }
            }
            ContentElement::Line { start, end, style } => {
                write_stroke_color_operator(&mut buf, &style.color);
                writeln!(buf, "{} w", style.width)?;
                writeln!(buf, "{} {} m {} {} l S", start.x, start.y, end.x, end.y)?;
            }
            ContentElement::Rectangle { rect, style } => {
                if let Some(fill) = &style.fill {
                    write_color_operator(&mut buf, fill);
                }
                if let Some(stroke) = &style.stroke {
                    write_stroke_color_operator(&mut buf, stroke);
                    writeln!(buf, "{} w", style.stroke_width)?;
                }
                let op = match (style.fill.is_some(), style.stroke.is_some()) {
                    (true, true) => "B",
                    (true, false) => "f",
                    (false, true) => "S",
                    (false, false) => "n",
                };
                writeln!(
                    buf,
                    "{} {} {} {} re {}",
                    rect.x1,
                    rect.y1,
                    rect.x2 - rect.x1,
                    rect.y2 - rect.y1,
                    op
                )?;
            }
            ContentElement::Image {
                image,
                position,
                width,
                height,
            } => {
                let name = format!("Im{}", *image_counter);
                *image_counter += 1;
                let img_id = (*next_id, 0);
                *next_id += 1;
                let compressed = miniz_oxide::deflate::compress_to_vec(
                    &premultiply_rgba(&image.rgba, image.width, image.height),
                    6,
                );
                let mut img_dict = Dictionary::new();
                img_dict.set(b"Type", Object::Name(b"XObject".to_vec()));
                img_dict.set(b"Subtype", Object::Name(b"Image".to_vec()));
                img_dict.set(b"Width", Object::Integer(image.width as i64));
                img_dict.set(b"Height", Object::Integer(image.height as i64));
                img_dict.set(b"ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
                img_dict.set(b"BitsPerComponent", Object::Integer(8));
                img_dict.set(b"Filter", Object::Name(b"FlateDecode".to_vec()));
                let img_stream = Stream::new(img_dict, compressed);
                doc.objects.insert(img_id, Object::Stream(img_stream));
                xobjects.set(name.as_bytes(), Object::Reference(img_id));
                writeln!(
                    buf,
                    "q {} 0 0 {} {} {} cm /{} Do Q",
                    width, height, position.x, position.y, name
                )?;
            }
            ContentElement::Table { table } => {
                render_table(&mut buf, table)?;
            }
        }
    }
    Ok(buf)
}

fn render_table(buf: &mut Vec<u8>, table: &TableBuilder) -> crate::PdfResult<()> {
    let ncols = table.headers.len();
    if ncols == 0 {
        return Ok(());
    }
    let widths: Vec<f64> = match &table.column_widths {
        Some(w) => w.clone(),
        None => vec![80.0; ncols],
    };
    if widths.len() != ncols {
        return Err(crate::PdfError::Generation(
            "column widths length must match headers length".into(),
        ));
    }

    let total_width: f64 = widths.iter().sum();
    let x = table.position.x;
    let mut y = table.position.y;
    let pad = table.style.cell_padding;

    write_stroke_color_operator(buf, &table.style.border_color);
    writeln!(buf, "0.5 w")?;

    if !table.headers.is_empty() {
        write_color_operator(buf, &table.style.header_fill);
        writeln!(
            buf,
            "{} {} {} {} re f",
            x,
            y - table.row_height,
            total_width,
            table.row_height
        )?;
        writeln!(
            buf,
            "{} {} {} {} re S",
            x,
            y - table.row_height,
            total_width,
            table.row_height
        )?;

        write_color_operator(buf, &Color::black());
        let mut cx = x + pad;
        for (i, header) in table.headers.iter().enumerate() {
            writeln!(
                buf,
                "BT /{} {} Tf {} {} Td ({}) Tj ET",
                table.style.font,
                table.style.font_size,
                cx,
                y - table.row_height + pad,
                escape_pdf_string(header)
            )?;
            cx += widths[i];
        }
        y -= table.row_height;
    }

    for row in &table.rows {
        if row.len() != ncols {
            return Err(crate::PdfError::Generation(
                "table row column count must match headers".into(),
            ));
        }
        writeln!(
            buf,
            "{} {} {} {} re S",
            x,
            y - table.row_height,
            total_width,
            table.row_height
        )?;
        write_color_operator(buf, &Color::black());
        let mut cx = x + pad;
        for (i, cell) in row.iter().enumerate() {
            writeln!(
                buf,
                "BT /{} {} Tf {} {} Td ({}) Tj ET",
                table.style.font,
                table.style.font_size,
                cx,
                y - table.row_height + pad,
                escape_pdf_string(cell)
            )?;
            cx += widths[i];
        }
        let mut lx = x;
        for &w in &widths {
            writeln!(buf, "{} {} m {} {} l S", lx, y, lx, y - table.row_height)?;
            lx += w;
        }
        writeln!(buf, "{} {} m {} {} l S", lx, y, lx, y - table.row_height)?;
        y -= table.row_height;
    }

    Ok(())
}

/// Width of `text` at `size` points. Uses the real advance widths when the
/// font program is registered with [`PdfBuilder::add_embedded_ttf`], and the
/// AFM tables in `afm.rs` for Helvetica, Times-Roman and Courier. Other fonts
/// fall back to a flat 0.5 em per character estimate.
fn approximate_text_width(text: &str, size: f64, metrics: Option<&FontWidths>) -> f64 {
    if let Some(width) = metrics.and_then(|m| m.text_width(text, size)) {
        return width;
    }
    text.chars().count() as f64 * size * 0.5
}

fn premultiply_rgba(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    let pixels = (width as usize) * (height as usize);
    for i in 0..pixels {
        let base = i * 4;
        if base + 3 >= rgba.len() {
            break;
        }
        let r = rgba[base];
        let g = rgba[base + 1];
        let b = rgba[base + 2];
        let a = rgba[base + 3];
        out.push(r);
        out.push(g);
        out.push(b);
        out.push(a);
    }
    out
}

#[cfg(test)]
mod metrics_tests {
    use super::*;

    fn system_font() -> Option<Vec<u8>> {
        [
            "C:/Windows/Fonts/arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        ]
        .iter()
        .find_map(|p| std::fs::read(p).ok())
    }

    #[test]
    fn registered_font_widths_come_from_hmtx() {
        let Some(font_bytes) = system_font() else {
            eprintln!("skipping: no system TrueType font");
            return;
        };
        let metrics = TtMetrics { font_bytes };
        let narrow = metrics.text_width("i", 10.0).expect("parse font");
        let wide = metrics.text_width("M", 10.0).expect("parse font");
        assert!(narrow > 0.0 && wide > narrow, "i={narrow} M={wide}");
        // The estimate path is only used when no metrics are registered.
        assert_eq!(approximate_text_width("ab", 10.0, None), 10.0);
        let registered = FontWidths::TrueType(metrics);
        assert_eq!(
            approximate_text_width("M", 10.0, Some(&registered)),
            wide,
            "registered metrics take precedence"
        );
    }

    #[test]
    fn base14_widths_use_afm_tables() {
        let helvetica = FontWidths::Standard(crate::afm::base14_widths("Helvetica").unwrap());
        // 'i' is 222/1000 em in Helvetica: 2.22 pt at 10 pt.
        assert!((approximate_text_width("i", 10.0, Some(&helvetica)) - 2.22).abs() < 1e-9);
        let times = FontWidths::Standard(crate::afm::base14_widths("Times-Roman").unwrap());
        // 'M' is 889/1000 em in Times-Roman.
        assert!((approximate_text_width("M", 10.0, Some(&times)) - 8.89).abs() < 1e-9);
        // Courier is 600 units for every glyph.
        let courier = FontWidths::Standard(crate::afm::base14_widths("Courier").unwrap());
        assert!((approximate_text_width("iM", 10.0, Some(&courier)) - 12.0).abs() < 1e-9);
    }
}
