//! Add missing ToUnicode maps to simple fonts.
//!
//! A simple font (Type1, MMType1 or TrueType) without a `/ToUnicode` CMap
//! cannot be searched or copied correctly. This module builds one from the
//! font's encoding where the glyph names are known:
//!
//! * `/Differences` entries whose names are ASCII names from the standard
//!   encoding, or follow the AGL `uniXXXX` / `uXXXX` naming rules.
//! * The printable ASCII range (codes 32..=126) of a named base encoding
//!   (`WinAnsiEncoding`, `MacRomanEncoding`, `StandardEncoding`).
//!
//! Other glyph names (for example `Aacute`) need the full Adobe Glyph List,
//! which this crate does not ship. Those glyphs are counted in
//! [`ToUnicodeReport::unmapped_glyphs`] and left without a mapping rather than
//! guessed. Symbolic fonts with no encoding are skipped.

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::type1::STANDARD_ASCII_NAMES;

/// What [`add_missing_to_unicode`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToUnicodeReport {
    /// Fonts that received a new ToUnicode CMap.
    pub fonts_fixed: usize,
    /// Fonts that lacked a ToUnicode map and were skipped: no usable
    /// encoding, or no glyph name could be mapped.
    pub fonts_skipped: usize,
    /// Glyph names that were present but could not be mapped.
    pub unmapped_glyphs: usize,
}

/// Unicode value of a glyph name, for the names this module supports.
///
/// Returns `None` for names outside the supported set. The AGL rules are
/// `uniXXXX` (four hex digits) and `uXXXX` to `uXXXXXX`; those are parsed as
/// written. Bare names come from the printable ASCII names in the standard
/// encoding; `quoteleft` and `quoteright` take their typographic AGL values.
pub fn glyph_name_to_unicode(name: &str) -> Option<char> {
    if let Some(hex) = name.strip_prefix("uni") {
        if hex.len() == 4 {
            return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
        }
        return None;
    }
    if let Some(hex) = name.strip_prefix('u') {
        if (4..=6).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
        }
        return None;
    }
    match name {
        "quoteleft" => return Some('\u{2018}'),
        "quoteright" => return Some('\u{2019}'),
        _ => {}
    }
    let index = STANDARD_ASCII_NAMES.iter().position(|n| *n == name)?;
    char::from_u32(32 + index as u32)
}

/// Build the body of a ToUnicode CMap from `(code, unicode)` pairs. Codes are
/// single bytes; entries are written as `beginbfchar` blocks of at most 100.
pub fn build_to_unicode_cmap(entries: &[(u8, char)]) -> String {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n\
         12 dict begin\n\
         begincmap\n\
         /CMapName /tpt-ToUnicode def\n\
         /CMapType 2 def\n\
         1 begincodespacerange\n\
         <00> <FF>\n\
         endcodespacerange\n",
    );
    for chunk in entries.chunks(100) {
        out.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (code, ch) in chunk {
            let mut buf = [0u16; 2];
            let units = ch.encode_utf16(&mut buf);
            let hex: String = units.iter().map(|u| format!("{u:04X}")).collect();
            out.push_str(&format!("<{code:02X}> <{hex}>\n"));
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

/// Add a ToUnicode map to every simple font that lacks one and can be mapped.
/// The document is changed in place.
pub fn add_missing_to_unicode(doc: &mut Document) -> ToUnicodeReport {
    let mut report = ToUnicodeReport::default();
    let font_ids: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter_map(|(id, obj)| match obj {
            Object::Dictionary(d) if is_simple_font(d) && d.get(b"ToUnicode").is_err() => Some(*id),
            _ => None,
        })
        .collect();

    for id in font_ids {
        let Some(Object::Dictionary(font)) = doc.objects.get(&id) else {
            continue;
        };
        let (entries, unmapped) = font_entries(doc, font);
        report.unmapped_glyphs += unmapped;
        if entries.is_empty() {
            report.fonts_skipped += 1;
            continue;
        }
        let cmap = build_to_unicode_cmap(&entries);
        let cmap_id = doc.add_object(Stream::new(Dictionary::new(), cmap.into_bytes()));
        if let Some(Object::Dictionary(font)) = doc.objects.get_mut(&id) {
            font.set("ToUnicode", Object::Reference(cmap_id));
        }
        report.fonts_fixed += 1;
    }
    report
}

fn is_simple_font(d: &Dictionary) -> bool {
    let is_font = matches!(d.get(b"Type"), Ok(Object::Name(n)) if n == b"Font");
    let simple = matches!(
        d.get(b"Subtype"),
        Ok(Object::Name(n)) if n == b"Type1" || n == b"MMType1" || n == b"TrueType"
    );
    is_font && simple
}

/// Entries for one font and the count of glyph names that could not be mapped.
fn font_entries(doc: &Document, font: &Dictionary) -> (Vec<(u8, char)>, usize) {
    let mut codes: Vec<Option<String>> = vec![None; 256];
    let mut has_base = false;
    match font.get(b"Encoding").ok().map(|e| resolve(doc, e)) {
        Some(Object::Name(name)) => {
            if fill_base(&mut codes, name) {
                has_base = true;
            }
        }
        Some(Object::Dictionary(enc)) => {
            if let Ok(Object::Name(base)) = enc.get(b"BaseEncoding").map(|b| resolve(doc, b)) {
                has_base = fill_base(&mut codes, base);
            }
            if let Ok(Object::Array(diffs)) = enc.get(b"Differences").map(|d| resolve(doc, d)) {
                apply_differences(&mut codes, diffs, doc);
                has_base = true;
            }
        }
        _ => {}
    }
    if !has_base {
        return (Vec::new(), 0);
    }

    let mut entries = Vec::new();
    let mut unmapped = 0;
    for (code, name) in codes.iter().enumerate() {
        let Some(name) = name else { continue };
        match glyph_name_to_unicode(name) {
            Some(ch) => entries.push((code as u8, ch)),
            None => unmapped += 1,
        }
    }
    (entries, unmapped)
}

fn resolve<'a>(doc: &'a Document, obj: &'a Object) -> &'a Object {
    match obj {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(obj),
        _ => obj,
    }
}

/// Fill printable ASCII names from a named base encoding. Returns false for
/// encodings this module does not know (the font is then skipped).
fn fill_base(codes: &mut [Option<String>], base: &[u8]) -> bool {
    match base {
        b"WinAnsiEncoding" | b"MacRomanEncoding" | b"StandardEncoding" => {
            for (i, name) in STANDARD_ASCII_NAMES.iter().enumerate() {
                codes[32 + i] = Some((*name).to_string());
            }
            true
        }
        _ => false,
    }
}

fn apply_differences(codes: &mut [Option<String>], diffs: &[Object], doc: &Document) {
    let mut code: Option<usize> = None;
    for item in diffs {
        match resolve(doc, item) {
            Object::Integer(n) => code = usize::try_from(*n).ok(),
            Object::Name(name) => {
                if let Some(c) = code {
                    if c < codes.len() {
                        codes[c] = Some(String::from_utf8_lossy(name).into_owned());
                    }
                    code = Some(c + 1);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_names_map_to_unicode() {
        assert_eq!(glyph_name_to_unicode("A"), Some('A'));
        assert_eq!(glyph_name_to_unicode("space"), Some(' '));
        assert_eq!(glyph_name_to_unicode("quoteright"), Some('\u{2019}'));
        assert_eq!(glyph_name_to_unicode("uni00E9"), Some('\u{e9}'));
        assert_eq!(glyph_name_to_unicode("u1F600"), Some('\u{1F600}'));
        assert_eq!(glyph_name_to_unicode("Aacute"), None);
        assert_eq!(glyph_name_to_unicode("uniZZZZ"), None);
    }

    #[test]
    fn cmap_has_bfchar_entries_in_utf16() {
        let cmap = build_to_unicode_cmap(&[(0x41, 'A'), (0x42, '\u{1F600}')]);
        assert!(cmap.contains("2 beginbfchar"));
        assert!(cmap.contains("<41> <0041>"));
        assert!(cmap.contains("<42> <D83DDE00>"));
    }

    fn font_doc(encoding: Object) -> (Document, ObjectId) {
        let mut doc = Document::with_version("1.4");
        let mut font = Dictionary::new();
        font.set("Type", Object::Name(b"Font".to_vec()));
        font.set("Subtype", Object::Name(b"Type1".to_vec()));
        font.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
        font.set("Encoding", encoding);
        let id = doc.add_object(Object::Dictionary(font));
        (doc, id)
    }

    #[test]
    fn differences_add_a_tounicode_map() {
        let mut enc = Dictionary::new();
        enc.set(
            "Differences",
            Object::Array(vec![
                Object::Integer(65),
                Object::Name(b"uni00E9".to_vec()),
                Object::Name(b"B".to_vec()),
                Object::Name(b"Aacute".to_vec()),
            ]),
        );
        let (mut doc, id) = font_doc(Object::Dictionary(enc));
        let report = add_missing_to_unicode(&mut doc);
        assert_eq!(report.fonts_fixed, 1);
        assert_eq!(
            report.unmapped_glyphs, 1,
            "Aacute is not in the supported set"
        );

        let font = doc.get_dictionary(id).unwrap();
        let cmap_id = font.get(b"ToUnicode").unwrap().as_reference().unwrap();
        let cmap = doc.get_object(cmap_id).unwrap().as_stream().unwrap();
        let text = String::from_utf8_lossy(&cmap.content).into_owned();
        assert!(text.contains("<41> <00E9>"), "{text}");
        assert!(text.contains("<42> <0042>"), "{text}");
    }

    #[test]
    fn fonts_with_a_tounicode_map_or_no_encoding_are_left_alone() {
        let (mut doc, id) = font_doc(Object::Name(b"WinAnsiEncoding".to_vec()));
        if let Some(Object::Dictionary(f)) = doc.objects.get_mut(&id) {
            f.set("ToUnicode", Object::Reference((999, 0)));
        }
        let report = add_missing_to_unicode(&mut doc);
        assert_eq!(report.fonts_fixed, 0);

        let mut bare = Document::with_version("1.4");
        let mut f = Dictionary::new();
        f.set("Type", Object::Name(b"Font".to_vec()));
        f.set("Subtype", Object::Name(b"Type1".to_vec()));
        bare.add_object(Object::Dictionary(f));
        let report = add_missing_to_unicode(&mut bare);
        assert_eq!(report.fonts_fixed, 0);
        assert_eq!(
            report.fonts_skipped, 1,
            "a font with no usable encoding is skipped"
        );
    }
}
