//! Phase 10.6 — Model Context Protocol (MCP) server.
//!
//! Lets an MCP-aware client (Claude Desktop, an IDE plugin, an
//! automation harness) drive a PDF over stdio JSON-RPC. The server
//! speaks the [Model Context Protocol] spec — JSON-RPC 2.0 over
//! newline-delimited streams, with `initialize`, `tools/list`, and
//! `tools/call`.
//!
//! Tools exposed:
//!
//!   - `pdf_open(path)` — open a PDF; returns `{doc_id}`.
//!   - `pdf_close(doc_id)` — release a doc.
//!   - `pdf_list_pages(doc_id)` — return page count + per-page
//!     dimensions.
//!   - `pdf_extract_text(doc_id, page_1_indexed?)` — embedded text
//!     for the page (or whole doc if `page_1_indexed` omitted).
//!   - `pdf_render_page(doc_id, page_1_indexed, dpi?)` — render a
//!     page to a base64-encoded PNG so the model can see it.
//!   - `pdf_search(doc_id, query, page_1_indexed?)` — keyword search.
//!   - `pdf_tables(doc_id, page_1_indexed?)` — detected tables as JSON.
//!   - `pdf_to_markdown(doc_id)` — whole document as Markdown.
//!   - `pdf_compliance_check(doc_id)` — combined compliance report.
//!   - `pdf_sign_status(doc_id)` — digital signature status (integrity,
//!     not trust).
//!   - `pdf_redact(path, output_path, page_1_indexed, rects)` — draws
//!     redaction boxes into a new file. It does not remove underlying text.
//!   - `pdf_ocr(doc_id, page_1_indexed, dpi?)` — only listed when built
//!     with the `ocr-tesseract` feature; otherwise calls fail with a
//!     JSON-RPC error.
//!
//! [Model Context Protocol]: https://modelcontextprotocol.io/

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

use crate::search::{search as full_search, search_page as page_search};
use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::{FormatConverter, TextExtractor};
use tpt_pdf_render::PageRenderer;

/// Internal state: one open document per id.
#[derive(Default)]
struct ServerState {
    docs: HashMap<String, DocEntry>,
}

struct DocEntry {
    doc: Arc<PdfDocument>,
    path: String,
}

/// A JSON-RPC 2.0 request frame.
#[derive(Debug, Deserialize)]
struct RpcRequest {
    #[serde(default)]
    id: Value,
    method: String,
    #[serde(default)]
    params: Value,
}

/// A JSON-RPC 2.0 response frame. `id` is omitted for notifications.
#[derive(Debug, Serialize)]
struct RpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcError>,
}

#[derive(Debug, Serialize)]
struct RpcError {
    code: i32,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
}

impl RpcResponse {
    fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        }
    }
    fn err(id: Value, code: i32, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(RpcError {
                code,
                message: message.into(),
                data: None,
            }),
        }
    }
}

const PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "tpt-pdf-mcp";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Tool descriptor for `tools/list`.
#[derive(Serialize)]
struct ToolDef {
    name: &'static str,
    description: &'static str,
    input_schema: Value,
}

/// Run the server on the supplied reader/writer. Blocks until EOF on
/// the input side. Used by the binary `tpt-pdf-mcp` (which uses
/// stdin/stdout) and by tests (which use in-memory pipes).
pub fn run<R: BufRead, W: Write>(input: R, output: W) -> std::io::Result<()> {
    let state = Arc::new(Mutex::new(ServerState::default()));
    let mut out = output;
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<RpcRequest>(&line) {
            Ok(req) => handle_request(req, &state),
            Err(e) => RpcResponse::err(Value::Null, -32700, format!("parse error: {e}")),
        };
        // Notifications (no id) don't get a response.
        let is_notification = match serde_json::from_str::<Value>(&line) {
            Ok(v) => v.get("id").is_none(),
            Err(_) => false,
        };
        if !is_notification {
            let s = serde_json::to_string(&response)
                .unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"));
            writeln!(out, "{s}")?;
            out.flush()?;
        }
    }
    Ok(())
}

fn handle_request(req: RpcRequest, state: &Arc<Mutex<ServerState>>) -> RpcResponse {
    match req.method.as_str() {
        "initialize" => RpcResponse::ok(
            req.id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "serverInfo": {"name": SERVER_NAME, "version": SERVER_VERSION},
                "capabilities": {"tools": {}},
            }),
        ),
        "ping" => RpcResponse::ok(req.id, json!({})),
        "tools/list" => {
            let mut tools = tool_definitions();
            tools.extend(extra_tool_definitions());
            RpcResponse::ok(req.id, json!({"tools": tools}))
        }
        "tools/call" => match req.params {
            Value::Object(map) => {
                let name = map
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if name == "pdf_ocr" && !crate::ocr::tesseract_available() {
                    return RpcResponse::err(
                        req.id,
                        -32000,
                        "tool pdf_ocr requires a build with the `ocr-tesseract` feature and the tesseract CLI installed",
                    );
                }
                let arguments = map
                    .get("arguments")
                    .cloned()
                    .unwrap_or(Value::Object(Default::default()));
                let result = call_tool(&name, arguments, state);
                match result {
                    Ok(v) => RpcResponse::ok(
                        req.id,
                        json!({"content": [{"type": "text", "text": v}], "isError": false}),
                    ),
                    Err(e) => RpcResponse::ok(
                        req.id,
                        json!({"content": [{"type": "text", "text": format!("error: {e}")}], "isError": true}),
                    ),
                }
            }
            _ => RpcResponse::err(req.id, -32602, "tools/call: params must be an object"),
        },
        "notifications/initialized" => RpcResponse::ok(req.id, json!({})),
        other => RpcResponse::err(req.id, -32601, format!("method not found: {other}")),
    }
}

fn tool_definitions() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "pdf_open",
            description: "Open a PDF from a file path. Returns a doc_id for subsequent calls.",
            input_schema: json!({
                "type": "object",
                "properties": {"path": {"type": "string", "description": "Absolute path to the PDF."}},
                "required": ["path"],
            }),
        },
        ToolDef {
            name: "pdf_close",
            description: "Release a previously-opened PDF doc.",
            input_schema: json!({
                "type": "object",
                "properties": {"doc_id": {"type": "string"}},
                "required": ["doc_id"],
            }),
        },
        ToolDef {
            name: "pdf_list_pages",
            description: "Return the page count and per-page MediaBox for the doc.",
            input_schema: json!({
                "type": "object",
                "properties": {"doc_id": {"type": "string"}},
                "required": ["doc_id"],
            }),
        },
        ToolDef {
            name: "pdf_extract_text",
            description: "Extract embedded text from a page (or the whole doc if page_1_indexed is omitted).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "doc_id": {"type": "string"},
                    "page_1_indexed": {"type": "integer", "minimum": 1},
                },
                "required": ["doc_id"],
            }),
        },
        ToolDef {
            name: "pdf_render_page",
            description: "Render a page to a base64-encoded PNG. Returns JSON `{width, height, png_b64}`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "doc_id": {"type": "string"},
                    "page_1_indexed": {"type": "integer", "minimum": 1},
                    "dpi": {"type": "number", "default": 144},
                },
                "required": ["doc_id", "page_1_indexed"],
            }),
        },
        ToolDef {
            name: "pdf_search",
            description: "Find occurrences of a query string across the doc (or a single page if page_1_indexed is set).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "doc_id": {"type": "string"},
                    "query": {"type": "string"},
                    "page_1_indexed": {"type": "integer", "minimum": 1},
                },
                "required": ["doc_id", "query"],
            }),
        },
    ]
}

fn call_tool(name: &str, args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    match name {
        "pdf_open" => tool_pdf_open(args, state),
        "pdf_close" => tool_pdf_close(args, state),
        "pdf_list_pages" => tool_pdf_list_pages(args, state),
        "pdf_extract_text" => tool_pdf_extract_text(args, state),
        "pdf_render_page" => tool_pdf_render_page(args, state),
        "pdf_search" => tool_pdf_search(args, state),
        "pdf_tables" => tool_pdf_tables(args, state),
        "pdf_to_markdown" => tool_pdf_to_markdown(args, state),
        "pdf_compliance_check" => tool_pdf_compliance_check(args, state),
        "pdf_sign_status" => tool_pdf_sign_status(args, state),
        "pdf_redact" => tool_pdf_redact(args),
        "pdf_ocr" => tool_pdf_ocr(args, state),
        other => Err(format!("unknown tool: {other}")),
    }
}

fn arg_string(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| format!("missing required argument: {key}"))
}

fn arg_u64(args: &Value, key: &str, default: Option<u64>) -> Result<u64, String> {
    match args.get(key) {
        Some(v) => v
            .as_u64()
            .ok_or_else(|| format!("argument {key} must be a non-negative integer")),
        None => default.ok_or_else(|| format!("missing required argument: {key}")),
    }
}

fn arg_f64(args: &Value, key: &str, default: f64) -> Result<f64, String> {
    match args.get(key) {
        Some(v) => v
            .as_f64()
            .ok_or_else(|| format!("argument {key} must be a number")),
        None => Ok(default),
    }
}

fn next_doc_id(state: &ServerState) -> String {
    // Deterministic but unique.
    let mut n = state.docs.len();
    loop {
        let id = format!("doc_{n}");
        if !state.docs.contains_key(&id) {
            return id;
        }
        n += 1;
    }
}

fn with_doc<F, R>(args: &Value, state: &Arc<Mutex<ServerState>>, f: F) -> Result<R, String>
where
    F: FnOnce(&DocEntry) -> Result<R, String>,
{
    let doc_id = arg_string(args, "doc_id")?;
    let s = state
        .lock()
        .map_err(|e| format!("state lock poisoned: {e}"))?;
    let entry = s
        .docs
        .get(&doc_id)
        .ok_or_else(|| format!("doc_id not found: {doc_id}"))?;
    f(entry)
}

fn tool_pdf_open(args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    let path = arg_string(&args, "path")?;
    let bytes = std::fs::read(&path).map_err(|e| format!("read {path:?}: {e}"))?;
    let doc = PdfDocument::load(&bytes).map_err(|e| format!("load failed: {e}"))?;
    let doc = Arc::new(doc);
    let mut s = state
        .lock()
        .map_err(|e| format!("state lock poisoned: {e}"))?;
    let id = next_doc_id(&s);
    s.docs.insert(
        id.clone(),
        DocEntry {
            doc,
            path: path.clone(),
        },
    );
    Ok(serde_json::to_string(&json!({
        "doc_id": id,
        "path": path,
        "page_count": s.docs[&id].doc.page_count(),
    }))
    .unwrap())
}

fn tool_pdf_close(args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    let doc_id = arg_string(&args, "doc_id")?;
    let mut s = state
        .lock()
        .map_err(|e| format!("state lock poisoned: {e}"))?;
    s.docs
        .remove(&doc_id)
        .ok_or_else(|| format!("doc_id not found: {doc_id}"))?;
    Ok(format!("closed {doc_id}"))
}

fn tool_pdf_list_pages(args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    with_doc(&args, state, |entry| {
        let n = entry.doc.page_count();
        let mut pages = Vec::with_capacity(n);
        for i in 1..=n {
            if let Ok(page) = entry.doc.get_page(i) {
                let mb = page.media_box();
                pages.push(json!({
                    "page_1_indexed": i,
                    "width_pt": mb.x2 - mb.x1,
                    "height_pt": mb.y2 - mb.y1,
                }));
            }
        }
        Ok(serde_json::to_string(&json!({
            "page_count": n,
            "pages": pages,
        }))
        .unwrap())
    })
}

fn tool_pdf_extract_text(args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    let page = args
        .get("page_1_indexed")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);
    with_doc(&args, state, |entry| {
        let mut out = String::new();
        let n = entry.doc.page_count();
        let range: Vec<usize> = match page {
            Some(p) => {
                if p == 0 || p > n {
                    return Err(format!("page {p} out of range"));
                }
                vec![p]
            }
            None => (1..=n).collect(),
        };
        let extractor = TextExtractor::new();
        for p in range {
            if let Ok(page) = entry.doc.get_page(p) {
                match extractor.extract_to_string(&page, &entry.doc) {
                    Ok(t) => {
                        if !out.is_empty() {
                            out.push_str("\n\n--- page ");
                            out.push_str(&p.to_string());
                            out.push_str(" ---\n");
                        }
                        out.push_str(&t);
                    }
                    Err(e) => out.push_str(&format!("[page {p}: extract failed: {e}]")),
                }
            }
        }
        Ok(out)
    })
}

fn tool_pdf_render_page(args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    let page = arg_u64(&args, "page_1_indexed", None)? as usize;
    let dpi = arg_f64(&args, "dpi", 144.0)?;
    let doc_id = arg_string(&args, "doc_id")?;
    let s = state
        .lock()
        .map_err(|e| format!("state lock poisoned: {e}"))?;
    let entry = s
        .docs
        .get(&doc_id)
        .ok_or_else(|| format!("doc_id not found: {doc_id}"))?;
    let n = entry.doc.page_count();
    if page == 0 || page > n {
        return Err(format!("page {page} out of range"));
    }
    let p = entry
        .doc
        .get_page(page)
        .map_err(|e| format!("get_page failed: {e}"))?;
    let bitmap = PageRenderer::new()
        .render_to_bitmap(&entry.doc, &p, dpi)
        .map_err(|e| format!("render failed: {e}"))?;
    let mut png = Vec::new();
    let dyn_img = image::DynamicImage::ImageRgba8(
        image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.data.clone())
            .ok_or_else(|| "invalid bitmap dimensions".to_string())?,
    );
    {
        use image::ImageEncoder;
        let encoder = image::codecs::png::PngEncoder::new(&mut png);
        encoder
            .write_image(
                dyn_img.as_bytes(),
                bitmap.width,
                bitmap.height,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("PNG encode failed: {e}"))?;
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    Ok(serde_json::to_string(&json!({
        "doc_id": doc_id,
        "page_1_indexed": page,
        "width": bitmap.width,
        "height": bitmap.height,
        "dpi": dpi,
        "png_b64": b64,
    }))
    .unwrap())
}

fn tool_pdf_search(args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    let query = arg_string(&args, "query")?;
    let page = args
        .get("page_1_indexed")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);
    with_doc(&args, state, |entry| {
        let hits = match page {
            Some(p) => page_search(&entry.doc, p, &query),
            None => full_search(&entry.doc, &query),
        };
        let json_hits: Vec<Value> = hits
            .iter()
            .map(|h| {
                json!({
                    "page_1_indexed": h.page_1_indexed,
                    "char_offset": h.char_offset,
                    "length": h.length,
                    "context": h.context,
                })
            })
            .collect();
        Ok(serde_json::to_string(&json!({"query": query, "hits": json_hits})).unwrap())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn build_pdf_bytes() -> Vec<u8> {
        let mut doc = lopdf::Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"BT /F1 18 Tf 72 720 Td (mcp smoke) Tj ET".to_vec();
        let content_id = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), content));
        let mut font = lopdf::Dictionary::new();
        font.set("Type", lopdf::Object::Name(b"Font".to_vec()));
        font.set("Subtype", lopdf::Object::Name(b"Type1".to_vec()));
        font.set("BaseFont", lopdf::Object::Name(b"Helvetica".to_vec()));
        let font_id = doc.add_object(lopdf::Object::Dictionary(font));
        let mut fonts = lopdf::Dictionary::new();
        fonts.set("F1", lopdf::Object::Reference(font_id));
        let mut resources = lopdf::Dictionary::new();
        resources.set("Font", lopdf::Object::Dictionary(fonts));
        let mut page = lopdf::Dictionary::new();
        page.set("Type", lopdf::Object::Name(b"Page".to_vec()));
        page.set("Parent", lopdf::Object::Reference(pages_id));
        page.set(
            "MediaBox",
            lopdf::Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Resources", lopdf::Object::Dictionary(resources));
        page.set("Contents", lopdf::Object::Reference(content_id));
        let page_id = doc.add_object(lopdf::Object::Dictionary(page));
        let mut pages = lopdf::Dictionary::new();
        pages.set("Type", lopdf::Object::Name(b"Pages".to_vec()));
        pages.set("Count", lopdf::Object::Integer(1));
        pages.set(
            "Kids",
            lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
        );
        doc.objects
            .insert(pages_id, lopdf::Object::Dictionary(pages));
        let mut catalog = lopdf::Dictionary::new();
        catalog.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", lopdf::Object::Reference(pages_id));
        let catalog_id = doc.add_object(lopdf::Object::Dictionary(catalog));
        doc.trailer
            .set("Root", lopdf::Object::Reference(catalog_id));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    fn send(rx: &str) -> String {
        let input = Cursor::new(rx.as_bytes());
        let mut output = Vec::new();
        run(input, &mut output).unwrap();
        String::from_utf8(output).unwrap()
    }

    #[test]
    fn initialize_handshake() {
        let resp = send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
        assert!(resp.contains("\"protocolVersion\""));
        assert!(resp.contains("tpt-pdf-mcp"));
    }

    #[test]
    fn tools_list_includes_pdf_open() {
        let resp = send(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#);
        assert!(resp.contains("pdf_open"));
        assert!(resp.contains("pdf_render_page"));
    }

    #[test]
    fn round_trip_open_extract_close() {
        // Each `run` call is one server session, so the whole round trip goes
        // through a single input stream.
        let tmp = std::env::temp_dir().join(format!(
            "tpt-pdf-mcp-{}-{}.pdf",
            std::process::id(),
            unique_suffix_helper()
        ));
        std::fs::write(&tmp, build_pdf_bytes()).unwrap();
        let path_json = serde_json::to_string(&tmp.to_string_lossy()).unwrap();
        let call = |id: u64, name: &str, args: Value| {
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                   "params": {"name": name, "arguments": args}})
        };
        let rx = [
            call(
                3,
                "pdf_open",
                json!({"path": serde_json::from_str::<Value>(&path_json).unwrap()}),
            ),
            call(4, "pdf_list_pages", json!({"doc_id": "doc_0"})),
            call(
                5,
                "pdf_extract_text",
                json!({"doc_id": "doc_0", "page_1_indexed": 1}),
            ),
            call(
                6,
                "pdf_render_page",
                json!({"doc_id": "doc_0", "page_1_indexed": 1, "dpi": 72}),
            ),
            call(7, "pdf_close", json!({"doc_id": "doc_0"})),
            call(8, "pdf_close", json!({"doc_id": "doc_0"})),
        ];
        let input: String = rx
            .iter()
            .map(|r| {
                format!(
                    "{r}
"
                )
            })
            .collect();
        let mut output = Vec::new();
        run(std::io::Cursor::new(input.as_bytes()), &mut output).unwrap();
        let responses: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(responses.len(), 6);
        let payload = |i: usize| -> Value {
            assert_eq!(
                responses[i]["result"]["isError"],
                json!(false),
                "{}",
                responses[i]
            );
            serde_json::from_str(
                responses[i]["result"]["content"][0]["text"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap()
        };

        assert_eq!(payload(0)["doc_id"], json!("doc_0"));
        assert_eq!(payload(1)["page_count"], json!(1));
        let text = responses[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap();
        assert!(text.contains("mcp smoke"), "extract text was {text:?}");
        assert!(payload(3)["png_b64"].is_string());
        assert_eq!(responses[4]["result"]["isError"], json!(false));
        // Second close of the same doc id is an error.
        assert_eq!(responses[5]["result"]["isError"], json!(true));

        std::fs::remove_file(&tmp).ok();
    }

    #[test]
    fn unknown_method_returns_error() {
        let resp = send(r#"{"jsonrpc":"2.0","id":9,"method":"does/not/exist","params":{}}"#);
        assert!(resp.contains("method not found"));
    }

    #[test]
    fn parse_error_returns_parse_code() {
        let resp = send("not even json");
        assert!(resp.contains("parse error"));
    }

    pub(super) fn unique_suffix_helper() -> u64 {
        super::unique_suffix()
    }
}

#[cfg(test)]
fn unique_suffix() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

// =====================================================================
// Phase 11.E tools: tables, markdown, compliance, signatures, redaction, OCR
// =====================================================================

/// Tool definitions added in Phase 11. `pdf_ocr` is only listed when the
/// `ocr-tesseract` feature is compiled in.
fn extra_tool_definitions() -> Vec<ToolDef> {
    let mut defs = vec![
        ToolDef {
            name: "pdf_tables",
            description: "Detect tables on a page (or every page if page_1_indexed is omitted). Returns JSON {tables: [{page_1_indexed, bbox, has_header, rows}]}, where rows is a list of cell-text lists.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "doc_id": {"type": "string"},
                    "page_1_indexed": {"type": "integer", "minimum": 1},
                },
                "required": ["doc_id"],
            }),
        },
        ToolDef {
            name: "pdf_to_markdown",
            description: "Convert the whole document to Markdown. Returns JSON {markdown}.",
            input_schema: json!({
                "type": "object",
                "properties": {"doc_id": {"type": "string"}},
                "required": ["doc_id"],
            }),
        },
        ToolDef {
            name: "pdf_compliance_check",
            description: "Run the combined compliance report (PDF/UA checks, structure, fonts, encryption). Returns the ComplianceReport as JSON.",
            input_schema: json!({
                "type": "object",
                "properties": {"doc_id": {"type": "string"}},
                "required": ["doc_id"],
            }),
        },
        ToolDef {
            name: "pdf_sign_status",
            description: "Report every digital signature in the document: signer, byte range, digest and integrity checks. Trust (certificate chain) is not validated. Returns JSON {signature_count, signatures}.",
            input_schema: json!({
                "type": "object",
                "properties": {"doc_id": {"type": "string"}},
                "required": ["doc_id"],
            }),
        },
        ToolDef {
            name: "pdf_redact",
            description: "Draw opaque black redaction rectangles on one page of the file at `path` and write the result to `output_path` (which must differ from `path`). Rectangles are [x1,y1,x2,y2] in PDF user space. WARNING: this only overlays boxes and adds /Redact annotations; the text under the boxes is NOT removed from the content stream. Returns a JSON report.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Absolute path to the input PDF."},
                    "output_path": {"type": "string", "description": "Where to write the redacted PDF."},
                    "page_1_indexed": {"type": "integer", "minimum": 1},
                    "rects": {
                        "type": "array",
                        "items": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4},
                    },
                },
                "required": ["path", "output_path", "page_1_indexed", "rects"],
            }),
        },
    ];
    if crate::ocr::tesseract_available() {
        defs.push(ToolDef {
            name: "pdf_ocr",
            description:
                "Run OCR on a page with the Tesseract engine. Returns the OcrPageResult as JSON.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "doc_id": {"type": "string"},
                    "page_1_indexed": {"type": "integer", "minimum": 1},
                    "dpi": {"type": "number", "default": 300},
                },
                "required": ["doc_id", "page_1_indexed"],
            }),
        });
    }
    defs
}

fn tool_pdf_tables(args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    let only_page = args
        .get("page_1_indexed")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize);
    with_doc(&args, state, |entry| {
        let extractor = TextExtractor::new().with_table_detection(true);
        let pages: Vec<usize> = match only_page {
            Some(p) => vec![p],
            None => (1..=entry.doc.page_count()).collect(),
        };
        let mut tables = Vec::new();
        for p in pages {
            let page = entry
                .doc
                .get_page(p)
                .map_err(|e| format!("page {p}: {e}"))?;
            let found = extractor
                .extract_tables(&page, &entry.doc)
                .map_err(|e| format!("page {p}: table detection failed: {e}"))?;
            for t in found {
                let rows: Vec<Vec<&str>> = t
                    .rows
                    .iter()
                    .map(|row| row.iter().map(|c| c.text.as_str()).collect())
                    .collect();
                tables.push(json!({
                    "page_1_indexed": p,
                    "bbox": [t.bbox.x1, t.bbox.y1, t.bbox.x2, t.bbox.y2],
                    "has_header": t.has_header,
                    "rows": rows,
                }));
            }
        }
        Ok(serde_json::to_string(&json!({"tables": tables})).unwrap())
    })
}

fn tool_pdf_to_markdown(args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    with_doc(&args, state, |entry| {
        let markdown = FormatConverter::pdf_to_markdown(&entry.doc)
            .map_err(|e| format!("markdown conversion failed: {e}"))?;
        Ok(serde_json::to_string(&json!({"markdown": markdown})).unwrap())
    })
}

fn tool_pdf_compliance_check(
    args: Value,
    state: &Arc<Mutex<ServerState>>,
) -> Result<String, String> {
    with_doc(&args, state, |entry| {
        let report = crate::compliance_report::run_compliance_report(&entry.doc, None);
        Ok(serde_json::to_string(&report).unwrap())
    })
}

fn tool_pdf_sign_status(args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    with_doc(&args, state, |entry| {
        let bytes =
            std::fs::read(&entry.path).map_err(|e| format!("read {:?}: {e}", entry.path))?;
        let reports = tpt_pdf_generation::signatures::signature_status(&bytes, &entry.doc)
            .map_err(|e| format!("signature check failed: {e}"))?;
        let signatures: Vec<Value> = reports
            .iter()
            .map(|r| {
                json!({
                    "index": r.index,
                    "signer": r.signer,
                    "byte_range": r.byte_range,
                    "signed_digest_sha256": r.signed_digest.map(|d| d.iter().map(|b| format!("{b:02x}")).collect::<String>()),
                    "signing_time": r.signing_time,
                    "digest_matches": r.digest_matches,
                    "integrity_ok": r.integrity_ok,
                    "reason": r.reason,
                })
            })
            .collect();
        Ok(serde_json::to_string(&json!({
            "signature_count": signatures.len(),
            "signatures": signatures,
        }))
        .unwrap())
    })
}

/// Stateless: operates on a file path, not an open doc, and writes a new file.
fn tool_pdf_redact(args: Value) -> Result<String, String> {
    let input = arg_string(&args, "path")?;
    let output = arg_string(&args, "output_path")?;
    if std::path::Path::new(&input) == std::path::Path::new(&output) {
        return Err("output_path must differ from path; refusing to overwrite the input".into());
    }
    let page = arg_u64(&args, "page_1_indexed", None)? as usize;
    let raw_rects = args
        .get("rects")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "missing required argument: rects".to_string())?;
    let mut rects = Vec::with_capacity(raw_rects.len());
    for r in raw_rects {
        let coords = r
            .as_array()
            .filter(|a| a.len() == 4)
            .ok_or_else(|| "each rect must be [x1, y1, x2, y2]".to_string())?;
        let mut rect = [0.0f64; 4];
        for (slot, v) in rect.iter_mut().zip(coords) {
            *slot = v
                .as_f64()
                .ok_or_else(|| "rect coordinates must be numbers".to_string())?;
        }
        rects.push(rect);
    }

    let bytes = std::fs::read(&input).map_err(|e| format!("read {input:?}: {e}"))?;
    let mut doc = PdfDocument::load(&bytes).map_err(|e| format!("load failed: {e}"))?;
    let mut redactions = tpt_pdf_core::redact::PageRedactions::new(page);
    for rect in &rects {
        redactions.add(*rect);
    }
    let written = tpt_pdf_core::redact::commit(&mut doc, &redactions)
        .map_err(|e| format!("redact failed: {e}"))?;
    let mut buf = Vec::new();
    doc.save(&mut buf)
        .map_err(|e| format!("serialise failed: {e}"))?;
    std::fs::write(&output, buf).map_err(|e| format!("write {output:?}: {e}"))?;

    Ok(serde_json::to_string(&json!({
        "input": input,
        "output": output,
        "page_1_indexed": page,
        "rects_requested": rects.len(),
        "rects_written": written,
        "note": "opaque rectangles were drawn over the page; the underlying text is not removed",
    }))
    .unwrap())
}

fn tool_pdf_ocr(args: Value, state: &Arc<Mutex<ServerState>>) -> Result<String, String> {
    let page = arg_u64(&args, "page_1_indexed", None)? as usize;
    let dpi = arg_f64(&args, "dpi", 300.0)?;
    with_doc(&args, state, |entry| {
        let engine = crate::ocr::default_ocr_engine();
        let result = crate::ocr::ocr_page(&entry.doc, page, dpi, engine.as_ref())
            .map_err(|e| format!("ocr failed: {e}"))?;
        Ok(serde_json::to_string(&result).unwrap())
    })
}

#[cfg(test)]
mod phase11_tests {
    use super::*;
    use std::io::Cursor;

    /// One-page PDF with a text line, built with lopdf (no fixtures needed).
    fn sample_pdf() -> Vec<u8> {
        let mut doc = lopdf::Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"BT /F1 18 Tf 72 720 Td (phase eleven) Tj ET".to_vec();
        let content_id = doc.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), content));
        let mut font = lopdf::Dictionary::new();
        font.set("Type", lopdf::Object::Name(b"Font".to_vec()));
        font.set("Subtype", lopdf::Object::Name(b"Type1".to_vec()));
        font.set("BaseFont", lopdf::Object::Name(b"Helvetica".to_vec()));
        let font_id = doc.add_object(lopdf::Object::Dictionary(font));
        let mut fonts = lopdf::Dictionary::new();
        fonts.set("F1", lopdf::Object::Reference(font_id));
        let mut resources = lopdf::Dictionary::new();
        resources.set("Font", lopdf::Object::Dictionary(fonts));
        let mut page = lopdf::Dictionary::new();
        page.set("Type", lopdf::Object::Name(b"Page".to_vec()));
        page.set("Parent", lopdf::Object::Reference(pages_id));
        page.set(
            "MediaBox",
            lopdf::Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]),
        );
        page.set("Resources", lopdf::Object::Dictionary(resources));
        page.set("Contents", lopdf::Object::Reference(content_id));
        let page_id = doc.add_object(lopdf::Object::Dictionary(page));
        let mut pages = lopdf::Dictionary::new();
        pages.set("Type", lopdf::Object::Name(b"Pages".to_vec()));
        pages.set("Count", lopdf::Object::Integer(1));
        pages.set(
            "Kids",
            lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]),
        );
        doc.objects
            .insert(pages_id, lopdf::Object::Dictionary(pages));
        let mut catalog = lopdf::Dictionary::new();
        catalog.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", lopdf::Object::Reference(pages_id));
        let catalog_id = doc.add_object(lopdf::Object::Dictionary(catalog));
        doc.trailer
            .set("Root", lopdf::Object::Reference(catalog_id));
        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    /// Run one JSON-RPC session (each line is a request) and return the parsed responses.
    fn session(lines: &[Value]) -> Vec<Value> {
        let rx: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut output = Vec::new();
        run(Cursor::new(rx.as_bytes()), &mut output).unwrap();
        String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn call(id: u64, name: &str, arguments: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
               "params": {"name": name, "arguments": arguments}})
    }

    /// Parse the JSON text payload of a successful tools/call response.
    fn payload(resp: &Value) -> Value {
        assert_eq!(
            resp["result"]["isError"],
            json!(false),
            "tool error: {resp}"
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap()
    }

    fn open(id: u64, path: &str) -> Value {
        call(id, "pdf_open", json!({"path": path}))
    }

    fn write_temp_pdf(dir: &std::path::Path, name: &str) -> String {
        let path = dir.join(name);
        std::fs::write(&path, sample_pdf()).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn tool_names() -> Vec<String> {
        let resp = session(&[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})]);
        resp[0]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn tools_list_has_phase11_tools() {
        let names = tool_names();
        for expected in [
            "pdf_open",
            "pdf_close",
            "pdf_list_pages",
            "pdf_extract_text",
            "pdf_render_page",
            "pdf_search",
            "pdf_tables",
            "pdf_to_markdown",
            "pdf_compliance_check",
            "pdf_sign_status",
            "pdf_redact",
        ] {
            assert!(names.iter().any(|n| n == expected), "missing {expected}");
        }
        assert_eq!(
            names.iter().any(|n| n == "pdf_ocr"),
            crate::ocr::tesseract_available()
        );
    }

    #[test]
    fn pdf_tables_returns_tables_array() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_temp_pdf(dir.path(), "tables.pdf");
        let resp = session(&[
            open(1, &path),
            call(2, "pdf_tables", json!({"doc_id": "doc_0"})),
        ]);
        let v = payload(&resp[1]);
        assert!(v["tables"].is_array());
    }

    #[test]
    fn pdf_to_markdown_returns_markdown() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_temp_pdf(dir.path(), "md.pdf");
        let resp = session(&[
            open(1, &path),
            call(2, "pdf_to_markdown", json!({"doc_id": "doc_0"})),
        ]);
        let md = payload(&resp[1])["markdown"].as_str().unwrap().to_string();
        assert!(md.contains("PDF Document"), "markdown was {md:?}");
    }

    #[test]
    fn pdf_compliance_check_returns_report() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_temp_pdf(dir.path(), "compliance.pdf");
        let resp = session(&[
            open(1, &path),
            call(2, "pdf_compliance_check", json!({"doc_id": "doc_0"})),
        ]);
        let v = payload(&resp[1]);
        assert!(v.is_object(), "report was {v}");
    }

    #[test]
    fn pdf_sign_status_reports_no_signatures() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_temp_pdf(dir.path(), "unsigned.pdf");
        let resp = session(&[
            open(1, &path),
            call(2, "pdf_sign_status", json!({"doc_id": "doc_0"})),
        ]);
        let v = payload(&resp[1]);
        assert_eq!(v["signature_count"], json!(0));
        assert_eq!(v["signatures"], json!([]));
    }

    #[test]
    fn pdf_redact_writes_output_and_reports() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_temp_pdf(dir.path(), "in.pdf");
        let output = dir.path().join("out.pdf").to_string_lossy().into_owned();
        let resp = session(&[call(
            1,
            "pdf_redact",
            json!({
                "path": input,
                "output_path": output,
                "page_1_indexed": 1,
                "rects": [[10.0, 10.0, 200.0, 40.0]],
            }),
        )]);
        let v = payload(&resp[0]);
        assert_eq!(v["rects_requested"], json!(1));
        assert_eq!(v["rects_written"], json!(1));
        let written = std::fs::read(&output).unwrap();
        assert!(PdfDocument::load(&written).is_ok());
    }

    #[test]
    fn pdf_redact_refuses_to_overwrite_input() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_temp_pdf(dir.path(), "same.pdf");
        let resp = session(&[call(
            1,
            "pdf_redact",
            json!({
                "path": input,
                "output_path": input,
                "page_1_indexed": 1,
                "rects": [[0, 0, 1, 1]],
            }),
        )]);
        assert_eq!(resp[0]["result"]["isError"], json!(true));
        assert!(resp[0]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("must differ"));
    }

    #[test]
    fn pdf_redact_rejects_malformed_rect() {
        let dir = tempfile::tempdir().unwrap();
        let input = write_temp_pdf(dir.path(), "bad.pdf");
        let output = dir
            .path()
            .join("bad_out.pdf")
            .to_string_lossy()
            .into_owned();
        let resp = session(&[call(
            1,
            "pdf_redact",
            json!({"path": input, "output_path": output, "page_1_indexed": 1, "rects": [[1, 2, 3]]}),
        )]);
        assert_eq!(resp[0]["result"]["isError"], json!(true));
    }

    #[test]
    fn pdf_ocr_without_feature_is_json_rpc_error() {
        if crate::ocr::tesseract_available() {
            return;
        }
        let resp = session(&[call(
            1,
            "pdf_ocr",
            json!({"doc_id": "doc_0", "page_1_indexed": 1}),
        )]);
        assert_eq!(resp[0]["error"]["code"], json!(-32000));
        assert!(resp[0]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("ocr-tesseract"));
    }
}
