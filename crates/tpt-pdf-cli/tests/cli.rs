//! End-to-end tests for the `tpt-pdf` binary, run against the fixtures in
//! `tpt-pdf-viewer/fixtures`. Exit codes are part of the contract: 0 ok,
//! 1 usage/IO, 2 PDF error, 3 verification or compliance failed.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tpt-pdf"))
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tpt-pdf-viewer/fixtures")
        .join(name)
}

fn run(args: &[&str]) -> Output {
    bin().args(args).output().expect("failed to launch tpt-pdf")
}

fn code(out: &Output) -> i32 {
    out.status.code().expect("process terminated by signal")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn path_str(p: &Path) -> String {
    p.to_str().expect("utf-8 path").to_string()
}

#[test]
fn version_and_help_exit_zero() {
    let out = run(&["--version"]);
    assert_eq!(code(&out), 0);
    assert!(stdout(&out).contains(env!("CARGO_PKG_VERSION")));

    let out = run(&["--help"]);
    assert_eq!(code(&out), 0);
    for sub in [
        "info",
        "extract",
        "doctor",
        "fix",
        "redact",
        "mcp",
        "completions",
    ] {
        assert!(stdout(&out).contains(sub), "help should list {sub}");
    }
}

#[test]
fn usage_errors_exit_one() {
    assert_eq!(code(&run(&["no-such-command"])), 1);
    assert_eq!(code(&run(&["info"])), 1, "missing file argument");
    let missing = run(&["info", "does-not-exist.pdf"]);
    assert_eq!(code(&missing), 1);
    assert!(stderr(&missing).starts_with("error: "));
    assert_eq!(stderr(&missing).lines().count(), 1, "one friendly line");
}

#[test]
fn garbage_input_is_a_pdf_error() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.pdf");
    std::fs::write(&bad, b"this is not a pdf").unwrap();
    let out = run(&["info", &path_str(&bad)]);
    assert_eq!(code(&out), 2, "stderr: {}", stderr(&out));
}

#[test]
fn info_text_and_json() {
    let file = path_str(&fixture("simple.pdf"));
    let out = run(&["info", &file]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("pages:"));

    let out = run(&["--json", "info", &file]);
    assert_eq!(code(&out), 0);
    let v: Value = serde_json::from_str(&stdout(&out)).expect("valid JSON");
    assert!(v["pages"].as_u64().unwrap() >= 1);
}

#[test]
fn page_out_of_range_is_usage_error() {
    let file = path_str(&fixture("simple.pdf"));
    assert_eq!(code(&run(&["text", &file, "--page", "999"])), 1);
    assert_eq!(code(&run(&["text", &file, "--page", "0"])), 1);
}

#[test]
fn text_and_tables_run_on_multi_page() {
    let file = path_str(&fixture("multi_page.pdf"));
    let out = run(&["--json", "text", &file]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let v: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert!(v.as_array().unwrap().len() > 1);

    let out = run(&["tables", &file]);
    assert_eq!(code(&out), 0);
}

#[test]
fn extract_formats() {
    let file = path_str(&fixture("simple.pdf"));
    let md = run(&["extract", &file, "--format", "md"]);
    assert_eq!(code(&md), 0);
    assert!(stdout(&md).contains("## Page 1"));

    let json = run(&["extract", &file, "--format", "json", "--no-ocr"]);
    assert_eq!(code(&json), 0);
    let v: Value = serde_json::from_str(&stdout(&json)).unwrap();
    assert_eq!(v["pages"][0]["page"], 1);

    // xlsx needs an output file; stdout is refused.
    assert_eq!(code(&run(&["extract", &file, "--format", "xlsx"])), 1);
}

#[test]
fn render_writes_png() {
    let dir = tempfile::tempdir().unwrap();
    let out_png = dir.path().join("page.png");
    let file = path_str(&fixture("simple.pdf"));
    let out = run(&[
        "render",
        &file,
        "--page",
        "1",
        "--dpi",
        "72",
        "-o",
        &path_str(&out_png),
    ]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let bytes = std::fs::read(&out_png).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
}

#[test]
fn convert_to_json_is_valid() {
    let file = path_str(&fixture("simple.pdf"));
    let out = run(&["convert", &file, "--to", "json"]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    serde_json::from_str::<Value>(&stdout(&out)).expect("valid JSON");
}

#[test]
fn merge_then_split_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let a = path_str(&fixture("simple.pdf"));
    let b = path_str(&fixture("multi_page.pdf"));
    let merged = dir.path().join("merged.pdf");
    let out = run(&["merge", &a, &b, "-o", &path_str(&merged)]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));

    let split_dir = dir.path().join("split");
    let out = run(&["split", &path_str(&merged), "-d", &path_str(&split_dir)]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let count = std::fs::read_dir(&split_dir).unwrap().count();
    let info = run(&["--json", "info", &b]);
    let b_pages = serde_json::from_str::<Value>(&stdout(&info)).unwrap()["pages"]
        .as_u64()
        .unwrap() as usize;
    assert_eq!(count, 1 + b_pages);
}

#[test]
fn unsigned_file_fails_verify_with_code_three() {
    let file = path_str(&fixture("simple.pdf"));
    assert_eq!(code(&run(&["verify", &file])), 3);
}

#[test]
fn sign_then_verify() {
    let dir = tempfile::tempdir().unwrap();
    let signed = dir.path().join("signed.pdf");
    let file = path_str(&fixture("simple.pdf"));
    let out = run(&[
        "sign",
        &file,
        "-o",
        &path_str(&signed),
        "--name",
        "Test Signer",
    ]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let out = run(&["verify", &path_str(&signed)]);
    assert_eq!(
        code(&out),
        0,
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
}

#[test]
fn compliance_and_doctor_report() {
    let file = path_str(&fixture("simple.pdf"));
    let out = run(&["compliance", &file]);
    assert!(matches!(code(&out), 0 | 3), "stderr: {}", stderr(&out));

    let out = run(&["--json", "doctor", &file]);
    assert!(matches!(code(&out), 0 | 3), "stderr: {}", stderr(&out));
    let v: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert!(v["suggested_fixes"].is_array());
}

#[test]
fn fix_writes_output() {
    let dir = tempfile::tempdir().unwrap();
    let out_pdf = dir.path().join("fixed.pdf");
    let file = path_str(&fixture("simple.pdf"));
    let out = run(&["fix", &file, "-o", &path_str(&out_pdf)]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(out_pdf.exists());
}

#[test]
fn redact_rejects_bad_rect_and_writes_output() {
    let dir = tempfile::tempdir().unwrap();
    let file = path_str(&fixture("simple.pdf"));
    let out_pdf = dir.path().join("redacted.pdf");
    assert_eq!(
        code(&run(&[
            "redact",
            &file,
            "--rect",
            "1,0,0",
            "-o",
            &path_str(&out_pdf)
        ])),
        1
    );
    let out = run(&[
        "redact",
        &file,
        "--rect",
        "1,10,10,200,60",
        "-o",
        &path_str(&out_pdf),
    ]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(out_pdf.exists());
}

#[test]
fn redact_verify_passes_and_text_is_gone() {
    // simple.pdf draws "Hello from the simple fixture" at (50, 750) in
    // 14 pt type. The rectangle covers that line.
    let dir = tempfile::tempdir().unwrap();
    let file = path_str(&fixture("simple.pdf"));
    let out_pdf = path_str(&dir.path().join("redacted.pdf"));
    let out = run(&[
        "--json",
        "redact",
        &file,
        "--rect",
        "1,40,740,260,772",
        "--verify",
        "-o",
        &out_pdf,
    ]);
    assert_eq!(
        code(&out),
        0,
        "stdout: {} stderr: {}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("json output");
    assert_eq!(json["verified"], serde_json::Value::Bool(true));
    assert_eq!(json["text_remaining"].as_array().map(Vec::len), Some(0));

    // Independent check: extracting the output must not find the words.
    let text = run(&["text", &out_pdf]);
    assert_eq!(code(&text), 0, "stderr: {}", stderr(&text));
    assert!(
        !stdout(&text).contains("Hello"),
        "redacted text still extractable: {}",
        stdout(&text)
    );
}

#[test]
fn redact_without_verify_reports_null_verified() {
    let dir = tempfile::tempdir().unwrap();
    let file = path_str(&fixture("simple.pdf"));
    let out_pdf = path_str(&dir.path().join("redacted.pdf"));
    let out = run(&[
        "--json",
        "redact",
        &file,
        "--rect",
        "1,10,10,200,60",
        "-o",
        &out_pdf,
    ]);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let json: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("json output");
    assert!(json["verified"].is_null());
}

#[test]
fn completions_print_script() {
    for shell in ["bash", "zsh", "powershell"] {
        let out = run(&["completions", shell]);
        assert_eq!(code(&out), 0, "shell {shell}");
        assert!(!stdout(&out).is_empty());
    }
}

#[test]
fn mcp_answers_initialize_and_exits_on_eof() {
    let mut child = bin()
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp");
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().unwrap();
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n")
            .unwrap();
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("tpt-pdf-mcp"));
}
