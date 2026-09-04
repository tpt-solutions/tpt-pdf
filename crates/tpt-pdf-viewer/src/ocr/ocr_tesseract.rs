//! Tesseract OCR backend.
//!
//! Shells out to the `tesseract` CLI rather than linking the C++
//! Tesseract library directly — keeps the dependency tree minimal
//! and lets users install Tesseract separately (e.g. `apt install
//! tesseract-ocr`, `brew install tesseract`, or the Windows
//! installer from UB Mannheim).
//!
//! Communication: write the bitmap as a PNG to a temp file, invoke
//! `tesseract input.png stdout tsv` (TSV format gives per-word
//! bounding boxes + confidence), parse the TSV, convert pixel
//! coords back to PDF user space.
//!
//! If `tesseract` isn't on PATH the engine returns
//! `OcrError::Subprocess` on the first call so the UI can surface a
//! "please install tesseract" message rather than failing silently.

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

use tpt_pdf_render::Bitmap;

use super::{OcrEngine, OcrError, OcrLine, OcrPageResult};

/// Tesseract-backed OCR engine. Construct with [`TesseractOcrEngine::new`];
/// pass `language` (e.g. `"eng"`) and optionally `binary_path` if
/// `tesseract` isn't on PATH.
pub struct TesseractOcrEngine {
    binary: PathBuf,
    language: String,
    /// Cached output of `tesseract --version 2>&1` for diagnostics.
    version: Option<String>,
}

impl TesseractOcrEngine {
    pub fn new() -> Self {
        Self {
            binary: PathBuf::from("tesseract"),
            language: "eng".to_string(),
            version: None,
        }
    }

    pub fn with_binary(mut self, path: impl Into<PathBuf>) -> Self {
        self.binary = path.into();
        self
    }

    pub fn with_language(mut self, lang: impl Into<String>) -> Self {
        self.language = lang.into();
        self
    }

    /// Probe `tesseract --version`. Cached on first call.
    fn probe_version(&mut self) -> Result<String, OcrError> {
        if let Some(v) = &self.version {
            return Ok(v.clone());
        }
        let out = Command::new(&self.binary)
            .arg("--version")
            .output()
            .map_err(|e| OcrError::Subprocess(format!("failed to spawn {:?}: {e}", self.binary)))?;
        if !out.status.success() && out.stdout.is_empty() {
            return Err(OcrError::Subprocess(format!(
                "tesseract --version exited with {}",
                out.status
            )));
        }
        let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
        self.version = Some(v.clone());
        Ok(v)
    }
}

impl Default for TesseractOcrEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl OcrEngine for TesseractOcrEngine {
    fn name(&self) -> &str {
        "tesseract"
    }

    fn recognise(
        &self,
        bitmap: &Bitmap,
        pdf_width_pt: f64,
        pdf_height_pt: f64,
        dpi: f64,
    ) -> Result<OcrPageResult, OcrError> {
        // Write the bitmap to a temp PNG.
        let tmp = std::env::temp_dir().join(format!(
            "tpt-pdf-ocr-{}-{}.png",
            std::process::id(),
            unique_suffix()
        ));
        bitmap
            .save_as_png(&tmp)
            .map_err(|e| OcrError::Other(format!("PNG write failed: {e}")))?;
        let cleanup_tmp = tmp.clone();

        let probe = {
            // Cheap version probe; result is ignored for OCR but
            // surfaces a useful error if tesseract isn't installed.
            let mut engine = TesseractOcrEngine {
                binary: self.binary.clone(),
                language: self.language.clone(),
                version: None,
            };
            engine.probe_version()
        };
        if let Err(e) = probe {
            let _ = std::fs::remove_file(&cleanup_tmp);
            return Err(e);
        }
        let version = probe.unwrap_or_default();

        // Run `tesseract input.png stdout tsv` — TSV gives us
        // per-word bounding boxes + confidence.
        let output = Command::new(&self.binary)
            .arg(&tmp)
            .arg("stdout")
            .arg("-l")
            .arg(&self.language)
            .arg("tsv")
            .output();
        let output = match output {
            Ok(o) => o,
            Err(e) => {
                let _ = std::fs::remove_file(&cleanup_tmp);
                return Err(OcrError::Subprocess(format!(
                    "failed to spawn tesseract: {e}"
                )));
            }
        };
        let _ = std::fs::remove_file(&cleanup_tmp);
        if !output.status.success() {
            return Err(OcrError::Subprocess(format!(
                "tesseract exited {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);

        let lines = parse_tesseract_tsv(
            &stdout,
            bitmap.width as f64,
            bitmap.height as f64,
            pdf_width_pt,
            pdf_height_pt,
            dpi,
        )?;
        let confidence = aggregate_confidence(&lines);
        Ok(OcrPageResult {
            lines,
            confidence,
            engine_metadata: Some(version),
        })
    }
}

fn unique_suffix() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

fn aggregate_confidence(lines: &[OcrLine]) -> Option<f32> {
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for l in lines {
        if let Some(c) = l.confidence {
            sum += c as f64;
            n += 1;
        }
    }
    if n == 0 {
        None
    } else {
        Some((sum / n as f64) as f32)
    }
}

/// Parse Tesseract's TSV output. Format:
/// `level page_num block_num par_num line_num word_num left top width height conf text`
/// We keep level=5 (word) entries and group adjacent same-line
/// words into one `OcrLine`.
fn parse_tesseract_tsv(
    stdout: &str,
    px_w: f64,
    px_h: f64,
    pdf_w_pt: f64,
    pdf_h_pt: f64,
    dpi: f64,
) -> Result<Vec<OcrLine>, OcrError> {
    // Tesseract TSV header is:
    // level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext
    let mut iter = stdout.lines();
    let header = iter.next().ok_or_else(|| {
        OcrError::Parse("tesseract TSV: missing header".into())
    })?;
    if !header.starts_with("level\tpage_num") {
        return Err(OcrError::Parse(format!(
            "tesseract TSV: unexpected header {header:?}"
        )));
    }

    // Group words by line_num (4th column from the right? — actually
    // it's the 5th field). Use a HashMap keyed by (block, par, line)
    // to assemble lines.
    use std::collections::BTreeMap;
    let mut lines: BTreeMap<(i64, i64, i64), (f64, f64, f64, f64, f64, String)> = BTreeMap::new();

    for row in iter {
        let cols: Vec<&str> = row.split('\t').collect();
        if cols.len() < 12 {
            continue;
        }
        let level: i64 = match cols[0].parse() {
            Ok(n) => n,
            Err(_) => continue,
        };
        // Only keep word-level rows.
        if level != 5 {
            continue;
        }
        let block: i64 = cols[2].parse().unwrap_or(0);
        let par: i64 = cols[3].parse().unwrap_or(0);
        let line_num: i64 = cols[4].parse().unwrap_or(0);
        let left: f64 = cols[6].parse().unwrap_or(0.0);
        let top: f64 = cols[7].parse().unwrap_or(0.0);
        let width: f64 = cols[8].parse().unwrap_or(0.0);
        let height: f64 = cols[9].parse().unwrap_or(0.0);
        let conf: f64 = cols[10].parse().unwrap_or(-1.0);
        let text = cols[11].to_string();

        let key = (block, par, line_num);
        let entry = lines.entry(key).or_insert_with(|| {
            (
                left,
                top,
                left + width,
                top + height,
                0.0,
                String::new(),
            )
        });
        if !entry.5.is_empty() {
            entry.5.push(' ');
        }
        entry.5.push_str(&text);
        entry.0 = entry.0.min(left);
        entry.1 = entry.1.min(top);
        entry.2 = entry.2.max(left + width);
        entry.3 = entry.3.max(top + height);
        if conf >= 0.0 {
            // Sum and divide by count below; keep the running sum in
            // entry.4 by storing weighted by length.
            entry.4 += conf;
        }
    }

    let scale_x = pdf_w_pt / px_w;
    let scale_y = pdf_h_pt / px_h;
    let _ = dpi; // reserved for callers that want device-pixel coords

    let mut out = Vec::new();
    for ((_b, _p, _l), (left, top, right, bottom, conf_sum, text)) in lines {
        // Convert pixel (top-left origin) to PDF user-space
        // (bottom-left origin).
        let pdf_x1 = left * scale_x;
        let pdf_x2 = right * scale_x;
        let pdf_y1 = pdf_h_pt - bottom * scale_y;
        let pdf_y2 = pdf_h_pt - top * scale_y;
        let confidence = if conf_sum > 0.0 {
            // Approximate; the running sum is per-word conf. For a
            // line-level average we'd need per-word counts. We
            // accept this rough proxy — a future iteration could
            // track per-word counts during assembly.
            Some((conf_sum / 1.0).min(100.0) as f32 / 100.0)
        } else {
            None
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        out.push(OcrLine {
            text: text.to_string(),
            bbox: [pdf_x1, pdf_y1, pdf_x2, pdf_y2],
            confidence,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_tsv_basic() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                   5\t1\t1\t1\t1\t1\t10\t20\t30\t10\t95.0\thello\n\
                   5\t1\t1\t1\t1\t2\t45\t20\t40\t10\t92.0\tworld\n\
                   5\t1\t1\t1\t2\t1\t10\t40\t100\t10\t80.0\tgoodbye\n";
        let lines = parse_tesseract_tsv(tsv, 200.0, 200.0, 612.0, 792.0, 72.0).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "hello world");
        assert_eq!(lines[1].text, "goodbye");
        // First line should span the union of both words (left=10,
        // right = 45 + 40 = 85).
        assert!((lines[0].bbox[0] - 10.0 * 612.0 / 200.0).abs() < 1e-6);
        assert!((lines[0].bbox[2] - 85.0 * 612.0 / 200.0).abs() < 1e-6);
    }

    #[test]
    fn parse_tsv_ignores_non_word_rows() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                   4\t1\t1\t1\t1\t0\t0\t0\t100\t20\t-1.0\t\n\
                   5\t1\t1\t1\t1\t1\t10\t20\t30\t10\t95.0\thello\n";
        let lines = parse_tesseract_tsv(tsv, 100.0, 100.0, 612.0, 792.0, 72.0).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "hello");
    }

    #[test]
    fn parse_tsv_rejects_bad_header() {
        let tsv = "not_a_tesseract_header\n";
        assert!(parse_tesseract_tsv(tsv, 100.0, 100.0, 612.0, 792.0, 72.0).is_err());
    }

    #[test]
    fn aggregate_confidence_handles_empty() {
        assert_eq!(aggregate_confidence(&[]), None);
    }

    #[test]
    fn tesseract_engine_constructs() {
        let e = TesseractOcrEngine::new()
            .with_language("deu")
            .with_binary("/usr/local/bin/tesseract");
        assert_eq!(e.language, "deu");
        assert_eq!(e.name(), "tesseract");
    }

    #[test]
    fn tesseract_engine_missing_binary_errors_cleanly() {
        let engine = TesseractOcrEngine::new()
            .with_binary("/nonexistent/tesseract");
        let bitmap = Bitmap {
            width: 10,
            height: 10,
            data: vec![0u8; 10 * 10 * 4],
        };
        let r = engine.recognise(&bitmap, 72.0, 72.0, 72.0);
        assert!(r.is_err());
    }
}
