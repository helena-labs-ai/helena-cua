//! `hc_mcp` — Model Context Protocol (MCP) JSON-RPC 2.0 stdio server for `helena-cua`.
//!
//! Reads newline-delimited JSON-RPC 2.0 requests from stdin and writes responses to stdout.
//! All diagnostics go exclusively to stderr.

#[cfg(windows)]
fn main() {
    use hc_brain::mcp::{serve_stdio, LiveBackend};
    use std::io;

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut backend = LiveBackend::new();
    if let Err(e) = serve_stdio(stdin.lock(), stdout.lock(), &mut backend) {
        eprintln!("hc_mcp: stdio error: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("hc_mcp requires Windows");
    std::process::exit(1);
}
