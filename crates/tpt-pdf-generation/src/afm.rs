//! Advance widths for the standard base-14 fonts, used only to estimate text
//! width (for example underline length) when no embedded font program is
//! registered.
//!
//! Source: the Adobe Core 14 AFM files for the twelve Latin text faces
//! (Helvetica, Times and Courier families, each in its Roman/Regular, Bold,
//! Oblique/Italic and BoldOblique/BoldItalic variants). The tables hold the
//! `C <code> ; WX <width>` lines for character codes 32..=126. The unit test
//! `widths_match_afm_files` checks every entry of every table against the
//! AFM files when `TPT_PDF_AFM_DIR` points at a directory containing them.
//! Where WinAnsiEncoding (the encoding this crate writes) differs from
//! StandardEncoding, the WinAnsi glyph is used: code 39 is `quotesingle`
//! (StandardEncoding has `quoteright` there) and code 96 is `grave`
//! (StandardEncoding has `quoteleft`).
//!
//! Symbol and ZapfDingbats use their own built-in encodings, not WinAnsi, so
//! their tables are keyed differently: entry `i` is the WX of the AFM entry
//! whose `C` code is `32 + i`, with no StandardEncoding or WinAnsi remapping.
//! That is correct for raw byte strings (which is what the builder writes),
//! because the font maps each byte through its built-in code. It does NOT map
//! Unicode text to glyphs; non-ASCII characters fall back to 0.5 em.

/// Helvetica widths for codes 32..=126 (1000 units per em).
pub(crate) static HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // 32-47
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // 48-57 digits
    278, 278, 584, 584, 584, 556, 1015, // 58-64
    667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, // 65-77 A-M
    722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, // 78-90 N-Z
    278, 278, 278, 469, 556, 333, // 91-96 [ \ ] ^ _ `
    556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, // 97-109 a-m
    556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, // 110-122 n-z
    334, 260, 334, 584, // 123-126 { | } ~
];

/// Times-Roman widths for codes 32..=126 (1000 units per em).
pub(crate) static TIMES_ROMAN: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, // 32-47
    500, 500, 500, 500, 500, 500, 500, 500, 500, 500, // 48-57 digits
    278, 278, 564, 564, 564, 444, 921, // 58-64
    722, 667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, // 65-77 A-M
    722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722, 722, 611, // 78-90 N-Z
    333, 278, 333, 469, 500, 333, // 91-96 [ \ ] ^ _ `
    444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, // 97-109 a-m
    500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, // 110-122 n-z
    480, 200, 480, 541, // 123-126 { | } ~
];

/// Courier is monospaced: every glyph is 600 units wide.
pub(crate) static COURIER: [u16; 95] = [600; 95];

/// Helvetica-Bold widths for codes 32..=126 (1000 units per em), from Helvetica-Bold.afm.
pub(crate) static HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667,
    611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556,
    278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

/// Helvetica-BoldOblique widths for codes 32..=126 (1000 units per em), from Helvetica-BoldOblique.afm.
pub(crate) static HELVETICA_BOLD_OBLIQUE: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667,
    611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556,
    278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

/// Times-Bold widths for codes 32..=126 (1000 units per em), from Times-Bold.afm.
pub(crate) static TIMES_BOLD: [u16; 95] = [
    250, 333, 555, 500, 500, 1000, 833, 278, 333, 333, 500, 570, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500, 930, 722, 667, 722, 722, 667,
    611, 778, 778, 389, 500, 778, 667, 944, 722, 778, 611, 778, 722, 556, 667, 722, 722, 1000, 722,
    722, 667, 333, 278, 333, 581, 500, 333, 500, 556, 444, 556, 444, 333, 500, 556, 278, 333, 556,
    278, 833, 556, 500, 556, 556, 444, 389, 333, 556, 500, 722, 500, 500, 444, 394, 220, 394, 520,
];

/// Times-Italic widths for codes 32..=126 (1000 units per em), from Times-Italic.afm.
pub(crate) static TIMES_ITALIC: [u16; 95] = [
    250, 333, 420, 500, 500, 833, 778, 214, 333, 333, 500, 675, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 333, 333, 675, 675, 675, 500, 920, 611, 611, 667, 722, 611,
    611, 722, 722, 333, 444, 667, 556, 833, 667, 722, 611, 722, 611, 500, 556, 722, 611, 833, 611,
    556, 556, 389, 278, 389, 422, 500, 333, 500, 500, 444, 500, 444, 278, 500, 500, 278, 278, 444,
    278, 722, 500, 500, 500, 500, 389, 389, 278, 500, 444, 667, 444, 444, 389, 400, 275, 400, 541,
];

/// Times-BoldItalic widths for codes 32..=126 (1000 units per em), from Times-BoldItalic.afm.
pub(crate) static TIMES_BOLD_ITALIC: [u16; 95] = [
    250, 389, 555, 500, 500, 833, 778, 278, 333, 333, 500, 570, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500, 832, 667, 667, 667, 722, 667,
    667, 722, 778, 389, 500, 667, 611, 889, 722, 722, 611, 722, 667, 556, 611, 722, 667, 889, 667,
    611, 611, 333, 278, 333, 570, 500, 333, 500, 500, 444, 500, 444, 333, 500, 556, 278, 278, 500,
    278, 778, 556, 500, 500, 500, 389, 389, 278, 556, 444, 667, 500, 444, 389, 348, 220, 348, 570,
];

/// Symbol widths for codes 32..=126, from Symbol.afm, keyed by the AFM `C`
/// code (the font's built-in encoding), not by WinAnsi. Every code in this
/// range has an AFM entry, so no slot is 0.
pub(crate) static SYMBOL: [u16; 95] = [
    250, 333, 713, 500, 549, 833, 778, 439, 333, 333, 500, 549, 250, 549, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 278, 278, 549, 549, 549, 444, 549, 722, 667, 722, 612, 611,
    763, 603, 722, 333, 631, 722, 686, 889, 722, 722, 768, 741, 556, 592, 611, 690, 439, 768, 645,
    795, 611, 333, 863, 333, 658, 500, 500, 631, 549, 549, 494, 439, 521, 411, 603, 329, 603, 549,
    549, 576, 521, 549, 549, 521, 549, 603, 439, 576, 713, 686, 493, 686, 494, 480, 200, 480, 549,
];

/// ZapfDingbats widths for codes 32..=126, from ZapfDingbats.afm, keyed by the
/// AFM `C` code (the font's built-in encoding), not by WinAnsi. Every code in
/// this range has an AFM entry, so no slot is 0.
pub(crate) static ZAPF_DINGBATS: [u16; 95] = [
    278, 974, 961, 974, 980, 719, 789, 790, 791, 690, 960, 939, 549, 855, 911, 933, 911, 945, 974,
    755, 846, 762, 761, 571, 677, 763, 760, 759, 754, 494, 552, 537, 577, 692, 786, 788, 788, 790,
    793, 794, 816, 823, 789, 841, 823, 833, 816, 831, 923, 744, 723, 749, 790, 792, 695, 776, 768,
    792, 759, 707, 708, 682, 701, 826, 815, 789, 789, 707, 687, 696, 689, 786, 787, 713, 791, 785,
    791, 873, 761, 762, 762, 759, 759, 892, 892, 788, 784, 438, 138, 277, 415, 392, 392, 668, 668,
];

/// Width table for a base-14 font name, if one is covered by this module.
///
/// Covers the twelve Latin text faces (WinAnsi-keyed), and Symbol and
/// ZapfDingbats (keyed by built-in code; see the module docs for the raw-byte
/// caveat). Other names return `None`.
pub(crate) fn base14_widths(base_font: &str) -> Option<&'static [u16; 95]> {
    match base_font {
        "Symbol" => Some(&SYMBOL),
        "ZapfDingbats" => Some(&ZAPF_DINGBATS),
        "Helvetica" | "Helvetica-Oblique" => Some(&HELVETICA),
        "Helvetica-Bold" => Some(&HELVETICA_BOLD),
        "Helvetica-BoldOblique" => Some(&HELVETICA_BOLD_OBLIQUE),
        "Times-Roman" => Some(&TIMES_ROMAN),
        "Times-Bold" => Some(&TIMES_BOLD),
        "Times-Italic" => Some(&TIMES_ITALIC),
        "Times-BoldItalic" => Some(&TIMES_BOLD_ITALIC),
        "Courier" | "Courier-Bold" | "Courier-Oblique" | "Courier-BoldOblique" => Some(&COURIER),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The twelve AFM files this module is checked against, with their tables.
    const VARIANTS: [(&str, &[u16; 95]); 12] = [
        ("Helvetica.afm", &HELVETICA),
        ("Helvetica-Bold.afm", &HELVETICA_BOLD),
        ("Helvetica-Oblique.afm", &HELVETICA),
        ("Helvetica-BoldOblique.afm", &HELVETICA_BOLD_OBLIQUE),
        ("Times-Roman.afm", &TIMES_ROMAN),
        ("Times-Bold.afm", &TIMES_BOLD),
        ("Times-Italic.afm", &TIMES_ITALIC),
        ("Times-BoldItalic.afm", &TIMES_BOLD_ITALIC),
        ("Courier.afm", &COURIER),
        ("Courier-Bold.afm", &COURIER),
        ("Courier-Oblique.afm", &COURIER),
        ("Courier-BoldOblique.afm", &COURIER),
    ];

    #[test]
    fn tables_cover_printable_ascii() {
        for table in [
            &HELVETICA,
            &HELVETICA_BOLD,
            &HELVETICA_BOLD_OBLIQUE,
            &TIMES_ROMAN,
            &TIMES_BOLD,
            &TIMES_ITALIC,
            &TIMES_BOLD_ITALIC,
            &COURIER,
            &SYMBOL,
            &ZAPF_DINGBATS,
        ] {
            assert_eq!(table.len(), 95);
            assert!(table.iter().all(|w| *w > 0));
        }
        // Symbol and ZapfDingbats are keyed by built-in code: no WinAnsi shift.
        assert_eq!(SYMBOL[97 - 32], 631); // alpha
        assert_eq!(ZAPF_DINGBATS[33 - 32], 974); // a1
        assert_eq!(ZAPF_DINGBATS[32 - 32], 278); // space
                                                 // Space, 'i' and 'M' anchor the expected sizes.
        assert_eq!(HELVETICA[0], 278);
        assert_eq!(HELVETICA['i' as usize - 32], 222);
        assert_eq!(HELVETICA['M' as usize - 32], 833);
        assert_eq!(TIMES_ROMAN['M' as usize - 32], 889);
        assert_eq!(HELVETICA_BOLD['M' as usize - 32], 833);
        assert_eq!(TIMES_BOLD['M' as usize - 32], 944);
        assert_eq!(TIMES_ITALIC['M' as usize - 32], 833);
        assert_eq!(TIMES_BOLD_ITALIC['M' as usize - 32], 889);
        assert_eq!(COURIER[0], 600);
    }

    /// Parses `C <code> ; WX <w> ; N <name> ; ...` lines into code and name maps.
    fn parse_afm(
        text: &str,
    ) -> (
        std::collections::HashMap<i32, u16>,
        std::collections::HashMap<String, u16>,
    ) {
        let mut by_code = std::collections::HashMap::new();
        let mut by_name = std::collections::HashMap::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split(';').map(str::trim).collect();
            if fields.len() < 3 {
                continue;
            }
            let Some(width) = fields[1]
                .strip_prefix("WX ")
                .and_then(|w| w.trim().parse::<u16>().ok())
            else {
                continue;
            };
            if let Some(code) = fields[0]
                .strip_prefix("C ")
                .and_then(|c| c.trim().parse::<i32>().ok())
            {
                by_code.insert(code, width);
            }
            if let Some(name) = fields[2].strip_prefix("N ") {
                by_name.insert(name.trim().to_string(), width);
            }
        }
        (by_code, by_name)
    }

    #[test]
    fn widths_match_afm_files() {
        let Some(dir) = std::env::var_os("TPT_PDF_AFM_DIR") else {
            eprintln!(
                "skipping widths_match_afm_files: set TPT_PDF_AFM_DIR to a directory containing \
                 the base-14 AFM files (Helvetica*.afm, Times-*.afm, Courier*.afm)"
            );
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        for (file, table) in VARIANTS {
            let path = dir.join(file);
            let bytes =
                std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
            let text = String::from_utf8_lossy(&bytes);
            let (by_code, by_name) = parse_afm(&text);
            for code in 32u8..=126 {
                // WinAnsi glyph for this code; the AFM's code slot holds the
                // StandardEncoding glyph for 39 and 96.
                let afm_width = match code {
                    39 => by_name.get("quotesingle"),
                    96 => by_name.get("grave"),
                    _ => by_code.get(&i32::from(code)),
                }
                .copied()
                .unwrap_or_else(|| panic!("{file}: no width for code {code}"));
                let rust_width = table[usize::from(code - 32)];
                assert_eq!(
                    rust_width,
                    afm_width,
                    "{file}: code {code} ({:?})",
                    char::from(code)
                );
            }
        }
    }

    #[test]
    fn base14_lookup_selects_family() {
        for (name, table) in [
            ("Helvetica", &HELVETICA),
            ("Helvetica-Oblique", &HELVETICA),
            ("Helvetica-Bold", &HELVETICA_BOLD),
            ("Helvetica-BoldOblique", &HELVETICA_BOLD_OBLIQUE),
            ("Times-Roman", &TIMES_ROMAN),
            ("Times-Bold", &TIMES_BOLD),
            ("Times-Italic", &TIMES_ITALIC),
            ("Times-BoldItalic", &TIMES_BOLD_ITALIC),
            ("Courier", &COURIER),
            ("Courier-Bold", &COURIER),
            ("Courier-Oblique", &COURIER),
            ("Courier-BoldOblique", &COURIER),
        ] {
            assert!(
                std::ptr::eq(base14_widths(name).unwrap(), table),
                "{name} maps to the wrong table"
            );
        }
        assert!(std::ptr::eq(base14_widths("Symbol").unwrap(), &SYMBOL));
        assert!(std::ptr::eq(
            base14_widths("ZapfDingbats").unwrap(),
            &ZAPF_DINGBATS
        ));
        assert!(base14_widths("Arial").is_none());
    }

    #[test]
    fn symbol_and_dingbats_fixed_values() {
        // Values from Symbol.afm (C 97 ; WX 631 ; N alpha) and
        // ZapfDingbats.afm (C 33 ; WX 974 ; N a1).
        let symbol = base14_widths("Symbol").unwrap();
        assert_eq!(symbol[usize::from(b'a' - 32)], 631);
        assert_eq!(symbol[usize::from(b'A' - 32)], 722); // Alpha
        let dingbats = base14_widths("ZapfDingbats").unwrap();
        assert_eq!(dingbats[usize::from(b'!' - 32)], 974);
        assert_eq!(dingbats[0], 278); // space
    }

    /// Checks SYMBOL and ZAPF_DINGBATS against the C-code WX lines of the AFM
    /// files. Skipped unless TPT_PDF_AFM_DIR is set.
    #[test]
    fn symbol_and_dingbats_widths_match_afm_files() {
        let Some(dir) = std::env::var_os("TPT_PDF_AFM_DIR") else {
            eprintln!(
                "skipping symbol_and_dingbats_widths_match_afm_files: set TPT_PDF_AFM_DIR \
                 to a directory containing Symbol.afm and ZapfDingbats.afm"
            );
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        for (file, table) in [
            ("Symbol.afm", &SYMBOL),
            ("ZapfDingbats.afm", &ZAPF_DINGBATS),
        ] {
            let path = dir.join(file);
            let bytes =
                std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
            let text = String::from_utf8_lossy(&bytes);
            let (by_code, _) = parse_afm(&text);
            for code in 32u8..=126 {
                let afm_width = by_code
                    .get(&i32::from(code))
                    .copied()
                    .unwrap_or_else(|| panic!("{file}: no C {code} entry"));
                let rust_width = table[usize::from(code - 32)];
                assert_eq!(rust_width, afm_width, "{file}: code {code}");
            }
        }
    }
}
