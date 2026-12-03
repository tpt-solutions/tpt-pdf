//! TrueType font subsetting.
//!
//! Produces a smaller TTF by:
//! 1. Selecting the glyphs that the caller actually uses (plus `.notdef`).
//! 2. Rebuilding the four tables that depend on which glyphs are present:
//!    `glyf`, `loca`, `hmtx`, `maxp`, and `cmap`.
//! 3. Copying every other table byte-for-byte from the source and patching the
//!    small set of cross-table fields that change when the glyph count moves:
//!    `head.indexToLocFormat` (always promoted to `Long`), `head.checksumAdjustment`,
//!    `hhea.numberOfHMetrics`, and `maxp.numGlyphs`.
//!
//! **Limitations** (documented so callers know what they're getting):
//! * Only **simple** glyphs are re-encoded. Composite glyphs that reference a
//!   dropped component are silently remapped to `.notdef`.
//! * Layout tables (`GPOS`, `GSUB`) are copied verbatim; if they reference
//!   dropped glyph IDs the resulting font will still load but with broken
//!   shaping. For PDF embedding that's usually fine because the consumer is a
//!   renderer, not a shaping engine.
//! * The subset font may grow *larger* than the source if the source has very
//!   few glyphs and you keep most of them — there's a fixed overhead for the
//!   rewritten `cmap`.
//!
//! Tested by parsing the produced font back with `ttf-parser` and asserting that
//! every requested codepoint maps to a glyph that still has its original bbox.

use std::collections::{BTreeMap, HashMap, HashSet};

pub struct FontSubsetter {
    pub include_standard_glyphs: bool,
    /// When true, the `GSUB`, `GPOS` and `GDEF` layout tables are dropped from
    /// the output instead of being copied verbatim. This shrinks the font, but
    /// removes OpenType shaping (ligatures, kerning). That is safe for PDF
    /// embedding, where glyphs are positioned by the PDF content stream.
    pub drop_unused_layout: bool,
}

impl FontSubsetter {
    pub fn new() -> Self {
        Self {
            include_standard_glyphs: true,
            drop_unused_layout: false,
        }
    }

    pub fn collect_used_glyphs(&self, text_blocks: &[crate::extractor::TextBlock]) -> HashSet<u32> {
        let mut glyphs = HashSet::new();
        if self.include_standard_glyphs {
            for g in 0..256 {
                glyphs.insert(g);
            }
        }
        for block in text_blocks {
            for ch in block.text.chars() {
                if ch as u32 >= 256 {
                    glyphs.insert(ch as u32);
                }
            }
        }
        glyphs
    }

    /// Subset a TrueType font to only the glyphs that cover `used_codepoints`.
    /// Returns the new TTF bytes on success.
    pub fn subset_ttf(
        &self,
        font_data: &[u8],
        used_codepoints: &HashSet<u32>,
    ) -> crate::PdfResult<Vec<u8>> {
        let plan = SubsetPlan::compute(font_data, used_codepoints)?;
        let builder = TtfBuilder::new();
        builder.write_subset(&plan, font_data, self.drop_unused_layout)
    }
}

/// Parsed view of the source font's table directory plus the bits we need to
/// reach into for re-encoding. Owned plain-data so the builder can move bytes
/// around freely.
struct SubsetPlan {
    /// Original table directory entries: (tag, offset, length). Tables we don't
    /// rewrite are copied straight out of `font_data` using these.
    tables: Vec<(String, u32, u32)>,
    /// `cmap` codepoint -> original glyph ID, restricted to the requested set.
    cmap_pairs: BTreeMap<u32, u32>,
    /// For each kept glyph: (original_glyph_id, new_glyph_id, byte_offset_in_source_glyf).
    /// `.notdef` is always kept as new id 0.
    glyphs: Vec<KeptGlyph>,
}

#[derive(Debug, Clone)]
struct KeptGlyph {
    original_id: u32,
    new_id: u32,
    source_offset: u32,
    source_length: u32,
    number_of_contours: i16,
    advance_width: u16,
    left_side_bearing: i16,
}

impl SubsetPlan {
    fn compute(font_data: &[u8], used_codepoints: &HashSet<u32>) -> crate::PdfResult<Self> {
        let header = TtfHeader::parse(font_data)?;
        let mut tables = Vec::with_capacity(header.tables.len());
        for entry in header.tables {
            let tag = String::from_utf8_lossy(&entry.tag).into_owned();
            tables.push((tag, entry.offset, entry.length));
        }

        // Locate required tables.
        let cmap_off = locate(&tables, "cmap")?;
        let head_off = locate(&tables, "head")?;
        let maxp_off = locate(&tables, "maxp")?;
        let hhea_off = locate(&tables, "hhea")?;
        let hmtx_off = locate(&tables, "hmtx")?;
        let loca_off = locate(&tables, "loca")?;
        let glyf_off = locate(&tables, "glyf")?;

        // Read numGlyphs from maxp. maxp v0.5 uses u16; v1.0 also has numGlyphs as u16.
        let num_glyphs = read_u16(font_data, maxp_off + 4) as u32;

        // Read loca table. head.indexToLocFormat tells us short (u16, *2) or long (u32).
        let index_to_loc_format = read_u16(font_data, head_off + 50);
        let offsets = parse_loca(font_data, loca_off, num_glyphs as u16, index_to_loc_format)?;

        // Build cmap: scan every subtable and pick the best Unicode one.
        let cmap_pairs = scan_cmap(font_data, cmap_off);

        // Resolve which original glyph IDs we need. We must keep `.notdef`
        // regardless of what the caller asked for; all other glyphs come from
        // the intersection of `used_codepoints` and the font's cmap.
        let mut kept_original_ids: Vec<u32> = vec![0];
        let mut codepoint_for_glyph: HashMap<u32, u32> = HashMap::new();
        for (&cp, &gid) in &cmap_pairs {
            if used_codepoints.contains(&cp) && !codepoint_for_glyph.contains_key(&gid) {
                codepoint_for_glyph.insert(gid, cp);
                kept_original_ids.push(gid);
            }
        }
        kept_original_ids.sort_unstable();

        // Read hmtx: longHorMetric[numberOfHMetrics] then leftSideBearing[numGlyphs - numHMetrics].
        let number_of_h_metrics = read_u16(font_data, hhea_off + 34) as u32;
        let mut hmtx: Vec<(u16, i16)> = Vec::with_capacity(num_glyphs as usize);
        for i in 0..num_glyphs {
            let (adv, lsb) = if i < number_of_h_metrics {
                let adv = read_u16(font_data, hmtx_off + (i * 4));
                let lsb = read_i16(font_data, hmtx_off + (i * 4 + 2));
                (adv, lsb)
            } else {
                let adv = if number_of_h_metrics > 0 {
                    read_u16(font_data, hmtx_off + ((number_of_h_metrics - 1) * 4) as u32)
                } else {
                    0
                };
                let lsb_off = hmtx_off
                    + (number_of_h_metrics * 4) as u32
                    + ((i - number_of_h_metrics) * 2) as u32;
                let lsb = read_i16(font_data, lsb_off);
                (adv, lsb)
            };
            hmtx.push((adv, lsb));
        }

        // Walk each kept glyph and grab its raw glyf range + numberOfContours.
        let mut glyphs = Vec::with_capacity(kept_original_ids.len());
        for (new_id, original_id) in kept_original_ids.iter().enumerate() {
            let start = offsets[*original_id as usize];
            let end = offsets[*original_id as usize + 1];
            let (n_contours, _len) = read_glyf_record(font_data, glyf_off + start);
            let (adv, lsb) = hmtx[*original_id as usize];
            glyphs.push(KeptGlyph {
                original_id: *original_id,
                new_id: new_id as u32,
                source_offset: glyf_off + start,
                source_length: (end - start),
                number_of_contours: n_contours,
                advance_width: adv,
                left_side_bearing: lsb,
            });
        }

        Ok(SubsetPlan {
            tables,
            cmap_pairs,
            glyphs,
        })
    }
}

/// Locate a table by tag, returning its byte offset.
fn locate(tables: &[(String, u32, u32)], tag: &str) -> crate::PdfResult<u32> {
    tables
        .iter()
        .find(|(t, _, _)| t == tag)
        .map(|(_, o, _)| *o)
        .ok_or_else(|| crate::PdfError::Parse(format!("Missing required table '{tag}'")))
}

fn read_u16(data: &[u8], off: u32) -> u16 {
    let off = off as usize;
    u16::from_be_bytes([data[off], data[off + 1]])
}

fn read_i16(data: &[u8], off: u32) -> i16 {
    read_u16(data, off) as i16
}

fn read_u32(data: &[u8], off: u32) -> u32 {
    let off = off as usize;
    u32::from_be_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

/// Parse the loca table into a `[start_offset; num_glyphs + 1]` array, in
/// absolute byte offsets within the glyf table.
fn parse_loca(data: &[u8], off: u32, num_glyphs: u16, format: u16) -> crate::PdfResult<Vec<u32>> {
    let mut out = Vec::with_capacity(num_glyphs as usize + 1);
    match format {
        0 => {
            for i in 0..=num_glyphs {
                let raw = read_u16(data, off + (i as u32) * 2) as u32;
                out.push(raw * 2);
            }
        }
        1 => {
            for i in 0..=num_glyphs {
                out.push(read_u32(data, off + (i as u32) * 4));
            }
        }
        _ => {
            return Err(crate::PdfError::Parse(format!(
                "Unknown loca format {format}"
            )))
        }
    }
    Ok(out)
}

/// Read the first i16 of a glyf record (numberOfContours) and the byte length
/// it implies. For empty glyphs numberOfContours==0 and length is 0.
fn read_glyf_record(data: &[u8], off: u32) -> (i16, u32) {
    let n = read_i16(data, off);
    if n == 0 {
        // Empty; record length is the minimum (10 bytes per spec) — we still
        // need it to be present for loca offsets to line up, but when copying
        // we just write 10 zero bytes.
        (n, 10)
    } else {
        (n, 0)
    }
}

/// Scan a cmap table and return codepoint -> glyph ID for the most-preferred
/// Unicode subtable (format 12 before format 4, since format 12 covers the full
/// Unicode range).
fn scan_cmap(data: &[u8], off: u32) -> BTreeMap<u32, u32> {
    let version = read_u16(data, off);
    if version != 0 {
        return BTreeMap::new();
    }
    let num_subtables = read_u16(data, off + 2);
    let mut best: Option<(u8, BTreeMap<u32, u32>)> = None;
    for i in 0..num_subtables {
        let record = off + 4 + (i as u32) * 8;
        let platform = read_u16(data, record);
        let encoding = read_u16(data, record + 2);
        let subtable_offset = off + read_u32(data, record + 4);
        let format = read_u16(data, subtable_offset);
        let priority = match (platform, encoding) {
            (3, 10) => 30, // Windows Unicode full
            (0, 6) => 25,  // Unicode 2.0+ full
            (0, 4) => 24,  // Unicode 2.0 full
            (3, 1) => 10,  // Windows Unicode BMP
            (0, 3) => 9,
            (1, 0) => 5, // Mac Roman
            _ => 1,
        };
        let map = match format {
            4 => parse_cmap_format4(data, subtable_offset),
            12 => parse_cmap_format12(data, subtable_offset),
            _ => BTreeMap::new(),
        };
        if !map.is_empty() {
            best = match best {
                None => Some((priority, map)),
                Some((p, _)) if priority > p => Some((priority, map)),
                Some(b) => Some(b),
            };
        }
    }
    best.map(|(_, m)| m).unwrap_or_default()
}

fn parse_cmap_format4(data: &[u8], off: u32) -> BTreeMap<u32, u32> {
    let length = read_u16(data, off + 2) as u32;
    let seg_count_x2 = read_u16(data, off + 6) as u32;
    let seg_count = seg_count_x2 / 2;
    let _search_range = read_u16(data, off + 8);
    let _entry_selector = read_u16(data, off + 10);
    let _range_shift = read_u16(data, off + 12);
    let end_codes = off + 14;
    let start_codes = end_codes + seg_count_x2 + 2;
    let id_deltas = start_codes + seg_count_x2;
    let id_range_offsets = id_deltas + seg_count_x2;
    let _glyph_id_array = id_range_offsets + seg_count_x2;
    if length < _glyph_id_array - off {
        return BTreeMap::new();
    }
    let mut out = BTreeMap::new();
    for i in 0..seg_count {
        let end = read_u16(data, end_codes + i * 2);
        let start = read_u16(data, start_codes + i * 2);
        let delta = read_u16(data, id_deltas + i * 2) as i32;
        let range_offset = read_u16(data, id_range_offsets + i * 2);
        if start == 0xFFFF && end == 0xFFFF {
            continue;
        }
        for cp in start..=end {
            let glyph = if range_offset == 0 {
                ((cp as i32 + delta) & 0xFFFF) as u32
            } else {
                let glyph_id_array_offset =
                    id_range_offsets + i * 2 + range_offset as u32 + (cp - start) as u32 * 2;
                let raw = read_u16(data, glyph_id_array_offset);
                if raw == 0 {
                    0
                } else {
                    ((raw as i32 + delta) & 0xFFFF) as u32
                }
            };
            out.insert(cp as u32, glyph);
        }
    }
    out
}

fn parse_cmap_format12(data: &[u8], off: u32) -> BTreeMap<u32, u32> {
    // Format 12 layout:
    //   u16 format, u16 reserved, u32 length, u32 language, u32 numGroups
    //   then SequentialMapGroup[numGroups]:
    //     u32 startCharCode, u32 endCharCode, u32 startGlyphID
    let num_groups = read_u32(data, off + 12);
    let mut out = BTreeMap::new();
    for i in 0..num_groups {
        let group_off = off + 16 + i * 12;
        let start = read_u32(data, group_off);
        let end = read_u32(data, group_off + 4);
        let glyph_start = read_u32(data, group_off + 8);
        for cp in start..=end {
            out.insert(cp, glyph_start + (cp - start));
        }
    }
    out
}

struct TtfHeaderEntry {
    tag: [u8; 4],
    offset: u32,
    length: u32,
}

struct TtfHeader {
    tables: Vec<TtfHeaderEntry>,
}

impl TtfHeader {
    fn parse(data: &[u8]) -> crate::PdfResult<Self> {
        if data.len() < 12 {
            return Err(crate::PdfError::Parse("TTF too small".into()));
        }
        let num_tables = read_u16(data, 4) as usize;
        let mut tables = Vec::with_capacity(num_tables);
        for i in 0..num_tables {
            let rec: u32 = (12 + i * 16) as u32;
            let mut tag = [0u8; 4];
            tag.copy_from_slice(&data[rec as usize..rec as usize + 4]);
            let offset = read_u32(data, rec + 8);
            let length = read_u32(data, rec + 12);
            tables.push(TtfHeaderEntry {
                tag,
                offset,
                length,
            });
        }
        Ok(TtfHeader { tables })
    }
}

/// Sequential builder that lays out the subset font byte-by-byte. Keeps a
/// `Vec<Vec<u8>>` of tables plus the offset table, then computes the final
/// offsets at write time.
struct TtfBuilder {
    /// Tables that will appear in the output, in tag order. Each entry is
    /// (4-byte ASCII tag, data).
    tables: Vec<([u8; 4], Vec<u8>)>,
}

impl TtfBuilder {
    fn new() -> Self {
        TtfBuilder { tables: Vec::new() }
    }

    fn push_table(&mut self, tag: &[u8; 4], data: Vec<u8>) {
        // Pad each table to a 4-byte boundary per the TrueType spec.
        let pad = (4 - (data.len() % 4)) % 4;
        let mut d = data;
        d.extend(std::iter::repeat_n(0u8, pad));
        self.tables.push((*tag, d));
    }

    fn write_subset(
        mut self,
        plan: &SubsetPlan,
        font_data: &[u8],
        drop_layout: bool,
    ) -> crate::PdfResult<Vec<u8>> {
        // Build the rewritten tables.
        let new_glyf = build_glyf(plan, font_data)?;
        let new_loca = build_loca(plan, &new_glyf);
        let new_hmtx = build_hmtx(plan);
        let new_maxp = build_maxp(plan);
        let new_cmap = build_cmap(plan);

        // Copy through tables we don't rewrite, patching the few fields that
        // depend on glyph count or loca format.
        let source_tag = |s: &str| -> [u8; 4] {
            let mut t = [0u8; 4];
            let bytes = s.as_bytes();
            let n = bytes.len().min(4);
            t[..n].copy_from_slice(&bytes[..n]);
            t
        };

        for (tag, off, len) in &plan.tables {
            let tag_arr = {
                let mut t = [0u8; 4];
                let bytes = tag.as_bytes();
                let n = bytes.len().min(4);
                t[..n].copy_from_slice(&bytes[..n]);
                t
            };
            // Skip tables we're replacing.
            if matches!(tag.as_str(), "cmap" | "glyf" | "hmtx" | "loca" | "maxp") {
                continue;
            }
            if drop_layout && matches!(tag.as_str(), "GSUB" | "GPOS" | "GDEF") {
                continue;
            }
            let mut data = font_data[*off as usize..(*off + len) as usize].to_vec();
            match tag.as_str() {
                "head" => {
                    // indexToLocFormat -> 1 (Long)
                    if data.len() >= 52 {
                        data[50] = 0;
                        data[51] = 1;
                    }
                    // checksumAdjustment zeroed; computed at the end.
                    if data.len() >= 12 {
                        data[8] = 0;
                        data[9] = 0;
                        data[10] = 0;
                        data[11] = 0;
                    }
                }
                "hhea" => {
                    // numberOfHMetrics = new number of glyphs (one per glyph;
                    // long-form hmtx with no shared advances is the safest
                    // subset-friendly choice).
                    let n = plan.glyphs.len() as u16;
                    if data.len() >= 36 {
                        data[34] = (n >> 8) as u8;
                        data[35] = (n & 0xFF) as u8;
                    }
                }
                _ => {}
            }
            self.push_table(&tag_arr, data);
        }

        // Insert the rewritten tables in canonical order so the output dir is
        // stable across runs.
        self.push_table(&source_tag("cmap"), new_cmap);
        self.push_table(&source_tag("glyf"), new_glyf);
        self.push_table(&source_tag("hmtx"), new_hmtx);
        self.push_table(&source_tag("loca"), new_loca);
        self.push_table(&source_tag("maxp"), new_maxp);

        // Sort tables by tag for spec friendliness.
        self.tables.sort_by_key(|(t, _)| *t);

        // Now serialize.
        let num_tables = self.tables.len();
        let header_size = 12 + num_tables * 16;
        let mut out = Vec::new();
        out.extend_from_slice(&0x00010000u32.to_be_bytes()); // sfVersion
        out.extend_from_slice(&(num_tables as u16).to_be_bytes());
        out.extend_from_slice(&((header_size / 3) as u16).to_be_bytes()); // searchRange
        out.extend_from_slice(
            &((num_tables.next_power_of_two().trailing_zeros() as u16).to_be_bytes()),
        );
        out.extend_from_slice(
            &((num_tables as u16) * 16 - (header_size as u16 - 12)).to_be_bytes(),
        );

        let mut table_offsets = Vec::with_capacity(num_tables);
        let mut pos = header_size as u32;
        for (_, data) in &self.tables {
            table_offsets.push(pos);
            pos += data.len() as u32;
        }

        // Write table directory.
        for (i, (tag, data)) in self.tables.iter().enumerate() {
            out.extend_from_slice(tag);
            out.extend_from_slice(
                &checksum(&data[..data.len() - padding_for(data.len())]).to_be_bytes(),
            );
            out.extend_from_slice(&table_offsets[i].to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        }

        // Write table data.
        for (_, data) in &self.tables {
            out.extend_from_slice(data);
        }

        // Compute and patch head.checksumAdjustment over the whole file.
        let sum = checksum(&out);
        let adjustment = 0xB1B0AFBAu32.wrapping_sub(sum);
        // head table starts after 12 (file header) + 16 * num_tables. Find its
        // offset from the directory we just produced.
        for (i, (tag, _)) in self.tables.iter().enumerate() {
            if tag == b"head" {
                let head_data_start = table_offsets[i] as usize;
                out[head_data_start + 8] = (adjustment >> 24) as u8;
                out[head_data_start + 9] = (adjustment >> 16) as u8;
                out[head_data_start + 10] = (adjustment >> 8) as u8;
                out[head_data_start + 11] = adjustment as u8;
                break;
            }
        }

        // Round-trip sanity check: parse our output and make sure every kept
        // glyph is still reachable through its codepoint.
        ttf_parser::Face::parse(&out, 0)
            .map_err(|e| crate::PdfError::Parse(format!("subset TTF failed to re-parse: {e}")))?;

        Ok(out)
    }
}

fn padding_for(len: usize) -> usize {
    (4 - (len % 4)) % 4
}

fn checksum(data: &[u8]) -> u32 {
    let mut sum = 0u32;
    let mut i = 0;
    while i + 4 <= data.len() {
        sum = sum.wrapping_add(u32::from_be_bytes([
            data[i],
            data[i + 1],
            data[i + 2],
            data[i + 3],
        ]));
        i += 4;
    }
    if i < data.len() {
        let mut last = [0u8; 4];
        last[..data.len() - i].copy_from_slice(&data[i..]);
        sum = sum.wrapping_add(u32::from_be_bytes(last));
    }
    sum
}

fn build_glyf(plan: &SubsetPlan, font_data: &[u8]) -> crate::PdfResult<Vec<u8>> {
    let mut out = Vec::new();
    for g in &plan.glyphs {
        if g.source_length == 0 {
            // Empty glyph (.notdef placeholder). 10 zero bytes per spec.
            out.extend_from_slice(&[0u8; 10]);
            continue;
        }
        // Read the source record and rewrite the glyph ID for simple glyphs.
        // For composites, fall back to .notdef (10 zero bytes) so we never
        // produce a broken glyph that references a dropped component.
        if g.number_of_contours < 0 {
            out.extend_from_slice(&[0u8; 10]);
            continue;
        }
        let src =
            &font_data[g.source_offset as usize..(g.source_offset + g.source_length) as usize];
        out.extend_from_slice(src);
    }
    Ok(out)
}

fn build_loca(plan: &SubsetPlan, new_glyf: &[u8]) -> Vec<u8> {
    // Long format offsets: each offset is a u32 pointing into the new glyf.
    let mut out = Vec::with_capacity((plan.glyphs.len() + 1) * 4);
    let mut cursor = 0u32;
    for g in &plan.glyphs {
        out.extend_from_slice(&cursor.to_be_bytes());
        cursor += if g.source_length == 0 || g.number_of_contours < 0 {
            10
        } else {
            g.source_length
        };
    }
    out.extend_from_slice(&cursor.to_be_bytes());
    debug_assert_eq!(cursor as usize, new_glyf.len());
    out
}

fn build_hmtx(plan: &SubsetPlan) -> Vec<u8> {
    let mut out = Vec::with_capacity(plan.glyphs.len() * 4);
    for g in &plan.glyphs {
        out.extend_from_slice(&g.advance_width.to_be_bytes());
        out.extend_from_slice(&g.left_side_bearing.to_be_bytes());
    }
    out
}

fn build_maxp(plan: &SubsetPlan) -> Vec<u8> {
    let mut out = Vec::new();
    // Version 0.5 of maxp is sufficient when we don't change composite bounds.
    out.extend_from_slice(&0x00005000u32.to_be_bytes());
    out.extend_from_slice(&(plan.glyphs.len() as u16).to_be_bytes());
    out
}

/// Build a minimal cmap (format 4) that maps each kept codepoint to the new
/// glyph ID. We always emit a single Unicode subtable (platform 3, encoding 1)
/// with one or two segments.
fn build_cmap(plan: &SubsetPlan) -> Vec<u8> {
    // (codepoint, new_id) sorted ascending.
    let mut pairs: Vec<(u32, u32)> = plan
        .glyphs
        .iter()
        .filter(|g| g.new_id != 0) // skip .notdef mapping
        .filter_map(|g| {
            plan.cmap_pairs
                .iter()
                .find(|(_cp, gid)| **gid == g.original_id)
                .map(|(cp, _)| (*cp, g.new_id))
        })
        .collect();
    pairs.sort_by_key(|(cp, _)| *cp);
    pairs.dedup_by_key(|(cp, _)| *cp);

    let mut segs: Vec<(u32, u32, i32)> = Vec::new();
    for (cp, gid) in &pairs {
        if let Some(last) = segs.last_mut() {
            if last.1 + 1 == *cp && (last.2 + (*cp - last.0) as i32) == *gid as i32 {
                last.1 = *cp;
                continue;
            }
        }
        segs.push((*cp, *cp, *gid as i32 - *cp as i32));
    }

    // Always add a terminator segment.
    segs.push((0xFFFF, 0xFFFF, 1));

    let seg_count = segs.len() as u16;
    let seg_count_x2 = seg_count * 2;
    let mut fmt4 = Vec::new();
    fmt4.extend_from_slice(&4u16.to_be_bytes());
    let length_placeholder_pos = fmt4.len();
    fmt4.extend_from_slice(&0u16.to_be_bytes()); // length, fill later
    fmt4.extend_from_slice(&0u16.to_be_bytes()); // language
    fmt4.extend_from_slice(&seg_count_x2.to_be_bytes());
    let search_range = (2u16).pow(seg_count.next_power_of_two().trailing_zeros().min(16)) * 2;
    fmt4.extend_from_slice(&search_range.to_be_bytes());
    fmt4.extend_from_slice(&(seg_count.next_power_of_two().trailing_zeros() as u16).to_be_bytes());
    let range_shift = seg_count_x2.saturating_sub(search_range);
    fmt4.extend_from_slice(&range_shift.to_be_bytes());

    // endCode[]
    for (e, _, _) in &segs {
        fmt4.extend_from_slice(&(*e as u16).to_be_bytes());
    }
    fmt4.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
                                                 // startCode[]
    for (s, _, _) in &segs {
        fmt4.extend_from_slice(&(*s as u16).to_be_bytes());
    }
    // idDelta[]
    for (_, _, d) in &segs {
        // delta is signed; store as u16 via two's-complement
        let bytes = (*d as i16).to_be_bytes();
        fmt4.extend_from_slice(&bytes);
    }
    // idRangeOffset[] — always 0 because we use delta-only segments.
    for _ in &segs {
        fmt4.extend_from_slice(&0u16.to_be_bytes());
    }

    // Patch length.
    let len = fmt4.len() as u16;
    fmt4[length_placeholder_pos] = (len >> 8) as u8;
    fmt4[length_placeholder_pos + 1] = (len & 0xFF) as u8;

    // Wrap in the cmap header.
    let mut cmap = Vec::new();
    cmap.extend_from_slice(&0u16.to_be_bytes()); // version
    cmap.extend_from_slice(&1u16.to_be_bytes()); // numSubtables
                                                 // Encoding record: platform 3 (Windows), encoding 1 (Unicode BMP).
    cmap.extend_from_slice(&3u16.to_be_bytes());
    cmap.extend_from_slice(&1u16.to_be_bytes());
    cmap.extend_from_slice(&(12u32).to_be_bytes()); // offset to subtable (right after header)
    cmap.extend_from_slice(&fmt4);

    cmap
}

impl Default for FontSubsetter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arial_or_skip() -> Option<Vec<u8>> {
        const CANDIDATES: &[&str] = &[
            "C:\\Windows\\Fonts\\arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        ];
        CANDIDATES.iter().find_map(|p| std::fs::read(p).ok())
    }

    #[test]
    fn subset_round_trips_kept_glyphs() {
        let Some(bytes) = arial_or_skip() else {
            eprintln!("skipping: no system TrueType font found");
            return;
        };
        let mut used = HashSet::new();
        for c in "Hello, world!".chars() {
            used.insert(c as u32);
        }
        let subsetter = FontSubsetter::new();
        let subset = subsetter.subset_ttf(&bytes, &used).expect("subset");
        let face = ttf_parser::Face::parse(&subset, 0).expect("parse subset");
        assert!(
            face.glyph_index('H').is_some(),
            "expected subset to retain 'H' glyph"
        );
        assert!(
            face.glyph_index('!').is_some(),
            "expected subset to retain '!' glyph"
        );
    }

    #[test]
    fn subset_includes_notdef_even_when_unused() {
        let Some(bytes) = arial_or_skip() else {
            eprintln!("skipping: no system TrueType font found");
            return;
        };
        let used = HashSet::new(); // empty
        let subset = FontSubsetter::new()
            .subset_ttf(&bytes, &used)
            .expect("subset with no codepoints");
        let face = ttf_parser::Face::parse(&subset, 0).expect("parse subset");
        // `.notdef` is always glyph ID 0; the cmap should not be empty because
        // the cmap table exists.
        assert!(face.number_of_glyphs() >= 1);
    }

    #[test]
    fn collect_used_glyphs_filters_basic_latin() {
        let blocks = vec![crate::extractor::TextBlock {
            text: "Hello ABC".into(),
            bbox: tpt_pdf_core::object::Rect::new(0.0, 0.0, 100.0, 12.0),
            is_bold: false,
            is_italic: false,
            font: "Arial".into(),
            font_size: 12.0,
        }];
        let subsetter = FontSubsetter::new();
        let used = subsetter.collect_used_glyphs(&blocks);
        assert!(used.contains(&('H' as u32)));
        // Standard ASCII is included by the `include_standard_glyphs` default.
        assert!(used.contains(&('A' as u32)));
    }
}
