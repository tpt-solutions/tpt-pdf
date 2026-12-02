//! Advance widths for the standard base-14 fonts, used only to estimate text
//! width (for example underline length) when no embedded font program is
//! registered.
//!
//! Source: the Adobe Core 14 AFM files (Helvetica, Times-Roman, Courier), the
//! `C <code> ; WX <width>` lines for character codes 32..=126. The unit test
//! `widths_match_afm_files` checks every entry against the AFM files when
//! `TPT_PDF_AFM_DIR` points at a directory containing them. Where
//! WinAnsiEncoding (the encoding this crate writes) differs from
//! StandardEncoding, the WinAnsi glyph is used: code 39 is `quotesingle`
//! (StandardEncoding has `quoteright` there) and code 96 is `grave`
//! (StandardEncoding has `quoteleft`).
//!
//! Bold and italic variants are not covered; callers fall back to a 0.5 em
//! estimate for them.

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

/// Width table for a base-14 font name, if one is covered by this module.
///
/// Covered: `Helvetica` and `Helvetica-Oblique` (same widths as regular),
/// `Times-Roman`, and every `Courier*` variant (all fixed at 600). Other
/// Helvetica or Times variants (bold, italic) differ in width and return `None`.
pub(crate) fn base14_widths(base_font: &str) -> Option<&'static [u16; 95]> {
    match base_font {
        "Helvetica" | "Helvetica-Oblique" => Some(&HELVETICA),
        "Times-Roman" => Some(&TIMES_ROMAN),
        name if name.starts_with("Courier") => Some(&COURIER),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_cover_printable_ascii() {
        assert_eq!(HELVETICA.len(), 95);
        assert_eq!(TIMES_ROMAN.len(), 95);
        // Space, 'i' and 'M' anchor the expected sizes.
        assert_eq!(HELVETICA[0], 278);
        assert_eq!(HELVETICA['i' as usize - 32], 222);
        assert_eq!(HELVETICA['M' as usize - 32], 833);
        assert_eq!(TIMES_ROMAN['M' as usize - 32], 889);
        assert_eq!(COURIER[0], 600);
    }

    /// Parses `C <code> ; WX <w> ; N <name> ; ...` lines into code and name maps.
    fn parse_afm(text: &str) -> (std::collections::HashMap<i32, u16>, std::collections::HashMap<String, u16>) {
        let mut by_code = std::collections::HashMap::new();
        let mut by_name = std::collections::HashMap::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split(';').map(str::trim).collect();
            if fields.len() < 3 {
                continue;
            }
            let Some(width) = fields[1].strip_prefix("WX ").and_then(|w| w.trim().parse::<u16>().ok()) else {
                continue;
            };
            if let Some(code) = fields[0].strip_prefix("C ").and_then(|c| c.trim().parse::<i32>().ok()) {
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
                 Helvetica.afm, Times-Roman.afm and Courier.afm"
            );
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        let cases: [(&str, &[u16; 95]); 3] = [
            ("Helvetica.afm", &HELVETICA),
            ("Times-Roman.afm", &TIMES_ROMAN),
            ("Courier.afm", &COURIER),
        ];
        for (file, table) in cases {
            let path = dir.join(file);
            let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display()));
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
                assert_eq!(rust_width, afm_width, "{file}: code {code} ({:?})", char::from(code));
            }
        }
    }

    #[test]
    fn base14_lookup_selects_family() {
        assert!(std::ptr::eq(base14_widths("Helvetica").unwrap(), &HELVETICA));
        assert!(std::ptr::eq(base14_widths("Times-Roman").unwrap(), &TIMES_ROMAN));
        assert!(std::ptr::eq(base14_widths("Courier-Bold").unwrap(), &COURIER));
        assert!(base14_widths("Helvetica-Bold").is_none());
        assert!(base14_widths("Symbol").is_none());
    }
}
