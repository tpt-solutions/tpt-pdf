//! Build the PDF font dictionary hierarchy for an embedded TrueType font.
//!
//! The standard "TrueType via CIDFont" hierarchy used by every PDF consumer
//! looks like this:
//!
//! ```text
//! Type0 font        (refs DescendantFonts, Encoding=CMap)
//!   └─ CIDFontType2 (refs FontDescriptor, CIDToGIDMap=Identity)
//!        └─ FontDescriptor (refs FontFile2 stream)
//!             └─ FontFile2 stream (the actual TrueType bytes)
//! ```
//!
//! Plus an optional `ToUnicode` CMap stream so that text extractors can map
//! glyph IDs back to Unicode. We emit a minimal Identity-H `ToUnicode`
//! mapping for whichever glyphs are actually used.
//!
//! The intention here is the minimum that every PDF consumer will accept;
//! nothing exotic (no vertical writing, no CFF fonts, no CIDToGIDMap stream).
use std::collections::BTreeMap;

use lopdf::{Dictionary, Object, Stream};

use crate::PdfResult;

/// FontDescriptor `/Flags` bit 1: fixed pitch.
pub(crate) const FLAG_FIXED_PITCH: u32 = 1 << 0;
/// FontDescriptor `/Flags` bit 3: symbolic (font has its own encoding).
pub(crate) const FLAG_NONSYMBOLIC: u32 = 1 << 5;
/// FontDescriptor `/Flags` bit 7: italic.
pub(crate) const FLAG_ITALIC: u32 = 1 << 6;

/// FontDescriptor metrics in PDF glyph space (1000 units per em).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DescriptorMetrics {
    pub font_bbox: [i64; 4],
    pub ascent: i64,
    pub descent: i64,
    pub cap_height: i64,
    pub italic_angle: f64,
    pub stem_v: i64,
    pub flags: u32,
}

/// Scale a value in font units to the PDF 1000-unit glyph space.
pub(crate) fn scale_to_1000(value: f64, units_per_em: f64) -> i64 {
    (value * 1000.0 / units_per_em).round() as i64
}

/// Read FontDescriptor metrics from a TrueType or OpenType program.
///
/// Sources (via `ttf-parser`):
/// * `FontBBox`: `head` xMin/yMin/xMax/yMax.
/// * `Ascent` / `Descent`: `OS/2` typo metrics when `USE_TYPO_METRICS` is set,
///   otherwise `hhea` ascender/descender.
/// * `CapHeight`: `OS/2` `sCapHeight` (version 2+). Falls back to 700 when the
///   table is absent or too old to carry it.
/// * `ItalicAngle`: `post` italicAngle.
/// * `Flags`: nonsymbolic, plus fixed pitch (`post` isFixedPitch) and italic
///   (`OS/2` fsSelection / `head` style) bits. Serif and script classification
///   is not derived from the font and is never set.
/// * `StemV`: not stored in TrueType files. Estimated from the `OS/2` weight
///   class (120 at weight 600 and above, otherwise 80). This is a heuristic.
///
/// Returns `None` when the bytes cannot be parsed or `unitsPerEm` is zero.
pub(crate) fn truetype_descriptor_metrics(font_bytes: &[u8]) -> Option<DescriptorMetrics> {
    let face = ttf_parser::Face::parse(font_bytes, 0).ok()?;
    let upem = f64::from(face.units_per_em());
    if upem <= 0.0 {
        return None;
    }
    let bbox = face.global_bounding_box();
    let scale = |v: f64| scale_to_1000(v, upem);
    let ascent = scale(f64::from(face.ascender()));
    let cap_height = face
        .capital_height()
        .map(|v| scale(f64::from(v)))
        .unwrap_or(700);
    let mut flags = FLAG_NONSYMBOLIC;
    if face.is_monospaced() {
        flags |= FLAG_FIXED_PITCH;
    }
    if face.is_italic() {
        flags |= FLAG_ITALIC;
    }
    let stem_v = if face.weight().to_number() >= 600 {
        120
    } else {
        80
    };
    Some(DescriptorMetrics {
        font_bbox: [
            scale(f64::from(bbox.x_min)),
            scale(f64::from(bbox.y_min)),
            scale(f64::from(bbox.x_max)),
            scale(f64::from(bbox.y_max)),
        ],
        ascent,
        descent: scale(f64::from(face.descender())),
        cap_height,
        italic_angle: f64::from(face.italic_angle()),
        stem_v,
        flags,
    })
}

/// One glyph in a font program, identified by GID (TrueType glyph index).
#[derive(Debug, Clone, Copy)]
pub struct EmbeddedGlyph {
    pub gid: u16,
    pub unicode: u32,
}

/// A subset-ready TrueType font program plus the glyphs the caller actually
/// wants to embed. `subset_font_for_rendering` in `tpt-pdf-render` is the
/// canonical way to produce these bytes; `FontEmbedder::subset_ttf` is the
/// byte-oriented entry point.
#[derive(Debug, Clone)]
pub struct FontProgram {
    /// The (possibly already-subsetted) TrueType program bytes.
    pub font_bytes: Vec<u8>,
    /// GIDs to expose. The subsetter guarantees these are remapped to the
    /// dense range `0..len()`; we trust it.
    pub glyphs: Vec<EmbeddedGlyph>,
    /// PostScript name (for `/BaseFont`).
    pub base_font: String,
}

/// Identifiers for the objects the embedder wrote into the parent document.
/// The caller is responsible for inserting them into the parent document
/// and for wiring the Type0 object into `/Resources/Font`.
#[derive(Debug, Clone)]
pub struct EmbeddedFontObjects {
    /// The Type0 font dictionary — what you put under `/Resources/Font/<name>`.
    pub type0: (u32, u16),
    /// The CIDFontType2 descendant font dictionary.
    pub cid_font: (u32, u16),
    /// The FontDescriptor dictionary.
    pub font_descriptor: (u32, u16),
    /// The FontFile2 stream (the TrueType program).
    pub font_file: (u32, u16),
    /// ToUnicode CMap stream (always emitted when there is at least one glyph).
    pub to_unicode: Option<(u32, u16)>,
}

/// Insert a full Type0/CIDFontType2/FontDescriptor/FontFile2/ToUnicode
/// hierarchy for `program` into `doc`. `next_id` is bumped for each new
/// object. Returns the object IDs so the caller can wire `type0` into the
/// page's `/Resources/Font`.
pub fn embed_true_type(
    doc: &mut lopdf::Document,
    next_id: &mut u32,
    program: &FontProgram,
) -> PdfResult<EmbeddedFontObjects> {
    if program.font_bytes.is_empty() {
        return Err(crate::PdfError::Generation(
            "font program has no bytes".into(),
        ));
    }
    if program.glyphs.is_empty() {
        return Err(crate::PdfError::Generation(
            "font program has no glyphs".into(),
        ));
    }

    let font_file_id = alloc(next_id);
    let font_descriptor_id = alloc(next_id);
    let cid_font_id = alloc(next_id);
    let to_unicode_id = alloc(next_id);
    let type0_id = alloc(next_id);

    // FontFile2 stream — the program bytes verbatim. Length is left to lopdf
    // to fill on save. No compression here so the bytes stay round-trippable
    // for verifiers.
    let mut font_file_dict = Dictionary::new();
    font_file_dict.set(b"Type", Object::Name(b"FontFile".to_vec()));
    font_file_dict.set(b"Subtype", Object::Name(b"TrueType".to_vec()));
    let font_file_stream = Stream::new(font_file_dict, program.font_bytes.clone());
    doc.objects
        .insert(font_file_id, Object::Stream(font_file_stream));

    // FontDescriptor. Metrics come from the program's head/hhea/OS2/post
    // tables when they can be parsed; otherwise the fallback values below.
    let metrics = truetype_descriptor_metrics(&program.font_bytes).unwrap_or(DescriptorMetrics {
        font_bbox: [0; 4],
        ascent: 800,
        descent: -200,
        cap_height: 700,
        italic_angle: 0.0,
        stem_v: 80,
        flags: FLAG_NONSYMBOLIC,
    });
    let mut font_descriptor = Dictionary::new();
    font_descriptor.set(b"Type", Object::Name(b"FontDescriptor".to_vec()));
    font_descriptor.set(
        b"FontName",
        Object::Name(program.base_font.as_bytes().to_vec()),
    );
    font_descriptor.set(b"Flags", Object::Integer(i64::from(metrics.flags)));
    font_descriptor.set(
        b"FontBBox",
        Object::Array(
            metrics
                .font_bbox
                .iter()
                .map(|v| Object::Integer(*v))
                .collect(),
        ),
    );
    font_descriptor.set(b"ItalicAngle", Object::Real(metrics.italic_angle as f32));
    font_descriptor.set(b"Ascent", Object::Integer(metrics.ascent));
    font_descriptor.set(b"Descent", Object::Integer(metrics.descent));
    font_descriptor.set(b"CapHeight", Object::Integer(metrics.cap_height));
    font_descriptor.set(b"StemV", Object::Integer(metrics.stem_v));
    font_descriptor.set(b"FontFile2", Object::Reference(font_file_id));
    doc.objects
        .insert(font_descriptor_id, Object::Dictionary(font_descriptor));

    // CIDFontType2 descendant font
    let mut cid_font = Dictionary::new();
    cid_font.set(b"Type", Object::Name(b"Font".to_vec()));
    cid_font.set(b"Subtype", Object::Name(b"CIDFontType2".to_vec()));
    cid_font.set(
        b"BaseFont",
        Object::Name(program.base_font.as_bytes().to_vec()),
    );
    cid_font.set(b"CIDSystemInfo", build_cid_system_info());
    cid_font.set(b"FontDescriptor", Object::Reference(font_descriptor_id));
    cid_font.set(b"CIDToGIDMap", Object::Name(b"Identity".to_vec()));
    cid_font.set(b"DW", Object::Integer(1000));
    // /W takes an array of either [c [w1 w2 ...]] or [c1 c2 w]. For Identity
    // CIDToGIDMap, we list one (cid, width) pair per glyph, which every PDF
    // consumer supports. Widths come from the program's hmtx table; glyphs
    // that cannot be read fall back to 600 (0.6 em).
    let face = ttf_parser::Face::parse(&program.font_bytes, 0).ok();
    let mut w_array: Vec<Object> = Vec::with_capacity(program.glyphs.len() * 2);
    let mut unique_widths: BTreeMap<u16, i64> = BTreeMap::new();
    for g in &program.glyphs {
        let w = face
            .as_ref()
            .and_then(|f| {
                let upem = f64::from(f.units_per_em());
                let advance = f.glyph_hor_advance(ttf_parser::GlyphId(g.gid))?;
                (upem > 0.0).then(|| scale_to_1000(f64::from(advance), upem))
            })
            .unwrap_or(600);
        unique_widths.insert(g.gid, w);
    }
    for (gid, w) in &unique_widths {
        w_array.push(Object::Integer(*gid as i64));
        w_array.push(Object::Integer(*w));
    }
    cid_font.set(b"W", Object::Array(w_array));
    doc.objects
        .insert(cid_font_id, Object::Dictionary(cid_font));

    // ToUnicode CMap stream — a small Identity-H mapping for every (gid,
    // unicode) pair we know about. PDF text extractors use this to recover
    // Unicode codepoints from the rendered glyphs.
    let cmap_text = build_to_unicode_cmap(&program.glyphs);
    let mut cmap_dict = Dictionary::new();
    cmap_dict.set(b"CMapName", Object::Name(b"Adobe-Identity-UCS".to_vec()));
    cmap_dict.set(b"CMapType", Object::Integer(2));
    let cmap_stream = Stream::new(cmap_dict, cmap_text.into_bytes());
    doc.objects
        .insert(to_unicode_id, Object::Stream(cmap_stream));

    // Type0 font dictionary
    let mut type0 = Dictionary::new();
    type0.set(b"Type", Object::Name(b"Font".to_vec()));
    type0.set(b"Subtype", Object::Name(b"Type0".to_vec()));
    type0.set(
        b"BaseFont",
        Object::Name(program.base_font.as_bytes().to_vec()),
    );
    type0.set(b"Encoding", Object::Name(b"Identity-H".to_vec()));
    let descendants = vec![Object::Reference(cid_font_id)];
    type0.set(b"DescendantFonts", Object::Array(descendants));
    type0.set(b"ToUnicode", Object::Reference(to_unicode_id));
    doc.objects.insert(type0_id, Object::Dictionary(type0));

    Ok(EmbeddedFontObjects {
        type0: type0_id,
        cid_font: cid_font_id,
        font_descriptor: font_descriptor_id,
        font_file: font_file_id,
        to_unicode: Some(to_unicode_id),
    })
}

fn alloc(next_id: &mut u32) -> (u32, u16) {
    let id = *next_id;
    *next_id += 1;
    (id, 0)
}

/// CIDSystemInfo dictionary — required for every CIDFont.
fn build_cid_system_info() -> Dictionary {
    let mut d = Dictionary::new();
    d.set(
        b"Registry",
        Object::String(b"Adobe".to_vec(), lopdf::StringFormat::Literal),
    );
    d.set(
        b"Ordering",
        Object::String(b"Identity".to_vec(), lopdf::StringFormat::Literal),
    );
    d.set(b"Supplement", Object::Integer(0));
    d
}

/// Build a minimal ToUnicode CMap (format 2 — non-BMP pairs collapsed to
/// single-char entries). One `bfchar` per (cid, unicode) pair.
fn build_to_unicode_cmap(glyphs: &[EmbeddedGlyph]) -> String {
    let mut s = String::new();
    s.push_str("/CIDInit /ProcSet findresource begin\n");
    s.push_str("12 dict begin\n");
    s.push_str("begincmap\n");
    s.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
    s.push_str("/CMapName /Adobe-Identity-UCS def\n");
    s.push_str("/CMapType 2 def\n");
    s.push_str("1 begincodespacerange\n");
    s.push_str("<0000> <FFFF>\n");
    s.push_str("endcodespacerange\n");
    let count = glyphs.len();
    s.push_str(&format!("{count} beginbfchar\n"));
    for g in glyphs {
        s.push_str(&format!(
            "<{:04X}> <{:04X}>\n",
            g.gid,
            // Mask to BMP; non-BMP codepoints can't be expressed in a
            // single UTF-16 code unit in a type-2 CMap.
            g.unicode.min(0xFFFF) as u16
        ));
    }
    s.push_str("endbfchar\n");
    s.push_str("endcmap\n");
    s.push_str("CMapMapByteRange UseCMap CMapName currentdict /CMap defineresource pop\n");
    s.push_str("end\n");
    s.push_str("end\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_ttf() -> Vec<u8> {
        // Just a single TrueType "font" with the correct magic.
        // ttf-parser validates table layout; embed_true_type doesn't.
        // For the embedder test we only need something that lopdf will
        // round-trip without complaining.
        let mut b = vec![0x00, 0x01, 0x00, 0x00];
        b.extend_from_slice(&[0u8; 12]); // header padding
        b
    }

    #[test]
    fn embeds_true_type_hierarchy_into_document() {
        let mut doc = lopdf::Document::with_version("1.7");
        let mut next_id = 1u32;
        let program = FontProgram {
            font_bytes: minimal_ttf(),
            glyphs: vec![
                EmbeddedGlyph {
                    gid: 1,
                    unicode: 0x41,
                },
                EmbeddedGlyph {
                    gid: 2,
                    unicode: 0x42,
                },
                EmbeddedGlyph {
                    gid: 3,
                    unicode: 0x43,
                },
            ],
            base_font: "TestFont".to_string(),
        };
        let objs = embed_true_type(&mut doc, &mut next_id, &program).expect("embed");
        assert_eq!(objs.font_file.0, 1);
        assert_eq!(objs.font_descriptor.0, 2);
        assert_eq!(objs.cid_font.0, 3);
        assert_eq!(objs.to_unicode.unwrap().0, 4);
        assert_eq!(objs.type0.0, 5);
        assert_eq!(next_id, 6);

        // Type0 font exists with the right shape.
        let type0 = doc.objects.get(&objs.type0).unwrap();
        if let Object::Dictionary(d) = type0 {
            assert_eq!(d.get(b"Subtype").unwrap().as_name().unwrap(), b"Type0");
            assert_eq!(
                d.get(b"Encoding").unwrap().as_name().unwrap(),
                b"Identity-H"
            );
            assert!(d.get(b"DescendantFonts").is_ok());
            assert!(d.get(b"ToUnicode").is_ok());
        } else {
            panic!("type0 not a dict");
        }

        // CIDFontType2 references the FontDescriptor and CIDToGIDMap.
        let cid = doc.objects.get(&objs.cid_font).unwrap();
        if let Object::Dictionary(d) = cid {
            assert_eq!(
                d.get(b"Subtype").unwrap().as_name().unwrap(),
                b"CIDFontType2"
            );
            assert_eq!(
                d.get(b"CIDToGIDMap").unwrap().as_name().unwrap(),
                b"Identity"
            );
        } else {
            panic!("cid not a dict");
        }

        // FontDescriptor has FontFile2.
        let fd = doc.objects.get(&objs.font_descriptor).unwrap();
        if let Object::Dictionary(d) = fd {
            assert_eq!(
                d.get(b"Type").unwrap().as_name().unwrap(),
                b"FontDescriptor"
            );
            assert_eq!(
                d.get(b"FontFile2").unwrap(),
                &Object::Reference(objs.font_file)
            );
        } else {
            panic!("fd not a dict");
        }

        // FontFile2 stream holds the program bytes.
        let ff = doc.objects.get(&objs.font_file).unwrap();
        if let Object::Stream(s) = ff {
            assert_eq!(s.content, program.font_bytes);
        } else {
            panic!("ff not a stream");
        }

        // ToUnicode CMap stream mentions our glyphs.
        let tu = doc.objects.get(&objs.to_unicode.unwrap()).unwrap();
        if let Object::Stream(s) = tu {
            let text = String::from_utf8_lossy(&s.content);
            assert!(text.contains("beginbfchar"));
            assert!(text.contains("<0001> <0041>"));
            assert!(text.contains("<0003> <0043>"));
        } else {
            panic!("to_unicode not a stream");
        }
    }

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
    fn descriptor_metrics_are_scaled_to_1000_units() {
        let Some(bytes) = system_font() else {
            eprintln!(
                "skipping descriptor_metrics_are_scaled_to_1000_units: no system TrueType font"
            );
            return;
        };
        let m = truetype_descriptor_metrics(&bytes).expect("parse system font");
        assert!(m.font_bbox[2] > m.font_bbox[0] && m.font_bbox[3] > m.font_bbox[1]);
        assert!(m.ascent > 0 && m.ascent <= 1500, "ascent {}", m.ascent);
        assert!(m.descent < 0 && m.descent >= -1000, "descent {}", m.descent);
        assert!(
            (400..=900).contains(&m.cap_height),
            "cap height {}",
            m.cap_height
        );
        assert_ne!(m.flags & FLAG_NONSYMBOLIC, 0);
        assert!(m.stem_v == 80 || m.stem_v == 120);
    }

    #[test]
    fn embedded_widths_come_from_hmtx() {
        let Some(bytes) = system_font() else {
            eprintln!("skipping embedded_widths_come_from_hmtx: no system TrueType font");
            return;
        };
        let face = ttf_parser::Face::parse(&bytes, 0).expect("parse");
        let gid = face.glyph_index('i').expect("glyph i").0;
        let mut doc = lopdf::Document::with_version("1.7");
        let mut next_id = 1u32;
        let program = FontProgram {
            font_bytes: bytes.clone(),
            glyphs: vec![EmbeddedGlyph {
                gid,
                unicode: 'i' as u32,
            }],
            base_font: "Test".to_string(),
        };
        let objs = embed_true_type(&mut doc, &mut next_id, &program).expect("embed");
        let Some(Object::Dictionary(cid)) = doc.objects.get(&objs.cid_font) else {
            panic!("cid font missing");
        };
        let w = cid.get(b"W").unwrap().as_array().unwrap();
        assert_eq!(w[0].as_i64().unwrap(), i64::from(gid));
        let expected = scale_to_1000(
            f64::from(face.glyph_hor_advance(ttf_parser::GlyphId(gid)).unwrap()),
            f64::from(face.units_per_em()),
        );
        assert_eq!(w[1].as_i64().unwrap(), expected);
    }

    #[test]
    fn embed_rejects_empty_program() {
        let mut doc = lopdf::Document::with_version("1.7");
        let mut next_id = 1u32;
        let program = FontProgram {
            font_bytes: vec![],
            glyphs: vec![EmbeddedGlyph {
                gid: 0,
                unicode: 0x41,
            }],
            base_font: "Empty".to_string(),
        };
        assert!(embed_true_type(&mut doc, &mut next_id, &program).is_err());
    }

    #[test]
    fn embed_rejects_no_glyphs() {
        let mut doc = lopdf::Document::with_version("1.7");
        let mut next_id = 1u32;
        let program = FontProgram {
            font_bytes: minimal_ttf(),
            glyphs: vec![],
            base_font: "NoGlyphs".to_string(),
        };
        assert!(embed_true_type(&mut doc, &mut next_id, &program).is_err());
    }
}
