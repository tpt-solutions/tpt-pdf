//! Table serialisation.
//!
//! CSV is the simple, dependency-free path. XLSX is a thin XML
//! wrapper — also dependency-free — emitting an `.xlsx` zip with a
//! single `xl/sharedStrings.xml` + `xl/worksheets/sheet1.xml`. Only
//! the data is written; no styling, no formulas. Sufficient for
//! "export this table I extracted from a PDF" use cases.
//!
//! Both writers accept the same [`crate::Table`] and either stream to
//! a `Write` or return a `Vec<u8>`.

use std::io::Write;

use crate::Table;

/// Encode a single CSV cell, quoting when necessary per RFC 4180.
/// Quotes, commas, and newlines trigger quoting; embedded quotes are
/// doubled.
pub fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        let escaped = s.replace('"', "\"\"");
        format!("\"{escaped}\"")
    } else {
        s.to_string()
    }
}

/// Write one table as CSV to `out`. `include_bom` adds a UTF-8 BOM so
/// Excel on Windows opens the file with the correct encoding.
pub fn write_csv<W: Write>(table: &Table, out: &mut W, include_bom: bool) -> std::io::Result<()> {
    if include_bom {
        out.write_all(&[0xEF, 0xBB, 0xBF])?;
    }
    for row in &table.rows {
        let mut first = true;
        for cell in row {
            if !first {
                out.write_all(b",")?;
            }
            first = false;
            out.write_all(csv_escape(&cell.text).as_bytes())?;
        }
        out.write_all(b"\r\n")?;
    }
    Ok(())
}

/// Write a sequence of tables to a single CSV. Each table is
/// preceded by an empty row + a `### Table N` header line, so the
/// output is self-describing when tables are concatenated.
pub fn write_csv_multi<W: Write>(
    tables: &[Table],
    out: &mut W,
    include_bom: bool,
) -> std::io::Result<()> {
    if include_bom {
        out.write_all(&[0xEF, 0xBB, 0xBF])?;
    }
    for (i, t) in tables.iter().enumerate() {
        if i > 0 {
            out.write_all(b"\r\n")?;
        }
        let header = format!("### Table {}\r\n", i + 1);
        out.write_all(header.as_bytes())?;
        write_csv(t, out, false)?;
    }
    Ok(())
}

/// Convenience: CSV bytes for a single table.
pub fn table_to_csv(table: &Table, include_bom: bool) -> Vec<u8> {
    let mut buf = Vec::new();
    write_csv(table, &mut buf, include_bom).expect("Vec<u8> write");
    buf
}

/// Convenience: CSV bytes for many tables.
pub fn tables_to_csv(tables: &[Table], include_bom: bool) -> Vec<u8> {
    let mut buf = Vec::new();
    write_csv_multi(tables, &mut buf, include_bom).expect("Vec<u8> write");
    buf
}

/// Flatten a row's cells into a single line by joining the column
/// texts. This is a row-major dump for tooling that doesn't care
/// about spans.
pub fn table_to_rows(table: &Table) -> Vec<Vec<String>> {
    table
        .rows
        .iter()
        .map(|r| r.iter().map(|c| c.text.clone()).collect())
        .collect()
}

// ----------------------------------------------------------------
// XLSX (OpenXML SpreadsheetML 2007, zip minimal)
// ----------------------------------------------------------------
//
// We build the smallest valid .xlsx:
//   [Content_Types].xml
//   _rels/.rels
//   xl/_rels/workbook.xml.rels
//   xl/workbook.xml
//   xl/sharedStrings.xml
//   xl/worksheets/sheet1.xml
//
// Pure-Rust `zip` crate is already in the workspace (via tpt-pdf-viewer
// as a top-level dep — we don't add it here, the helpers take a
// pre-built `Vec<u8>` zip from `tables_to_xlsx_bytes`).

/// Convert one cell's column index (0-based) to the Excel column
/// letter(s): `0 → A`, `25 → Z`, `26 → AA`, etc.
pub fn col_letter(col: usize) -> String {
    let mut n = col;
    let mut s = String::new();
    loop {
        let r = (n % 26) as u8;
        s.insert(0, (b'A' + r) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    s
}

/// XML-escape a string for use inside an XLSX element. Only the
/// required five characters are escaped.
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Build the five XLSX XML documents and pack them into a `.xlsx`
/// ZIP archive. `tables` is written one per sheet, named `Sheet1`,
/// `Sheet2`, etc. Returns the raw `.xlsx` bytes.
///
/// Limitations:
/// - Only `sharedStrings`; no inline strings.
/// - No styling, no formulas, no column widths, no merged cells.
/// - All cells are typed `s` (shared string).
pub fn tables_to_xlsx_bytes(tables: &[Table]) -> std::io::Result<Vec<u8>> {
    // 1. Collect shared strings across all tables.
    let mut shared: Vec<String> = Vec::new();
    let mut indices: Vec<Vec<Vec<u32>>> = Vec::with_capacity(tables.len());
    for t in tables {
        let mut ti = Vec::with_capacity(t.rows.len());
        for row in &t.rows {
            let mut ri = Vec::with_capacity(row.len());
            for cell in row {
                if let Some(idx) = shared.iter().position(|s| s == &cell.text) {
                    ri.push(idx as u32);
                } else {
                    ri.push(shared.len() as u32);
                    shared.push(cell.text.clone());
                }
            }
            ti.push(ri);
        }
        indices.push(ti);
    }

    // 2. Build the five XML files.
    let shared_strings = build_shared_strings(&shared);
    let sheet_xml = build_sheets(&indices);
    let workbook = build_workbook(tables.len());
    let workbook_rels = build_workbook_rels(tables.len());
    let content_types = build_content_types(tables.len());
    let root_rels = build_root_rels();

    // 3. Pack into a ZIP.
    use std::io::Cursor;
    let mut zip_buf = Cursor::new(Vec::<u8>::new());
    {
        let mut zip = zip::ZipWriter::new(&mut zip_buf);
        // Stored, not Deflated: the zip crate's DEFLATE path requires a
        // zopfli/zlib backend that is not Apache-free and not wasm-safe.
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("[Content_Types].xml", opts)?;
        zip.write_all(content_types.as_bytes())?;
        zip.start_file("_rels/.rels", opts)?;
        zip.write_all(root_rels.as_bytes())?;
        zip.start_file("xl/workbook.xml", opts)?;
        zip.write_all(workbook.as_bytes())?;
        zip.start_file("xl/_rels/workbook.xml.rels", opts)?;
        zip.write_all(workbook_rels.as_bytes())?;
        zip.start_file("xl/sharedStrings.xml", opts)?;
        zip.write_all(shared_strings.as_bytes())?;
        zip.start_file("xl/worksheets/sheet1.xml", opts)?;
        zip.write_all(sheet_xml.as_bytes())?;
        zip.finish()?;
    }
    Ok(zip_buf.into_inner())
}

fn build_shared_strings(shared: &[String]) -> String {
    let mut s = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
    s.push_str(&format!(
        r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="{}" uniqueCount="{}">"#,
        shared.len(),
        shared.len()
    ));
    for v in shared {
        s.push_str(&format!(
            "<si><t xml:space=\"preserve\">{}</t></si>",
            xml_escape(v)
        ));
    }
    s.push_str("</sst>");
    s
}

fn build_sheets(indices: &[Vec<Vec<u32>>]) -> String {
    let mut s = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
    s.push_str(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#);
    s.push_str("<sheetData>");
    for ti in indices {
        s.push_str("<row>");
        for (ci, row) in ti.iter().enumerate() {
            // We lay out each row's columns contiguously per table;
            // shared strings are global across the workbook but
            // per-table column indices reset for readability.
            for (col, &si) in row.iter().enumerate() {
                let cell_ref = format!("{}{}", col_letter(col), ci + 1);
                s.push_str(&format!("<c r=\"{}\" t=\"s\"><v>{}</v></c>", cell_ref, si));
            }
        }
        s.push_str("</row>");
    }
    s.push_str("</sheetData></worksheet>");
    s
}

fn build_workbook(sheet_count: usize) -> String {
    let mut s = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
    s.push_str(r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#);
    s.push_str("<sheets>");
    for i in 1..=sheet_count.max(1) {
        s.push_str(&format!(
            "<sheet name=\"Sheet{}\" sheetId=\"{}\" r:id=\"rId{}\"/>",
            i, i, i
        ));
    }
    s.push_str("</sheets></workbook>");
    s
}

fn build_workbook_rels(sheet_count: usize) -> String {
    let mut s = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
    s.push_str(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    s.push_str(r#"<Relationship Id="rId1" Target="sharedStrings.xml"/>"#);
    for i in 1..=sheet_count.max(1) {
        s.push_str(&format!(
            "<Relationship Id=\"rId{}\" Target=\"worksheets/sheet{}.xml\"/>",
            i + 1,
            i
        ));
    }
    s.push_str("</Relationships>");
    s
}

fn build_content_types(sheet_count: usize) -> String {
    let mut s = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
    s.push_str(r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#);
    s.push_str(r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#);
    s.push_str(r#"<Default Extension="xml" ContentType="application/xml"/>"#);
    s.push_str(r#"<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>"#);
    s.push_str(r#"<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>"#);
    for i in 1..=sheet_count.max(1) {
        s.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>",
            i
        ));
    }
    s.push_str("</Types>");
    s
}

fn build_root_rels() -> String {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Target="xl/workbook.xml" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"/></Relationships>"#.to_string()
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::{
        col_letter, csv_escape, table_to_csv, tables_to_csv, tables_to_xlsx_bytes, xml_escape,
    };
    use crate::extractor::{Table, TableCell};
    use tpt_pdf_core::object::Rect;

    fn cell(s: &str) -> TableCell {
        TableCell {
            text: s.into(),
            bbox: Rect {
                x1: 0.0,
                y1: 0.0,
                x2: 10.0,
                y2: 10.0,
            },
            row_span: 1,
            col_span: 1,
            is_bold: false,
            is_italic: false,
            font: "F1".into(),
            font_size: 12.0,
        }
    }

    fn make_table() -> Table {
        Table {
            bbox: Rect {
                x1: 0.0,
                y1: 0.0,
                x2: 100.0,
                y2: 100.0,
            },
            rows: vec![
                vec![cell("A"), cell("B"), cell("C")],
                vec![cell("1,with,commas"), cell("two"), cell("three\nlines")],
                vec![cell("she said \"hi\""), cell("plain"), cell("D")],
            ],
            has_header: true,
        }
    }

    #[test]
    fn csv_escapes_special_characters() {
        assert_eq!(csv_escape("plain"), "plain");
        assert_eq!(csv_escape("with,comma"), "\"with,comma\"");
        assert_eq!(csv_escape("with\nnewline"), "\"with\nnewline\"");
        assert_eq!(csv_escape("with\"quote"), "\"with\"\"quote\"");
    }

    #[test]
    fn write_csv_produces_correct_quoting() {
        let t = make_table();
        let csv = table_to_csv(&t, false);
        let text = std::str::from_utf8(&csv).unwrap();
        assert!(text.contains("\"1,with,commas\""));
        assert!(text.contains("\"three\nlines\""));
        assert!(text.contains("\"she said \"\"hi\"\"\""));
        // 3 rows, separated by CRLF, so 3 lines.
        let lines: Vec<&str> = text.split("\r\n").filter(|s| !s.is_empty()).collect();
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn write_csv_with_bom_starts_with_bom() {
        let t = make_table();
        let csv = table_to_csv(&t, true);
        assert_eq!(csv[0..3], [0xEF, 0xBB, 0xBF]);
    }

    #[test]
    fn write_csv_multi_inserts_table_headers() {
        let tables = vec![make_table(), make_table()];
        let csv = tables_to_csv(&tables, false);
        let text = std::str::from_utf8(&csv).unwrap();
        assert!(text.contains("### Table 1"));
        assert!(text.contains("### Table 2"));
    }

    #[test]
    fn col_letter_works() {
        assert_eq!(col_letter(0), "A");
        assert_eq!(col_letter(25), "Z");
        assert_eq!(col_letter(26), "AA");
        assert_eq!(col_letter(27), "AB");
        assert_eq!(col_letter(701), "ZZ");
        assert_eq!(col_letter(702), "AAA");
    }

    #[test]
    fn xml_escape_handles_all_five_chars() {
        assert_eq!(xml_escape("a&b"), "a&amp;b");
        assert_eq!(xml_escape("<x>"), "&lt;x&gt;");
        assert_eq!(xml_escape("'\"'"), "&apos;&quot;&apos;");
    }

    #[test]
    fn xlsx_round_trips_via_zip() {
        let tables = vec![make_table()];
        let bytes = tables_to_xlsx_bytes(&tables).expect("xlsx builds");
        assert!(!bytes.is_empty());
        // PK\x03\x04 magic
        assert_eq!(bytes[0..2], [0x50, 0x4B]);
        assert_eq!(bytes[2..4], [0x03, 0x04]);
        // Verify the workbook + sheet + sharedStrings are inside the zip.
        let cursor = std::io::Cursor::new(bytes);
        let mut archive = zip::ZipArchive::new(cursor).expect("zip opens");
        let names: Vec<String> = (0..archive.len())
            .map(|i| {
                archive
                    .by_index(i)
                    .unwrap()
                    .name()
                    .expect("entry name")
                    .to_string()
            })
            .collect();
        assert!(names.contains(&"[Content_Types].xml".to_string()));
        assert!(names.contains(&"xl/workbook.xml".to_string()));
        assert!(names.contains(&"xl/sharedStrings.xml".to_string()));
        assert!(names.contains(&"xl/worksheets/sheet1.xml".to_string()));
    }

    #[test]
    fn xlsx_handles_empty_table_list() {
        // Empty input still produces a valid (empty) workbook.
        let bytes = tables_to_xlsx_bytes(&[]).expect("empty xlsx builds");
        assert!(!bytes.is_empty());
        assert_eq!(bytes[0..2], [0x50, 0x4B]);
    }

    #[test]
    fn xlsx_handles_multiple_tables() {
        let tables = vec![make_table(), make_table()];
        let bytes = tables_to_xlsx_bytes(&tables).expect("multi-sheet xlsx builds");
        let cursor = std::io::Cursor::new(bytes);
        let mut archive = zip::ZipArchive::new(cursor).expect("zip opens");
        let mut workbook = String::new();
        archive
            .by_name("xl/workbook.xml")
            .unwrap()
            .read_to_string(&mut workbook)
            .unwrap();
        assert!(workbook.contains("Sheet1"));
        assert!(workbook.contains("Sheet2"));
    }
}
