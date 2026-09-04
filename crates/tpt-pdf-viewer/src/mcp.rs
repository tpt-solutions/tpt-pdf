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
//!
//! [Model Context Protocol]: https://modelcontextprotocol.io/

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};

use tpt_pdf_core::PdfDocument;
use tpt_pdf_intelligence::TextExtractor;
use tpt_pdf_render::PageRenderer;
use crate::search::{search as full_search, search_page as page_search};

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
    jsonrpc: String,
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
        "tools/list" => RpcResponse::ok(req.id, json!({"tools": tool_definitions()})),
        "tools/call" => match req.params {
            Value::Object(map) => {
                let name = map
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let arguments = map.get("arguments").cloned().unwrap_or(Value::Object(Default::default()));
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
    let s = state.lock().map_err(|e| format!("state lock poisoned: {e}"))?;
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
    let mut s = state.lock().map_err(|e| format!("state lock poisoned: {e}"))?;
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
    let mut s = state.lock().map_err(|e| format!("state lock poisoned: {e}"))?;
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
    let s = state.lock().map_err(|e| format!("state lock poisoned: {e}"))?;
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
        pages.set("Kids", lopdf::Object::Array(vec![lopdf::Object::Reference(page_id)]));
        doc.objects
            .insert(pages_id, lopdf::Object::Dictionary(pages));
        let mut catalog = lopdf::Dictionary::new();
        catalog.set("Type", lopdf::Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", lopdf::Object::Reference(pages_id));
        let catalog_id = doc.add_object(lopdf::Object::Dictionary(catalog));
        doc.trailer.set("Root", lopdf::Object::Reference(catalog_id));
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
        // Write the fixture to a temp file so pdf_open can read it.
        let tmp = std::env::temp_dir().join(format!(
            "tpt-pdf-mcp-{}-{}.pdf",
            std::process::id(),
            unique_suffix_helper()
        ));
        std::fs::write(&tmp, build_pdf_bytes()).unwrap();

        let path_str = tmp.to_string_lossy().to_string();
        let path_json = serde_json::to_string(&path_str).unwrap();
        // Open
        let open = send(&format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"pdf_open","arguments":{{"path":{path_json}}}}}}}"#
        ));
        assert!(open.contains("\"doc_id\""));
        let doc_id_pos = open.find("\"doc_id\"").unwrap();
        let id_start = open[doc_id_pos..].find(':').unwrap() + doc_id_pos + 2;
        let id_end = open[id_start..].find('"').unwrap() + id_start;
        let doc_id = open[id_start..id_end].to_string();
        assert!(doc_id.starts_with("doc_"));

        // List pages
        let list = send(&format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"pdf_list_pages","arguments":{{"doc_id":"{doc_id}"}}}}}}"#
        ));
        assert!(list.contains("\"page_count\":1"));

        // Extract text
        let extract = send(&format!(
            r#"{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"pdf_extract_text","arguments":{{"doc_id":"{doc_id}","page_1_indexed":1}}}}}}"#
        ));
        assert!(extract.contains("mcp smoke"));

        // Render page
        let render = send(&format!(
            r#"{{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{{"name":"pdf_render_page","arguments":{{"doc_id":"{doc_id}","page_1_indexed":1,"dpi":72}}}}}}"#
        ));
        assert!(render.contains("\"png_b64\""));

        // Close
        let close = send(&format!(
            r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"pdf_close","arguments":{{"doc_id":"{doc_id}"}}}}}}"#
        ));
        assert!(close.contains("closed"));

        // Re-close should error.
        let again = send(&format!(
            r#"{{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{{"name":"pdf_close","arguments":{{"doc_id":"{doc_id}"}}}}}}"#
        ));
        assert!(again.contains("isError\":true") || again.contains("not found"));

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

fn unique_suffix() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}
