//! Subcommand implementations. Every function returns a [`CliResult`];
//! `main` turns the error into one stderr line and the matching exit code.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use tpt_pdf_core::{
    extract_page, merge as merge_docs, recompress_streams, strip_unused_objects, DocumentInfo,
    PageRedactions, PdfDocument,
};
use tpt_pdf_generation::{
    build_structure_tree, run_preflight, signature_status, DigitalSigner, PdfUAValidator,
    PreflightConfig, PreflightKind,
};
use tpt_pdf_intelligence::{
    table_export::{table_to_rows, tables_to_csv, tables_to_xlsx_bytes},
    FormatConverter, Table, TextBlock, TextExtractor,
};
use tpt_pdf_render::PageRenderer;
use tpt_pdf_viewer::{ocr_page, run_compliance_report, OcrEngine};

use crate::{io_err, pdf_err, CliError, CliResult, ConvertFormat, ExtractFormat, PdfALevel};

// ---------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------

/// Read a file and parse it. Returns the raw bytes too, because signature
/// verification needs the exact bytes the document was loaded from.
fn load(path: &str) -> CliResult<(Vec<u8>, PdfDocument)> {
    let bytes = fs::read(path).map_err(|e| io_err(&format!("cannot read '{path}'"), e))?;
    let doc = PdfDocument::load(&bytes)
        .map_err(|e| pdf_err(&format!("'{path}' is not a readable PDF"), e))?;
    Ok((bytes, doc))
}

/// Validate a 1-based page number against the document.
fn check_page(doc: &PdfDocument, page: usize) -> CliResult<()> {
    let count = doc.page_count();
    if page == 0 || page > count {
        return Err(CliError::Usage(format!(
            "page {page} is out of range (document has {count} page(s))"
        )));
    }
    Ok(())
}

/// Pages to process: one page when `page` is given, otherwise all of them.
fn selected_pages(doc: &PdfDocument, page: Option<usize>) -> CliResult<Vec<usize>> {
    match page {
        Some(p) => {
            check_page(doc, p)?;
            Ok(vec![p])
        }
        None => Ok((1..=doc.page_count()).collect()),
    }
}

fn get_page(doc: &PdfDocument, number: usize) -> CliResult<tpt_pdf_core::Page> {
    doc.get_page(number)
        .map_err(|e| pdf_err(&format!("cannot read page {number}"), e))
}

fn write_output(path: &str, bytes: &[u8]) -> CliResult<()> {
    fs::write(path, bytes).map_err(|e| io_err(&format!("cannot write '{path}'"), e))
}

fn save_doc(doc: &PdfDocument) -> CliResult<Vec<u8>> {
    let mut buf = Vec::new();
    doc.save(&mut buf)
        .map_err(|e| pdf_err("cannot serialise PDF", e))?;
    Ok(buf)
}

fn print_json(value: &Value) -> CliResult<()> {
    let s = serde_json::to_string_pretty(value)
        .map_err(|e| CliError::Pdf(format!("cannot encode JSON: {e}")))?;
    println!("{s}");
    Ok(())
}

fn text_extractor() -> TextExtractor {
    TextExtractor::new().with_table_detection(true)
}

fn page_text(doc: &PdfDocument, number: usize) -> CliResult<String> {
    let page = get_page(doc, number)?;
    TextExtractor::new()
        .extract_to_string(&page, doc)
        .map_err(|e| pdf_err(&format!("cannot extract text from page {number}"), e))
}

fn page_tables(doc: &PdfDocument, number: usize) -> CliResult<Vec<Table>> {
    let page = get_page(doc, number)?;
    text_extractor()
        .extract_tables(&page, doc)
        .map_err(|e| pdf_err(&format!("cannot detect tables on page {number}"), e))
}

/// The OCR engine available on this machine, if any. Tesseract is used
/// only when the `ocr` feature is compiled in and `tesseract --version`
/// runs successfully.
fn ocr_engine() -> Option<Box<dyn OcrEngine>> {
    #[cfg(feature = "ocr")]
    {
        let ok = std::process::Command::new("tesseract")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if ok {
            return Some(Box::new(tpt_pdf_viewer::TesseractOcrEngine::new()));
        }
    }
    None
}

// ---------------------------------------------------------------------
// info / text / tables
// ---------------------------------------------------------------------

fn encrypted(doc: &PdfDocument) -> bool {
    doc.inner
        .as_ref()
        .map(|d| d.trailer.has(b"Encrypt"))
        .unwrap_or(false)
}

pub fn info(file: &str, json: bool) -> CliResult<()> {
    let (_, doc) = load(file)?;
    let meta = DocumentInfo::from_document(&doc).ok();
    let mut pages = Vec::new();
    for n in 1..=doc.page_count() {
        let page = get_page(&doc, n)?;
        let mb = page.media_box();
        pages.push(json!({
            "page": n,
            "width_pt": (mb.x2 - mb.x1).abs(),
            "height_pt": (mb.y2 - mb.y1).abs(),
        }));
    }
    let version = format!("{:?}", doc.version)
        .trim_start_matches("V")
        .replace('_', ".");
    let meta_json = meta.as_ref().map(|m| {
        json!({
            "title": m.title, "author": m.author, "subject": m.subject,
            "keywords": m.keywords, "creator": m.creator, "producer": m.producer,
            "creation_date": m.creation_date, "mod_date": m.mod_date,
        })
    });

    if json {
        return print_json(&json!({
            "file": file,
            "pdf_version": version,
            "pages": doc.page_count(),
            "encrypted": encrypted(&doc),
            "metadata": meta_json,
            "page_sizes": pages,
        }));
    }

    println!("file:       {file}");
    println!("PDF:        {version}");
    println!("pages:      {}", doc.page_count());
    println!("encrypted:  {}", if encrypted(&doc) { "yes" } else { "no" });
    if let Some(m) = &meta {
        let fields = [
            ("title", &m.title),
            ("author", &m.author),
            ("subject", &m.subject),
            ("creator", &m.creator),
            ("producer", &m.producer),
            ("created", &m.creation_date),
            ("modified", &m.mod_date),
        ];
        for (label, value) in fields {
            if let Some(v) = value {
                println!("{label:<11} {v}");
            }
        }
    }
    for p in pages.iter().take(5) {
        println!(
            "page {:<5} {:.1} x {:.1} pt",
            p["page"],
            p["width_pt"].as_f64().unwrap_or(0.0),
            p["height_pt"].as_f64().unwrap_or(0.0)
        );
    }
    if pages.len() > 5 {
        println!(
            "... {} more page(s); use --json for all sizes",
            pages.len() - 5
        );
    }
    Ok(())
}

pub fn text(file: &str, page: Option<usize>, json: bool) -> CliResult<()> {
    let (_, doc) = load(file)?;
    let numbers = selected_pages(&doc, page)?;
    let mut entries = Vec::new();
    for n in numbers {
        entries.push((n, page_text(&doc, n)?));
    }
    if json {
        let arr: Vec<Value> = entries
            .iter()
            .map(|(n, t)| json!({ "page": n, "text": t }))
            .collect();
        return print_json(&Value::Array(arr));
    }
    let multi = entries.len() > 1;
    for (n, t) in &entries {
        if multi {
            println!("--- page {n} ---");
        }
        println!("{}", t.trim_end());
    }
    Ok(())
}

pub fn tables(file: &str, page: Option<usize>, json: bool) -> CliResult<()> {
    let (_, doc) = load(file)?;
    let numbers = selected_pages(&doc, page)?;
    let mut per_page: Vec<(usize, Vec<Vec<Vec<String>>>)> = Vec::new();
    for n in numbers {
        let tables = page_tables(&doc, n)?;
        per_page.push((n, tables.iter().map(table_to_rows).collect()));
    }
    if json {
        let arr: Vec<Value> = per_page
            .iter()
            .map(|(n, tables)| json!({ "page": n, "tables": tables }))
            .collect();
        return print_json(&Value::Array(arr));
    }
    let total: usize = per_page.iter().map(|(_, t)| t.len()).sum();
    if total == 0 {
        println!("no tables detected");
        return Ok(());
    }
    for (n, tables) in &per_page {
        for (i, rows) in tables.iter().enumerate() {
            println!("--- page {n}, table {} ({} rows) ---", i + 1, rows.len());
            for row in rows {
                println!("{}", row.join("\t"));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------
// extract / render / convert
// ---------------------------------------------------------------------

/// Text for one page, falling back to OCR when the text layer is empty.
/// Returns `(text, used_ocr)`.
fn page_text_with_ocr(
    doc: &PdfDocument,
    n: usize,
    engine: Option<&dyn OcrEngine>,
    no_ocr: bool,
) -> CliResult<(String, bool)> {
    let text = page_text(doc, n)?;
    if !text.trim().is_empty() || no_ocr {
        return Ok((text, false));
    }
    match engine {
        Some(engine) => {
            let result = ocr_page(doc, n, 300.0, engine)
                .map_err(|e| CliError::Pdf(format!("OCR failed on page {n}: {e}")))?;
            Ok((result.text(), true))
        }
        None => {
            eprintln!(
                "note: page {n} has no text layer and no OCR engine is available \
                 (install tesseract, or pass --no-ocr to silence this note)"
            );
            Ok((String::new(), false))
        }
    }
}

fn table_to_markdown(rows: &[Vec<String>]) -> String {
    let Some((header, body)) = rows.split_first() else {
        return String::new();
    };
    let width = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let cell = |s: &str| s.replace('|', "\\|").replace('\n', " ");
    let pad = |row: &[String]| {
        (0..width)
            .map(|i| cell(row.get(i).map(String::as_str).unwrap_or("")))
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let mut out = format!("| {} |\n", pad(header));
    out.push_str(&format!("|{}\n", " --- |".repeat(width)));
    for row in body {
        out.push_str(&format!("| {} |\n", pad(row)));
    }
    out
}

pub fn extract(
    file: &str,
    format: ExtractFormat,
    output: Option<&str>,
    page: Option<usize>,
    no_ocr: bool,
) -> CliResult<()> {
    let (_, doc) = load(file)?;
    let numbers = selected_pages(&doc, page)?;
    let engine = if no_ocr { None } else { ocr_engine() };

    let mut texts: Vec<(usize, String, bool)> = Vec::new();
    let mut all_tables: Vec<Table> = Vec::new();
    let mut table_rows: Vec<(usize, Vec<Vec<Vec<String>>>)> = Vec::new();
    for n in numbers {
        let (text, used_ocr) = page_text_with_ocr(&doc, n, engine.as_deref(), no_ocr)?;
        let tables = page_tables(&doc, n)?;
        table_rows.push((n, tables.iter().map(table_to_rows).collect()));
        all_tables.extend(tables);
        texts.push((n, text, used_ocr));
    }

    let bytes: Vec<u8> = match format {
        ExtractFormat::Md => {
            let mut out = String::new();
            for (n, text, ocr) in &texts {
                out.push_str(&format!("## Page {n}\n\n"));
                if *ocr {
                    out.push_str("<!-- text recognised by OCR -->\n\n");
                }
                out.push_str(text.trim_end());
                out.push_str("\n\n");
                for (pn, tables) in &table_rows {
                    if pn == n {
                        for rows in tables {
                            out.push_str(&table_to_markdown(rows));
                            out.push('\n');
                        }
                    }
                }
            }
            out.into_bytes()
        }
        ExtractFormat::Json => {
            let pages: Vec<Value> = texts
                .iter()
                .map(|(n, text, ocr)| {
                    let tables = table_rows
                        .iter()
                        .find(|(pn, _)| pn == n)
                        .map(|(_, t)| t.clone())
                        .unwrap_or_default();
                    json!({ "page": n, "text": text, "ocr": ocr, "tables": tables })
                })
                .collect();
            let v = json!({ "file": file, "pages": pages });
            serde_json::to_vec_pretty(&v)
                .map_err(|e| CliError::Pdf(format!("cannot encode JSON: {e}")))?
        }
        ExtractFormat::Csv => {
            if all_tables.is_empty() {
                eprintln!("note: no tables found; CSV output is empty");
            }
            tables_to_csv(&all_tables, false)
        }
        ExtractFormat::Xlsx => {
            if output.is_none() {
                return Err(CliError::Usage("xlsx output requires -o <file>".into()));
            }
            if all_tables.is_empty() {
                return Err(CliError::Usage(
                    "no tables found; nothing to write to xlsx".into(),
                ));
            }
            tables_to_xlsx_bytes(&all_tables).map_err(|e| io_err("cannot build xlsx", e))?
        }
    };

    match output {
        Some(path) => write_output(path, &bytes),
        None => {
            io::stdout()
                .write_all(&bytes)
                .map_err(|e| io_err("cannot write to stdout", e))?;
            Ok(())
        }
    }
}

pub fn render(
    file: &str,
    page: usize,
    dpi: f64,
    output: Option<&str>,
    json: bool,
) -> CliResult<()> {
    if !(dpi.is_finite() && dpi > 0.0 && dpi <= 1200.0) {
        return Err(CliError::Usage("--dpi must be between 0 and 1200".into()));
    }
    let (_, doc) = load(file)?;
    check_page(&doc, page)?;
    let pdf_page = get_page(&doc, page)?;
    let bitmap = PageRenderer::new()
        .render_to_bitmap(&doc, &pdf_page, dpi)
        .map_err(|e| pdf_err(&format!("cannot render page {page}"), e))?;
    let path = output
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("page-{page}.png")));
    bitmap
        .save_as_png(&path)
        .map_err(|e| pdf_err(&format!("cannot write '{}'", path.display()), e))?;
    if json {
        return print_json(&json!({
            "file": file,
            "page": page,
            "dpi": dpi,
            "output": path.display().to_string(),
            "width": bitmap.width,
            "height": bitmap.height,
        }));
    }
    println!(
        "wrote {} ({}x{})",
        path.display(),
        bitmap.width,
        bitmap.height
    );
    Ok(())
}

pub fn convert(file: &str, to: ConvertFormat, output: Option<&str>) -> CliResult<()> {
    let (_, doc) = load(file)?;
    let text =
        match to {
            ConvertFormat::Md => FormatConverter::pdf_to_markdown(&doc)
                .map_err(|e| pdf_err("markdown conversion failed", e))?,
            ConvertFormat::Html => FormatConverter::pdf_to_html(&doc)
                .map_err(|e| pdf_err("HTML conversion failed", e))?,
            ConvertFormat::Txt => FormatConverter::pdf_to_text(&doc)
                .map_err(|e| pdf_err("text conversion failed", e))?,
            ConvertFormat::Json => {
                let v = FormatConverter::pdf_to_json(&doc)
                    .map_err(|e| pdf_err("JSON conversion failed", e))?;
                serde_json::to_string_pretty(&v)
                    .map_err(|e| CliError::Pdf(format!("cannot encode JSON: {e}")))?
            }
        };
    match output {
        Some(path) => write_output(path, text.as_bytes()),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------
// merge / split / sign / verify
// ---------------------------------------------------------------------

pub fn merge(files: &[String], output: &str, json: bool) -> CliResult<()> {
    let (_, mut target) = load(&files[0])?;
    for f in &files[1..] {
        let (_, other) = load(f)?;
        merge_docs(&mut target, &other).map_err(|e| pdf_err(&format!("cannot merge '{f}'"), e))?;
    }
    let bytes = save_doc(&target)?;
    write_output(output, &bytes)?;
    if json {
        return print_json(&json!({ "output": output, "pages": target.page_count() }));
    }
    println!("wrote {output} ({} pages)", target.page_count());
    Ok(())
}

pub fn split(file: &str, out_dir: &str, json: bool) -> CliResult<()> {
    let (_, doc) = load(file)?;
    fs::create_dir_all(out_dir).map_err(|e| io_err(&format!("cannot create '{out_dir}'"), e))?;
    let count = doc.page_count();
    let width = count.to_string().len().max(3);
    let mut written = Vec::new();
    for index in 0..count {
        let single = extract_page(&doc, index)
            .map_err(|e| pdf_err(&format!("cannot extract page {}", index + 1), e))?;
        let bytes = save_doc(&single)?;
        let path =
            Path::new(out_dir).join(format!("page-{:0width$}.pdf", index + 1, width = width));
        write_output(&path.display().to_string(), &bytes)?;
        written.push(path.display().to_string());
    }
    if json {
        return print_json(&json!({ "files": written }));
    }
    println!("wrote {} file(s) to {out_dir}", written.len());
    Ok(())
}

pub fn sign(
    file: &str,
    output: &str,
    name: &str,
    key: Option<&str>,
    cert: Option<&str>,
    json: bool,
) -> CliResult<()> {
    let (_, mut doc) = load(file)?;
    let signer = match (key, cert) {
        (Some(key_path), Some(cert_path)) => {
            let key_der =
                fs::read(key_path).map_err(|e| io_err(&format!("cannot read '{key_path}'"), e))?;
            let cert_der = fs::read(cert_path)
                .map_err(|e| io_err(&format!("cannot read '{cert_path}'"), e))?;
            DigitalSigner::from_pkcs8(cert_der, name.to_string(), &key_der)
                .map_err(|e| pdf_err("cannot load signing key", e))?
        }
        _ => DigitalSigner::self_signed(name)
            .map_err(|e| pdf_err("cannot create self-signed certificate", e))?,
    };
    signer
        .sign_with_byte_range(&mut doc)
        .map_err(|e| pdf_err("signing failed", e))?;
    // Re-serializing `doc` would invalidate the signature; write the exact
    // bytes the signer produced instead.
    let bytes = signer
        .last_signed_pdf()
        .ok_or_else(|| pdf_err("signing failed", "no signed output produced"))?;
    write_output(output, &bytes)?;
    if json {
        return print_json(&json!({ "output": output, "signer": name }));
    }
    println!("signed {file} -> {output} (signer: {name})");
    Ok(())
}

pub fn verify(file: &str, json: bool) -> CliResult<()> {
    let (bytes, doc) = load(file)?;
    let reports =
        signature_status(&bytes, &doc).map_err(|e| pdf_err("cannot read signatures", e))?;
    if reports.is_empty() {
        return Err(CliError::Verify(format!(
            "'{file}' contains no digital signatures"
        )));
    }
    let ok = |r: &tpt_pdf_generation::SignatureReport| r.digest_matches && r.integrity_ok;
    let all_ok = reports.iter().all(ok);
    if json {
        let arr: Vec<Value> = reports
            .iter()
            .map(|r| {
                json!({
                    "index": r.index,
                    "signer": r.signer,
                    "signing_time": r.signing_time,
                    "digest_matches": r.digest_matches,
                    "integrity_ok": r.integrity_ok,
                    "valid": ok(r),
                    "reason": r.reason,
                })
            })
            .collect();
        print_json(&json!({ "file": file, "valid": all_ok, "signatures": arr }))?;
    } else {
        for r in &reports {
            println!(
                "signature #{}: {} | signed {} | integrity {}{}",
                r.index,
                r.signer,
                r.signing_time.as_deref().unwrap_or("unknown"),
                if ok(r) { "OK" } else { "FAILED" },
                r.reason
                    .as_ref()
                    .map(|s| format!(" ({s})"))
                    .unwrap_or_default()
            );
        }
    }
    if all_ok {
        Ok(())
    } else {
        Err(CliError::Verify(format!(
            "one or more signatures in '{file}' failed verification"
        )))
    }
}

// ---------------------------------------------------------------------
// compliance / doctor / fix
// ---------------------------------------------------------------------

pub fn compliance(file: &str, pdfa: Option<PdfALevel>, json: bool) -> CliResult<()> {
    let (_, doc) = load(file)?;
    let report = run_compliance_report(&doc, pdfa.map(Into::into));
    if json {
        print_json(&json!({
            "file": file,
            "compliant": report.is_compliant(),
            "report": report,
        }))?;
    } else {
        match &report.pdfa {
            Some(a) => println!("PDF/A:  {}", if a.is_valid { "valid" } else { "INVALID" }),
            None => println!("PDF/A:  not checked (pass --pdfa <level>)"),
        }
        println!(
            "PDF/UA: {}",
            if report.pdfua.is_valid {
                "valid"
            } else {
                "INVALID"
            }
        );
        let issues = report
            .pdfa
            .iter()
            .flat_map(|a| a.errors.iter().map(|e| ("PDF/A", e)))
            .chain(report.pdfua.errors.iter().map(|e| ("PDF/UA", e)));
        for (std, e) in issues {
            println!("  error [{std} {}]: {}", e.code, e.message);
        }
        println!(
            "{} error(s), {} warning(s)",
            report.error_count(),
            report.warning_count()
        );
    }
    if report.is_compliant() {
        Ok(())
    } else {
        Err(CliError::Verify(format!("'{file}' is not compliant")))
    }
}

/// A suggested remediation for a finding.
#[derive(Default)]
struct Advice {
    problems: Vec<String>,
    fixes: Vec<String>,
}

pub fn doctor(file: &str, pdfa: Option<PdfALevel>, json: bool) -> CliResult<()> {
    let (bytes, doc) = load(file)?;
    let preflight = run_preflight(&doc, &PreflightConfig::default())
        .map_err(|e| pdf_err("preflight failed", e))?;
    let compliance = run_compliance_report(&doc, pdfa.map(Into::into));
    let signatures = signature_status(&bytes, &doc).ok();
    let struct_tree = has_struct_tree(&doc);
    let marked = is_marked(&doc);
    let is_encrypted = encrypted(&doc);

    let mut advice = Advice::default();
    if preflight
        .issues
        .iter()
        .any(|i| i.kind == PreflightKind::MissingFont)
    {
        advice.problems.push("font(s) not embedded".into());
        advice.fixes.push(
            "embed fonts with tpt-pdf-generation's FontEmbedder when generating the file".into(),
        );
    }
    if preflight
        .issues
        .iter()
        .any(|i| i.kind == PreflightKind::NonCmykColor)
    {
        advice
            .problems
            .push("non-CMYK colour used (press preflight)".into());
        advice.fixes.push("convert colours to DeviceCMYK in the source application, or ignore if the target is screen".into());
    }
    if preflight
        .issues
        .iter()
        .any(|i| i.kind == PreflightKind::LowResolutionImage)
    {
        advice.problems.push("low-resolution image(s)".into());
        advice
            .fixes
            .push("replace images with versions at 150 ppi or higher at placed size".into());
    }
    if !struct_tree || !marked {
        advice
            .problems
            .push("document is not tagged (PDF/UA)".into());
        advice.fixes.push("run `tpt-pdf fix` to add a structure tree and MarkInfo; content still needs tagging by the authoring tool".into());
    }
    if is_encrypted {
        advice.problems.push("document is encrypted".into());
        advice.fixes.push("PDF/A and most archives forbid encryption; decrypt with the password tools before archiving".into());
    }
    if let Some(a) = &compliance.pdfa {
        if !a.is_valid {
            advice
                .problems
                .push(format!("{} PDF/A error(s)", a.errors.len()));
            advice.fixes.push("PDF/A conversion is not automated by `tpt-pdf fix`; use PdfAValidator::make_compliant in the generation crate".into());
        }
    }
    if !compliance.pdfua.is_valid {
        advice
            .problems
            .push(format!("{} PDF/UA error(s)", compliance.pdfua.errors.len()));
    }
    let signed = signatures.as_ref().map(|s| !s.is_empty()).unwrap_or(false);

    let failing = !compliance.pdfua.is_valid
        || pdfa.is_some()
            && compliance
                .pdfa
                .as_ref()
                .map(|a| !a.is_valid)
                .unwrap_or(false);

    if json {
        print_json(&json!({
            "file": file,
            "pages": doc.page_count(),
            "encrypted": is_encrypted,
            "structure_tree": struct_tree,
            "marked": marked,
            "signed": signed,
            "signatures": signatures.as_ref().map(|s| s.len()).unwrap_or(0),
            "preflight": {
                "clean": preflight.is_clean(),
                "pages_checked": preflight.pages_checked,
                "images_checked": preflight.images_checked,
                "issue_counts": preflight.issue_counts(),
            },
            "compliance": compliance,
            "problems": advice.problems,
            "suggested_fixes": advice.fixes,
            "healthy": !failing,
        }))?;
    } else {
        println!("file:            {file}");
        println!("pages:           {}", doc.page_count());
        println!("encrypted:       {}", yes_no(is_encrypted));
        println!("structure tree:  {}", yes_no(struct_tree));
        println!("tagged (MarkInfo): {}", yes_no(marked));
        println!(
            "signatures:      {}",
            signatures
                .as_ref()
                .map(|s| s.len().to_string())
                .unwrap_or_else(|| "unreadable".into())
        );
        println!(
            "preflight:       {}",
            if preflight.is_clean() {
                "clean".to_string()
            } else {
                format!(
                    "{} issue(s) {:?}",
                    preflight.issues.len(),
                    preflight.issue_counts()
                )
            }
        );
        println!("PDF/UA:          {}", yes_no(compliance.pdfua.is_valid));
        if let Some(a) = &compliance.pdfa {
            println!("PDF/A:           {}", yes_no(a.is_valid));
        }
        if advice.problems.is_empty() {
            println!("\nno problems found");
        } else {
            println!("\nproblems:");
            for p in &advice.problems {
                println!("  - {p}");
            }
            println!("suggested fixes:");
            for f in &advice.fixes {
                println!("  - {f}");
            }
        }
    }
    if failing {
        Err(CliError::Verify(format!(
            "'{file}' has compliance errors (see report)"
        )))
    } else {
        Ok(())
    }
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

fn catalog(doc: &PdfDocument) -> Option<&lopdf::Dictionary> {
    let inner = doc.inner.as_ref()?;
    let root = inner.trailer.get(b"Root").ok()?;
    let id = root.as_reference().ok()?;
    inner.get_object(id).ok()?.as_dict().ok()
}

fn has_struct_tree(doc: &PdfDocument) -> bool {
    catalog(doc)
        .map(|c| c.has(b"StructTreeRoot"))
        .unwrap_or(false)
}

fn is_marked(doc: &PdfDocument) -> bool {
    catalog(doc)
        .and_then(|c| c.get(b"MarkInfo").ok())
        .and_then(|m| m.as_dict().ok())
        .and_then(|d| d.get(b"Marked").ok())
        .and_then(|m| m.as_bool().ok())
        .unwrap_or(false)
}

pub fn fix(file: &str, output: &str, recompress: bool, json: bool) -> CliResult<()> {
    let (_, mut doc) = load(file)?;
    let mut applied: Vec<String> = Vec::new();
    let mut manual: Vec<String> = Vec::new();

    let size =
        strip_unused_objects(&mut doc).map_err(|e| pdf_err("cannot strip unused objects", e))?;
    if size.objects_removed > 0 {
        applied.push(format!(
            "removed {} unused object(s) ({} bytes)",
            size.objects_removed, size.objects_removed_bytes
        ));
    }

    if recompress {
        let r = recompress_streams(&mut doc, flate2::Compression::default())
            .map_err(|e| pdf_err("cannot recompress streams", e))?;
        applied.push(format!(
            "recompressed {} stream(s) ({:+} bytes)",
            r.streams_recompressed, r.streams_bytes_delta
        ));
    }

    if !has_struct_tree(&doc) {
        build_structure_tree(&mut doc).map_err(|e| pdf_err("cannot build structure tree", e))?;
        applied.push("added a structure tree (content was not re-tagged)".into());
    }
    PdfUAValidator::new()
        .make_accessible(&mut doc)
        .map_err(|e| pdf_err("cannot set accessibility markers", e))?;
    applied.push("set MarkInfo/Marked and ensured XMP metadata".into());

    let info = DocumentInfo::from_document(&doc).ok();
    if info.as_ref().map(|i| i.title.is_none()).unwrap_or(true) {
        manual
            .push("document title is missing; set it with set_metadata (not guessed here)".into());
    }
    let tu = match doc.inner.as_mut() {
        Some(inner) => tpt_pdf_generation::add_missing_to_unicode(inner),
        None => tpt_pdf_generation::ToUnicodeReport::default(),
    };
    if tu.fonts_fixed > 0 {
        applied.push(format!(
            "added ToUnicode maps to {} font(s) from their encodings",
            tu.fonts_fixed
        ));
    }
    if tu.fonts_skipped > 0 || tu.unmapped_glyphs > 0 {
        manual.push(format!(
            "ToUnicode not added for {} font(s) and {} glyph(s): no usable encoding, or glyph names outside the built-in set",
            tu.fonts_skipped, tu.unmapped_glyphs
        ));
    }
    manual.push("ICC profile remediation is not available as an automatic fix".into());

    let remaining = PdfUAValidator::new()
        .validate(&doc)
        .map(|r| {
            r.errors
                .iter()
                .map(|e| format!("{}: {}", e.code, e.message))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    manual.extend(
        remaining
            .iter()
            .map(|r| format!("still failing PDF/UA: {r}")),
    );

    let bytes = save_doc(&doc)?;
    write_output(output, &bytes)?;

    if json {
        return print_json(&json!({ "output": output, "applied": applied, "manual": manual }));
    }
    println!("wrote {output}");
    for a in &applied {
        println!("  fixed:  {a}");
    }
    for m in &manual {
        println!("  manual: {m}");
    }
    Ok(())
}

// ---------------------------------------------------------------------
// redact
// ---------------------------------------------------------------------

fn parse_rect(spec: &str) -> CliResult<(usize, [f64; 4])> {
    let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
    if parts.len() != 5 {
        return Err(CliError::Usage(format!(
            "invalid --rect '{spec}': expected PAGE,X1,Y1,X2,Y2"
        )));
    }
    let page: usize = parts[0]
        .parse()
        .map_err(|_| CliError::Usage(format!("invalid page in --rect '{spec}'")))?;
    if page == 0 {
        return Err(CliError::Usage("page numbers are 1-based".into()));
    }
    let mut rect = [0.0f64; 4];
    for (i, p) in parts[1..].iter().enumerate() {
        rect[i] = p
            .parse()
            .map_err(|_| CliError::Usage(format!("invalid coordinate '{p}' in --rect '{spec}'")))?;
    }
    Ok((page, rect))
}

fn intersects(block: &TextBlock, r: &[f64; 4]) -> bool {
    let (bx1, bx2) = (
        block.bbox.x1.min(block.bbox.x2),
        block.bbox.x1.max(block.bbox.x2),
    );
    let (by1, by2) = (
        block.bbox.y1.min(block.bbox.y2),
        block.bbox.y1.max(block.bbox.y2),
    );
    let (rx1, rx2) = (r[0].min(r[2]), r[0].max(r[2]));
    let (ry1, ry2) = (r[1].min(r[3]), r[1].max(r[3]));
    bx1 < rx2 && bx2 > rx1 && by1 < ry2 && by2 > ry1
}

pub fn redact(
    file: &str,
    rects: &[String],
    output: &str,
    verify: bool,
    json: bool,
) -> CliResult<()> {
    let (_, mut doc) = load(file)?;
    let mut by_page: BTreeMap<usize, PageRedactions> = BTreeMap::new();
    for spec in rects {
        let (page, rect) = parse_rect(spec)?;
        check_page(&doc, page)?;
        by_page
            .entry(page)
            .or_insert_with(|| PageRedactions::new(page))
            .add(rect);
    }

    let mut committed = 0usize;
    for pr in by_page.values() {
        let coverage = tpt_pdf_core::coverage_report(&doc, pr)
            .map_err(|e| pdf_err(&format!("cannot check page {}", pr.page_1_indexed), e))?;
        if !coverage.all_covered() {
            return Err(CliError::Usage(format!(
                "a --rect on page {} extends outside the page",
                pr.page_1_indexed
            )));
        }
        committed += tpt_pdf_core::commit_redactions(&mut doc, pr)
            .map_err(|e| pdf_err(&format!("cannot redact page {}", pr.page_1_indexed), e))?;
    }

    let bytes = save_doc(&doc)?;
    write_output(output, &bytes)?;

    // Leftover text under any rectangle, found by re-extracting the output.
    let mut leftover: Vec<String> = Vec::new();
    if verify {
        let reread =
            PdfDocument::load(&bytes).map_err(|e| pdf_err("cannot re-read redacted output", e))?;
        let extractor = TextExtractor::new();
        for (page_no, pr) in &by_page {
            let page = get_page(&reread, *page_no)?;
            let blocks = extractor
                .extract_text_blocks(&page, &reread)
                .map_err(|e| pdf_err(&format!("cannot re-extract page {page_no}"), e))?;
            for block in &blocks {
                if pr.rects.iter().any(|r| intersects(block, r)) && !block.text.trim().is_empty() {
                    leftover.push(format!("page {page_no}: '{}'", block.text.trim()));
                }
            }
        }
    }

    let verified = !verify || leftover.is_empty();
    if json {
        print_json(&json!({
            "output": output,
            "rectangles": rects.len(),
            "objects_committed": committed,
            "verified": if verify { Value::Bool(verified) } else { Value::Null },
            "text_remaining": leftover,
        }))?;
    } else {
        println!("wrote {output} ({} rectangle(s) applied)", rects.len());
        if verify {
            if verified {
                println!("verify: no text found under the redaction rectangles");
            } else {
                println!("verify: text still present under redaction rectangles:");
                for l in &leftover {
                    println!("  {l}");
                }
            }
        }
    }
    if verified {
        Ok(())
    } else {
        Err(CliError::Verify(format!(
            "redaction verification failed: {} text block(s) remain under the rectangles \
             (output was still written to '{output}')",
            leftover.len()
        )))
    }
}

// ---------------------------------------------------------------------
// mcp
// ---------------------------------------------------------------------

pub fn mcp() -> CliResult<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    tpt_pdf_viewer::mcp::run(BufReader::new(stdin.lock()), stdout.lock())
        .map_err(|e| io_err("MCP server stopped", e))
}
