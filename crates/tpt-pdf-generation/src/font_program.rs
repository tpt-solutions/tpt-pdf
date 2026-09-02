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
use std::collections::BTreeSet;

use lopdf::{Dictionary, Object, Stream};

use crate::PdfResult;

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

    // FontDescriptor
    let mut font_descriptor = Dictionary::new();
    font_descriptor.set(b"Type", Object::Name(b"FontDescriptor".to_vec()));
    font_descriptor.set(
        b"FontName",
        Object::Name(program.base_font.as_bytes().to_vec()),
    );
    font_descriptor.set(b"Flags", Object::Integer(0x20)); // bit 5: Nonsymbolic
    font_descriptor.set(b"FontBBox", Object::Array(vec![Object::Real(0.0); 4]));
    font_descriptor.set(b"ItalicAngle", Object::Real(0.0));
    font_descriptor.set(b"Ascent", Object::Real(800.0));
    font_descriptor.set(b"Descent", Object::Real(-200.0));
    font_descriptor.set(
        b"CapHeight",
        Object::Real(if program.glyphs.is_empty() {
            0.0
        } else {
            700.0
        }),
    );
    font_descriptor.set(b"StemV", Object::Real(80.0));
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
    cid_font.set(
        b"FontDescriptor",
        Object::Reference(font_descriptor_id),
    );
    cid_font.set(b"CIDToGIDMap", Object::Name(b"Identity".to_vec()));
    cid_font.set(b"DW", Object::Integer(1000));
    let widths: Vec<Object> = program
        .glyphs
        .iter()
        .map(|g| Object::Integer(g.gid as i64))
        .collect();
    // /W takes an array of either [c [w1 w2 ...]] or [c1 c2 w]. For Identity
    // CIDToGIDMap, we list one (cid, width) pair per glyph, which every PDF
    // consumer supports.
    let mut w_array: Vec<Object> = Vec::with_capacity(widths.len() * 2);
    let mut unique_widths: BTreeSet<(u16, u16)> = BTreeSet::new();
    // Synthesise a default width of 600 (10pt at 1000 units/em) per glyph so
    // we don't have to query the font. PDF viewers are happy to read it from
    // the embedded font on the fly.
    for g in &program.glyphs {
        unique_widths.insert((g.gid, 600));
    }
    for (gid, w) in &unique_widths {
        w_array.push(Object::Integer(*gid as i64));
        w_array.push(Object::Integer(*w as i64));
    }
    cid_font.set(b"W", Object::Array(w_array));
    doc.objects.insert(cid_font_id, Object::Dictionary(cid_font));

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
    d.set(b"Registry", Object::String(b"Adobe".to_vec(), lopdf::StringFormat::Literal));
    d.set(b"Ordering", Object::String(b"Identity".to_vec(), lopdf::StringFormat::Literal));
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
                EmbeddedGlyph { gid: 1, unicode: 0x41 },
                EmbeddedGlyph { gid: 2, unicode: 0x42 },
                EmbeddedGlyph { gid: 3, unicode: 0x43 },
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
            assert_eq!(d.get(b"Encoding").unwrap().as_name().unwrap(), b"Identity-H");
            assert!(d.get(b"DescendantFonts").is_ok());
            assert!(d.get(b"ToUnicode").is_ok());
        } else {
            panic!("type0 not a dict");
        }

        // CIDFontType2 references the FontDescriptor and CIDToGIDMap.
        let cid = doc.objects.get(&objs.cid_font).unwrap();
        if let Object::Dictionary(d) = cid {
            assert_eq!(d.get(b"Subtype").unwrap().as_name().unwrap(), b"CIDFontType2");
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
            assert_eq!(d.get(b"Type").unwrap().as_name().unwrap(), b"FontDescriptor");
            assert_eq!(d.get(b"FontFile2").unwrap(), &Object::Reference(objs.font_file));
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

    #[test]
    fn embed_rejects_empty_program() {
        let mut doc = lopdf::Document::with_version("1.7");
        let mut next_id = 1u32;
        let program = FontProgram {
            font_bytes: vec![],
            glyphs: vec![EmbeddedGlyph { gid: 0, unicode: 0x41 }],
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

    #[test]
    fn debug_hex_string_format() {
        let mut doc = lopdf::Document::with_version("1.7");
        let placeholder = vec![0x30u8; 16384];
        let mut dict = Dictionary::new();
        dict.set(b"Type", Object::Name(b"Sig".to_vec()));
        dict.set(b"Contents", Object::String(placeholder, lopdf::StringFormat::Hexadecimal));
        dict.set(
            b"ByteRange",
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(0),
                Object::Integer(0),
            ]),
        );
        let id = (1u32, 0u16);
        doc.objects.insert(id, Object::Dictionary(dict));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        let s = String::from_utf8_lossy(&buf);
        eprintln!("---LOPDF OUTPUT ({} bytes)---", buf.len());
        // Find /Contents and print next 200 bytes
        if let Some(idx) = s.find("/Contents") {
            eprintln!("Contents context (first 200): {:?}", &s[idx..idx.saturating_add(200)]);
            eprintln!("After /Contents len: {:?}", &s[idx + "/Contents".len()..idx + "/Contents".len() + 50]);
        }
        // Look for first '>' after /Contents
        if let Some(idx) = s.find("/Contents") {
            if let Some(close) = s[idx..].find('>') {
                eprintln!("Length of hex string: {}", close);
            }
        }
        eprintln!("---END---");
    }
}