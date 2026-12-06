use std::collections::{BTreeSet, HashSet};

use lopdf::{Dictionary, Object, Stream};
use tpt_pdf_intelligence::FontSubsetter;
use ttf_parser::{Face, GlyphId};

use crate::font_program::{embed_true_type, EmbeddedFontObjects, EmbeddedGlyph, FontProgram};

pub struct FontEmbedder;

#[derive(Debug, Clone)]
pub struct EmbeddedFont {
    pub name: String,
    pub base_font: String,
    pub glyph_count: usize,
    pub units_per_em: u16,
    pub ascent: i16,
    pub descent: i16,
}

/// A simple (single-byte) TrueType font written into a document by
/// [`FontEmbedder::embed_ttf`].
#[derive(Debug, Clone)]
pub struct EmbeddedFontHandle {
    /// The `/Font` dictionary object; put it under `/Resources /Font`.
    pub font: (u32, u16),
    /// The `/BaseFont` name written into the dictionary (with a subset tag
    /// prefix when subsetting).
    pub base_font: String,
}

/// First and last character codes covered by a simple font's `/Widths`.
/// Codes are interpreted as WinAnsi; this covers printable ASCII and
/// Latin-1. The 0x80-0x9F block is approximated as Latin-1 control codes.
const FIRST_CHAR: u32 = 32;
const LAST_CHAR: u32 = 255;

/// Subset tag prefix (ISO 32000-1 §9.6.4 requires six uppercase letters and `+`).
const SUBSET_TAG: &str = "TPTSUB+";

impl FontEmbedder {
    pub fn new() -> Self {
        Self
    }

    pub fn parse_ttf(&self, font_data: &[u8]) -> crate::PdfResult<EmbeddedFont> {
        if font_data.len() < 4 {
            return Err(crate::PdfError::Generation("TTF data too short".into()));
        }
        let magic = u32::from_be_bytes([font_data[0], font_data[1], font_data[2], font_data[3]]);
        let valid_magic = matches!(magic, 0x00010000 | 0x74727565 | 0x4F54544F);
        if !valid_magic {
            return Err(crate::PdfError::Generation(format!(
                "TTF magic mismatch: 0x{:08X}",
                magic
            )));
        }
        let face = Face::parse(font_data, 0)
            .map_err(|e| crate::PdfError::Parse(format!("TrueType parse: {e}")))?;
        let mut base_font = "EmbeddedFont".to_string();
        for name in face.names().into_iter() {
            if name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME {
                if let Some(s) = name.to_string() {
                    base_font = s;
                    break;
                }
            }
        }
        Ok(EmbeddedFont {
            name: String::new(),
            base_font,
            glyph_count: face.number_of_glyphs() as usize,
            units_per_em: face.units_per_em(),
            ascent: face.ascender(),
            descent: face.descender(),
        })
    }

    /// Embed a TrueType font as a simple font (`/Subtype /TrueType`,
    /// `/Encoding /WinAnsiEncoding`) with `FontDescriptor`, `FontFile2`,
    /// `/FirstChar`, `/LastChar`, `/Widths` and a `/ToUnicode` CMap.
    ///
    /// When `subset` is true and `used` is non-empty, only the glyphs for
    /// the code points in `used` are kept, via `tpt_pdf_intelligence`'s
    /// `FontSubsetter`. Widths are always taken from the full font, so
    /// they stay correct for every code.
    pub fn embed_ttf(
        &self,
        doc: &mut lopdf::Document,
        next_id: &mut u32,
        font_data: &[u8],
        used: &HashSet<u32>,
        subset: bool,
    ) -> crate::PdfResult<EmbeddedFontHandle> {
        let info = self.parse_ttf(font_data)?;
        let program = self.program_bytes(font_data, used, subset)?;
        let full = Face::parse(font_data, 0)
            .map_err(|e| crate::PdfError::Parse(format!("TrueType parse: {e}")))?;
        let upem = full.units_per_em() as f64;
        let scale = |v: f64| (v * 1000.0 / upem).round() as i64;

        let subsetting = subset && !used.is_empty();
        let base_font = if subsetting {
            format!("{SUBSET_TAG}{}", info.base_font)
        } else {
            info.base_font.clone()
        };

        let font_file_id = alloc(next_id);
        let descriptor_id = alloc(next_id);
        let to_unicode_id = alloc(next_id);
        let font_id = alloc(next_id);

        let mut file_dict = Dictionary::new();
        file_dict.set("Length1", Object::Integer(program.len() as i64));
        file_dict.set("Length", Object::Integer(program.len() as i64));
        doc.objects.insert(
            font_file_id,
            Object::Stream(Stream::new(file_dict, program)),
        );

        let bbox = full.global_bounding_box();
        let cap_height = full.capital_height().unwrap_or(full.ascender());
        let mut descriptor = Dictionary::new();
        descriptor.set("Type", Object::Name(b"FontDescriptor".to_vec()));
        descriptor.set("FontName", Object::Name(base_font.as_bytes().to_vec()));
        descriptor.set("Flags", Object::Integer(0x20)); // Nonsymbolic
        descriptor.set(
            "FontBBox",
            Object::Array(vec![
                Object::Integer(scale(bbox.x_min as f64)),
                Object::Integer(scale(bbox.y_min as f64)),
                Object::Integer(scale(bbox.x_max as f64)),
                Object::Integer(scale(bbox.y_max as f64)),
            ]),
        );
        descriptor.set("ItalicAngle", Object::Real(f64::from(full.italic_angle())));
        descriptor.set("Ascent", Object::Integer(scale(full.ascender() as f64)));
        descriptor.set("Descent", Object::Integer(scale(full.descender() as f64)));
        descriptor.set("CapHeight", Object::Integer(scale(cap_height as f64)));
        descriptor.set("StemV", Object::Integer(80));
        descriptor.set("FontFile2", Object::Reference(font_file_id));
        doc.objects
            .insert(descriptor_id, Object::Dictionary(descriptor));

        let widths: Vec<Object> = (FIRST_CHAR..=LAST_CHAR)
            .map(|code| {
                let advance = char::from_u32(code)
                    .and_then(|c| full.glyph_index(c))
                    .and_then(|g| full.glyph_hor_advance(g))
                    .unwrap_or(0);
                Object::Integer(scale(advance as f64))
            })
            .collect();

        let mut font = Dictionary::new();
        font.set("Type", Object::Name(b"Font".to_vec()));
        font.set("Subtype", Object::Name(b"TrueType".to_vec()));
        font.set("BaseFont", Object::Name(base_font.as_bytes().to_vec()));
        font.set("FirstChar", Object::Integer(FIRST_CHAR as i64));
        font.set("LastChar", Object::Integer(LAST_CHAR as i64));
        font.set("Widths", Object::Array(widths));
        font.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
        font.set("FontDescriptor", Object::Reference(descriptor_id));
        font.set("ToUnicode", Object::Reference(to_unicode_id));
        doc.objects.insert(font_id, Object::Dictionary(font));

        let cmap = simple_to_unicode_cmap();
        let mut cmap_dict = Dictionary::new();
        cmap_dict.set("Length", Object::Integer(cmap.len() as i64));
        doc.objects.insert(
            to_unicode_id,
            Object::Stream(Stream::new(cmap_dict, cmap.into_bytes())),
        );

        Ok(EmbeddedFontHandle {
            font: font_id,
            base_font,
        })
    }

    /// Embed a Type 1 font program (PFB or PFA) as a simple `/Subtype /Type1`
    /// font with a `FontFile` stream, `FontDescriptor`, `/FirstChar 32`,
    /// `/LastChar 126`, `/Widths` and a `/ToUnicode` CMap for the ASCII range.
    ///
    /// The font's built-in encoding is used (no `/Encoding` entry is written).
    /// Widths are the charstring `hsbw` advances scaled by `FontMatrix`.
    /// Descriptor `Ascent`/`Descent` come from the `FontBBox` top and bottom;
    /// `CapHeight` is read from the `H` outline (700 if it cannot be read) and `StemV` is 80 (not read). Non-PFB/PFA
    /// input is a parse error. Limits are described in `type1.rs`.
    pub fn embed_type1(
        &self,
        doc: &mut lopdf::Document,
        next_id: &mut u32,
        font_data: &[u8],
    ) -> crate::PdfResult<EmbeddedFontHandle> {
        let prog = crate::type1::parse(font_data)?;
        let base_font = prog.font_name.clone();

        let file_id = alloc(next_id);
        let descriptor_id = alloc(next_id);
        let to_unicode_id = alloc(next_id);
        let font_id = alloc(next_id);

        // FontFile: Length1 = cleartext, Length2 = binary eexec, Length3 = trailer.
        let mut file_dict = Dictionary::new();
        file_dict.set("Length1", Object::Integer(prog.clear.len() as i64));
        file_dict.set("Length2", Object::Integer(prog.eexec.len() as i64));
        file_dict.set("Length3", Object::Integer(prog.trailer.len() as i64));
        let mut content = prog.clear.clone();
        content.extend_from_slice(&prog.eexec);
        content.extend_from_slice(&prog.trailer);
        file_dict.set("Length", Object::Integer(content.len() as i64));
        doc.objects
            .insert(file_id, Object::Stream(Stream::new(file_dict, content)));

        let bbox = prog.font_bbox.unwrap_or([0, -200, 1000, 800]);
        let mut flags = crate::font_program::FLAG_NONSYMBOLIC;
        if prog.fixed_pitch {
            flags |= crate::font_program::FLAG_FIXED_PITCH;
        }
        if prog.italic_angle.unwrap_or(0.0) != 0.0 {
            flags |= crate::font_program::FLAG_ITALIC;
        }
        let mut descriptor = Dictionary::new();
        descriptor.set("Type", Object::Name(b"FontDescriptor".to_vec()));
        descriptor.set("FontName", Object::Name(base_font.as_bytes().to_vec()));
        descriptor.set("Flags", Object::Integer(i64::from(flags)));
        descriptor.set(
            "FontBBox",
            Object::Array(bbox.iter().map(|v| Object::Integer(*v)).collect()),
        );
        descriptor.set(
            "ItalicAngle",
            Object::Real(prog.italic_angle.unwrap_or(0.0) as f64),
        );
        descriptor.set("Ascent", Object::Integer(bbox[3]));
        descriptor.set("Descent", Object::Integer(bbox[1]));
        descriptor.set("CapHeight", Object::Integer(prog.cap_height.unwrap_or(700)));
        descriptor.set("StemV", Object::Integer(prog.stem_v.unwrap_or(80)));
        descriptor.set("FontFile", Object::Reference(file_id));
        doc.objects
            .insert(descriptor_id, Object::Dictionary(descriptor));

        let first = 32u32;
        let last = 126u32;
        let widths: Vec<Object> = (first..=last)
            .map(|code| {
                let width = prog.encoding[code as usize]
                    .as_ref()
                    .and_then(|name| prog.glyph_widths.get(name))
                    .copied()
                    .unwrap_or(0);
                Object::Integer(width)
            })
            .collect();

        let mut font = Dictionary::new();
        font.set("Type", Object::Name(b"Font".to_vec()));
        font.set("Subtype", Object::Name(b"Type1".to_vec()));
        font.set("BaseFont", Object::Name(base_font.as_bytes().to_vec()));
        font.set("FirstChar", Object::Integer(first as i64));
        font.set("LastChar", Object::Integer(last as i64));
        font.set("Widths", Object::Array(widths));
        font.set("FontDescriptor", Object::Reference(descriptor_id));
        font.set("ToUnicode", Object::Reference(to_unicode_id));
        doc.objects.insert(font_id, Object::Dictionary(font));

        // ToUnicode: each ASCII code whose encoding name is a standard ASCII
        // glyph name maps to that character.
        let pairs: Vec<(u32, u32)> = (first..=last)
            .filter_map(|code| {
                let name = prog.encoding[code as usize].as_ref()?;
                let mapped = crate::type1::ascii_code_for_name(name)?;
                Some((code, u32::from(mapped)))
            })
            .collect();
        let mut cmap = String::new();
        cmap.push_str("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n");
        cmap.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
        cmap.push_str("/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n");
        cmap.push_str("1 begincodespacerange\n<00> <FF>\nendcodespacerange\n");
        cmap.push_str(&format!("{} beginbfchar\n", pairs.len()));
        for (code, uni) in pairs {
            cmap.push_str(&format!("<{:02X}> <{:04X}>\n", code, uni));
        }
        cmap.push_str(
            "endbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n",
        );
        let mut cmap_dict = Dictionary::new();
        cmap_dict.set("Length", Object::Integer(cmap.len() as i64));
        doc.objects.insert(
            to_unicode_id,
            Object::Stream(Stream::new(cmap_dict, cmap.into_bytes())),
        );

        Ok(EmbeddedFontHandle {
            font: font_id,
            base_font,
        })
    }

    /// Embed a TrueType font as a composite font (Type0 / CIDFontType2 with
    /// `Identity-H`, `FontFile2`, `ToUnicode`). `/W` holds the real advance
    /// widths of the glyphs for the code points in `used`. Subsetting follows
    /// [`FontEmbedder::embed_ttf`].
    pub fn embed_cid_font(
        &self,
        doc: &mut lopdf::Document,
        next_id: &mut u32,
        font_data: &[u8],
        used: &HashSet<u32>,
        subset: bool,
    ) -> crate::PdfResult<EmbeddedFontObjects> {
        let info = self.parse_ttf(font_data)?;
        let program_bytes = self.program_bytes(font_data, used, subset)?;
        let face = Face::parse(&program_bytes, 0)
            .map_err(|e| crate::PdfError::Parse(format!("TrueType parse: {e}")))?;

        // Glyph IDs must come from the program actually embedded, because
        // subsetting renumbers glyphs.
        let mut glyphs = Vec::new();
        let mut sorted: BTreeSet<u32> = used.iter().copied().collect();
        sorted.retain(|cp| *cp != 0);
        for cp in sorted {
            if let Some(gid) = char::from_u32(cp).and_then(|c| face.glyph_index(c)) {
                glyphs.push(EmbeddedGlyph {
                    gid: gid.0,
                    unicode: cp,
                });
            }
        }
        if glyphs.is_empty() {
            return Err(crate::PdfError::Generation(
                "none of the requested characters are mapped by the font".into(),
            ));
        }

        let widths: Vec<Object> = glyphs
            .iter()
            .flat_map(|g| {
                let advance = face.glyph_hor_advance(GlyphId(g.gid)).unwrap_or(0) as f64;
                let upem = face.units_per_em() as f64;
                let w = (advance * 1000.0 / upem).round() as i64;
                [
                    Object::Integer(g.gid as i64),
                    Object::Array(vec![Object::Integer(w)]),
                ]
            })
            .collect();

        let program = FontProgram {
            font_bytes: program_bytes,
            glyphs: glyphs.clone(),
            base_font: info.base_font.clone(),
        };
        let objects = embed_true_type(doc, next_id, &program)?;

        // embed_true_type writes a placeholder /W; replace it with real widths.
        match doc.objects.get_mut(&objects.cid_font) {
            Some(Object::Dictionary(cid)) => {
                cid.set("W", Object::Array(widths));
                cid.set("DW", Object::Integer(1000));
            }
            _ => {
                return Err(crate::PdfError::Generation(
                    "CIDFont object missing after embedding".into(),
                ))
            }
        }
        Ok(objects)
    }

    /// The font program to embed: the subset when requested and `used` is
    /// non-empty, otherwise the input bytes.
    fn program_bytes(
        &self,
        font_data: &[u8],
        used: &HashSet<u32>,
        subset: bool,
    ) -> crate::PdfResult<Vec<u8>> {
        if subset && !used.is_empty() {
            self.subset_ttf(font_data, used)
        } else {
            Ok(font_data.to_vec())
        }
    }

    pub fn subset_ttf(
        &self,
        font_data: &[u8],
        used_codepoints: &HashSet<u32>,
    ) -> crate::PdfResult<Vec<u8>> {
        let info = self.parse_ttf(font_data)?;
        if info.glyph_count == 0 {
            return Err(crate::PdfError::Generation("TTF font has no glyphs".into()));
        }
        if used_codepoints.is_empty() {
            return Ok(font_data.to_vec());
        }
        // The intelligence crate's subsetter keeps the glyphs that cover the
        // given code points and rebuilds glyf/loca/hmtx/cmap/maxp.
        FontSubsetter::new().subset_ttf(font_data, used_codepoints)
    }
}

impl Default for FontEmbedder {
    fn default() -> Self {
        Self::new()
    }
}

fn alloc(next_id: &mut u32) -> (u32, u16) {
    let id = *next_id;
    *next_id += 1;
    (id, 0)
}

/// ToUnicode CMap for simple single-byte codes `FIRST_CHAR..=LAST_CHAR`,
/// mapping each code to the Unicode scalar with the same value (Latin-1).
fn simple_to_unicode_cmap() -> String {
    let codes: Vec<u32> = (FIRST_CHAR..=LAST_CHAR)
        .filter(|c| !(0x7F..=0x9F).contains(c))
        .collect();
    let mut s = String::new();
    s.push_str("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n");
    s.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
    s.push_str("/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n");
    s.push_str("1 begincodespacerange\n<00> <FF>\nendcodespacerange\n");
    s.push_str(&format!("{} beginbfchar\n", codes.len()));
    for code in codes {
        s.push_str(&format!("<{:02X}> <{:04X}>\n", code, code));
    }
    s.push_str("endbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system_font() -> Option<Vec<u8>> {
        const CANDIDATES: &[&str] = &[
            "C:\\Windows\\Fonts\\arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        ];
        CANDIDATES.iter().find_map(|p| std::fs::read(p).ok())
    }

    #[test]
    fn subset_ttf_shrinks_arial_for_short_text() {
        let Some(bytes) = system_font() else {
            eprintln!("skipping: no system TrueType font found");
            return;
        };
        let mut used = HashSet::new();
        for c in "Hello, world!".chars() {
            used.insert(c as u32);
        }
        let embedder = FontEmbedder::new();
        let subset = embedder
            .subset_ttf(&bytes, &used)
            .expect("subset succeeded");
        assert!(
            subset.len() < bytes.len(),
            "expected subset ({} bytes) to be smaller than full font ({} bytes)",
            subset.len(),
            bytes.len()
        );
        let face = Face::parse(&subset, 0).expect("parse subset");
        assert!(face.glyph_index('H').is_some());
    }

    #[test]
    fn embed_ttf_creates_simple_font_objects_with_real_widths() {
        let Some(bytes) = system_font() else {
            eprintln!("skipping: no system TrueType font found");
            return;
        };
        let embedder = FontEmbedder::new();
        let mut doc = lopdf::Document::with_version("1.7");
        let mut next_id = 1u32;
        let used: HashSet<u32> = "Hi".chars().map(|c| c as u32).collect();
        let handle = embedder
            .embed_ttf(&mut doc, &mut next_id, &bytes, &used, true)
            .expect("embed");
        let Some(Object::Dictionary(font)) = doc.objects.get(&handle.font) else {
            panic!("font dictionary missing");
        };
        assert_eq!(
            font.get(b"Subtype").unwrap().as_name().unwrap(),
            b"TrueType"
        );
        assert_eq!(font.get(b"FirstChar").unwrap().as_i64().unwrap(), 32);
        assert_eq!(font.get(b"LastChar").unwrap().as_i64().unwrap(), 255);
        let widths = font.get(b"Widths").unwrap().as_array().unwrap();
        assert_eq!(widths.len(), (LAST_CHAR - FIRST_CHAR + 1) as usize);
        // 'i' is narrower than 'H' in every common UI font.
        let w_of = |c: char| widths[c as usize - FIRST_CHAR as usize].as_i64().unwrap();
        assert!(w_of('H') > 0);
        assert!(w_of('i') < w_of('H'));
        assert!(font.get(b"ToUnicode").is_ok());
        assert!(font.get(b"FontDescriptor").is_ok());
        assert!(handle.base_font.starts_with(SUBSET_TAG));
    }

    #[test]
    fn embed_type1_rejects_non_type1_and_truncated_headers() {
        let embedder = FontEmbedder::new();
        let mut doc = lopdf::Document::with_version("1.7");
        let mut next_id = 1u32;
        assert!(matches!(
            embedder.embed_type1(&mut doc, &mut next_id, b"not a font"),
            Err(crate::PdfError::Parse(_))
        ));
        // A valid header with no eexec section cannot be embedded.
        assert!(matches!(
            embedder.embed_type1(&mut doc, &mut next_id, b"%!PS-AdobeFont-1.0: Test"),
            Err(crate::PdfError::Parse(_))
        ));
    }

    /// Embeds a real Type 1 font when one is present under
    /// `tests/fixtures/` (`*.pfb` or `*.pfa`). No font is shipped with the
    /// crate, so without a fixture this test reports a skip and passes.
    #[test]
    fn embed_type1_fixture_when_present() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let fixture = std::fs::read_dir(&dir).ok().and_then(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .find(|p| matches!(p.extension().and_then(|x| x.to_str()), Some("pfb" | "pfa")))
        });
        let Some(path) = fixture else {
            eprintln!(
                "skipping embed_type1_fixture_when_present: no .pfb/.pfa fixture in {}",
                dir.display()
            );
            return;
        };
        let bytes = std::fs::read(&path).expect("read Type 1 fixture");
        let embedder = FontEmbedder::new();
        let mut doc = lopdf::Document::with_version("1.7");
        let mut next_id = 1u32;
        let handle = embedder
            .embed_type1(&mut doc, &mut next_id, &bytes)
            .expect("embed Type 1 fixture");
        let Some(Object::Dictionary(font)) = doc.objects.get(&handle.font) else {
            panic!("font dictionary missing");
        };
        assert_eq!(font.get(b"Subtype").unwrap().as_name().unwrap(), b"Type1");
        let widths = font.get(b"Widths").unwrap().as_array().unwrap();
        assert_eq!(widths.len(), 95);
        // Lowercase 'i' is narrower than 'M' in every common Type 1 text face.
        let w = |c: char| widths[c as usize - 32].as_i64().unwrap();
        assert!(w('M') > w('i') && w('i') > 0);
    }

    #[test]
    fn to_unicode_cmap_maps_latin1_codes() {
        let cmap = simple_to_unicode_cmap();
        assert!(cmap.contains("<41> <0041>"));
        assert!(cmap.contains("<FF> <00FF>"));
        assert!(!cmap.contains("<7F> "));
    }
}

#[cfg(test)]
mod cid_tests {
    use super::*;

    fn system_font() -> Option<Vec<u8>> {
        [
            "C:/Windows/Fonts/arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        ]
        .iter()
        .find_map(|p| std::fs::read(p).ok())
    }

    #[test]
    fn embed_cid_font_writes_type0_with_real_widths() {
        let Some(bytes) = system_font() else {
            eprintln!("skipping: no system TrueType font found");
            return;
        };
        let embedder = FontEmbedder::new();
        let mut doc = lopdf::Document::with_version("1.7");
        let mut next_id = 1u32;
        let used: HashSet<u32> = "Hi".chars().map(|c| c as u32).collect();
        let objs = embedder
            .embed_cid_font(&mut doc, &mut next_id, &bytes, &used, true)
            .expect("embed CID font");
        let Some(Object::Dictionary(type0)) = doc.objects.get(&objs.type0) else {
            panic!("Type0 dictionary missing");
        };
        assert_eq!(type0.get(b"Subtype").unwrap().as_name().unwrap(), b"Type0");
        let Some(Object::Dictionary(cid)) = doc.objects.get(&objs.cid_font) else {
            panic!("CIDFont dictionary missing");
        };
        let w = cid.get(b"W").unwrap().as_array().unwrap();
        // Entries are `gid [width]` pairs, one per glyph, with a non-zero width.
        assert_eq!(w.len() % 2, 0);
        assert!(w.len() >= 4, "expected at least two glyph entries");
        let width = w[1].as_array().unwrap()[0].as_i64().unwrap();
        assert!(width > 0, "real advance width expected, got {width}");
    }
}
