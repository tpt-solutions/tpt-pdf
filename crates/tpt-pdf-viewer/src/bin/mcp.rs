//! `tpt-pdf-mcp` — stdio JSON-RPC server exposing PDF operations to
//! MCP-aware clients (Claude Desktop, IDE plugins, etc.).
//!
//! Speaks the Model Context Protocol over newline-delimited JSON on
//! stdin/stdout. See `tpt_pdf_viewer::mcp` for the tool list and
//! request format.

use std::io::{self, BufReader};

fn main() -> std::io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let stdout = stdout.lock();
    tpt_pdf_viewer::mcp::run(BufReader::new(stdin.lock()), stdout)
}
