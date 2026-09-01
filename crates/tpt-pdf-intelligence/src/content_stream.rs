use tpt_pdf_core::object::Dictionary;

#[derive(Debug, Clone)]
pub struct ContentStream {
    pub operators: Vec<PdfOperator>,
    pub resources: ResourceDictionary,
}

#[derive(Debug, Clone)]
pub enum PdfOperator {
    BeginText,
    EndText,
    SetFontAndSize(FontRef, f64),
    SetTextLeading(f64),
    SetTextMatrix(f64, f64, f64, f64, f64, f64),
    MoveTextPosition(f64, f64),
    ShowText(TextString),
    ShowTextWithPositioning(Vec<TextElement>),
    SetCharacterSpacing(f64),
    SetWordSpacing(f64),
    SetHorizontalScaling(f64),
    SetTextRise(f64),
    SaveState,
    RestoreState,
    ConcatenateMatrix(f64, f64, f64, f64, f64, f64),
    SetLineWidth(f64),
    SetLineCap(LineCap),
    SetLineJoin(LineJoin),
    SetMiterLimit(f64),
    SetLineDashPattern(Vec<f64>, f64),
    SetRenderingIntent(RenderingIntent),
    SetFlatness(f64),
    MoveTo(f64, f64),
    LineTo(f64, f64),
    CurveTo(f64, f64, f64, f64, f64, f64),
    CurveToV(f64, f64, f64, f64),
    CurveToY(f64, f64, f64, f64),
    Rectangle(f64, f64, f64, f64),
    ClosePath,
    Stroke,
    Fill(FillRule),
    FillAndStroke(FillRule),
    EndPath,
    Clip(FillRule),
    EvenOddClip,
    SetFillColorSpace(ColorSpace),
    SetStrokeColorSpace(ColorSpace),
    SetFillColor(Color),
    SetStrokeColor(Color),
    SetFillColorAndStroke(Color, Color),
    Shade(ShadingRef),
    BeginInlineImage,
    InlineImageData(Vec<u8>),
    EndInlineImage,
    DrawXObject(XObjectRef),
    BeginMarkedContent(Tag),
    BeginMarkedContentWithProperties(Tag, Dictionary),
    EndMarkedContent,
}

pub fn parse_content_stream(
    _data: &[u8],
    _resources: &ResourceDictionary,
) -> crate::PdfResult<ContentStream> {
    todo!("Implement content stream parser")
}

#[derive(Debug, Clone)]
pub struct ResourceDictionary {
    pub fonts: std::collections::HashMap<String, FontRef>,
    pub x_objects: std::collections::HashMap<String, XObjectRef>,
    pub color_spaces: std::collections::HashMap<String, ColorSpace>,
    pub properties: std::collections::HashMap<String, PropertiesDict>,
}

#[derive(Debug, Clone)]
pub struct FontRef(pub String);
#[derive(Debug, Clone)]
pub struct XObjectRef(pub String);
#[derive(Debug, Clone)]
pub struct ColorSpace;
#[derive(Debug, Clone)]
pub struct PropertiesDict;
#[derive(Debug, Clone)]
pub struct TextString(pub Vec<u8>);
#[derive(Debug, Clone)]
pub struct TextElement;
#[derive(Debug, Clone)]
pub struct LineCap;
#[derive(Debug, Clone)]
pub struct LineJoin;
#[derive(Debug, Clone)]
pub struct RenderingIntent;
#[derive(Debug, Clone)]
pub struct FillRule;
#[derive(Debug, Clone)]
pub struct Color;
#[derive(Debug, Clone)]
pub struct ShadingRef;
#[derive(Debug, Clone)]
pub struct Tag;
