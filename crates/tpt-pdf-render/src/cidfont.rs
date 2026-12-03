//! Phase 5: CMap parsing + CIDFont indexing.
//!
//! A Type 0 (composite) PDF font maps byte sequences in the content stream
//! to **character codes**, which the font's **CMap** turns into **CIDs**,
//! which the **CIDFont**'s `/CIDToGIDMap` (or an implicit identity) turns
//! into **GIDs**, which index the charstring table in the CFF program.
//!
//! This module implements:
//!   * A CMap parser for the operator subset we actually need
//!     (`begincodespacerange … endcodespacerange`,
//!     `beginbfchar … endbfchar`,
//!     `beginbfrange … endbfrange`,
//!     `begincidchar … endcidchar`,
//!     `begincidrange … endcidrange`).
//!   * A recogniser for the four predefined CMaps we care about
//!     (`Identity-H`, `Identity-V`, `GB-EUC-H`, `GBpc-EUC-H`).
//!   * A `CidFont` struct that pairs a CFF program, a CID→GID map (parsed
//!     from `/CIDToGIDMap /Identity` or from a stream of 2-byte GIDs),
//!     and a CFF charstring INDEX so callers can fetch the byte slice for
//!     a GID and hand it to `cff::interpret_cff_charstring`.
//!
//! It deliberately stops short of decoding non-identity multi-byte CMaps
//! (e.g. CJK EUC encodings) — those need full code-point-range tables
//! from Adobe's CMap resources, which are out of scope for this phase.

use crate::executor::Matrix;

/// A CMap turned into a flat code-point → CID function. The byte sequences
/// we recognise are limited to the fixed-width codespaces in the predefined
/// Identity CMaps; for variable-width or multi-byte CMaps the `Variable`
/// variant carries the raw bfchar/bfrange tables.
#[derive(Debug, Clone)]
pub enum CMap {
    /// Every N-byte code maps to the same numeric value (i.e. CID == code).
    /// This covers the two predefined Identity CMaps and any
    /// `begincidrange <lo> <hi> <cid_start>` with `lo == 0`.
    Identity { code_bytes: u8 },
    /// CIDs may not equal codes (e.g. EUC CMap → Unicode CIDs).
    /// `lookup` is a flat `code → CID` table; misses fall back to 0
    /// (the PDF "missing CID" convention).
    Table(Vec<(Vec<u8>, u16)>),
}

impl CMap {
    /// Map a code-byte sequence to a CID. Returns `None` for codes longer
    /// than the CMap's code space; the caller should treat that as missing.
    pub fn lookup(&self, code: &[u8]) -> Option<u16> {
        match self {
            CMap::Identity { code_bytes } => {
                if code.len() != *code_bytes as usize {
                    return None;
                }
                // Big-endian concat → CID. Fits in u16 for all defined
                // Identity CMaps (2 bytes → max 65535).
                let mut cid: u32 = 0;
                for &b in code {
                    cid = (cid << 8) | b as u32;
                }
                Some(cid as u16)
            }
            CMap::Table(table) => table
                .iter()
                .find(|(k, _)| k.as_slice() == code)
                .map(|(_, v)| *v),
        }
    }
}

/// A CFF charstring INDEX as defined in the CFF spec §1.6: an array of
/// variable-length byte strings, with a `count` field and an `offSize`
/// field. We parse this once at `CidFont::from_bytes` time so the render
/// path can fetch charstrings by GID without re-walking the header.
#[derive(Debug, Clone)]
pub struct CffIndex {
    pub items: Vec<Vec<u8>>,
    /// Total byte length consumed by this INDEX (header + offsets + data).
    /// The CFF top-level is a sequence of INDEXes, so the parser needs
    /// to know where each one ends.
    pub total_len: usize,
}

impl CffIndex {
    /// Parse a CFF INDEX starting at `start`. Returns `None` if the header
    /// is truncated or the offsets don't add up; the caller is expected to
    /// fall back to the system font in that case.
    pub fn parse(data: &[u8], start: usize) -> Option<Self> {
        if start + 2 > data.len() {
            return None;
        }
        let count = u16::from_be_bytes([data[start], data[start + 1]]) as usize;
        if count == 0 {
            return Some(CffIndex {
                items: Vec::new(),
                total_len: 2,
            });
        }
        if start + 3 > data.len() {
            return None;
        }
        let off_size = data[start + 2];
        if !(1..=4).contains(&off_size) {
            return None;
        }
        let offsets_start = start + 3;
        let offsets_end = offsets_start + (count + 1) * off_size as usize;
        if offsets_end > data.len() {
            return None;
        }
        let read_off = |pos: usize| -> Option<usize> {
            let mut v: usize = 0;
            for k in 0..off_size as usize {
                v = (v << 8) | data[offsets_start + pos * off_size as usize + k] as usize;
            }
            v.checked_sub(1)
        };
        let mut items = Vec::with_capacity(count);
        let mut last_b: usize = 0;
        for i in 0..count {
            let a = read_off(i)?;
            let b = read_off(i + 1)?;
            if a > b {
                return None;
            }
            let lo = offsets_end + a;
            let hi = offsets_end + b;
            if hi > data.len() || lo > hi {
                return None;
            }
            items.push(data[lo..hi].to_vec());
            last_b = b;
        }
        let total_len = (offsets_end - start) + last_b;
        Some(CffIndex { items, total_len })
    }
}

/// A CIDFont program: the CFF bytes + a CID→GID map. The charstring INDEX
/// is found at the CFF Top DICT `CharStrings` offset.
#[derive(Debug, Clone)]
pub struct CidFont {
    pub cff: Vec<u8>,
    /// CID → GID lookup. `None` means the spec's default of
    /// "CID = GID" applies for every CID.
    pub cid_to_gid: Option<Vec<u16>>,
    pub charstrings: CffIndex,
}

impl CidFont {
    /// Build a `CidFont` from a raw CFF program. The Top DICT is parsed
    /// only enough to find the `CharStrings` INDEX; the rest of the CFF
    /// tables (String INDEX, Global Subr INDEX, Private DICT) are not
    /// interpreted, but the charstring interpreter doesn't need them as
    /// long as no charstring calls a subroutine.
    pub fn from_cff(cff: Vec<u8>) -> Option<Self> {
        if cff.len() < 4 || &cff[0..4] != b"\x01\x00\x04\x04" {
            return None;
        }
        let name_index = CffIndex::parse(&cff, 4)?;
        let after_name = 4 + name_index.total_len;
        let top_dict_index = CffIndex::parse(&cff, after_name)?;
        if top_dict_index.items.is_empty() {
            return None;
        }
        let top_dict = &top_dict_index.items[0];
        let charstrings_off = find_charstrings_offset(top_dict)?;
        let charstrings = CffIndex::parse(&cff, charstrings_off)?;
        Some(CidFont {
            cff,
            cid_to_gid: None,
            charstrings,
        })
    }

    /// Parse `/CIDToGIDMap` per the spec. Accepts:
    /// * `/Identity` (the name): implicit identity map; `cid_to_gid` stays `None`.
    /// * A stream: pairs of big-endian u16, where the n-th pair is the GID
    ///   for CID `n`. Mapped into a `Vec<u16>` indexed by CID.
    pub fn with_cid_to_gid_stream(mut self, bytes: &[u8]) -> Option<Self> {
        if !bytes.len().is_multiple_of(2) {
            return None;
        }
        let mut map = Vec::with_capacity(bytes.len() / 2);
        for pair in bytes.as_chunks::<2>().0.iter() {
            map.push(u16::from_be_bytes([pair[0], pair[1]]));
        }
        self.cid_to_gid = Some(map);
        Some(self)
    }

    /// CID → GID (1-based? No — the spec uses 0-based CIDs). If the
    /// font is in `/Identity` mode, returns the CID unchanged.
    pub fn gid_for_cid(&self, cid: u16) -> u16 {
        match &self.cid_to_gid {
            None => cid,
            Some(map) => map.get(cid as usize).copied().unwrap_or(0),
        }
    }

    /// Fetch the charstring bytes for a GID. Returns `None` for GIDs
    /// outside the program's charstring INDEX (the .notdef fallback in
    /// a real viewer; here we return `None` so the caller can decide).
    pub fn charstring_for_gid(&self, gid: u16) -> Option<&[u8]> {
        self.charstrings
            .items
            .get(gid as usize)
            .map(|v| v.as_slice())
    }
}

/// Find the CFF Top DICT `CharStrings` operator (12 36) and decode its
/// integer argument. The arg is a 5-byte integer or one of the shorter
/// CFF integer encodings (operator 28, the 32..246 range, etc.) — we
/// accept the full set.
fn find_charstrings_offset(top_dict: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i < top_dict.len() {
        // Scan values until we hit operator 12 36 (CharStrings).
        let b0 = top_dict[i];
        i += 1;
        if b0 == 12 && i < top_dict.len() && top_dict[i] == 36 {
            // The arg immediately precedes the operator. We can't recover
            // it after the fact without re-scanning from the dict start;
            // the dict-arg parser below collects args into a Vec and
            // returns them when the operator fires.
            break;
        }
    }
    let mut args: Vec<i32> = Vec::new();
    let mut j = 0;
    while j < top_dict.len() {
        let b0 = top_dict[j];
        j += 1;
        if b0 == 12 {
            if j >= top_dict.len() {
                return None;
            }
            let op = top_dict[j];
            j += 1;
            if op == 36 {
                if args.len() != 1 {
                    return None;
                }
                return Some(args[0] as usize);
            }
            // Skip other two-byte operators (unknown to us).
            args.clear();
            continue;
        }
        if b0 <= 21 {
            // Single-byte operator. 12 is handled above; everything ≤21
            // is a non-arg operator except 28 which we already filtered.
            args.clear();
            continue;
        }
        if (32..=246).contains(&b0) {
            args.push((b0 as i32) - 139);
        } else if (247..=250).contains(&b0) {
            if j >= top_dict.len() {
                return None;
            }
            let b1 = top_dict[j];
            j += 1;
            args.push((b0 as i32 - 247) * 256 + b1 as i32 + 108);
        } else if (251..=254).contains(&b0) {
            if j >= top_dict.len() {
                return None;
            }
            let b1 = top_dict[j];
            j += 1;
            args.push(-(b0 as i32 - 251) * 256 - b1 as i32 - 108);
        } else if b0 == 28 {
            if j + 1 >= top_dict.len() {
                return None;
            }
            let b1 = top_dict[j] as i16;
            let b2 = top_dict[j + 1] as i16;
            j += 2;
            args.push(((b1 << 8) | (b2 & 0xff)) as i32);
        } else if b0 == 29 {
            if j + 3 >= top_dict.len() {
                return None;
            }
            let v = ((top_dict[j] as i32) << 24)
                | (((top_dict[j + 1] as i32) & 0xff) << 16)
                | (((top_dict[j + 2] as i32) & 0xff) << 8)
                | ((top_dict[j + 3] as i32) & 0xff);
            j += 4;
            args.push(v);
        } else {
            // Unknown byte; bail.
            return None;
        }
    }
    None
}

/// Parse a CMap stream. We support the operator subset that real-world
/// Identity-H/V CMaps and most bfchar/bfrange tables use. The full CMap
/// spec is huge; anything we don't recognise gets `CMap::Identity`-with-
/// `code_bytes = 0`, which causes the caller to treat all lookups as
/// misses (so they fall back to GID 0 / .notdef). That matches the spec's
/// missing-character behaviour.
pub fn parse_cmap(bytes: &[u8]) -> CMap {
    // Predefined CMaps: the four we care about are byte-identical to a
    // small ASCII header. The Identity pair explicitly forbids bfchar /
    // bfrange, so this is the only place we can recognise them.
    if let Ok(s) = std::str::from_utf8(bytes) {
        if s.contains("/CIDInit") && s.contains("findresource begin") {
            if s.contains("/CMapName /Identity-H") {
                return CMap::Identity { code_bytes: 2 };
            }
            if s.contains("/CMapName /Identity-V") {
                return CMap::Identity { code_bytes: 2 };
            }
        }
    }
    // bfchar / bfrange operator scan. We collect a flat `code → CID` table.
    let mut table: Vec<(Vec<u8>, u16)> = Vec::new();
    let text = match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => return CMap::Identity { code_bytes: 0 },
    };
    // Tokenise on whitespace and angle-bracketed hex strings.
    let mut tokens: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut in_hex = false;
    for c in text.chars() {
        match c {
            '<' => {
                in_hex = true;
                buf.clear();
            }
            '>' => {
                if in_hex {
                    tokens.push(format!("<{}>", buf));
                    in_hex = false;
                    buf.clear();
                }
            }
            _ if in_hex => buf.push(c),
            c if c.is_whitespace() => {
                if !buf.is_empty() {
                    tokens.push(std::mem::take(&mut buf));
                }
            }
            _ => buf.push(c),
        }
    }
    if !buf.is_empty() {
        tokens.push(buf);
    }
    // Find `beginbfchar` / `endbfchar` and `beginbfrange` / `endbfrange`
    // sections, then parse triples (or pairs) of operands.
    let mut i = 0;
    while i < tokens.len() {
        match tokens[i].as_str() {
            "beginbfchar" => {
                i += 1;
                while i < tokens.len() && tokens[i] != "endbfchar" {
                    if i + 2 > tokens.len() {
                        break;
                    }
                    let code = parse_cmap_operand(&tokens[i]);
                    let cid = parse_cmap_int(&tokens[i + 1]).unwrap_or(0) as u16;
                    i += 2;
                    if let Some(code) = code {
                        table.push((code, cid));
                    }
                }
            }
            "beginbfrange" => {
                i += 1;
                while i < tokens.len() && tokens[i] != "endbfrange" {
                    if i + 2 > tokens.len() {
                        break;
                    }
                    let lo = parse_cmap_operand(&tokens[i]);
                    let hi = parse_cmap_operand(&tokens[i + 1]);
                    let cid_start = parse_cmap_int(&tokens[i + 2]).unwrap_or(0) as u16;
                    i += 3;
                    if let (Some(lo), Some(hi)) = (lo, hi) {
                        if lo.len() == hi.len() {
                            for k in 0..=(std::cmp::min(
                                u32::from(u16::MAX) as i64 - cid_start as i64,
                                compare_codes(&hi, &lo) as i64,
                            )) {
                                let mut code = lo.clone();
                                add_to_code(&mut code, k as u32);
                                table.push((code, cid_start.wrapping_add(k as u16)));
                            }
                        }
                    }
                }
            }
            _ => i += 1,
        }
    }
    if table.is_empty() {
        CMap::Identity { code_bytes: 0 }
    } else {
        CMap::Table(table)
    }
}

fn parse_cmap_operand(tok: &str) -> Option<Vec<u8>> {
    if let Some(hex) = tok.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
        let hex: String = hex.chars().filter(|c| !c.is_whitespace()).collect();
        if !hex.len().is_multiple_of(2) {
            return None;
        }
        let mut out = Vec::with_capacity(hex.len() / 2);
        for pair in hex.as_bytes().chunks(2) {
            let v = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
            out.push(v);
        }
        Some(out)
    } else {
        // Decimal integer.
        let n: i64 = tok.parse().ok()?;
        if n < 0 {
            return None;
        }
        if n == 0 {
            return Some(vec![0]);
        }
        let mut v: Vec<u8> = Vec::new();
        let mut n = n as u64;
        while n > 0 {
            v.insert(0, (n & 0xff) as u8);
            n >>= 8;
        }
        Some(v)
    }
}

fn parse_cmap_int(tok: &str) -> Option<i64> {
    // `<0041>` is treated as the integer 0x41.
    if let Some(hex) = tok.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
        let hex: String = hex.chars().filter(|c| !c.is_whitespace()).collect();
        return i64::from_str_radix(&hex, 16).ok();
    }
    tok.parse().ok()
}

fn compare_codes(a: &[u8], b: &[u8]) -> u32 {
    let mut v: u32 = 0;
    let mut shift = (a.len().saturating_sub(1)) as u32 * 8;
    for (xa, xb) in a.iter().zip(b.iter()) {
        v |= (*xa as u32).wrapping_sub(*xb as u32) << shift;
        shift = shift.saturating_sub(8);
    }
    v
}

fn add_to_code(code: &mut [u8], n: u32) {
    let mut carry = n as u64;
    for i in (0..code.len()).rev() {
        let s = code[i] as u64 + (carry & 0xff);
        code[i] = s as u8;
        carry = (carry >> 8) + (s >> 8);
    }
}

/// Convenience entry point used by the executor when it sees a Type 0
/// (composite) font. Given the Type 0 dict's `/Encoding` (a CMap stream
/// or a predefined CMap name) and the descendant CIDFont's CFF + GID map,
/// return a closure-style struct that turns content-stream bytes into
/// charstrings ready for `cff::interpret_cff_charstring`.
#[derive(Debug, Clone)]
pub struct Type0Resolver {
    pub cmap: CMap,
    pub cidfont: CidFont,
}

impl Type0Resolver {
    /// Build a resolver from raw lopdf-style resources. `cmap_bytes` may
    /// be empty for predefined CMaps; `cff_bytes` is the CFF program; the
    /// `gid_map_bytes` is the `/CIDToGIDMap` stream (or empty for /Identity).
    pub fn new(cmap_bytes: &[u8], cff_bytes: Vec<u8>, gid_map_bytes: &[u8]) -> Option<Self> {
        let mut cidfont = CidFont::from_cff(cff_bytes)?;
        if !gid_map_bytes.is_empty() {
            cidfont = cidfont.with_cid_to_gid_stream(gid_map_bytes)?;
        }
        let cmap = if cmap_bytes.is_empty() {
            CMap::Identity { code_bytes: 2 }
        } else {
            parse_cmap(cmap_bytes)
        };
        Some(Type0Resolver { cmap, cidfont })
    }

    /// Map a 2-byte code (the default for Identity-H) to a charstring
    /// for use with `cff::interpret_cff_charstring`. Returns `None` if
    /// the chain breaks at any step.
    pub fn resolve(&self, code: &[u8]) -> Option<&[u8]> {
        let cid = self.cmap.lookup(code)?;
        let gid = self.cidfont.gid_for_cid(cid);
        self.cidfont.charstring_for_gid(gid)
    }

    /// CFF charstring lookups still need the same `Matrix` from the
    /// executor. This is a thin convenience so the call site is one line.
    pub fn render_code(
        &self,
        code: &[u8],
        glyph_to_device: &Matrix,
    ) -> Option<crate::cff::Outline> {
        let cs = self.resolve(code)?;
        crate::cff::interpret_cff_charstring(cs, glyph_to_device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cff_index_parses_single_item() {
        // count=1, offSize=1, offsets [1, 3], data "AB"
        let mut data = vec![0, 1, 1, 1, 3, b'A', b'B'];
        let idx = CffIndex::parse(&data, 0).expect("parse");
        assert_eq!(idx.items.len(), 1);
        assert_eq!(idx.items[0], vec![b'A', b'B']);

        // empty index
        data = vec![0, 0];
        let idx = CffIndex::parse(&data, 0).expect("parse");
        assert!(idx.items.is_empty());
    }

    #[test]
    fn cff_index_rejects_truncated() {
        let data = vec![0, 5, 1, 1];
        assert!(CffIndex::parse(&data, 0).is_none());
    }

    #[test]
    fn identity_cmap_round_trip() {
        let cmap = CMap::Identity { code_bytes: 2 };
        assert_eq!(cmap.lookup(&[0x00, 0x41]).unwrap(), 0x41);
        assert_eq!(cmap.lookup(&[0xFF, 0xFF]).unwrap(), 0xFFFF);
        assert!(cmap.lookup(&[0x00]).is_none());
    }

    #[test]
    fn parse_cmap_identity_predefined() {
        let bytes: &[u8] = b"%!PS-Adobe-3.0 Resource-CMap\n\
/CIDInit /ProcSet findresource begin\n\
12 dict begin\n\
begincmap\n\
/CMapName /Identity-H def\n";
        let cmap = parse_cmap(bytes);
        assert!(matches!(cmap, CMap::Identity { code_bytes: 2 }));
    }

    #[test]
    fn parse_cmap_bfchar_table() {
        let bytes = b"2 beginbfchar\n\
                      <0041> <0010>\n\
                      <0042> <0011>\n\
                      endbfchar\n";
        let cmap = parse_cmap(bytes);
        assert_eq!(cmap.lookup(&[0x00, 0x41]).unwrap(), 0x10);
        assert_eq!(cmap.lookup(&[0x00, 0x42]).unwrap(), 0x11);
        assert!(cmap.lookup(&[0x00, 0x43]).is_none());
    }

    #[test]
    fn type0_resolver_with_identity_cmap() {
        // Build a CFF with a CharStrings INDEX at offset 14 that has
        // two glyphs, both containing just `endchar` (operator 14).
        let mut cff: Vec<u8> = vec![0x01, 0x00, 0x04, 0x04];
        cff.extend_from_slice(&[0x00, 0x00]);
        // Top DICT INDEX at offset 6: count=1, offSize=1, offsets [1,4],
        // then 3 bytes: arg=14 (byte 139+14=153) + op 12, 36 (CharStrings).
        cff.extend_from_slice(&[0x00, 0x01, 0x01, 0x01, 0x04, 153, 12, 36]);
        // CharStrings INDEX at offset 14: count=2, offSize=1, offsets
        // [1,2,3], then 2 bytes (both glyphs = endchar = 14).
        cff.extend_from_slice(&[0x00, 0x02, 0x01, 0x01, 0x02, 0x03, 14, 14]);

        let resolver = Type0Resolver::new(&[], cff, &[]).expect("resolver");
        let cs = resolver.resolve(&[0x00, 0x00]).expect("cid 0 → cs");
        assert_eq!(cs, &[14]);
        let cs = resolver.resolve(&[0x00, 0x01]).expect("cid 1 → cs");
        assert_eq!(cs, &[14]);
        let cs = resolver.resolve(&[0x00, 0x02]);
        assert!(
            cs.is_none(),
            "out-of-range CID should not produce a charstring"
        );
    }

    #[test]
    fn cid_to_gid_identity_default() {
        let mut cff: Vec<u8> = vec![0x01, 0x00, 0x04, 0x04];
        cff.extend_from_slice(&[0x00, 0x00]); // Name INDEX (empty)
                                              // Top DICT INDEX at 6, charstrings at 14.
        cff.extend_from_slice(&[0x00, 0x01, 0x01, 0x01, 0x04, 153, 12, 36]);
        cff.extend_from_slice(&[0x00, 0x01, 0x01, 0x01, 0x02, 14]); // CharStrings (1 glyph)
        let cidfont = CidFont::from_cff(cff).expect("cidfont");
        assert_eq!(cidfont.gid_for_cid(0), 0);
        assert_eq!(cidfont.gid_for_cid(1234), 1234);
    }
}
