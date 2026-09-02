use std::io::Write;
use std::path::Path;

use tpt_pdf_intelligence::{Table, TableCell};

use crate::PdfResult;

pub fn write_csv(table: &Table, path: impl AsRef<Path>) -> PdfResult<()> {
    let mut w = std::fs::File::create(path.as_ref())?;
    for row in &table.rows {
        let mut first = true;
        for cell in row {
            if !first {
                write!(w, ",")?;
            }
            first = false;
            write!(w, "{}", csv_escape(&cell.text))?;
        }
        writeln!(w)?;
    }
    Ok(())
}

pub fn write_xlsx(table: &Table, path: impl AsRef<Path>) -> PdfResult<()> {
    let file = std::fs::File::create(path.as_ref())?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    zip.start_file("[Content_Types].xml", options)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
</Types>"#,
    )?;

    zip.start_file("_rels/.rels", options)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
    )?;

    zip.start_file("xl/_rels/workbook.xml.rels", options)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
</Relationships>"#,
    )?;

    zip.start_file("xl/workbook.xml", options)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
    )?;

    zip.start_file("xl/styles.xml", options)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>
<fills count="1"><fill><patternFill patternType="none"/></fill></fills>
<borders count="1"><border/></borders>
<cellStyleXfs count="1"><xf/></cellStyleXfs>
<cellXfs count="1"><xf/></cellXfs>
</styleSheet>"#,
    )?;

    let mut shared = Vec::new();
    let mut sheet = String::new();
    sheet.push_str(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
    sheet.push_str(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#);
    for (row_idx, row) in table.rows.iter().enumerate() {
        let r = row_idx + 1;
        sheet.push_str(&format!("<row r=\"{r}\">"));
        for (col_idx, cell) in row.iter().enumerate() {
            let col_letter = column_letter(col_idx);
            let sst_idx = match shared.iter().position(|s| s == &cell.text) {
                Some(i) => i,
                None => {
                    let i = shared.len();
                    shared.push(cell.text.clone());
                    i
                }
            };
            let t_ref = format!(" t=\"s\"");
            let v_ref = format!("<v>{sst_idx}</v>");
            sheet.push_str(&format!(
                "<c r=\"{col_letter}{r}\"{t_ref}><is><t>{}</t></is>{v_ref}</c>",
                xml_escape(&cell.text),
            ));
        }
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData></worksheet>");

    let mut shared_xml = String::new();
    shared_xml.push_str(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
    shared_xml.push_str(&format!(
        r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="{}" uniqueCount="{}">"#,
        shared.iter().map(|s| cell_occurrences(table, s)).sum::<usize>(),
        shared.len(),
    ));
    for s in &shared {
        shared_xml.push_str(&format!("<si><t>{}</t></si>", xml_escape(s)));
    }
    shared_xml.push_str("</sst>");

    zip.start_file("xl/sharedStrings.xml", options)?;
    zip.write_all(shared_xml.as_bytes())?;

    zip.start_file("xl/worksheets/sheet1.xml", options)?;
    zip.write_all(sheet.as_bytes())?;

    zip.finish()?;
    Ok(())
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        let escaped = s.replace('"', "\"\"");
        format!("\"{escaped}\"")
    } else {
        s.to_string()
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn column_letter(mut col: usize) -> String {
    let mut s = String::new();
    col += 1;
    while col > 0 {
        let rem = (col - 1) % 26;
        s.insert(0, (b'A' + rem as u8) as char);
        col = (col - 1) / 26;
    }
    s
}

fn cell_occurrences(table: &Table, needle: &str) -> usize {
    table
        .rows
        .iter()
        .flat_map(|r| r.iter())
        .filter(|c: &&TableCell| c.text == needle)
        .count()
}
