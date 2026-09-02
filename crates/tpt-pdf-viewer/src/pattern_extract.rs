use std::path::Path;

use regex::Regex;
use serde::{Deserialize, Serialize};
use tpt_pdf_intelligence::extractor::TextExtractor;

use crate::PdfResult;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatternRule {
    pub name: String,
    pub pattern: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExtractionRow {
    pub source: String,
    pub page: usize,
    pub name: String,
    pub value: String,
}

pub fn extract_text(pdf_bytes: &[u8]) -> PdfResult<Vec<(usize, String)>> {
    let mut doc = tpt_pdf_core::PdfDocument::load(pdf_bytes)?;
    let mut extractor = TextExtractor::new().with_table_detection(false);
    let mut out = Vec::new();
    let count = doc.page_count();
    for i in 1..=count {
        let page = doc.get_page(i)?;
        let text = extractor
            .extract_to_string(&page)
            .unwrap_or_default();
        out.push((i, text));
    }
    let _ = doc;
    Ok(out)
}

pub fn apply_rules(pages: &[(usize, String)], rules: &[PatternRule], source: &str) -> Vec<ExtractionRow> {
    let mut rows = Vec::new();
    for rule in rules {
        let compiled = match Regex::new(&rule.pattern) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for (page_num, text) in pages {
            for cap in compiled.captures_iter(text) {
                let value = cap
                    .get(1)
                    .or_else(|| cap.get(0))
                    .map(|m| m.as_str().to_string())
                    .unwrap_or_default();
                rows.push(ExtractionRow {
                    source: source.to_string(),
                    page: *page_num,
                    name: rule.name.clone(),
                    value,
                });
            }
        }
    }
    rows
}

pub fn write_csv(rows: &[ExtractionRow], path: impl AsRef<Path>) -> PdfResult<()> {
    let mut w = std::fs::File::create(path.as_ref())?;
    writeln!(w, "source,page,name,value")?;
    for r in rows {
        writeln!(
            w,
            "{},{},{},{}",
            csv_escape(&r.source),
            r.page,
            csv_escape(&r.name),
            csv_escape(&r.value),
        )?;
    }
    Ok(())
}

use std::io::Write;

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        let escaped = s.replace('"', "\"\"");
        format!("\"{escaped}\"")
    } else {
        s.to_string()
    }
}

/// Convenience helper: extract a single PDF, apply rules, return the rows.
pub fn extract_from_pdf(pdf_path: impl AsRef<Path>, rules: &[PatternRule]) -> PdfResult<Vec<ExtractionRow>> {
    let bytes = std::fs::read(pdf_path.as_ref())?;
    let source = pdf_path
        .as_ref()
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string();
    let pages = extract_text(&bytes)?;
    Ok(apply_rules(&pages, rules, &source))
}
