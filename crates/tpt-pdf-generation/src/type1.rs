//! Minimal Type 1 font program reader used by `FontEmbedder::embed_type1`.
//!
//! Scope, deliberately limited:
//!
//! * Accepts PFB (segmented, `0x80 0x01/0x02/0x03` headers) and PFA
//!   (cleartext followed by a hex or binary `eexec` section) input.
//! * Splits the program into the three PDF parts: `Length1` (cleartext up to
//!   and including `eexec` and the following whitespace), `Length2` (the
//!   binary, still-encrypted eexec section) and `Length3` (trailer of zeros
//!   and `cleartomark`, possibly empty). Hex eexec data is converted to binary.
//! * Reads from the cleartext: `/FontName`, `/FontBBox`, `/FontMatrix`,
//!   `/ItalicAngle`, `/isFixedPitch`, and the `/Encoding` (custom `dup n /name
//!   put` entries, or StandardEncoding).
//! * Decrypts the eexec section and each charstring (`lenIV`, default 4) and
//!   reads the advance width `wx` from the leading `hsbw` (or `sbw`) operator.
//!
//! Not done: glyph outlines, Subrs, OtherSubrs, hints, and any validation
//! beyond the above. The trailer split is a heuristic (a run of at least 64
//! zero/whitespace bytes before `cleartomark`), so a few trailing cipher
//! bytes of a hex-encoded PFA may land in `Length3`; viewers only need the
//! charstrings, which precede them.

use std::collections::HashMap;

use crate::{PdfError, PdfResult};

const EEXEC_KEY: u16 = 55665;
const CHARSTRING_KEY: u16 = 4330;
const CRYPT_C1: u16 = 52845;
const CRYPT_C2: u16 = 22719;

/// Glyph names for character codes 32..=126 in Adobe StandardEncoding.
/// Typed from the standard Adobe StandardEncoding table (Type 1 Font Format,
/// Appendix D); the ASCII range is the same in every common built-in encoding.
pub(crate) const STANDARD_ASCII_NAMES: [&str; 95] = [
    "space",
    "exclam",
    "quotedbl",
    "numbersign",
    "dollar",
    "percent",
    "ampersand",
    "quoteright",
    "parenleft",
    "parenright",
    "asterisk",
    "plus",
    "comma",
    "hyphen",
    "period",
    "slash",
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "colon",
    "semicolon",
    "less",
    "equal",
    "greater",
    "question",
    "at",
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "N",
    "O",
    "P",
    "Q",
    "R",
    "S",
    "T",
    "U",
    "V",
    "W",
    "X",
    "Y",
    "Z",
    "bracketleft",
    "backslash",
    "bracketright",
    "asciicircum",
    "underscore",
    "quoteleft",
    "a",
    "b",
    "c",
    "d",
    "e",
    "f",
    "g",
    "h",
    "i",
    "j",
    "k",
    "l",
    "m",
    "n",
    "o",
    "p",
    "q",
    "r",
    "s",
    "t",
    "u",
    "v",
    "w",
    "x",
    "y",
    "z",
    "braceleft",
    "bar",
    "braceright",
    "asciitilde",
];

/// Cleartext, eexec section, trailer, and whether the input was PFB.
type Type1Parts = (Vec<u8>, Vec<u8>, Vec<u8>, bool);

/// One parsed charstring entry: (name, body start, body length, next index).
type CharstringEntry = (String, usize, usize, usize);

/// Parsed Type 1 program, split into the parts PDF needs.
#[derive(Debug, Clone)]
pub(crate) struct Type1Program {
    /// PostScript name from `/FontName`, or `EmbeddedFont` if absent.
    pub font_name: String,
    /// Cleartext portion (`Length1`).
    pub clear: Vec<u8>,
    /// Binary eexec portion, still encrypted (`Length2`).
    pub eexec: Vec<u8>,
    /// Trailer of zeros and `cleartomark` (`Length3`); may be empty.
    pub trailer: Vec<u8>,
    /// `/FontBBox` in 1000-unit glyph space, when present.
    pub font_bbox: Option<[i64; 4]>,
    /// `/ItalicAngle`, when present.
    pub italic_angle: Option<f64>,
    /// `/isFixedPitch true`.
    pub fixed_pitch: bool,
    /// Glyph name for each character code 0..=255 (built-in or custom encoding).
    pub encoding: Vec<Option<String>>,
    /// Advance width per glyph name, in 1000-unit glyph space.
    pub glyph_widths: HashMap<String, i64>,
    /// Top edge of the `H` outline in 1000-unit glyph space, or `None` when
    /// the glyph is missing or uses a feature this reader does not run
    /// (`seac`, or subroutine nesting past the limit).
    pub cap_height: Option<i64>,
    /// Vertical stem width from the `I` (or `l`) hints, in 1000-unit glyph
    /// space, or `None` when the font has no usable vertical hints.
    pub stem_v: Option<i64>,
}

/// Parse a Type 1 font program (PFB or PFA).
pub(crate) fn parse(data: &[u8]) -> PdfResult<Type1Program> {
    let (clear, raw_eexec, trailer, is_pfb) = split_parts(data)?;
    let eexec = if is_pfb || !looks_hex(&raw_eexec) {
        raw_eexec
    } else {
        hex_decode(&raw_eexec)
    };
    if eexec.is_empty() {
        return Err(PdfError::Parse("Type 1 font has no eexec section".into()));
    }
    let private = decrypt(&eexec, EEXEC_KEY, 4);

    let font_name = word_after(&clear, b"/FontName")
        .and_then(|w| w.strip_prefix('/').map(str::to_string))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "EmbeddedFont".to_string());
    let font_bbox = bracketed_numbers(&clear, b"/FontBBox")
        .and_then(|v| (v.len() >= 4).then(|| [v[0], v[1], v[2], v[3]].map(|x| x.round() as i64)));
    let italic_angle = word_after(&clear, b"/ItalicAngle").and_then(|w| w.parse::<f64>().ok());
    let fixed_pitch = word_after(&clear, b"/isFixedPitch") == Some("true");
    // FontMatrix maps glyph units to text space; the usual value is 0.001.
    let matrix_a = bracketed_numbers(&clear, b"/FontMatrix")
        .and_then(|v| v.first().copied())
        .filter(|a| *a > 0.0)
        .unwrap_or(0.001);
    let encoding = parse_encoding(&clear);
    let glyph_widths = charstring_widths(&private, matrix_a * 1000.0)?;
    let cap_height = glyph_top(&private, "H").map(|top| (top * matrix_a * 1000.0).round() as i64);
    let stem_v = glyph_vstem(&private, "I")
        .or_else(|| glyph_vstem(&private, "l"))
        .map(|w| (w * matrix_a * 1000.0).round() as i64);

    Ok(Type1Program {
        font_name,
        clear,
        eexec,
        trailer,
        font_bbox,
        italic_angle,
        fixed_pitch,
        encoding,
        glyph_widths,
        cap_height,
        stem_v,
    })
}

/// Map a glyph name from the ASCII range to its character code (32..=126).
pub(crate) fn ascii_code_for_name(name: &str) -> Option<u8> {
    STANDARD_ASCII_NAMES
        .iter()
        .position(|n| *n == name)
        .map(|i| 32 + i as u8)
}

/// Returns (cleartext, eexec section as stored, trailer, came_from_pfb).
fn split_parts(data: &[u8]) -> PdfResult<Type1Parts> {
    if data.len() > 6 && data[0] == 0x80 && data[1] == 0x01 {
        return split_pfb(data);
    }
    if !(data.starts_with(b"%!PS-AdobeFont") || data.starts_with(b"%!FontType1")) {
        return Err(PdfError::Parse(
            "not a Type 1 font (expected PFB or PFA header)".into(),
        ));
    }
    let p = find(data, b"eexec")
        .ok_or_else(|| PdfError::Parse("Type 1 font has no eexec marker".into()))?;
    let mut split = p + 5;
    while split < data.len() && is_ws(data[split]) {
        split += 1;
    }
    let clear = data[..split].to_vec();
    let rest = &data[split..];
    let end = rfind(rest, b"cleartomark").unwrap_or(rest.len());
    let mut start = end;
    while start > 0 && (rest[start - 1] == b'0' || is_ws(rest[start - 1])) {
        start -= 1;
    }
    let (eexec, trailer) = if end - start >= 64 {
        (rest[..start].to_vec(), rest[start..].to_vec())
    } else {
        (rest[..end].to_vec(), rest[end..].to_vec())
    };
    Ok((clear, eexec, trailer, false))
}

fn split_pfb(data: &[u8]) -> PdfResult<Type1Parts> {
    let mut clear = Vec::new();
    let mut binary = Vec::new();
    let mut trailer = Vec::new();
    let mut in_binary = false;
    let mut i = 0usize;
    while i + 1 < data.len() {
        if data[i] != 0x80 {
            return Err(PdfError::Parse("malformed PFB segment header".into()));
        }
        match data[i + 1] {
            3 => break,
            kind @ (1 | 2) => {
                if i + 6 > data.len() {
                    return Err(PdfError::Parse("truncated PFB segment header".into()));
                }
                let len = u32::from_le_bytes([data[i + 2], data[i + 3], data[i + 4], data[i + 5]])
                    as usize;
                let end = (i + 6)
                    .checked_add(len)
                    .filter(|e| *e <= data.len())
                    .ok_or_else(|| PdfError::Parse("PFB segment overruns file".into()))?;
                let payload = &data[i + 6..end];
                match (kind, in_binary) {
                    (1, false) => clear.extend_from_slice(payload),
                    (1, true) => trailer.extend_from_slice(payload),
                    _ => {
                        in_binary = true;
                        binary.extend_from_slice(payload);
                    }
                }
                i = end;
            }
            other => return Err(PdfError::Parse(format!("unknown PFB segment type {other}"))),
        }
    }
    if binary.is_empty() {
        return Err(PdfError::Parse("PFB has no binary eexec segment".into()));
    }
    Ok((clear, binary, trailer, true))
}

fn parse_encoding(clear: &[u8]) -> Vec<Option<String>> {
    let mut enc: Vec<Option<String>> = vec![None; 256];
    let Some(pos) = find(clear, b"/Encoding") else {
        return standard_encoding();
    };
    let rest = &clear[pos + "/Encoding".len()..];
    if word_after(rest, b"") == Some("StandardEncoding") {
        return standard_encoding();
    }
    let limit = find(rest, b"readonly def").unwrap_or(rest.len().min(1 << 16));
    let text = String::from_utf8_lossy(&rest[..limit]);
    let tokens: Vec<&str> = text.split_ascii_whitespace().collect();
    for w in tokens.windows(4) {
        if w[0] == "dup" && w[3] == "put" {
            if let (Ok(code), Some(name)) = (w[1].parse::<usize>(), w[2].strip_prefix('/')) {
                if code < 256 {
                    enc[code] = Some(name.to_string());
                }
            }
        }
    }
    enc
}

fn standard_encoding() -> Vec<Option<String>> {
    let mut enc: Vec<Option<String>> = vec![None; 256];
    for (i, name) in STANDARD_ASCII_NAMES.iter().enumerate() {
        enc[32 + i] = Some((*name).to_string());
    }
    enc
}

/// Read `/CharStrings` entries (`/name len RD <bytes> ND`) from the decrypted
/// private section and extract each glyph's advance width.
fn charstring_widths(private: &[u8], scale: f64) -> PdfResult<HashMap<String, i64>> {
    let start = find(private, b"/CharStrings")
        .ok_or_else(|| PdfError::Parse("Type 1 font has no /CharStrings".into()))?;
    let len_iv = word_after(private, b"/lenIV")
        .and_then(|w| w.parse::<i64>().ok())
        .unwrap_or(4);
    let mut widths = HashMap::new();
    let mut pos = start + "/CharStrings".len();
    while pos < private.len() {
        if private[pos] != b'/' {
            pos += 1;
            continue;
        }
        match charstring_entry(private, pos) {
            Some((name, body_start, body_len, next)) => {
                let raw = &private[body_start..body_start + body_len];
                let cs = if len_iv < 0 {
                    raw.to_vec()
                } else {
                    decrypt(raw, CHARSTRING_KEY, len_iv as usize)
                };
                if let Some(wx) = hsbw_width(&cs) {
                    widths.insert(name, (wx * scale).round() as i64);
                }
                pos = next;
            }
            None => pos += 1,
        }
    }
    if widths.is_empty() {
        return Err(PdfError::Parse(
            "no readable charstrings in Type 1 font".into(),
        ));
    }
    Ok(widths)
}

/// Parse one `/name len TOKEN <len bytes>` entry at `pos` (which is `/`).
/// Returns (name, body start, body length, index after the entry).
fn charstring_entry(data: &[u8], pos: usize) -> Option<CharstringEntry> {
    let mut i = pos + 1;
    let name_start = i;
    while i < data.len() && !is_ws(data[i]) && !is_delim(data[i]) {
        i += 1;
    }
    if i == name_start {
        return None;
    }
    let name = String::from_utf8(data[name_start..i].to_vec()).ok()?;
    while i < data.len() && is_ws(data[i]) {
        i += 1;
    }
    let num_start = i;
    while i < data.len() && data[i].is_ascii_digit() {
        i += 1;
    }
    if i == num_start || i - num_start > 9 {
        return None;
    }
    let body_len: usize = std::str::from_utf8(&data[num_start..i])
        .ok()?
        .parse()
        .ok()?;
    if i >= data.len() || !is_ws(data[i]) {
        return None;
    }
    i += 1;
    let tok_start = i;
    while i < data.len() && (data[i].is_ascii_alphabetic() || data[i] == b'-' || data[i] == b'|') {
        i += 1;
    }
    let token = &data[tok_start..i];
    if !(token == b"RD" || token == b"-|" || token == b"rd") {
        return None;
    }
    // Exactly one space separates the token from the binary body.
    if i >= data.len() || data[i] != b' ' {
        return None;
    }
    let body_start = i + 1;
    let next = body_start.checked_add(body_len)?;
    if next > data.len() {
        return None;
    }
    Some((name, body_start, body_len, next))
}

/// Width `wx` from the first operator of a Type 1 charstring, which must be
/// `hsbw` (13) or `sbw` (12 7). Returns `None` for anything else.
fn hsbw_width(cs: &[u8]) -> Option<f64> {
    let mut stack: Vec<f64> = Vec::new();
    let mut i = 0usize;
    while i < cs.len() {
        let v = cs[i];
        match v {
            32..=246 => {
                stack.push(f64::from(i32::from(v) - 139));
                i += 1;
            }
            247..=250 => {
                let w = i32::from(*cs.get(i + 1)?);
                stack.push(f64::from((i32::from(v) - 247) * 256 + w + 108));
                i += 2;
            }
            251..=254 => {
                let w = i32::from(*cs.get(i + 1)?);
                stack.push(f64::from(-(i32::from(v) - 251) * 256 - w - 108));
                i += 2;
            }
            255 => {
                let b = cs.get(i + 1..i + 5)?;
                stack.push(f64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]])));
                i += 5;
            }
            13 => {
                // hsbw: sbx wx hsbw
                return (stack.len() >= 2).then(|| stack[stack.len() - 1]);
            }
            12 => {
                // sbw: sbx sby wx wy sbw
                return (cs.get(i + 1) == Some(&7) && stack.len() >= 4)
                    .then(|| stack[stack.len() - 2]);
            }
            _ => return None,
        }
    }
    None
}

/// Top edge (largest y, in glyph units) of the named glyph's outline, or
/// `None` if the glyph is absent or cannot be run.
fn glyph_top(private: &[u8], name: &str) -> Option<f64> {
    let st = run_glyph(private, name)?;
    st.top.is_finite().then_some(st.top)
}

/// First vertical stem width of the named glyph, in glyph units.
fn glyph_vstem(private: &[u8], name: &str) -> Option<f64> {
    let st = run_glyph(private, name)?;
    st.vstem_widths.first().copied().filter(|w| *w > 0.0)
}

/// Run the named glyph and return the interpreter state, or `None` if the
/// glyph is absent or cannot be run.
fn run_glyph(private: &[u8], name: &str) -> Option<PathState> {
    let start = find(private, b"/CharStrings")?;
    let len_iv = word_after(private, b"/lenIV")
        .and_then(|w| w.parse::<i64>().ok())
        .unwrap_or(4);
    let subrs = parse_subrs(private, len_iv);
    let mut pos = start + "/CharStrings".len();
    while pos < private.len() {
        if private[pos] != b'/' {
            pos += 1;
            continue;
        }
        match charstring_entry(private, pos) {
            Some((entry_name, body_start, body_len, next)) => {
                if entry_name == name {
                    let raw = &private[body_start..body_start + body_len];
                    let cs = if len_iv < 0 {
                        raw.to_vec()
                    } else {
                        decrypt(raw, CHARSTRING_KEY, len_iv as usize)
                    };
                    let mut st = PathState::new();
                    run_charstring(&cs, &subrs, &mut st, 0).ok()?;
                    return Some(st);
                }
                pos = next;
            }
            None => pos += 1,
        }
    }
    None
}

/// Local subroutines from the private dictionary, decrypted. Entries are
/// `dup <index> <length> RD <bytes> NP`; missing indices stay empty.
fn parse_subrs(private: &[u8], len_iv: i64) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let Some(start) = find(private, b"/Subrs") else {
        return out;
    };
    let end = find(private, b"/CharStrings").unwrap_or(private.len());
    let mut pos = start;
    while pos < end {
        if !private[pos..].starts_with(b"dup ") {
            pos += 1;
            continue;
        }
        let mut i = pos + 4;
        let num_start = i;
        while i < private.len() && private[i].is_ascii_digit() {
            i += 1;
        }
        let Some(index) = std::str::from_utf8(&private[num_start..i])
            .ok()
            .and_then(|t| t.parse::<usize>().ok())
        else {
            pos += 4;
            continue;
        };
        while i < private.len() && is_ws(private[i]) {
            i += 1;
        }
        let len_start = i;
        while i < private.len() && private[i].is_ascii_digit() {
            i += 1;
        }
        let Some(body_len) = std::str::from_utf8(&private[len_start..i])
            .ok()
            .and_then(|t| t.parse::<usize>().ok())
        else {
            pos += 4;
            continue;
        };
        while i < private.len() && is_ws(private[i]) {
            i += 1;
        }
        let tok_start = i;
        while i < private.len()
            && (private[i].is_ascii_alphabetic() || private[i] == b'-' || private[i] == b'|')
        {
            i += 1;
        }
        let token = &private[tok_start..i];
        if !(token == b"RD" || token == b"-|" || token == b"rd") || i >= private.len() {
            pos += 4;
            continue;
        }
        let body_start = i + 1;
        let Some(body_end) = body_start
            .checked_add(body_len)
            .filter(|e| *e <= private.len())
        else {
            break;
        };
        let raw = &private[body_start..body_end];
        let body = if len_iv < 0 {
            raw.to_vec()
        } else {
            decrypt(raw, CHARSTRING_KEY, len_iv as usize)
        };
        if out.len() <= index {
            out.resize(index + 1, Vec::new());
        }
        out[index] = body;
        pos = body_end;
    }
    out
}

/// Path extents and interpreter state for [`glyph_top`].
struct PathState {
    x: f64,
    y: f64,
    top: f64,
    stack: Vec<f64>,
    ps_stack: Vec<f64>,
    ended: bool,
    vstem_widths: Vec<f64>,
}

impl PathState {
    fn new() -> Self {
        PathState {
            x: 0.0,
            y: 0.0,
            top: f64::NEG_INFINITY,
            stack: Vec::new(),
            ps_stack: Vec::new(),
            ended: false,
            vstem_widths: Vec::new(),
        }
    }

    fn touch(&mut self) {
        self.top = self.top.max(self.y);
    }

    fn pop(&mut self) -> f64 {
        self.stack.pop().unwrap_or(0.0)
    }

    /// The top `n` operands, bottom-first. `Err` when there are fewer.
    fn args(&self, n: usize) -> Result<Vec<f64>, ()> {
        if self.stack.len() < n {
            return Err(());
        }
        Ok(self.stack[self.stack.len() - n..].to_vec())
    }
}

/// Run one Type 1 charstring (or subroutine body) against `st`. Returns `Err`
/// for features this reader does not implement, so the caller gives up on the
/// glyph instead of guessing. Hint operators are ignored.
fn run_charstring(
    cs: &[u8],
    subrs: &[Vec<u8>],
    st: &mut PathState,
    depth: usize,
) -> Result<(), ()> {
    if depth > 10 {
        return Err(());
    }
    let mut i = 0usize;
    while i < cs.len() && !st.ended {
        let v = cs[i];
        match v {
            32..=246 => {
                st.stack.push(f64::from(i32::from(v) - 139));
                i += 1;
            }
            247..=250 => {
                let w = i32::from(*cs.get(i + 1).ok_or(())?);
                st.stack
                    .push(f64::from((i32::from(v) - 247) * 256 + w + 108));
                i += 2;
            }
            251..=254 => {
                let w = i32::from(*cs.get(i + 1).ok_or(())?);
                st.stack
                    .push(f64::from(-(i32::from(v) - 251) * 256 - w - 108));
                i += 2;
            }
            255 => {
                let b = cs.get(i + 1..i + 5).ok_or(())?;
                st.stack
                    .push(f64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]])));
                i += 5;
            }
            _ => {
                i += 1;
                match v {
                    1 => st.stack.clear(), // hstem
                    3 => {
                        // vstem: (x dx) pairs; keep the widths in order
                        let a = st.stack.clone();
                        for k in 0..a.len() / 2 {
                            st.vstem_widths.push(a[2 * k + 1]);
                        }
                        st.stack.clear();
                    }
                    4 => {
                        // vmoveto
                        st.y += st.pop();
                        st.touch();
                        st.stack.clear();
                    }
                    5 => {
                        // rlineto
                        let a = st.args(2)?;
                        st.x += a[0];
                        st.y += a[1];
                        st.touch();
                        st.stack.clear();
                    }
                    6 => {
                        // hlineto
                        st.x += st.pop();
                        st.touch();
                        st.stack.clear();
                    }
                    7 => {
                        // vlineto
                        st.y += st.pop();
                        st.touch();
                        st.stack.clear();
                    }
                    8 => {
                        // rrcurveto: dx1 dy1 dx2 dy2 dx3 dy3
                        let a = st.args(6)?;
                        let x1 = st.x + a[0];
                        let y1 = st.y + a[1];
                        let x2 = x1 + a[2];
                        let y2 = y1 + a[3];
                        st.x = x2 + a[4];
                        st.y = y2 + a[5];
                        st.top = st.top.max(y1).max(y2);
                        st.touch();
                        st.stack.clear();
                    }
                    9 => st.stack.clear(), // closepath
                    10 => {
                        // callsubr
                        let idx = st.pop();
                        let idx = if idx >= 0.0 { idx as usize } else { usize::MAX };
                        let body = subrs.get(idx).ok_or(())?.clone();
                        run_charstring(&body, subrs, st, depth + 1)?;
                    }
                    11 => return Ok(()), // return
                    13 => {
                        // hsbw: sbx wx
                        let a = st.args(2)?;
                        st.x = a[0];
                        st.y = 0.0;
                        st.stack.clear();
                    }
                    14 => st.ended = true, // endchar
                    21 => {
                        // rmoveto
                        let a = st.args(2)?;
                        st.x += a[0];
                        st.y += a[1];
                        st.touch();
                        st.stack.clear();
                    }
                    22 => {
                        // hmoveto
                        st.x += st.pop();
                        st.stack.clear();
                    }
                    30 => {
                        // vhcurveto: dy1 dx2 dy2 dx3
                        let a = st.args(4)?;
                        let y1 = st.y + a[0];
                        let x2 = st.x + a[1];
                        let y2 = y1 + a[2];
                        st.x = x2 + a[3];
                        st.y = y2;
                        st.top = st.top.max(y1).max(y2);
                        st.stack.clear();
                    }
                    31 => {
                        // hvcurveto: dx1 dx2 dy2 dy3
                        let a = st.args(4)?;
                        let x1 = st.x + a[0];
                        let x2 = x1 + a[1];
                        let y2 = st.y + a[2];
                        st.x = x2;
                        st.y = y2 + a[3];
                        st.top = st.top.max(y2).max(st.y);
                        st.stack.clear();
                    }
                    12 => {
                        let e = *cs.get(i).ok_or(())?;
                        i += 1;
                        match e {
                            0..=2 => st.stack.clear(), // dotsection, vstem3, hstem3
                            6 => return Err(()),       // seac: needs another glyph
                            7 => {
                                // sbw: sbx sby wx wy
                                let a = st.args(4)?;
                                st.x = a[0];
                                st.y = a[1];
                                st.stack.clear();
                            }
                            12 => {
                                // div
                                let b = st.pop();
                                let a = st.pop();
                                st.stack.push(if b != 0.0 { a / b } else { 0.0 });
                            }
                            16 => {
                                // callothersubr: arg1 .. argn n othersubr#.
                                // The arguments go to the PostScript stack so
                                // that `pop` returns them in order. Flex and
                                // hint replacement then run through callsubr;
                                // their points already arrived as rmoveto
                                // operands, which moved x and y.
                                let _other = st.pop();
                                let n = st.pop().max(0.0) as usize;
                                let mut args = Vec::with_capacity(n);
                                for _ in 0..n {
                                    args.push(st.pop());
                                }
                                st.ps_stack = args.into_iter().rev().collect();
                            }
                            17 => {
                                // pop
                                let v = st.ps_stack.pop().unwrap_or(0.0);
                                st.stack.push(v);
                            }
                            33 => {
                                // setcurrentpoint: x y. The rmoveto path has
                                // already placed the point, so only pop.
                                st.stack.clear();
                            }
                            _ => st.stack.clear(),
                        }
                    }
                    _ => st.stack.clear(),
                }
            }
        }
    }
    Ok(())
}

/// Type 1 decryption (eexec and charstrings share the algorithm). The first
/// `skip` decrypted bytes are dropped.
pub(crate) fn decrypt(data: &[u8], key: u16, skip: usize) -> Vec<u8> {
    let mut r = key;
    let mut out = Vec::with_capacity(data.len());
    for &c in data {
        out.push(c ^ (r >> 8) as u8);
        r = u16::from(c)
            .wrapping_add(r)
            .wrapping_mul(CRYPT_C1)
            .wrapping_add(CRYPT_C2);
    }
    out.split_off(skip.min(out.len()))
}

fn looks_hex(data: &[u8]) -> bool {
    data.len() >= 4 && data[..4].iter().all(|b| b.is_ascii_hexdigit())
}

fn hex_decode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut high: Option<u8> = None;
    for &b in data {
        if is_ws(b) {
            continue;
        }
        let Some(n) = (b as char).to_digit(16) else {
            break;
        };
        match high.take() {
            None => high = Some(n as u8),
            Some(h) => out.push((h << 4) | n as u8),
        }
    }
    out
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0x00)
}

fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'/' | b'[' | b']' | b'{' | b'}' | b'(' | b')' | b'<' | b'>'
    )
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

/// The whitespace-delimited token following the first occurrence of `key`.
/// An empty `key` means the first token of `hay`.
fn word_after<'a>(hay: &'a [u8], key: &[u8]) -> Option<&'a str> {
    let mut i = if key.is_empty() {
        0
    } else {
        find(hay, key)? + key.len()
    };
    while i < hay.len() && is_ws(hay[i]) {
        i += 1;
    }
    let start = i;
    while i < hay.len() && !is_ws(hay[i]) && !matches!(hay[i], b'[' | b'{' | b'/') {
        i += 1;
    }
    std::str::from_utf8(&hay[start..i])
        .ok()
        .filter(|s| !s.is_empty())
}

/// Numbers inside the first `[...]` or `{...}` after `key`.
fn bracketed_numbers(hay: &[u8], key: &[u8]) -> Option<Vec<f64>> {
    let start = find(hay, key)? + key.len();
    let rest = &hay[start..];
    let open = rest.iter().position(|&b| b == b'[' || b == b'{')?;
    let close = rest[open..].iter().position(|&b| b == b']' || b == b'}')? + open;
    let inner = std::str::from_utf8(&rest[open + 1..close]).ok()?;
    Some(
        inner
            .split_ascii_whitespace()
            .filter_map(|t| t.parse::<f64>().ok())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Inverse of `decrypt`, used only to build test inputs.
    fn encrypt(plain: &[u8], key: u16, prefix: usize) -> Vec<u8> {
        let mut data = vec![0u8; prefix];
        data.extend_from_slice(plain);
        let mut r = key;
        let mut out = Vec::with_capacity(data.len());
        for &p in &data {
            let c = p ^ (r >> 8) as u8;
            out.push(c);
            r = u16::from(c)
                .wrapping_add(r)
                .wrapping_mul(CRYPT_C1)
                .wrapping_add(CRYPT_C2);
        }
        out
    }

    #[test]
    fn decrypt_inverts_encrypt() {
        let plain = b"dup /Private 8 dict dup begin";
        let cipher = encrypt(plain, EEXEC_KEY, 4);
        assert_eq!(decrypt(&cipher, EEXEC_KEY, 4), plain);
    }

    #[test]
    fn hsbw_width_reads_wx() {
        // sbx=0 is 139. wx=500 uses the two-byte form (v-247)*256 + w + 108
        // with v=248, w=136: 256 + 136 + 108 = 500.
        let cs = [139u8, 248, 136, 13];
        assert_eq!(hsbw_width(&cs), Some(500.0));
        // A charstring that does not start with hsbw/sbw has no usable width.
        assert_eq!(hsbw_width(&[139u8, 139, 10]), None);
    }

    #[test]
    fn hex_eexec_is_decoded() {
        assert_eq!(hex_decode(b"0aFf\n10"), vec![0x0a, 0xff, 0x10]);
    }

    #[test]
    fn ascii_names_round_trip() {
        assert_eq!(ascii_code_for_name("A"), Some(65));
        assert_eq!(ascii_code_for_name("space"), Some(32));
        assert_eq!(ascii_code_for_name("asciitilde"), Some(126));
        assert_eq!(ascii_code_for_name("Aacute"), None);
    }

    #[test]
    fn rejects_non_type1_input() {
        assert!(matches!(parse(b"not a font"), Err(PdfError::Parse(_))));
        assert!(matches!(
            parse(b"%!PS-AdobeFont-1.0: Test"),
            Err(PdfError::Parse(_))
        ));
    }

    /// Encode an integer operand the way Type 1 charstrings do (small range).
    fn num(n: i32) -> u8 {
        assert!((-107..=107).contains(&n));
        (n + 139) as u8
    }

    #[test]
    fn cap_height_comes_from_the_top_of_the_outline() {
        // hsbw(0, 500); rmoveto(0, 620); rlineto(100, 0); endchar
        let cs = [
            num(0),
            248,
            136,
            13,
            num(0),
            249,
            0,
            21,
            num(100),
            num(0),
            5,
            14,
        ];
        let mut st = PathState::new();
        run_charstring(&cs, &[], &mut st, 0).unwrap();
        assert_eq!(st.top, 620.0 + 0.0);
    }

    #[test]
    fn curve_control_points_count_toward_the_top() {
        // hsbw(0,500); rrcurveto(0,50, 0,50, 100,-20): the control point at
        // y = 100 is above the end point at y = 80, so the top is 100.
        let cs = [
            num(0),
            248,
            136,
            13,
            num(0),
            num(0),
            21,
            num(0),
            num(50),
            num(0),
            num(50),
            num(100),
            num(-20),
            8,
            14,
        ];
        let mut st = PathState::new();
        run_charstring(&cs, &[], &mut st, 0).unwrap();
        assert_eq!(st.top, 100.0);
    }

    #[test]
    fn callsubr_runs_the_subroutine_body() {
        // Subroutine 0 is "0 400 rmoveto return": it moves up 400 and returns.
        // 400 is encoded as two bytes: (400 - 108) = 292 = 1 * 256 + 36.
        let body0 = vec![num(0), 248, 36, 21, 11];
        // Glyph: hsbw(0, 500); 0 callsubr; endchar.
        let cs = [num(0), 248, 136, 13, num(0), 10, 14];
        let mut st = PathState::new();
        run_charstring(&cs, &[body0], &mut st, 0).unwrap();
        assert_eq!(st.top, 400.0);
    }

    #[test]
    fn seac_is_refused_rather_than_guessed() {
        // hsbw(0,500); 0 0 0 0 0 seac-style escape (12 6)
        let cs = [num(0), 248, 136, 13, 12, 6];
        let mut st = PathState::new();
        assert!(run_charstring(&cs, &[], &mut st, 0).is_err());
    }

    #[test]
    fn vstem_widths_are_recorded_from_hint_pairs() {
        // hsbw(0,500); vstem(0,20); vstem(364,80); endchar (364 = 248,0)
        let cs = [
            num(0),
            248,
            136,
            13,
            num(0),
            num(20),
            3,
            248,
            0,
            num(80),
            3,
            14,
        ];
        let mut st = PathState::new();
        run_charstring(&cs, &[], &mut st, 0).unwrap();
        assert_eq!(st.vstem_widths, vec![20.0, 80.0]);
    }
}
