use crate::PdfResult;
use flate2::bufread::ZlibDecoder;
use std::io::Read;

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
            crate::Filter::Jbig2Decode => {
                return Err(crate::PdfError::Unsupported(
                    "Jbig2Decode not yet implemented".into(),
                ));
            }
            crate::Filter::JpxDecode => {
                return Err(crate::PdfError::Unsupported(
                    "JpxDecode not yet implemented".into(),
                ));
            }
            crate::Filter::Crypt => {
                return Err(crate::PdfError::Unsupported(
                    "Crypt not yet implemented".into(),
                ));
            }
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
