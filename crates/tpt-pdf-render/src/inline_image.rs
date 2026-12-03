//! Inline images (`BI ... ID <data> EI`) and stream filter decoding for the
//! renderer.
//!
//! The shared content-stream parser has no way to
//! carry binary image data, so the renderer splits decoded content into text
//! runs and inline images before parsing. Text runs go through the normal
//! parser; each inline image becomes a `lopdf::Stream` that goes through the
//! same decode path as image XObjects.

use lopdf::{Dictionary, Object, Stream};

/// One piece of a decoded content stream.
pub(crate) enum Segment<'a> {
    /// Operator text, parsed by `tpt_pdf_intelligence`.
    Text(&'a [u8]),
    /// An inline image, with its abbreviations already expanded.
    Image(Stream),
}

/// Splits decoded content into text runs and inline images.
pub(crate) fn split_content(content: &[u8]) -> Vec<Segment<'_>> {
    let n = content.len();
    let mut out = Vec::new();
    let mut text_start = 0;
    let mut i = 0;
    while i < n {
        match content[i] {
            b'%' => {
                while i < n && content[i] != b'\n' && content[i] != b'\r' {
                    i += 1;
                }
            }
            b'(' => i = skip_literal_string(content, i),
            b'<' if content.get(i + 1) != Some(&b'<') => {
                while i < n && content[i] != b'>' {
                    i += 1;
                }
                i += 1;
            }
            b'B' if content[i..].starts_with(b"BI")
                && token_boundary_before(content, i)
                && is_delim_or_ws(content.get(i + 2).copied()) =>
            {
                match parse_inline_image(content, i + 2) {
                    Some((stream, end)) => {
                        if i > text_start {
                            out.push(Segment::Text(&content[text_start..i]));
                        }
                        out.push(Segment::Image(stream));
                        text_start = end;
                        i = end;
                    }
                    None => i += 2,
                }
            }
            _ => i += 1,
        }
    }
    if text_start < n {
        out.push(Segment::Text(&content[text_start..]));
    }
    out
}

fn skip_literal_string(content: &[u8], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < content.len() {
        match content[i] {
            b'\\' => i += 1,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    content.len()
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' | b'\0')
}

fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn is_delim_or_ws(b: Option<u8>) -> bool {
    match b {
        None => true,
        Some(b) => is_ws(b) || is_delim(b),
    }
}

fn token_boundary_before(content: &[u8], i: usize) -> bool {
    i == 0 || is_delim_or_ws(Some(content[i - 1]))
}

fn skip_ws(content: &[u8], mut p: usize) -> usize {
    while p < content.len() && is_ws(content[p]) {
        p += 1;
    }
    p
}

/// Parses the dictionary and data that follow `BI` (starting at `pos`).
/// Returns the image stream and the position just after `EI`.
fn parse_inline_image(content: &[u8], pos: usize) -> Option<(Stream, usize)> {
    let n = content.len();
    let mut p = pos;
    let mut dict = Dictionary::new();
    loop {
        p = skip_ws(content, p);
        if p >= n {
            return None;
        }
        if content[p..].starts_with(b"ID") && is_delim_or_ws(content.get(p + 2).copied()) {
            p += 2;
            break;
        }
        if content[p] != b'/' {
            return None;
        }
        let (key, after_key) = parse_name(content, p)?;
        p = skip_ws(content, after_key);
        let (value, after_value) = parse_value(content, p)?;
        dict.set(expand_key(&key), expand_value(&key, value));
        p = after_value;
    }
    // Exactly one whitespace byte separates `ID` from the data.
    if p < n && is_ws(content[p]) {
        p += 1;
    }
    let data_start = p;

    let filters = filter_names_of(&dict);
    let data_end = if filters.is_empty() {
        let len = unfiltered_len(&dict)?;
        let end = data_start.checked_add(len)?;
        if end > n {
            return None;
        }
        end
    } else {
        find_ei(content, data_start)?
    };
    // Position just after the `EI` keyword.
    let ei_pos = find_ei(content, data_end)?;
    let after_ei = ei_pos + 2;
    let mut data_end = if filters.is_empty() { data_end } else { ei_pos };
    // Whitespace before EI is not part of the data (filtered data only; the
    // unfiltered length is exact).
    if !filters.is_empty() {
        while data_end > data_start && is_ws(content[data_end - 1]) {
            data_end -= 1;
        }
    }
    let data = content[data_start..data_end].to_vec();
    Some((Stream::new(dict, data), after_ei))
}

/// Byte offset of the `EI` keyword at or after `from`, provided it is a
/// standalone token.
fn find_ei(content: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i + 1 < content.len() {
        if content[i] == b'E'
            && content[i + 1] == b'I'
            && (i == from || i == 0 || is_ws(content[i - 1]) || is_delim(content[i - 1]))
            && is_delim_or_ws(content.get(i + 2).copied())
        {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Data length for an unfiltered inline image, in bytes.
fn unfiltered_len(dict: &Dictionary) -> Option<usize> {
    let w = dict.get(b"Width").ok()?.as_i64().ok()?.max(0) as usize;
    let h = dict.get(b"Height").ok()?.as_i64().ok()?.max(0) as usize;
    let is_mask = dict
        .get(b"ImageMask")
        .ok()
        .and_then(|o| o.as_bool().ok())
        .unwrap_or(false);
    let bpc = if is_mask {
        1
    } else {
        dict.get(b"BitsPerComponent")
            .ok()
            .and_then(|o| o.as_i64().ok())
            .unwrap_or(8)
            .max(1) as usize
    };
    let channels = if is_mask {
        1
    } else {
        match dict.get(b"ColorSpace").ok().and_then(|o| o.as_name().ok()) {
            Some(b"DeviceRGB") | Some(b"RGB") | Some(b"CalRGB") | Some(b"Lab") => 3,
            Some(b"DeviceCMYK") | Some(b"CMYK") => 4,
            _ => 1,
        }
    };
    Some((w * channels * bpc).div_ceil(8) * h)
}

fn parse_name(content: &[u8], start: usize) -> Option<(Vec<u8>, usize)> {
    if content.get(start) != Some(&b'/') {
        return None;
    }
    let mut i = start + 1;
    let mut name = Vec::new();
    while i < content.len() && !is_ws(content[i]) && !is_delim(content[i]) {
        name.push(content[i]);
        i += 1;
    }
    Some((name, i))
}

/// Parses one value: name, number, boolean, array, nested dictionary, or
/// string. Returns `None` on anything else.
fn parse_value(content: &[u8], pos: usize) -> Option<(Object, usize)> {
    let p = skip_ws(content, pos);
    let b = *content.get(p)?;
    match b {
        b'/' => {
            let (name, end) = parse_name(content, p)?;
            Some((Object::Name(name), end))
        }
        b'[' => {
            let mut items = Vec::new();
            let mut q = p + 1;
            loop {
                q = skip_ws(content, q);
                match content.get(q)? {
                    b']' => return Some((Object::Array(items), q + 1)),
                    _ => {
                        let (v, next) = parse_value(content, q)?;
                        items.push(v);
                        q = next;
                    }
                }
            }
        }
        b'<' if content.get(p + 1) == Some(&b'<') => {
            let mut dict = Dictionary::new();
            let mut q = p + 2;
            loop {
                q = skip_ws(content, q);
                if content.get(q..q + 2) == Some(&b">>"[..]) {
                    return Some((Object::Dictionary(dict), q + 2));
                }
                let (key, after_key) = parse_name(content, q)?;
                let (value, next) = parse_value(content, after_key)?;
                dict.set(key, value);
                q = next;
            }
        }
        b'(' => {
            let end = skip_literal_string(content, p);
            Some((
                Object::String(
                    content[p + 1..end.saturating_sub(1)].to_vec(),
                    lopdf::StringFormat::Literal,
                ),
                end,
            ))
        }
        b'<' => {
            let end = content[p..].iter().position(|&c| c == b'>')? + p + 1;
            Some((
                Object::String(
                    hex_decode_loose(&content[p + 1..end - 1]),
                    lopdf::StringFormat::Hexadecimal,
                ),
                end,
            ))
        }
        b't' if content[p..].starts_with(b"true") => Some((Object::Boolean(true), p + 4)),
        b'f' if content[p..].starts_with(b"false") => Some((Object::Boolean(false), p + 5)),
        b'0'..=b'9' | b'+' | b'-' | b'.' => {
            let mut q = p;
            while q < content.len()
                && (content[q].is_ascii_digit() || matches!(content[q], b'+' | b'-' | b'.'))
            {
                q += 1;
            }
            let text = std::str::from_utf8(&content[p..q]).ok()?;
            let value = if text.contains('.') {
                Object::Real(text.parse::<f32>().ok()?)
            } else {
                Object::Integer(text.parse::<i64>().ok()?)
            };
            Some((value, q))
        }
        _ => None,
    }
}

fn hex_decode_loose(hex: &[u8]) -> Vec<u8> {
    let digits: Vec<u8> = hex.iter().filter_map(|&c| hex_val(c)).collect();
    digits
        .chunks(2)
        .map(|c| (c[0] << 4) | c.get(1).copied().unwrap_or(0))
        .collect()
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Expands an inline-image key abbreviation to its full XObject key name.
fn expand_key(key: &[u8]) -> Vec<u8> {
    let full: &[u8] = match key {
        b"W" => b"Width",
        b"H" => b"Height",
        b"BPC" => b"BitsPerComponent",
        b"CS" => b"ColorSpace",
        b"D" => b"Decode",
        b"DP" => b"DecodeParms",
        b"F" => b"Filter",
        b"IM" => b"ImageMask",
        b"I" => b"Interpolate",
        b"L" => b"Length",
        other => other,
    };
    full.to_vec()
}

/// Expands filter and colour-space name abbreviations used in inline images.
fn expand_value(key: &[u8], value: Object) -> Object {
    match (key, value) {
        (b"F" | b"Filter", Object::Name(n)) => Object::Name(expand_filter(&n)),
        (b"F" | b"Filter", Object::Array(items)) => Object::Array(
            items
                .into_iter()
                .map(|o| match o {
                    Object::Name(n) => Object::Name(expand_filter(&n)),
                    other => other,
                })
                .collect(),
        ),
        (b"CS" | b"ColorSpace", Object::Name(n)) => Object::Name(match n.as_slice() {
            b"G" => b"DeviceGray".to_vec(),
            b"RGB" => b"DeviceRGB".to_vec(),
            b"CMYK" => b"DeviceCMYK".to_vec(),
            _ => n,
        }),
        (_, other) => other,
    }
}

fn expand_filter(name: &[u8]) -> Vec<u8> {
    let full: &[u8] = match name {
        b"AHx" => b"ASCIIHexDecode",
        b"A85" => b"ASCII85Decode",
        b"LZW" => b"LZWDecode",
        b"Fl" => b"FlateDecode",
        b"RL" => b"RunLengthDecode",
        b"CCF" => b"CCITTFaxDecode",
        b"DCT" => b"DCTDecode",
        other => other,
    };
    full.to_vec()
}

fn filter_names_of(dict: &Dictionary) -> Vec<Vec<u8>> {
    match dict.get(b"Filter").ok() {
        Some(Object::Name(n)) => vec![n.clone()],
        Some(Object::Array(arr)) => arr
            .iter()
            .filter_map(|o| o.as_name().ok().map(|n| n.to_vec()))
            .collect(),
        _ => Vec::new(),
    }
}

/// Decodes `raw` through the filters in `filters` (application order).
/// `parms(i)` returns the `DecodeParms` dictionary for filter `i`. Flate and
/// LZW go through lopdf; ASCIIHex, ASCII85 and RunLength are decoded here.
/// Returns `None` if a filter fails to decode, or if an unknown filter is
/// reached.
pub(crate) fn decode_filter_chain<'a>(
    filters: &[Vec<u8>],
    parms: &dyn Fn(usize) -> Option<&'a Dictionary>,
    raw: &[u8],
) -> Option<Vec<u8>> {
    let mut data = raw.to_vec();
    for (i, filter) in filters.iter().enumerate() {
        data = match filter.as_slice() {
            b"ASCIIHexDecode" => ascii_hex_decode(&data),
            b"ASCII85Decode" => ascii85_decode(&data)?,
            b"RunLengthDecode" => run_length_decode(&data),
            b"FlateDecode" | b"LZWDecode" => {
                // lopdf refuses to decode streams that carry /Subtype /Image,
                // so decode through a stripped single-filter stream.
                let mut d = Dictionary::new();
                d.set("Filter", Object::Name(filter.clone()));
                if let Some(p) = parms(i) {
                    d.set("DecodeParms", Object::Dictionary(p.clone()));
                }
                Stream::new(d, data).decompressed_content().ok()?
            }
            _ => return None,
        };
    }
    Some(data)
}

fn ascii_hex_decode(data: &[u8]) -> Vec<u8> {
    let digits: Vec<u8> = data
        .iter()
        .take_while(|&&c| c != b'>')
        .filter_map(|&c| hex_val(c))
        .collect();
    digits
        .chunks(2)
        .map(|c| (c[0] << 4) | c.get(1).copied().unwrap_or(0))
        .collect()
}

fn ascii85_decode(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut group: Vec<u8> = Vec::with_capacity(5);
    for &c in data {
        match c {
            b'~' => break,
            b if is_ws(b) => continue,
            b'z' if group.is_empty() => out.extend_from_slice(&[0, 0, 0, 0]),
            b'!'..=b'u' => {
                group.push(c - b'!');
                if group.len() == 5 {
                    let v = group.iter().fold(0u64, |acc, &d| acc * 85 + d as u64);
                    out.extend_from_slice(&(v as u32).to_be_bytes());
                    group.clear();
                }
            }
            _ => return None,
        }
    }
    if group.len() > 1 {
        let n = group.len();
        while group.len() < 5 {
            group.push(84);
        }
        let v = group.iter().fold(0u64, |acc, &d| acc * 85 + d as u64);
        let bytes = (v as u32).to_be_bytes();
        out.extend_from_slice(&bytes[..n - 1]);
    }
    Some(out)
}

fn run_length_decode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let len = data[i];
        i += 1;
        match len {
            128 => break,
            0..=127 => {
                let end = (i + len as usize + 1).min(data.len());
                out.extend_from_slice(&data[i..end]);
                i = end;
            }
            _ => {
                if let Some(&b) = data.get(i) {
                    out.extend(std::iter::repeat_n(b, 257 - len as usize));
                }
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_finds_inline_image_and_ignores_bi_inside_strings() {
        let content = b"(BI not an image) Tj BI /W 1 /H 1 /BPC 8 /CS /G ID \x80\nEI Q";
        let segs = split_content(content);
        let images = segs
            .iter()
            .filter(|s| matches!(s, Segment::Image(_)))
            .count();
        assert_eq!(images, 1);
        match &segs[0] {
            Segment::Text(t) => assert_eq!(*t, &content[..b"(BI not an image) Tj ".len()]),
            _ => panic!("first segment should be text"),
        }
    }

    #[test]
    fn filtered_inline_image_data_ends_at_ei() {
        let content = b"BI /W 1 /H 1 /BPC 8 /CS /G /F /AHx ID 80> EI Q";
        let segs = split_content(content);
        let stream = segs
            .iter()
            .find_map(|s| match s {
                Segment::Image(st) => Some(st),
                _ => None,
            })
            .expect("image");
        assert_eq!(stream.content, b"80>".to_vec());
        let tail = segs.last().unwrap();
        assert!(matches!(tail, Segment::Text(t) if t.trim_ascii() == b"Q"));
    }

    #[test]
    fn ascii_hex_and_run_length_decode() {
        let filters = vec![b"ASCIIHexDecode".to_vec()];
        let parms = |_: usize| None;
        let out = decode_filter_chain(&filters, &parms, b"0a FF>").unwrap();
        assert_eq!(out, vec![0x0A, 0xFF]);
        let rl = vec![b"RunLengthDecode".to_vec()];
        // Literal run of 2 bytes (len 1 => 2 bytes), then repeat 'x' 3 times (len 254 => 3).
        let out = decode_filter_chain(&rl, &parms, &[1, b'a', b'b', 254, b'x', 128]).unwrap();
        assert_eq!(out, b"abxxx".to_vec());
    }

    #[test]
    fn ascii85_decodes_known_value() {
        // "Man " encodes to 9jqo^ in ASCII85.
        let filters = vec![b"ASCII85Decode".to_vec()];
        let parms = |_: usize| None;
        let out = decode_filter_chain(&filters, &parms, b"9jqo^~>").unwrap();
        assert_eq!(out, b"Man ".to_vec());
    }
}
