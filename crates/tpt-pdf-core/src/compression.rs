use crate::PdfResult;
use flate2::bufread::ZlibDecoder;
use std::io::Read;

pub const DEFAULT_LZW_EARLY_CHANGE: u8 = 1;

/// Encode `data` with `filter`, using flate2's default compression level for
/// FlateDecode. Use [`encode_stream_with_level`] to choose the level.
///
/// `Crypt` is the identity filter and returns the input unchanged.
/// `Jbig2Decode` and `JpxDecode` are decode-only in this crate: encoding them
/// returns [`crate::PdfError::Unsupported`].
pub fn encode_stream(data: &[u8], filter: crate::Filter) -> crate::PdfResult<Vec<u8>> {
    encode_stream_with_level(data, filter, flate2::Compression::default())
}

/// Like [`encode_stream`], but `level` controls FlateDecode compression
/// (0 = store, 9 = best). The level has no effect on other filters.
pub fn encode_stream_with_level(
    data: &[u8],
    filter: crate::Filter,
    level: flate2::Compression,
) -> crate::PdfResult<Vec<u8>> {
    match filter {
        crate::Filter::FlateDecode => {
            let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), level);
            std::io::Write::write_all(&mut encoder, data)
                .map_err(|e| crate::PdfError::Parse(format!("Flate encode error: {}", e)))?;
            encoder
                .finish()
                .map_err(|e| crate::PdfError::Parse(format!("Flate finish error: {}", e)))
        }
        crate::Filter::LzwDecode => Ok(encode_lzw(data, DEFAULT_LZW_EARLY_CHANGE)),
        crate::Filter::Ascii85Decode => Ok(encode_ascii85(data).into_bytes()),
        crate::Filter::AsciiHexDecode => Ok(encode_ascii_hex(data).into_bytes()),
        crate::Filter::Crypt => Ok(data.to_vec()),
        crate::Filter::Jbig2Decode | crate::Filter::JpxDecode => Err(crate::PdfError::Unsupported(
            format!("{:?} is decode-only in tpt-pdf-core", filter),
        )),
    }
}

pub fn decode_stream(stream: &crate::Stream) -> crate::PdfResult<Vec<u8>> {
    let mut data = stream.data.clone();
    for filter in &stream.filters {
        data = match filter {
            crate::Filter::FlateDecode => {
                let mut decoder = ZlibDecoder::new(&data[..]);
                let mut out = Vec::new();
                decoder
                    .read_to_end(&mut out)
                    .map_err(|e| crate::PdfError::Parse(format!("FlateDecode error: {}", e)))?;
                out
            }
            crate::Filter::LzwDecode => decode_lzw(&data)?,
            crate::Filter::Ascii85Decode => {
                let decoded = decode_ascii85(&data)
                    .map_err(|e| crate::PdfError::Parse(format!("Ascii85Decode error: {}", e)))?;
                decoded
            }
            crate::Filter::AsciiHexDecode => {
                let decoded = decode_ascii_hex(&data)
                    .map_err(|e| crate::PdfError::Parse(format!("AsciiHexDecode error: {}", e)))?;
                decoded
            }
            // JBIG2 and JPX image codecs are not decoded by this crate. The
            // render crate (tpt-pdf-render, via hayro) owns image decoding and
            // this function returns a typed `Unsupported` error rather than
            // guessing at the raw bytes, so callers can route the stream there.
            crate::Filter::Jbig2Decode => {
                return Err(crate::PdfError::Unsupported(
                    "Jbig2Decode is not decoded in tpt-pdf-core; decode image streams with tpt-pdf-render".into(),
                ));
            }
            crate::Filter::JpxDecode => {
                return Err(crate::PdfError::Unsupported(
                    "JpxDecode is not decoded in tpt-pdf-core; decode image streams with tpt-pdf-render".into(),
                ));
            }
            // Crypt is the identity filter: the stream bytes pass through.
            crate::Filter::Crypt => data,
        };
    }
    Ok(data)
}

fn decode_lzw(data: &[u8]) -> PdfResult<Vec<u8>> {
    if data.len() < 2 {
        return Err(crate::PdfError::Parse("LZW data too short".into()));
    }
    let early_change = data[0];
    let mut pos = 1;
    let mut output = Vec::new();
    let mut code_size = 9;
    let mut next_code = 258;
    let mut table: Vec<Option<Vec<u8>>> = Vec::with_capacity(4096);
    for i in 0..256 {
        table.push(Some(vec![i as u8]));
    }
    table.push(None);
    table.push(None);

    let mut prev: Option<Vec<u8>> = None;
    let mut bit_pos = 0usize;

    'decode: while pos < data.len() || bit_pos > 0 {
        let code = read_code(&data[pos..], &mut bit_pos, code_size)?;
        pos += bit_pos / 8;
        bit_pos %= 8;

        if code == 256 {
            code_size = 9;
            next_code = 258;
            table.truncate(258);
            prev = None;
            continue;
        }
        if code == 257 {
            break 'decode;
        }
        let entry: Option<Vec<u8>>;
        let first_byte: u8;
        let code_usize = code as usize;
        if code_usize < table.len() {
            entry = table[code_usize].clone();
            first_byte = entry.as_ref().map(|v| v[0]).unwrap_or(0);
        } else if let Some(ref p) = prev {
            let mut e = p.clone();
            first_byte = p[0];
            e.push(first_byte);
            entry = Some(e);
        } else {
            return Err(crate::PdfError::Parse("Invalid LZW code".into()));
        };
        if let Some(ref bytes) = entry {
            output.extend_from_slice(bytes);
        }
        if let Some(ref p) = prev {
            if next_code < 4096 {
                table.push(Some({
                    let mut e = p.clone();
                    e.push(first_byte);
                    e
                }));
                next_code += 1;
                if next_code > (1 << code_size) && code_size < 12 {
                    code_size += 1;
                }
            }
        }
        prev = entry;
        if next_code > (1 << code_size) + early_change as usize && code_size < 12 {
            code_size += 1;
        }
    }
    Ok(output)
}

fn read_code(data: &[u8], bit_pos: &mut usize, code_size: usize) -> PdfResult<u16> {
    if data.is_empty() {
        return Err(crate::PdfError::Parse("Unexpected end of LZW data".into()));
    }
    let mut code: u16 = 0;
    for i in 0..code_size {
        let byte_idx = (*bit_pos + i) / 8;
        let bit_idx = (*bit_pos + i) % 8;
        if byte_idx >= data.len() {
            break;
        }
        let bit = (data[byte_idx] >> bit_idx) & 1;
        code |= (bit as u16) << i;
    }
    *bit_pos += code_size;
    Ok(code)
}

fn decode_ascii85(data: &[u8]) -> PdfResult<Vec<u8>> {
    let input = String::from_utf8(data.to_vec())
        .map_err(|e| crate::PdfError::Parse(format!("Invalid ASCII85 string: {}", e)))?;
    let input = input.trim();
    if input.is_empty() || input == "<~" || input == "~>" {
        return Ok(Vec::new());
    }
    let trimmed = input.trim_start_matches("<~").trim_end_matches("~>");
    let mut out = Vec::new();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        if chars[i] == 'z' {
            out.extend_from_slice(&[0, 0, 0, 0]);
            i += 1;
            continue;
        }
        if chars[i] == '~' {
            break;
        }
        let mut count = 0;
        let mut value: u32 = 0;
        while count < 5
            && i < chars.len()
            && !chars[i].is_whitespace()
            && chars[i] != '~'
            && chars[i] != 'z'
        {
            let val = match chars[i] {
                '!'..='u' => chars[i] as u32 - 33,
                _ => {
                    return Err(crate::PdfError::Parse(format!(
                        "Invalid ASCII85 character: {}",
                        chars[i]
                    )))
                }
            };
            value = value * 85 + val;
            count += 1;
            i += 1;
        }
        if count == 5 {
            out.extend_from_slice(&[
                ((value >> 24) & 0xFF) as u8,
                ((value >> 16) & 0xFF) as u8,
                ((value >> 8) & 0xFF) as u8,
                (value & 0xFF) as u8,
            ]);
        } else if count > 1 {
            for _ in 0..(5 - count) {
                value = value * 85 + 84;
            }
            let bytes = [
                ((value >> 24) & 0xFF) as u8,
                ((value >> 16) & 0xFF) as u8,
                ((value >> 8) & 0xFF) as u8,
                (value & 0xFF) as u8,
            ];
            out.extend_from_slice(&bytes[..count - 1]);
        }
    }
    Ok(out)
}

fn decode_ascii_hex(data: &[u8]) -> PdfResult<Vec<u8>> {
    let s = String::from_utf8(data.to_vec())
        .map_err(|e| crate::PdfError::Parse(format!("Invalid hex string: {}", e)))?;
    let s = s.trim();
    if s.is_empty() {
        return Ok(Vec::new());
    }
    let trimmed = s.trim_start_matches('<').trim_end_matches('>');
    let mut out = Vec::new();
    let mut buf = 0u8;
    let mut buf_len = 0;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            continue;
        }
        let val = ch
            .to_digit(16)
            .ok_or_else(|| crate::PdfError::Parse(format!("Invalid hex digit: {}", ch)))?
            as u8;
        if buf_len == 0 {
            buf = val << 4;
            buf_len = 1;
        } else {
            buf |= val;
            out.push(buf);
            buf = 0;
            buf_len = 0;
        }
    }
    if buf_len == 1 {
        out.push(buf);
    }
    Ok(out)
}

fn encode_ascii85(data: &[u8]) -> String {
    let mut out = String::from("<~");
    let mut i = 0;
    while i + 4 <= data.len() {
        let value: u32 = ((data[i] as u32) << 24)
            | ((data[i + 1] as u32) << 16)
            | ((data[i + 2] as u32) << 8)
            | (data[i + 3] as u32);
        let c5 = (value % 85) as u8 + 33;
        let v = value / 85;
        let c4 = (v % 85) as u8 + 33;
        let v = v / 85;
        let c3 = (v % 85) as u8 + 33;
        let v = v / 85;
        let c2 = (v % 85) as u8 + 33;
        let c1 = (v / 85) as u8 + 33;
        out.push(c1 as char);
        out.push(c2 as char);
        out.push(c3 as char);
        out.push(c4 as char);
        out.push(c5 as char);
        i += 4;
    }
    if i < data.len() {
        let mut value: u32 = 0;
        let mut count = 0;
        while i < data.len() && count < 4 {
            value = (value << 8) | (data[i] as u32);
            i += 1;
            count += 1;
        }
        value <<= (4 - count) * 8;
        let mut chars = [0u8; 5];
        let mut v = value;
        for k in (0..5).rev() {
            chars[k] = (v % 85) as u8 + 33;
            v /= 85;
        }
        let encoded = &chars[..count + 1];
        for c in encoded {
            out.push(*c as char);
        }
    }
    out.push('~');
    out.push('>');
    out
}

fn encode_ascii_hex(data: &[u8]) -> String {
    let mut s = String::from("<");
    for byte in data {
        s.push_str(&format!("{:02X}", byte));
    }
    s.push('>');
    s
}

fn encode_lzw(data: &[u8], early_change: u8) -> Vec<u8> {
    const MAX_CODE: u16 = 4095;
    const CLEAR: u16 = 256;
    const EOD: u16 = 257;

    let mut table: std::collections::HashMap<Vec<u8>, u16> = std::collections::HashMap::new();
    for i in 0..256 {
        table.insert(vec![i as u8], i as u16);
    }
    table.insert(vec![], 256);

    let mut code_size: usize = 9;
    let mut next_code: u16 = 258;
    let mut bits: u32 = 0;
    let mut bit_count: usize = 0;
    let mut out: Vec<u8> = Vec::new();
    out.push(early_change);

    {
        let write_code = |code: u16,
                          code_size: usize,
                          bits: &mut u32,
                          bit_count: &mut usize,
                          out: &mut Vec<u8>| {
            *bits |= (code as u32) << *bit_count;
            *bit_count += code_size;
            while *bit_count >= 8 {
                out.push(((*bits) & 0xFF) as u8);
                *bits >>= 8;
                *bit_count -= 8;
            }
        };

        write_code(CLEAR, code_size, &mut bits, &mut bit_count, &mut out);

        let mut prev: Vec<u8> = Vec::new();
        for &b in data {
            let mut candidate = prev.clone();
            candidate.push(b);
            if table.contains_key(&candidate) {
                prev = candidate;
            } else {
                let code = *table.get(&prev).unwrap();
                write_code(code, code_size, &mut bits, &mut bit_count, &mut out);
                if next_code <= MAX_CODE {
                    table.insert(candidate, next_code);
                    next_code += 1;
                    let threshold = (1u16 << code_size) + early_change as u16;
                    if next_code >= threshold && code_size < 12 {
                        code_size += 1;
                    }
                }
                prev = vec![b];
            }
        }
        if !prev.is_empty() {
            let code = *table.get(&prev).unwrap();
            write_code(code, code_size, &mut bits, &mut bit_count, &mut out);
        }
        write_code(EOD, code_size, &mut bits, &mut bit_count, &mut out);
    }
    if bit_count > 0 {
        out.push((bits & 0xFF) as u8);
    }
    out
}
