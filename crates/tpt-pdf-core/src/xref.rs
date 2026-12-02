//! Native cross-reference table parser.
//!
//! Provides raw access to a PDF's cross-reference table and trailer(s),
//! useful for diagnostics, repair, and as a fallback for files lopdf
//! cannot load.
//!
//! Supports both the classic xref table (single section) and multi-section
//! tables produced by incremental updates.

use crate::PdfResult;

#[derive(Debug, Clone, PartialEq)]
pub struct XrefEntry {
    pub offset: u64,
    pub generation: u16,
    pub in_use: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct XrefSection {
    pub first_object_number: u64,
    pub entry_count: u64,
    pub entries: Vec<XrefEntry>,
}

#[derive(Debug, Clone, Default)]
pub struct XrefTable {
    pub sections: Vec<XrefSection>,
}

impl XrefTable {
    pub fn total_entries(&self) -> u64 {
        self.sections.iter().map(|s| s.entry_count).sum()
    }

    pub fn lookup(&self, object_number: u64) -> Option<&XrefEntry> {
        for section in &self.sections {
            if object_number >= section.first_object_number
                && object_number < section.first_object_number + section.entry_count
            {
                let idx = (object_number - section.first_object_number) as usize;
                return section.entries.get(idx);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Default)]
pub struct ParsedTrailer {
    pub dict: std::collections::HashMap<String, Vec<u8>>,
    pub raw: String,
}

pub fn parse_xref(data: &[u8]) -> PdfResult<XrefTable> {
    let text = std::str::from_utf8(data)
        .map_err(|e| crate::PdfError::Parse(format!("xref data is not UTF-8: {}", e)))?;
    parse_xref_text(text)
}

pub fn parse_xref_text(text: &str) -> PdfResult<XrefTable> {
    let mut table = XrefTable::default();
    let mut cursor = 0usize;

    while let Some(rel) = find_xref_keyword(&text[cursor..]) {
        let abs = cursor + rel;
        let mut p = abs + "xref".len();
        loop {
            p = skip_ascii_whitespace(text, p);
            if p >= text.len() {
                return Ok(table);
            }
            let next_chars = &text[p..];
            if next_chars.starts_with("trailer") {
                break;
            }
            if next_chars.starts_with("startxref") {
                break;
            }
            let header_end = text[p..]
                .find('\n')
                .ok_or_else(|| crate::PdfError::Parse("malformed xref header".into()))?
                + p;
            let header_line = &text[p..header_end];
            let mut header_parts = header_line.split_whitespace();
            let first = header_parts.next().ok_or_else(|| {
                crate::PdfError::Parse("xref section missing first object number".into())
            })?;
            let count = header_parts
                .next()
                .ok_or_else(|| crate::PdfError::Parse("xref section missing entry count".into()))?;
            let first_num: u64 = first.parse().map_err(|e| {
                crate::PdfError::Parse(format!("invalid first object number: {}", e))
            })?;
            let entry_count: u64 = count
                .parse()
                .map_err(|e| crate::PdfError::Parse(format!("invalid entry count: {}", e)))?;

            // The count comes from untrusted bytes, so it must not size the
            // allocation directly: a fuzzer found a 31-byte input asking for a
            // 5 GB buffer. Each entry takes at least two bytes of input, so the
            // remaining input bounds the capacity; a count larger than the input
            // fails in the loop below.
            let remaining = text.len().saturating_sub(header_end + 1);
            let mut entries = Vec::with_capacity((entry_count as usize).min(remaining / 2));
            let mut entry_pos = header_end + 1;
            for _ in 0..entry_count {
                let line_end = text[entry_pos..]
                    .find('\n')
                    .ok_or_else(|| crate::PdfError::Parse("unterminated xref entry".into()))?
                    + entry_pos;
                let line = &text[entry_pos..line_end];
                let entry = parse_xref_entry(line).ok_or_else(|| {
                    crate::PdfError::Parse(format!("malformed xref entry: {:?}", line))
                })?;
                entries.push(entry);
                entry_pos = line_end + 1;
            }

            table.sections.push(XrefSection {
                first_object_number: first_num,
                entry_count,
                entries,
            });
            p = entry_pos;
        }
        cursor = p;
    }
    Ok(table)
}

fn find_xref_keyword(text: &str) -> Option<usize> {
    let mut start = 0usize;
    while let Some(rel) = text[start..].find("xref") {
        let abs = start + rel;
        let prev_ok = abs == 0 || !text.as_bytes()[abs - 1].is_ascii_alphanumeric();
        let next_ok = abs + 4 >= text.len() || text.as_bytes()[abs + 4].is_ascii_whitespace();
        if prev_ok && next_ok {
            return Some(abs);
        }
        start = abs + 1;
    }
    None
}

fn parse_xref_entry(line: &str) -> Option<XrefEntry> {
    // Fixed-width fields are read from bytes: a non-ASCII character can put a
    // field boundary inside it, and slicing the str there would panic.
    let bytes = line.as_bytes();
    if bytes.len() < 18 {
        return None;
    }
    let offset_str = std::str::from_utf8(&bytes[0..10]).ok()?;
    let gen_str = std::str::from_utf8(&bytes[11..15]).ok()?;
    let flag = bytes[17];
    let offset: u64 = offset_str.trim().parse().ok()?;
    let generation: u16 = gen_str.trim().parse().ok()?;
    let in_use = flag == b'n';
    Some(XrefEntry {
        offset,
        generation,
        in_use,
    })
}

pub fn find_xref_offset(data: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(data).ok()?;
    let idx = text.rfind("startxref")?;
    let rest = &text[idx + "startxref".len()..];
    let rest = rest.trim_start();
    let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

pub fn parse_trailer_dict(data: &[u8], xref_offset: u64) -> PdfResult<ParsedTrailer> {
    use crate::PdfError;
    let text = std::str::from_utf8(data)
        .map_err(|e| PdfError::Parse(format!("trailer data is not UTF-8: {}", e)))?;
    let start = xref_offset as usize;
    let after_xref = &text[start..];
    let trailer_idx = after_xref
        .find("trailer")
        .ok_or_else(|| PdfError::Parse("no trailer keyword found after xref".into()))?;
    let dict_start = skip_ascii_whitespace(after_xref, trailer_idx + "trailer".len());
    let slice = &after_xref[dict_start..];
    let dict_text = extract_dictionary(slice)
        .ok_or_else(|| PdfError::Parse("malformed trailer dictionary".into()))?;
    let raw = dict_text
        .iter()
        .map(|(k, v)| format!("/{} {}", k, v))
        .collect::<Vec<_>>()
        .join(" ");
    let mut dict = std::collections::HashMap::new();
    for (k, v) in &dict_text {
        dict.insert(k.clone(), v.clone().into_bytes());
    }
    Ok(ParsedTrailer { dict, raw })
}

fn extract_dictionary(text: &str) -> Option<Vec<(String, String)>> {
    let open = skip_ascii_whitespace(text, 0);
    let open = text[open..].find("<<")? + open;
    let close = match_balanced(text, open)?;
    let body = &text[open + 2..close];
    let mut entries = Vec::new();
    let mut p = 0usize;
    while p < body.len() {
        p = skip_ascii_whitespace(body, p);
        if p >= body.len() {
            break;
        }
        if !body[p..].starts_with('/') {
            return None;
        }
        let name_start = p + 1;
        let name_end = body[name_start..]
            .find(|c: char| c.is_whitespace() || c == '/' || c == '(' || c == '<' || c == '[')
            .map(|i| i + name_start)
            .unwrap_or(body.len());
        let name = body[name_start..name_end].to_string();
        p = skip_ascii_whitespace(body, name_end);
        let value_end = next_dict_boundary(body, p)?;
        let value = body[p..value_end].trim().to_string();
        entries.push((name, value));
        p = value_end;
    }
    Some(entries)
}

fn next_dict_boundary(body: &str, start: usize) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut depth = 0i32;
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        if depth == 0 && b == b'/' {
            return Some(i);
        }
        match b {
            b'<' if bytes.get(i + 1) == Some(&b'<') => depth += 1,
            b'>' if bytes.get(i + 1) == Some(&b'>') => depth -= 1,
            b'(' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b')' {
                        break;
                    }
                    i += 1;
                }
            }
            b'[' => depth += 1,
            b']' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    Some(bytes.len())
}

fn match_balanced(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if !bytes.get(open..)?.starts_with(b"<<") {
        return None;
    }
    let mut depth = 0i32;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'<' if bytes.get(i + 1) == Some(&b'<') => {
                depth += 1;
                i += 2;
            }
            b'>' if bytes.get(i + 1) == Some(&b'>') => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => i += 1,
        }
    }
    None
}

fn skip_ascii_whitespace(text: &str, mut pos: usize) -> usize {
    let bytes = text.as_bytes();
    while pos < bytes.len() && matches!(bytes[pos], b' ' | b'\t' | b'\r' | b'\n' | b'\x0C') {
        pos += 1;
    }
    pos
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL_XREF: &str = "\
xref\n\
0 4\n\
0000000000 65535 f \n\
0000000009 00000 n \n\
0000000058 00000 n \n\
0000000115 00000 n \n\
trailer\n\
<< /Size 4 /Root 1 0 R >>\n";

    #[test]
    fn parses_single_section_xref() {
        let table = parse_xref_text(MINIMAL_XREF).unwrap();
        assert_eq!(table.sections.len(), 1);
        assert_eq!(table.sections[0].first_object_number, 0);
        assert_eq!(table.sections[0].entry_count, 4);
        assert!(!table.sections[0].entries[0].in_use);
        assert!(table.sections[0].entries[1].in_use);
        assert_eq!(table.sections[0].entries[1].offset, 9);
        assert_eq!(table.total_entries(), 4);
    }

    #[test]
    fn lookup_finds_entry_in_range() {
        let table = parse_xref_text(MINIMAL_XREF).unwrap();
        let entry = table.lookup(2).unwrap();
        assert_eq!(entry.offset, 58);
        assert_eq!(entry.generation, 0);
    }

    #[test]
    fn lookup_returns_none_out_of_range() {
        let table = parse_xref_text(MINIMAL_XREF).unwrap();
        assert!(table.lookup(99).is_none());
    }

    #[test]
    fn parses_multi_section_xref() {
        let text = "\
xref\n\
0 2\n\
0000000000 65535 f \n\
0000000009 00000 n \n\
3 1\n\
0000000058 00000 n \n\
trailer\n";
        let table = parse_xref_text(text).unwrap();
        assert_eq!(table.sections.len(), 2);
        assert_eq!(table.sections[0].first_object_number, 0);
        assert_eq!(table.sections[0].entry_count, 2);
        assert_eq!(table.sections[1].first_object_number, 3);
        assert_eq!(table.sections[1].entry_count, 1);
    }

    #[test]
    fn parses_multi_update_xref() {
        let text = "\
xref\n\
0 1\n\
0000000000 65535 f \n\
trailer\n<< /Size 1 >>\n\
startxref\n\
58\n\
%%EOF\n\
xref\n\
0 2\n\
0000000000 65535 f \n\
0000000058 00000 n \n\
trailer\n<< /Size 2 /Prev 0 >>\n";
        let table = parse_xref_text(text).unwrap();
        assert_eq!(table.sections.len(), 2);
    }

    #[test]
    fn finds_startxref_value() {
        let text = b"%PDF-1.4\n...trailer stuff...\nstartxref\n1234\n%%EOF\n";
        assert_eq!(find_xref_offset(text), Some(1234));
    }

    #[test]
    fn extracts_trailer_dict_entries() {
        let text = b"xref\n0 1\n0000000000 65535 f \ntrailer\n<< /Size 4 /Root 1 0 R /Info 5 0 R >>\nstartxref\n42\n";
        let trailer = parse_trailer_dict(text, 0).unwrap();
        assert_eq!(
            trailer.dict.get("Size").map(|v| v.as_slice()),
            Some(b"4".as_slice())
        );
        assert!(trailer.dict.contains_key("Root"));
    }

    #[test]
    fn huge_entry_count_is_rejected_without_a_large_allocation() {
        // Regression input: the fuzzer artifact whose header claimed billions
        // of entries (about 5 GB allocation) with one byte of data behind it.
        let input: &[u8] = b"\x00\x00\x00\x00\x78\x72\x65\x66\x0d\x33\x33\x0d\x33\x33\x33\x33\x33\x33\x33\x33\x33\x0d\x36\x36\x04\x2d\x00\x34\x03\x37\x0a";
        assert!(parse_xref(input).is_err());
        assert!(parse_xref_text("xref\n0 3333333333\n0000000000 65535 f\n").is_err());
    }

    #[test]
    fn non_ascii_entry_line_is_rejected_without_panicking() {
        // Fuzzer finding: a multi-byte character straddles the offset field.
        assert!(parse_xref_text("xref\n0 1\n123456789\u{14B}0000 0 n\n").is_err());
    }
}
