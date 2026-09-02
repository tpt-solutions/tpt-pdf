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
    BeginMarkedContentWithProperties(Tag, Dictionary),
    EndMarkedContent,
}

pub fn parse_content_stream(data: &[u8]) -> crate::PdfResult<ContentStream> {
    let text = std::str::from_utf8(data)
        .map_err(|e| crate::PdfError::Parse(format!("Invalid UTF-8 in content stream: {}", e)))?;
    let tokens = tokenize(text)?;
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
    String(Vec<u8>),
    Name(String),
    Operator(String),
    Array(Vec<Token>),
}

fn tokenize(text: &str) -> crate::PdfResult<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&ch) = chars.peek() {
        match ch {
            ' ' | '\t' | '\n' | '\r' | '\0' => {
                chars.next();
            }
            '%' => {
                chars.next();
                while let Some(&c) = chars.peek() {
                    if c == '\n' || c == '\r' {
                        break;
                    }
                    chars.next();
                }
            }
            '(' => {
                let s = read_literal_string(&mut chars)?;
                tokens.push(Token::String(s));
            }
            '<' => {
                let mut probe = chars.clone();
                probe.next();
                if probe.peek() == Some(&'<') {
                    chars.next();
                    chars.next();
                    let mut dict_text = String::new();
                    let mut depth = 1;
                    while let Some(&c) = chars.peek() {
                        if c == '<' && depth == 1 {
                            depth += 1;
                            chars.next();
                        } else if c == '>' && depth == 2 {
                            chars.next();
                            if chars.peek() == Some(&'>') {
                                chars.next();
                                break;
                            }
                        } else {
                            dict_text.push(c);
                            chars.next();
                        }
                    }
                    tokens.push(Token::Name(format!("<<{}", dict_text)));
                } else {
                    chars.next();
                    let mut hex = String::new();
                    while let Some(&c) = chars.peek() {
                        if c == '>' {
                            chars.next();
                            break;
                        }
                        if !c.is_whitespace() {
                            hex.push(c);
                        }
                        chars.next();
                    }
                    let decoded = decode_hex(&hex)?;
                    tokens.push(Token::String(decoded));
                }
            }
            '[' => {
                chars.next();
                let arr = read_array(&mut chars)?;
                tokens.push(Token::Array(arr));
            }
            ']' => {
                chars.next();
                tokens.push(Token::Operator("]".to_string()));
            }
            '/' => {
                chars.next();
                let mut name = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || is_delimiter(c) {
                        break;
                    }
                    name.push(c);
                    chars.next();
                }
                tokens.push(Token::Name(name));
            }
            c if is_delimiter(c) => {
                chars.next();
                tokens.push(Token::Operator(c.to_string()));
            }
            _ => {
                let token = read_token(&mut chars)?;
                tokens.push(token);
            }
        }
    }
    Ok(tokens)
}

fn read_token(chars: &mut std::iter::Peekable<std::str::Chars>) -> crate::PdfResult<Token> {
    let mut num_str = String::new();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() || is_delimiter(c) {
            break;
        }
        num_str.push(c);
        chars.next();
    }
    if let Ok(n) = num_str.parse::<i64>() {
        Ok(Token::Number(n as f64))
    } else if let Ok(n) = num_str.parse::<f64>() {
        Ok(Token::Number(n))
    } else {
        Ok(Token::Operator(num_str))
    }
}

fn read_array(chars: &mut std::iter::Peekable<std::str::Chars>) -> crate::PdfResult<Vec<Token>> {
    let mut arr = Vec::new();
    let mut depth = 1;
    while depth > 0 {
        match chars.peek().copied() {
            Some(']') => {
                chars.next();
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Some('[') => {
                chars.next();
                let inner = read_array(chars)?;
                arr.push(Token::Array(inner));
            }
            Some(c) if c.is_whitespace() => {
                chars.next();
            }
            Some('(') => {
                let s = read_literal_string(chars)?;
                arr.push(Token::String(s));
            }
            Some('<') => {
                let next = chars.clone();
                let mut probe = next;
                probe.next();
                if probe.peek() == Some(&'<') {
                    let mut dict_text = String::new();
                    let mut d = 1;
                    chars.next();
                    chars.next();
                    while let Some(&c) = chars.peek() {
                        if c == '<' && d == 1 {
                            d += 1;
                            chars.next();
                        } else if c == '>' && d == 2 {
                            chars.next();
                            if chars.peek() == Some(&'>') {
                                chars.next();
                                break;
                            }
                        } else {
                            dict_text.push(c);
                            chars.next();
                        }
                    }
                    arr.push(Token::Name(format!("<<{}", dict_text)));
                } else {
                    chars.next();
                    let mut hex = String::new();
                    while let Some(&c) = chars.peek() {
                        if c == '>' {
                            chars.next();
                            break;
                        }
                        if !c.is_whitespace() {
                            hex.push(c);
                        }
                        chars.next();
                    }
                    let decoded = decode_hex(&hex)?;
                    arr.push(Token::String(decoded));
                }
            }
            Some('/') => {
                chars.next();
                let mut name = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || is_delimiter(c) {
                        break;
                    }
                    name.push(c);
                    chars.next();
                }
                arr.push(Token::Name(name));
            }
            Some(c) if is_delimiter(c) => {
                chars.next();
                arr.push(Token::Operator(c.to_string()));
            }
            Some(_) => {
                let token = read_token(chars)?;
                arr.push(token);
            }
            None => break,
        }
    }
    Ok(arr)
}

fn read_literal_string(
    chars: &mut std::iter::Peekable<std::str::Chars>,
) -> crate::PdfResult<Vec<u8>> {
    chars.next();
    let mut s = Vec::new();
    let mut depth = 1;
    while depth > 0 {
        match chars.next() {
            Some('(') => {
                s.push(b'(');
                depth += 1;
            }
            Some(')') => {
                depth -= 1;
                if depth > 0 {
                    s.push(b')');
                }
            }
            Some('\\') => match chars.next() {
                Some('n') => s.push(b'\n'),
                Some('r') => s.push(b'\r'),
                Some('t') => s.push(b'\t'),
                Some('b') => s.push(0x08),
                Some('f') => s.push(0x0C),
                Some('\\') => s.push(b'\\'),
                Some('(') => s.push(b'('),
                Some(')') => s.push(b')'),
                Some('\n') => {}
                Some('\r') => {}
                Some(c) => s.push(c as u8),
                None => break,
            },
            Some(c) => s.push(c as u8),
            None => break,
        }
    }
    Ok(s)
}

fn decode_hex(hex: &str) -> crate::PdfResult<Vec<u8>> {
    let hex = hex.trim();
    if hex.is_empty() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    let mut i = 0;
    let chars: Vec<char> = hex.chars().collect();
    while i < chars.len() {
        let hi = hex_digit_value(chars.get(i).copied().unwrap_or('0'));
        let lo = hex_digit_value(chars.get(i + 1).copied().unwrap_or('0'));
        result.push((hi << 4) | lo);
        i += 2;
    }
    Ok(result)
}

fn hex_digit_value(c: char) -> u8 {
    match c {
        '0'..='9' => (c as u8) - b'0',
        'A'..='F' => (c as u8) - b'A' + 10,
        'a'..='f' => (c as u8) - b'a' + 10,
        _ => 0,
    }
}

fn is_delimiter(c: char) -> bool {
    matches!(c, '(' | ')' | '<' | '>' | '[' | ']' | '{' | '}' | '/' | '%')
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
                        if let (Some(Token::Name(_props)), Some(Token::Name(tag))) =
                            (stack.pop(), stack.pop())
                        {
                            ops.push(PdfOperator::BeginMarkedContentWithProperties(
                                Tag(tag),
                                Dictionary::default(),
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
