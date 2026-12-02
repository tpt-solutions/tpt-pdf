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
    SetTextRenderingMode(i64),
    SaveState,
    RestoreState,
    ConcatenateMatrix(f64, f64, f64, f64, f64, f64),
    SetLineWidth(f64),
    SetLineCap(LineCap),
    SetLineJoin(LineJoin),
    SetMiterLimit(f64),
    SetLineDashPattern(f64),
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
    SetFillGray(f64),
    SetStrokeGray(f64),
    SetFillRGB(f64, f64, f64),
    SetStrokeRGB(f64, f64, f64),
    SetFillCMYK(f64, f64, f64, f64),
    SetStrokeCMYK(f64, f64, f64, f64),
    SetFillColor(Color),
    SetStrokeColor(Color),
    SetFillColorAndStroke(Color, Color),
    Shade(ShadingRef),
    BeginInlineImage,
    InlineImageData(Vec<u8>),
    EndInlineImage,
    DrawXObject(XObjectRef),
    BeginMarkedContent(Tag),
    BeginMarkedContentWithProperties(Tag, PropertyList),
    EndMarkedContent,
}

/// Parses a content stream. Input is raw bytes: PDF content streams are not
/// required to be UTF-8, and literal strings carry arbitrary glyph codes.
pub fn parse_content_stream(data: &[u8]) -> crate::PdfResult<ContentStream> {
    let tokens = Lexer::new(data).tokens();
    let operators = parse_tokens(tokens)?;
    Ok(ContentStream {
        operators,
        resources: ResourceDictionary {
            fonts: std::collections::HashMap::new(),
            x_objects: std::collections::HashMap::new(),
            color_spaces: std::collections::HashMap::new(),
            properties: std::collections::HashMap::new(),
        },
    })
}

#[derive(Debug, Clone)]
pub enum Token {
    Number(f64),
    /// Literal or hexadecimal string, decoded to raw bytes.
    String(Vec<u8>),
    /// Name object, with `#xx` escapes resolved. Non-UTF-8 bytes are replaced.
    Name(String),
    Operator(String),
    Array(Vec<Token>),
    /// Inline dictionary (`<< ... >>`). The body is kept as raw text and is
    /// not parsed further.
    Dict(String),
}

/// Maximum nesting of arrays. Deeper `[` are treated as operators so that
/// hostile input cannot exhaust the stack.
const MAX_ARRAY_DEPTH: usize = 128;

fn is_pdf_whitespace(b: u8) -> bool {
    matches!(b, 0x00 | b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

fn is_delimiter(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

/// Byte-oriented lexer for content streams (PDF 32000-1:2008 7.2 and 7.3).
struct Lexer<'a> {
    data: &'a [u8],
    pos: usize,
    array_depth: usize,
}

impl<'a> Lexer<'a> {
    fn new(data: &'a [u8]) -> Self {
        Lexer {
            data,
            pos: 0,
            array_depth: 0,
        }
    }

    fn tokens(mut self) -> Vec<Token> {
        let mut out = Vec::new();
        while let Some(tok) = self.next_token() {
            out.push(tok);
        }
        out
    }

    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.data.get(self.pos + offset).copied()
    }

    fn next_byte(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    /// Returns the next token, or `None` at end of input.
    fn next_token(&mut self) -> Option<Token> {
        loop {
            let b = self.peek()?;
            match b {
                _ if is_pdf_whitespace(b) => self.pos += 1,
                b'%' => {
                    while let Some(c) = self.next_byte() {
                        if c == b'\n' || c == b'\r' {
                            break;
                        }
                    }
                }
                b'(' => return Some(Token::String(self.read_literal_string())),
                b'<' if self.peek_at(1) == Some(b'<') => {
                    self.pos += 2;
                    return Some(Token::Dict(self.read_dict_body()));
                }
                b'<' => {
                    self.pos += 1;
                    return Some(Token::String(self.read_hex_string()));
                }
                b'[' => {
                    self.pos += 1;
                    if self.array_depth >= MAX_ARRAY_DEPTH {
                        return Some(Token::Operator("[".to_string()));
                    }
                    self.array_depth += 1;
                    let items = self.read_array();
                    self.array_depth -= 1;
                    return Some(Token::Array(items));
                }
                b'/' => {
                    self.pos += 1;
                    return Some(Token::Name(self.read_name()));
                }
                _ if is_delimiter(b) => {
                    self.pos += 1;
                    return Some(Token::Operator((b as char).to_string()));
                }
                _ => return Some(self.read_regular()),
            }
        }
    }

    /// Reads a number or an operator keyword. Called only when the next byte
    /// is a regular character, so it always consumes input.
    fn read_regular(&mut self) -> Token {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if is_pdf_whitespace(b) || is_delimiter(b) {
                break;
            }
            self.pos += 1;
        }
        let text = String::from_utf8_lossy(&self.data[start..self.pos]);
        // Rust also parses "inf" and "NaN"; restrict numbers to PDF syntax.
        let numeric = text
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.'));
        match text.parse::<f64>() {
            Ok(n) if numeric => Token::Number(n),
            _ => Token::Operator(text.into_owned()),
        }
    }

    fn read_name(&mut self) -> String {
        let mut bytes = Vec::new();
        while let Some(b) = self.peek() {
            if is_pdf_whitespace(b) || is_delimiter(b) {
                break;
            }
            self.pos += 1;
            if b == b'#' {
                let hi = self.peek().filter(|c| c.is_ascii_hexdigit());
                let lo = self.peek_at(1).filter(|c| c.is_ascii_hexdigit());
                if let (Some(hi), Some(lo)) = (hi, lo) {
                    bytes.push((hex_value(hi) << 4) | hex_value(lo));
                    self.pos += 2;
                    continue;
                }
            }
            bytes.push(b);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn read_array(&mut self) -> Vec<Token> {
        let mut items = Vec::new();
        while let Some(tok) = self.next_token() {
            if matches!(&tok, Token::Operator(op) if op == "]") {
                break;
            }
            items.push(tok);
        }
        items
    }

    /// Reads a literal string; the opening `(` is still pending. Handles
    /// balanced parentheses, the escapes of PDF 32000-1 7.3.4.2 (`\n \r \t
    /// \b \f \( \) \\`, one to three digit octal `\ddd`, and line
    /// continuation), and drops the backslash before any other character.
    fn read_literal_string(&mut self) -> Vec<u8> {
        self.pos += 1;
        let mut out = Vec::new();
        let mut depth = 1usize;
        while let Some(b) = self.next_byte() {
            match b {
                b'(' => {
                    depth += 1;
                    out.push(b);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(b);
                }
                b'\\' => {
                    let Some(e) = self.next_byte() else { break };
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0C),
                        b'0'..=b'7' => {
                            let mut value = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        value = value * 8 + u32::from(d - b'0');
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            // Values above 255 overflow; only the low byte is kept.
                            out.push((value & 0xFF) as u8);
                        }
                        b'\r' => {
                            // Line continuation; CR, CRLF and LF are all skipped.
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                }
                _ => out.push(b),
            }
        }
        out
    }

    /// Reads a hexadecimal string; the opening `<` has been consumed.
    /// Whitespace is ignored and an odd final digit is padded with 0.
    fn read_hex_string(&mut self) -> Vec<u8> {
        let mut digits = Vec::new();
        while let Some(b) = self.next_byte() {
            if b == b'>' {
                break;
            }
            if !is_pdf_whitespace(b) {
                digits.push(b);
            }
        }
        digits
            .chunks(2)
            .map(|pair| {
                let hi = hex_value(pair[0]);
                let lo = pair.get(1).map_or(0, |&c| hex_value(c));
                (hi << 4) | lo
            })
            .collect()
    }

    /// Reads the body of an inline dictionary; the opening `<<` has been
    /// consumed. Nested `<<`/`>>` pairs are balanced.
    fn read_dict_body(&mut self) -> String {
        let start = self.pos;
        let mut depth = 1usize;
        while let Some(b) = self.peek() {
            if b == b'<' && self.peek_at(1) == Some(b'<') {
                depth += 1;
                self.pos += 2;
            } else if b == b'>' && self.peek_at(1) == Some(b'>') {
                depth -= 1;
                if depth == 0 {
                    let body = String::from_utf8_lossy(&self.data[start..self.pos]).into_owned();
                    self.pos += 2;
                    return body;
                }
                self.pos += 2;
            } else {
                self.pos += 1;
            }
        }
        String::from_utf8_lossy(&self.data[start..]).into_owned()
    }
}

fn hex_value(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'A'..=b'F' => c - b'A' + 10,
        b'a'..=b'f' => c - b'a' + 10,
        _ => 0,
    }
}

fn parse_tj_array(arr: &[Token]) -> Vec<TextElement> {
    let mut flat: Vec<Token> = Vec::new();
    flatten_array(arr, &mut flat);

    let mut out: Vec<TextElement> = Vec::new();
    let mut pending_adjust: Option<f64> = None;
    for tok in flat {
        match tok {
            Token::String(data) => {
                out.push(TextElement {
                    text: data,
                    adjustment: pending_adjust.take().unwrap_or(0.0),
                });
            }
            Token::Number(n) => {
                if let Some(last) = out.last_mut() {
                    last.adjustment = n;
                } else {
                    pending_adjust = Some(n);
                }
            }
            _ => {}
        }
    }
    out
}

fn flatten_array(arr: &[Token], out: &mut Vec<Token>) {
    for tok in arr {
        match tok {
            Token::Array(inner) => flatten_array(inner, out),
            other => out.push(other.clone()),
        }
    }
}

fn parse_tokens(tokens: Vec<Token>) -> crate::PdfResult<Vec<PdfOperator>> {
    use Token::*;
    let mut ops = Vec::new();
    let mut stack: Vec<Token> = Vec::new();
    for token in tokens {
        match token {
            Operator(name) => {
                match name.as_str() {
                    "BT" => ops.push(PdfOperator::BeginText),
                    "ET" => ops.push(PdfOperator::EndText),
                    "Tf" => {
                        if let (Some(Number(size)), Some(Name(font))) = (stack.pop(), stack.pop()) {
                            ops.push(PdfOperator::SetFontAndSize(FontRef(font), size));
                        }
                    }
                    "TL" => {
                        if let Some(Number(leading)) = stack.pop() {
                            ops.push(PdfOperator::SetTextLeading(leading));
                        }
                    }
                    "Tm" => {
                        if let (
                            Some(Number(f)),
                            Some(Number(e)),
                            Some(Number(d)),
                            Some(Number(c)),
                            Some(Number(b)),
                            Some(Number(a)),
                        ) = (
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                        ) {
                            ops.push(PdfOperator::SetTextMatrix(a, b, c, d, e, f));
                        }
                    }
                    "Td" => {
                        if let (Some(Number(ty)), Some(Number(tx))) = (stack.pop(), stack.pop()) {
                            ops.push(PdfOperator::MoveTextPosition(tx, ty));
                        }
                    }
                    "Tj" => {
                        if let Some(String(data)) = stack.pop() {
                            ops.push(PdfOperator::ShowText(TextString(data)));
                        }
                    }
                    "TJ" => {
                        if let Some(Token::Array(arr)) = stack.pop() {
                            let elements = parse_tj_array(&arr);
                            ops.push(PdfOperator::ShowTextWithPositioning(elements));
                        }
                    }
                    "Tc" => {
                        if let Some(Number(spacing)) = stack.pop() {
                            ops.push(PdfOperator::SetCharacterSpacing(spacing));
                        }
                    }
                    "Tw" => {
                        if let Some(Number(spacing)) = stack.pop() {
                            ops.push(PdfOperator::SetWordSpacing(spacing));
                        }
                    }
                    "Th" => {
                        if let Some(Number(scale)) = stack.pop() {
                            ops.push(PdfOperator::SetHorizontalScaling(scale));
                        }
                    }
                    "Ts" => {
                        if let Some(Number(rise)) = stack.pop() {
                            ops.push(PdfOperator::SetTextRise(rise));
                        }
                    }
                    "Tr" => {
                        if let Some(Number(mode)) = stack.pop() {
                            ops.push(PdfOperator::SetTextRenderingMode(mode as i64));
                        }
                    }
                    "q" => ops.push(PdfOperator::SaveState),
                    "Q" => ops.push(PdfOperator::RestoreState),
                    "cm" => {
                        if let (
                            Some(Number(f)),
                            Some(Number(e)),
                            Some(Number(d)),
                            Some(Number(c)),
                            Some(Number(b)),
                            Some(Number(a)),
                        ) = (
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                        ) {
                            ops.push(PdfOperator::ConcatenateMatrix(a, b, c, d, e, f));
                        }
                    }
                    "w" => {
                        if let Some(Number(width)) = stack.pop() {
                            ops.push(PdfOperator::SetLineWidth(width));
                        }
                    }
                    "J" => {
                        if let Some(Number(cap)) = stack.pop() {
                            ops.push(PdfOperator::SetLineCap(LineCap(cap as i32)));
                        }
                    }
                    "j" => {
                        if let Some(Number(join)) = stack.pop() {
                            ops.push(PdfOperator::SetLineJoin(LineJoin(join as i32)));
                        }
                    }
                    "M" => {
                        if let Some(Number(limit)) = stack.pop() {
                            ops.push(PdfOperator::SetMiterLimit(limit));
                        }
                    }
                    "d" => {
                        if let Some(Number(phase)) = stack.pop() {
                            ops.push(PdfOperator::SetLineDashPattern(phase));
                        }
                    }
                    "ri" => {
                        if let Some(Name(intent)) = stack.pop() {
                            ops.push(PdfOperator::SetRenderingIntent(RenderingIntent(intent)));
                        }
                    }
                    "i" => {
                        if let Some(Number(flatness)) = stack.pop() {
                            ops.push(PdfOperator::SetFlatness(flatness));
                        }
                    }
                    "m" => {
                        if let (Some(Number(y)), Some(Number(x))) = (stack.pop(), stack.pop()) {
                            ops.push(PdfOperator::MoveTo(x, y));
                        }
                    }
                    "l" => {
                        if let (Some(Number(y)), Some(Number(x))) = (stack.pop(), stack.pop()) {
                            ops.push(PdfOperator::LineTo(x, y));
                        }
                    }
                    "c" => {
                        if let (
                            Some(Number(y3)),
                            Some(Number(x3)),
                            Some(Number(y2)),
                            Some(Number(x2)),
                            Some(Number(y1)),
                            Some(Number(x1)),
                        ) = (
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                            stack.pop(),
                        ) {
                            ops.push(PdfOperator::CurveTo(x1, y1, x2, y2, x3, y3));
                        }
                    }
                    "v" => {
                        if let (
                            Some(Number(y2)),
                            Some(Number(x2)),
                            Some(Number(y1)),
                            Some(Number(x1)),
                        ) = (stack.pop(), stack.pop(), stack.pop(), stack.pop())
                        {
                            ops.push(PdfOperator::CurveToV(x1, y1, x2, y2));
                        }
                    }
                    "y" => {
                        if let (
                            Some(Number(y2)),
                            Some(Number(x2)),
                            Some(Number(y1)),
                            Some(Number(x1)),
                        ) = (stack.pop(), stack.pop(), stack.pop(), stack.pop())
                        {
                            ops.push(PdfOperator::CurveToY(x1, y1, x2, y2));
                        }
                    }
                    "re" => {
                        if let (
                            Some(Number(h)),
                            Some(Number(w)),
                            Some(Number(y)),
                            Some(Number(x)),
                        ) = (stack.pop(), stack.pop(), stack.pop(), stack.pop())
                        {
                            ops.push(PdfOperator::Rectangle(x, y, w, h));
                        }
                    }
                    "S" => ops.push(PdfOperator::Stroke),
                    "f" => ops.push(PdfOperator::Fill(FillRule::non_zero())),
                    "F" => ops.push(PdfOperator::Fill(FillRule::non_zero())),
                    "f*" => ops.push(PdfOperator::Fill(FillRule::even_odd())),
                    "B" => ops.push(PdfOperator::FillAndStroke(FillRule::non_zero())),
                    "B*" => ops.push(PdfOperator::FillAndStroke(FillRule::even_odd())),
                    "n" => ops.push(PdfOperator::EndPath),
                    "W" => ops.push(PdfOperator::Clip(FillRule::non_zero())),
                    "W*" => ops.push(PdfOperator::EvenOddClip),
                    "cs" => {
                        if let Some(Name(cs)) = stack.pop() {
                            ops.push(PdfOperator::SetFillColorSpace(ColorSpace(cs)));
                        }
                    }
                    "CS" => {
                        if let Some(Name(cs)) = stack.pop() {
                            ops.push(PdfOperator::SetStrokeColorSpace(ColorSpace(cs)));
                        }
                    }
                    "g" => {
                        if let Some(Number(gray)) = stack.pop() {
                            ops.push(PdfOperator::SetFillGray(gray));
                        }
                    }
                    "G" => {
                        if let Some(Number(gray)) = stack.pop() {
                            ops.push(PdfOperator::SetStrokeGray(gray));
                        }
                    }
                    "rg" => {
                        if let (Some(Number(b)), Some(Number(g)), Some(Number(r))) =
                            (stack.pop(), stack.pop(), stack.pop())
                        {
                            ops.push(PdfOperator::SetFillRGB(r, g, b));
                        }
                    }
                    "RG" => {
                        if let (Some(Number(b)), Some(Number(g)), Some(Number(r))) =
                            (stack.pop(), stack.pop(), stack.pop())
                        {
                            ops.push(PdfOperator::SetStrokeRGB(r, g, b));
                        }
                    }
                    "k" => {
                        if let (
                            Some(Number(k)),
                            Some(Number(y)),
                            Some(Number(m)),
                            Some(Number(c)),
                        ) = (stack.pop(), stack.pop(), stack.pop(), stack.pop())
                        {
                            ops.push(PdfOperator::SetFillCMYK(c, m, y, k));
                        }
                    }
                    "K" => {
                        if let (
                            Some(Number(k)),
                            Some(Number(y)),
                            Some(Number(m)),
                            Some(Number(c)),
                        ) = (stack.pop(), stack.pop(), stack.pop(), stack.pop())
                        {
                            ops.push(PdfOperator::SetStrokeCMYK(c, m, y, k));
                        }
                    }
                    "sc" | "scn" | "SC" | "SCN" => {
                        let mut pattern_name = None;
                        if matches!(stack.last(), Some(Name(_))) {
                            if let Some(Name(n)) = stack.pop() {
                                pattern_name = Some(n);
                            }
                        }
                        let components = stack
                            .drain(..)
                            .filter_map(|tok| match tok {
                                Number(n) => Some(n),
                                _ => None,
                            })
                            .collect();
                        let color = Color {
                            components,
                            pattern_name,
                        };
                        if name.as_str() == "sc" || name.as_str() == "scn" {
                            ops.push(PdfOperator::SetFillColor(color));
                        } else {
                            ops.push(PdfOperator::SetStrokeColor(color));
                        }
                    }
                    "sh" => {
                        if let Some(Name(name)) = stack.pop() {
                            ops.push(PdfOperator::Shade(ShadingRef(name)));
                        }
                    }
                    "BI" => ops.push(PdfOperator::BeginInlineImage),
                    "ID" => {
                        if let Some(String(data)) = stack.pop() {
                            ops.push(PdfOperator::InlineImageData(data));
                        }
                    }
                    "EI" => ops.push(PdfOperator::EndInlineImage),
                    "Do" => {
                        if let Some(Name(name)) = stack.pop() {
                            ops.push(PdfOperator::DrawXObject(XObjectRef(name)));
                        }
                    }
                    "BMC" => {
                        if let Some(Token::Name(tag)) = stack.pop() {
                            ops.push(PdfOperator::BeginMarkedContent(Tag(tag)));
                        }
                    }
                    "BDC" => {
                        // Operands are `tag properties`; the properties operand is on top.
                        let props = match stack.pop() {
                            Some(Token::Name(n)) => Some(PropertyList::Name(n)),
                            Some(Token::Dict(d)) => Some(PropertyList::Inline(d)),
                            _ => None,
                        };
                        if let (Some(props), Some(Token::Name(tag))) = (props, stack.pop()) {
                            ops.push(PdfOperator::BeginMarkedContentWithProperties(
                                Tag(tag),
                                props,
                            ));
                        }
                    }
                    "EMC" => ops.push(PdfOperator::EndMarkedContent),
                    _ => {}
                }
                stack.clear();
            }
            token => {
                stack.push(token);
            }
        }
    }
    Ok(ops)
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
pub struct ColorSpace(pub String);
#[derive(Debug, Clone)]
pub struct PropertiesDict;
#[derive(Debug, Clone)]
pub struct TextString(pub Vec<u8>);
#[derive(Debug, Clone)]
pub struct TextElement {
    pub text: Vec<u8>,
    pub adjustment: f64,
}
#[derive(Debug, Clone)]
pub struct LineCap(pub i32);
#[derive(Debug, Clone)]
pub struct LineJoin(pub i32);
#[derive(Debug, Clone)]
pub struct RenderingIntent(pub String);
#[derive(Debug, Clone)]
pub struct FillRule(pub String);
#[derive(Debug, Clone)]
pub struct Color {
    pub components: Vec<f64>,
    pub pattern_name: Option<String>,
}
#[derive(Debug, Clone)]
pub struct ShadingRef(pub String);
#[derive(Debug, Clone)]
pub struct Tag(pub String);
/// Operand of `BDC`: either a property-list name, resolved by the caller
/// through the page's `/Properties` resources, or an inline dictionary body
/// (raw text, not parsed).
#[derive(Debug, Clone)]
pub enum PropertyList {
    Name(String),
    Inline(String),
}

impl FillRule {
    pub fn non_zero() -> Self {
        Self("NonZero".to_string())
    }
    pub fn even_odd() -> Self {
        Self("EvenOdd".to_string())
    }
}

impl std::fmt::Display for FillRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::fmt::Display for LineCap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::fmt::Display for LineJoin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
