//! Model Context Protocol (MCP) JSON-RPC 2.0 stdio server for `helena-cua`.
//!
//! Pure JSON-RPC framing, method routing, parameter validation, and tool schemas live here
//! and are tested on every platform; the live Windows `Desk` backend lives behind `#[cfg(windows)]`.

use serde_json::{json, Value};
use std::io::{BufRead, Write};

pub const PROTOCOL_VERSION: &str = "2024-11-05";
pub const SERVER_NAME: &str = "helena-cua";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const ERR_PARSE: i64 = -32700;
pub const ERR_INVALID_REQUEST: i64 = -32600;
pub const ERR_METHOD_NOT_FOUND: i64 = -32601;
pub const ERR_INVALID_PARAMS: i64 = -32602;
pub const ERR_INTERNAL: i64 = -32603;

#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(ERR_INVALID_PARAMS, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ERR_INTERNAL, message)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    pub content: Vec<Value>,
    pub is_error: bool,
}

impl ToolResult {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![json!({ "type": "text", "text": text.into() })],
            is_error: false,
        }
    }

    pub fn error_text(text: impl Into<String>) -> Self {
        Self {
            content: vec![json!({ "type": "text", "text": text.into() })],
            is_error: true,
        }
    }
}

/// Execution backend for `tools/call`.
pub trait ToolBackend {
    fn call(&mut self, name: &str, args: &Value) -> Result<ToolResult, RpcError>;
}

/// JSON Schema definitions for every `helena-cua` MCP tool.
pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "helena_monitors",
            "description": "List connected display monitors with virtual-desktop coordinates, work areas, effective DPI, scale factor, and primary flag.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "helena_windows",
            "description": "List the visible top-level windows opened by this session (or dialogs they own), with HWND, title, class name, virtual-desktop rectangle, and effective DPI. Windows that do not belong to this session are never listed.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title_contains": {
                        "type": "string",
                        "description": "Optional case-insensitive substring filter on window title."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "helena_snapshot",
            "description": "Return the filtered UI Automation tree with stable #id handles for a target window (identified by hwnd or title substring). Only windows opened by this session (via helena_act 'open') or their dialogs are allowed; any other window is refused.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "hwnd": {
                        "type": "integer",
                        "description": "Window handle (HWND as integer)."
                    },
                    "title": {
                        "type": "string",
                        "description": "Case-insensitive substring matching a visible top-level window title."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "helena_look",
            "description": "Capture a target window as a PNG image (full window, dirty 32px tile bounding box, or explicit x/y/w/h crop) using DXGI GPU readback with GDI fallback. Only windows opened by this session (via helena_act 'open') or their dialogs are allowed; any other window is refused. In this isolated mode, screenshots of Explorer (CabinetWClass) and file dialogs (#32770) are also refused, even for session windows, to prevent leaking filenames.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "hwnd": {
                        "type": "integer",
                        "description": "Window handle (HWND as integer)."
                    },
                    "title": {
                        "type": "string",
                        "description": "Case-insensitive substring matching a visible top-level window title."
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["full", "dirty", "region"],
                        "description": "Capture mode: full (default), dirty (changed 32px tile region), or region (explicit crop)."
                    },
                    "x": { "type": "integer", "description": "Crop left offset in pixels (required when mode is region)." },
                    "y": { "type": "integer", "description": "Crop top offset in pixels (required when mode is region)." },
                    "w": { "type": "integer", "description": "Crop width in pixels, > 0 (required when mode is region)." },
                    "h": { "type": "integer", "description": "Crop height in pixels, > 0 (required when mode is region)." },
                    "pad": { "type": "integer", "description": "Optional pixel padding for dirty mode (default 8)." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "helena_act",
            "description": "Execute one or more helena-cua action-language lines (e.g. open, press #id, focus #id, value #id text, type text, key ctrl+s, click x y, drag ...) through the Desk safety guardrails.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "actions": {
                        "type": "string",
                        "description": "Newline-separated helena-cua action lines to execute."
                    },
                    "hwnd": {
                        "type": "integer",
                        "description": "Optional target window handle to bring to front before acting."
                    },
                    "title": {
                        "type": "string",
                        "description": "Optional target window title substring to bring to front before acting."
                    }
                },
                "required": ["actions"],
                "additionalProperties": false
            }
        }),
    ]
}

fn ok_response(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn err_response(id: Value, err: RpcError) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": err.code,
            "message": err.message
        }
    })
}

/// Handle one parsed JSON-RPC 2.0 request/notification. Returns `None` for notifications.
pub fn handle_message<B: ToolBackend>(msg: &Value, backend: &mut B) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(err_response(Value::Null, RpcError::new(ERR_INVALID_REQUEST, "request must be a JSON object")));
    };

    let id = obj.get("id").cloned();
    let is_notification = id.is_none();

    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        if is_notification {
            return None;
        }
        return Some(err_response(
            id.unwrap_or(Value::Null),
            RpcError::new(ERR_INVALID_REQUEST, "jsonrpc must be '2.0'"),
        ));
    }

    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        if is_notification {
            return None;
        }
        return Some(err_response(
            id.unwrap_or(Value::Null),
            RpcError::new(ERR_INVALID_REQUEST, "missing string method"),
        ));
    };

    // Notifications (no id, or notifications/*) never receive a JSON-RPC response.
    if is_notification || method == "notifications/initialized" || method.starts_with("notifications/") {
        return None;
    }

    let id = id.unwrap_or(Value::Null);
    let params = obj.get("params");

    let res: Result<Value, RpcError> = match method {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {
                "tools": {}
            },
            "serverInfo": {
                "name": SERVER_NAME,
                "version": SERVER_VERSION
            }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({
            "tools": tool_definitions()
        })),
        "tools/call" => dispatch_tool_call(params, backend),
        other => Err(RpcError::new(ERR_METHOD_NOT_FOUND, format!("method not found: {other}"))),
    };

    Some(match res {
        Ok(v) => ok_response(id, v),
        Err(e) => err_response(id, e),
    })
}

fn dispatch_tool_call<B: ToolBackend>(params: Option<&Value>, backend: &mut B) -> Result<Value, RpcError> {
    let Some(p) = params.and_then(Value::as_object) else {
        return Err(RpcError::invalid_params("tools/call requires a params object"));
    };
    let Some(name) = p.get("name").and_then(Value::as_str) else {
        return Err(RpcError::invalid_params("tools/call requires a string 'name'"));
    };
    let empty_obj = json!({});
    let args = match p.get("arguments") {
        None | Some(Value::Null) => &empty_obj,
        Some(v) if v.is_object() => v,
        Some(_) => return Err(RpcError::invalid_params("tools/call 'arguments' must be an object")),
    };

    let known = tool_definitions()
        .iter()
        .any(|t| t.get("name").and_then(Value::as_str) == Some(name));
    if !known {
        return Err(RpcError::invalid_params(format!("unknown tool: {name}")));
    }

    let tr = backend.call(name, args)?;
    let mut out = json!({ "content": tr.content });
    if tr.is_error {
        out["isError"] = json!(true);
    }
    Ok(out)
}

/// Handle one raw JSON line from stdin. Empty/whitespace lines are ignored.
pub fn handle_line<B: ToolBackend>(line: &str, backend: &mut B) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let resp = match serde_json::from_str::<Value>(trimmed) {
        Ok(v) => handle_message(&v, backend),
        Err(e) => Some(err_response(
            Value::Null,
            RpcError::new(ERR_PARSE, format!("parse error: {e}")),
        )),
    };
    resp.map(|v| v.to_string())
}

/// Run the line-delimited JSON-RPC 2.0 loop over `reader` and `writer`.
pub fn serve_stdio<R: BufRead, W: Write, B: ToolBackend>(
    reader: R,
    mut writer: W,
    backend: &mut B,
) -> std::io::Result<()> {
    for line in reader.lines() {
        let line = line?;
        if let Some(reply) = handle_line(&line, backend) {
            writeln!(writer, "{reply}")?;
            writer.flush()?;
        }
    }
    Ok(())
}

/// Why helena_look refuses Explorer and file dialogs in an isolated MCP session.
pub const LOOK_FORBIDDEN_CLASS: &str =
    "refused: screenshots of Explorer and file dialogs are refused in isolated mode to prevent leaking filenames";

/// Why helena_look refuses a session window that something else covers.
pub const LOOK_COVERED: &str =
    "refused: another window or dialog covers this window, so a screenshot would show it; close the dialog first";

/// Pure class check for helena_look in isolated MCP mode: Explorer windows (CabinetWClass)
/// and file/common dialogs (#32770) show filenames that the UI Automation text already filters
/// out, so their screenshots are refused even when the window belongs to the session.
/// Returns the refusal message, or None when the class may be captured.
pub fn look_forbidden_class(class: &str) -> Option<&'static str> {
    if class.eq_ignore_ascii_case("CabinetWClass") || class == "#32770" {
        Some(LOOK_FORBIDDEN_CLASS)
    } else {
        None
    }
}

#[cfg(windows)]
mod win_backend {
    use super::*;
    use crate::desk::{class, Desk};
    use crate::pic;
    use crate::parse_line;
    use hc_hands::dpi::{dpi_for_window, dpi_to_scale, monitors, virtual_screen};
    use hc_hands::win::{bring_front, title};
    use hc_tiles::Rect;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetAncestor, GetWindowRect, IsWindow, IsWindowVisible, GA_ROOT, GA_ROOTOWNER,
    };

    #[derive(Debug, Clone)]
    struct WinEntry {
        hwnd: isize,
        title: String,
        class: String,
        rect: RECT,
        dpi: u32,
    }

    unsafe extern "system" fn enum_win_cb(h: HWND, l: LPARAM) -> BOOL {
        if IsWindowVisible(h).as_bool() {
            let t = title(h);
            if !t.trim().is_empty() {
                let mut r = RECT::default();
                if GetWindowRect(h, &mut r).is_ok() && r.right > r.left && r.bottom > r.top {
                    let out = &mut *(l.0 as *mut Vec<WinEntry>);
                    out.push(WinEntry {
                        hwnd: h.0 as isize,
                        title: t,
                        class: class(h),
                        rect: r,
                        dpi: dpi_for_window(h),
                    });
                }
            }
        }
        BOOL(1)
    }

    fn list_visible_windows(filter: Option<&str>) -> Vec<WinEntry> {
        let mut out: Vec<WinEntry> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(enum_win_cb), LPARAM(&mut out as *mut _ as isize));
        }
        if let Some(q) = filter {
            let ql = q.to_ascii_lowercase();
            out.retain(|w| w.title.to_ascii_lowercase().contains(&ql));
        }
        out
    }

    fn resolve_target(args: &Value) -> Result<HWND, RpcError> {
        if let Some(h_val) = args.get("hwnd") {
            let h_int = h_val
                .as_i64()
                .ok_or_else(|| RpcError::invalid_params("'hwnd' must be an integer"))?;
            let h = HWND(h_int as isize as *mut _);
            if unsafe { IsWindow(h).as_bool() } {
                return Ok(h);
            }
            return Err(RpcError::invalid_params(format!("hwnd {h_int} is not a valid window")));
        }
        if let Some(t_val) = args.get("title") {
            let q = t_val
                .as_str()
                .ok_or_else(|| RpcError::invalid_params("'title' must be a string"))?;
            let wins = list_visible_windows(Some(q));
            let first = wins
                .into_iter()
                .next()
                .ok_or_else(|| RpcError::invalid_params(format!("no visible window matching title {q:?}")))?;
            return Ok(HWND(first.hwnd as *mut _));
        }
        Err(RpcError::invalid_params("provide either 'hwnd' or 'title'"))
    }


    fn rect_json(r: Rect) -> Value {
        json!({ "left": r.left, "top": r.top, "right": r.right, "bottom": r.bottom })
    }

    fn win_rect_json(r: RECT) -> Value {
        json!({ "left": r.left, "top": r.top, "right": r.right, "bottom": r.bottom })
    }

    /// Refusal shared by `helena_snapshot`, `helena_look` and `helena_act`.
    const NOT_OURS: &str =
        "refused: this window was not opened by this session; use the open action first";

    /// Live Windows MCP backend wrapping `Desk`.
    pub struct LiveBackend {
        desk: Desk,
    }

    impl LiveBackend {
        pub fn new() -> Self {
            hc_hands::mouse::real_pixels();
            let mut desk = Desk::new();
            // An MCP client must never take over a Notepad or Outlook the user already had open.
            desk.isolate_session = true;
            Self { desk }
        }

        /// Gestures only go to windows this session opened (or their dialogs), as in `Desk::front`.
        fn is_ours(&self, h: HWND) -> bool {
            let owner = unsafe { GetAncestor(h, GA_ROOTOWNER) };
            self.desk.mine.iter().any(|m| m.0 == h.0 as isize || m.0 == owner.0 as isize)
        }
    }

    impl Default for LiveBackend {
        fn default() -> Self {
            Self::new()
        }
    }

    impl ToolBackend for LiveBackend {
        fn call(&mut self, name: &str, args: &Value) -> Result<ToolResult, RpcError> {
            match name {
                "helena_monitors" => {
                    let vs = virtual_screen();
                    let mons: Vec<Value> = monitors()
                        .into_iter()
                        .map(|m| {
                            json!({
                                "device_name": m.device_name,
                                "rect": rect_json(m.rect),
                                "work_area": rect_json(m.work_area),
                                "dpi_x": m.dpi_x,
                                "dpi_y": m.dpi_y,
                                "scale": m.scale,
                                "primary": m.primary
                            })
                        })
                        .collect();
                    let payload = json!({
                        "virtual_screen": {
                            "left": vs.left,
                            "top": vs.top,
                            "width": vs.width,
                            "height": vs.height
                        },
                        "monitors": mons
                    });
                    Ok(ToolResult::text(payload.to_string()))
                }
                "helena_windows" => {
                    let filter = match args.get("title_contains") {
                        None | Some(Value::Null) => None,
                        Some(v) => Some(
                            v.as_str()
                                .ok_or_else(|| RpcError::invalid_params("'title_contains' must be a string"))?,
                        ),
                    };
                    let wins: Vec<Value> = list_visible_windows(filter)
                        .into_iter()
                        .filter(|w| self.is_ours(HWND(w.hwnd as *mut _)))
                        .map(|w| {
                            json!({
                                "hwnd": w.hwnd,
                                "title": w.title,
                                "class": w.class,
                                "rect": win_rect_json(w.rect),
                                "dpi": w.dpi,
                                "scale": dpi_to_scale(w.dpi)
                            })
                        })
                        .collect();
                    Ok(ToolResult::text(json!({ "windows": wins }).to_string()))
                }
                "helena_snapshot" => {
                    let h = resolve_target(args)?;
                    if !self.is_ours(h) {
                        return Ok(ToolResult::error_text(NOT_OURS));
                    }
                    let mut r = RECT::default();
                    let _ = unsafe { GetWindowRect(h, &mut r) };
                    let dpi = dpi_for_window(h);
                    let nodes: Vec<String> = self.desk.nodes(h).into_iter().map(|n| n.line).collect();
                    let header = json!({
                        "hwnd": h.0 as isize,
                        "title": title(h),
                        "class": class(h),
                        "rect": win_rect_json(r),
                        "dpi": dpi,
                        "scale": dpi_to_scale(dpi),
                        "element_count": nodes.len()
                    });
                    let body = format!("{header}

elements:
{}", nodes.join("
"));
                    Ok(ToolResult::text(body))
                }
                "helena_look" => {
                    let h = resolve_target(args)?;
                    if !self.is_ours(h) {
                        return Ok(ToolResult::error_text(NOT_OURS));
                    }
                    // Isolated MCP mode: never screenshot Explorer or a file dialog (filenames leak).
                    // Checked on the target and on its root / root owner, before any capture or focus change.
                    if self.desk.isolate_session {
                        let root = unsafe { GetAncestor(h, GA_ROOT) };
                        let owner = unsafe { GetAncestor(h, GA_ROOTOWNER) };
                        for w in [h, root, owner] {
                            if w.0.is_null() {
                                continue;
                            }
                            if let Some(why) = look_forbidden_class(&class(w)) {
                                return Ok(ToolResult::error_text(why));
                            }
                        }
                    }
                    let mode = match args.get("mode") {
                        None | Some(Value::Null) => "full",
                        Some(v) => v
                            .as_str()
                            .ok_or_else(|| RpcError::invalid_params("'mode' must be a string"))?,
                    };
                    if !matches!(mode, "full" | "dirty" | "region") {
                        return Err(RpcError::invalid_params(format!(
                            "invalid mode {mode:?} (expected full, dirty, or region)"
                        )));
                    }

                    let region = if mode == "region" {
                        let get_i32 = |k: &str| -> Result<i32, RpcError> {
                            args.get(k)
                                .and_then(Value::as_i64)
                                .and_then(|n| i32::try_from(n).ok())
                                .ok_or_else(|| RpcError::invalid_params(format!("mode 'region' requires integer '{k}'")))
                        };
                        let (x, y, w, hh) = (get_i32("x")?, get_i32("y")?, get_i32("w")?, get_i32("h")?);
                        if x < 0 || y < 0 || w <= 0 || hh <= 0 {
                            return Err(RpcError::invalid_params("region requires x>=0, y>=0, w>0, h>0"));
                        }
                        Some(Rect { left: x, top: y, right: x + w, bottom: y + hh })
                    } else {
                        None
                    };
                    let pad = args
                        .get("pad")
                        .and_then(Value::as_i64)
                        .and_then(|n| i32::try_from(n).ok())
                        .unwrap_or(8);

                    if !bring_front(h) {
                        return Ok(ToolResult::error_text("could not bring target window to foreground"));
                    }
                    let mut r = RECT::default();
                    if unsafe { GetWindowRect(h, &mut r) }.is_err() {
                        return Ok(ToolResult::error_text("GetWindowRect failed"));
                    }
                    // DXGI copies the screen, not the window: a file dialog or a user window above the target
                    // would be in the picture. Checked before and after, in case one appears meanwhile.
                    if self.desk.isolate_session && hc_hands::mouse::covered_at(h, r).is_some() {
                        return Ok(ToolResult::error_text(LOOK_COVERED));
                    }
                    let (diff, capture) = match self.desk.eyes.capture_if_changed(h, r, true) {
                        Ok(v) => v,
                        Err(e) => return Ok(ToolResult::error_text(format!("capture failed: {e}"))),
                    };
                    if self.desk.isolate_session && hc_hands::mouse::covered_at(h, r).is_some() {
                        return Ok(ToolResult::error_text(LOOK_COVERED));
                    }

                    let (png_bytes, crop_rect) = match mode {
                        "full" => {
                            let b = pic::png(capture.w, capture.h, &capture.bgra)
                                .map_err(RpcError::internal)?;
                            (b, Rect { left: 0, top: 0, right: capture.w as i32, bottom: capture.h as i32 })
                        }
                        "dirty" => {
                            match pic::png_dirty(capture.w, capture.h, &capture.bgra, &diff.regions, pad)
                                .map_err(RpcError::internal)?
                            {
                                Some(c) => (c.png, c.rect),
                                None => {
                                    let b = pic::png(capture.w, capture.h, &capture.bgra)
                                        .map_err(RpcError::internal)?;
                                    (b, Rect { left: 0, top: 0, right: capture.w as i32, bottom: capture.h as i32 })
                                }
                            }
                        }
                        "region" => {
                            let cr = region.expect("validated above");
                            let b = pic::png_crop(capture.w, capture.h, &capture.bgra, cr)
                                .map_err(RpcError::invalid_params)?;
                            (b, cr)
                        }
                        _ => unreachable!(),
                    };

                    let meta = json!({
                        "hwnd": h.0 as isize,
                        "title": title(h),
                        "mode": mode,
                        "width": crop_rect.right - crop_rect.left,
                        "height": crop_rect.bottom - crop_rect.top,
                        "crop_rect": rect_json(crop_rect),
                        "bytes": png_bytes.len(),
                        "changed_tiles": diff.changed_tiles,
                        "source": format!("{:?}", diff.source)
                    });
                    Ok(ToolResult {
                        content: vec![
                            json!({
                                "type": "image",
                                "data": pic::b64(&png_bytes),
                                "mimeType": "image/png"
                            }),
                            json!({
                                "type": "text",
                                "text": meta.to_string()
                            }),
                        ],
                        is_error: false,
                    })
                }
                "helena_act" => {
                    let actions_str = args
                        .get("actions")
                        .and_then(Value::as_str)
                        .ok_or_else(|| RpcError::invalid_params("helena_act requires a string 'actions'"))?;

                    if args.get("hwnd").is_some() || args.get("title").is_some() {
                        let h = resolve_target(args)?;
                        if !self.is_ours(h) {
                            return Ok(ToolResult::error_text(NOT_OURS));
                        }
                        let _ = bring_front(h);
                    }

                    let mut results = Vec::new();
                    let mut any_error = false;
                    for raw_line in actions_str.lines() {
                        let trimmed = raw_line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match parse_line(trimmed) {
                            Err(e) => {
                                any_error = true;
                                results.push(json!({
                                    "line": trimmed,
                                    "kind": "refused",
                                    "detail": format!("parse error: {e}"),
                                    "ok": false
                                }));
                            }
                            Ok(act) => {
                                let out = self.desk.act(&act);
                                let ok = out.is_success();
                                if !ok {
                                    any_error = true;
                                }
                                results.push(json!({
                                    "line": trimmed,
                                    "kind": out.kind(),
                                    "detail": out.detail(),
                                    "ok": ok
                                }));
                            }
                        }
                    }
                    let obs = self.desk.observe();
                    let payload = json!({
                        "results": results,
                        "observation": obs
                    });
                    Ok(ToolResult {
                        content: vec![json!({ "type": "text", "text": payload.to_string() })],
                        is_error: any_error,
                    })
                }
                other => Err(RpcError::invalid_params(format!("unknown tool: {other}"))),
            }
        }
    }
}

#[cfg(windows)]
pub use win_backend::LiveBackend;

#[cfg(test)]
mod tests {
    use super::*;

    struct MockBackend {
        calls: Vec<(String, Value)>,
    }

    impl MockBackend {
        fn new() -> Self {
            Self { calls: Vec::new() }
        }
    }

    impl ToolBackend for MockBackend {
        fn call(&mut self, name: &str, args: &Value) -> Result<ToolResult, RpcError> {
            self.calls.push((name.to_string(), args.clone()));
            Ok(ToolResult::text(format!("called:{name}")))
        }
    }

    #[test]
    fn initialize_and_ping_and_notification() {
        let mut b = MockBackend::new();

        let init = handle_message(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            &mut b,
        )
        .unwrap();
        assert_eq!(init["jsonrpc"], "2.0");
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(init["result"]["serverInfo"]["name"], SERVER_NAME);
        assert!(init["result"]["capabilities"]["tools"].is_object());

        // Notification returns None (no stdout response).
        assert!(handle_message(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            &mut b
        )
        .is_none());

        let ping = handle_message(
            &json!({ "jsonrpc": "2.0", "id": "p-1", "method": "ping" }),
            &mut b,
        )
        .unwrap();
        assert_eq!(ping["id"], "p-1");
        assert_eq!(ping["result"], json!({}));
    }

    #[test]
    fn tools_list_and_schema_validation() {
        let mut b = MockBackend::new();
        let resp = handle_message(
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            &mut b,
        )
        .unwrap();
        let tools = resp["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            vec!["helena_monitors", "helena_windows", "helena_snapshot", "helena_look", "helena_act"]
        );
        for t in tools {
            assert!(!t["description"].as_str().unwrap().is_empty());
            let schema = t["inputSchema"].as_object().unwrap();
            assert_eq!(schema.get("type").and_then(Value::as_str), Some("object"));
            assert!(schema.get("properties").and_then(Value::as_object).is_some());
        }
    }

    #[test]
    fn unknown_method_and_invalid_params_and_parse_error() {
        let mut b = MockBackend::new();

        // Unknown method -> -32601
        let unk = handle_message(
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "foo/bar" }),
            &mut b,
        )
        .unwrap();
        assert_eq!(unk["error"]["code"], ERR_METHOD_NOT_FOUND);

        // Invalid params (missing name) -> -32602
        let bad_p = handle_message(
            &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {} }),
            &mut b,
        )
        .unwrap();
        assert_eq!(bad_p["error"]["code"], ERR_INVALID_PARAMS);

        // Unknown tool -> -32602
        let bad_t = handle_message(
            &json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "nope" } }),
            &mut b,
        )
        .unwrap();
        assert_eq!(bad_t["error"]["code"], ERR_INVALID_PARAMS);

        // Non-object arguments -> -32602
        let bad_a = handle_message(
            &json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "helena_monitors", "arguments": "bad" } }),
            &mut b,
        )
        .unwrap();
        assert_eq!(bad_a["error"]["code"], ERR_INVALID_PARAMS);

        // Valid tools/call routes to backend
        let ok = handle_message(
            &json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "helena_monitors" } }),
            &mut b,
        )
        .unwrap();
        assert_eq!(ok["result"]["content"][0]["text"], "called:helena_monitors");
        assert_eq!(b.calls.len(), 1);

        // Malformed JSON line -> -32700
        let raw = handle_line("{not json", &mut b).unwrap();
        let parsed: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["error"]["code"], ERR_PARSE);
    }

    /// Snapshot, look and act must all refuse a real window this session did not open,
    /// without reading, capturing or bringing it to the front.
    #[cfg(windows)]
    #[test]
    fn session_guard_refuses_foreign_windows_on_snapshot_look_and_act() {
        use super::LiveBackend;
        use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

        let mut b = LiveBackend::new();
        // The desktop window always exists and is never opened by an MCP session.
        let foreign = unsafe { GetDesktopWindow() }.0 as isize;
        assert_ne!(foreign, 0);

        let refused = |r: &ToolResult| {
            r.is_error
                && r.content.len() == 1
                && r.content[0]["type"] == "text"
                && r.content[0]["text"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("refused: this window was not opened by this session"))
        };

        let snap = b.call("helena_snapshot", &json!({ "hwnd": foreign })).unwrap();
        assert!(refused(&snap), "helena_snapshot must refuse a foreign window: {snap:?}");

        let look = b.call("helena_look", &json!({ "hwnd": foreign })).unwrap();
        assert!(refused(&look), "helena_look must refuse a foreign window: {look:?}");
        assert!(
            look.content.iter().all(|c| c["type"] != "image"),
            "helena_look must not return any image of a foreign window"
        );

        let act = b
            .call("helena_act", &json!({ "hwnd": foreign, "actions": "key a" }))
            .unwrap();
        assert!(refused(&act), "helena_act must refuse a foreign window: {act:?}");
    }
    /// A fresh MCP session owns no window, so helena_windows must not leak any desktop window title.
    #[cfg(windows)]
    #[test]
    fn helena_windows_lists_only_session_windows() {
        use super::LiveBackend;

        let mut b = LiveBackend::new();
        let r = b.call("helena_windows", &json!({})).unwrap();
        assert!(!r.is_error, "helena_windows failed: {r:?}");
        let text = r.content[0]["text"].as_str().expect("text content");
        let v: Value = serde_json::from_str(text).expect("json payload");
        assert_eq!(v["windows"], json!([]), "fresh session must list no window: {text}");

        let filtered = b.call("helena_windows", &json!({ "title_contains": "" })).unwrap();
        let text = filtered.content[0]["text"].as_str().expect("text content");
        let v: Value = serde_json::from_str(text).expect("json payload");
        assert_eq!(v["windows"], json!([]), "title filter must not reveal foreign windows: {text}");
    }

    /// In MCP isolated mode, opening Notepad or Outlook never adopts a window the user already had open.
    #[cfg(windows)]
    #[test]
    fn mcp_open_refuses_to_adopt_preexisting_notepad_or_outlook() {
        use super::LiveBackend;
        use crate::desk::windows_of;

        let mut b = LiveBackend::new();
        for (app, class_name) in [("notepad", "Notepad"), ("outlook", "Outlook Host")] {
            let before = windows_of(class_name);
            if before.is_empty() {
                continue; // nothing pre-existing to adopt; the pure policy test covers the rule
            }
            let r = b
                .call("helena_act", &json!({ "actions": format!("open {app}") }))
                .unwrap();
            let text = r.content[0]["text"].as_str().expect("text content");
            let v: Value = serde_json::from_str(text).expect("json payload");
            assert_eq!(v["results"][0]["kind"], "refused", "open {app} must refuse a pre-existing window: {text}");
            assert!(
                v["results"][0]["detail"].as_str().is_some_and(|d| d.contains("belongs to the user, not this session")),
                "unexpected refusal detail: {text}"
            );
            let listed = b.call("helena_windows", &json!({})).unwrap();
            let lt = listed.content[0]["text"].as_str().expect("text content");
            let lv: Value = serde_json::from_str(lt).expect("json payload");
            assert_eq!(lv["windows"], json!([]), "refused window must not become ours: {lt}");
        }
    }

    #[test]
    fn look_refuses_explorer_and_file_dialog_classes() {
        use super::{look_forbidden_class, LOOK_FORBIDDEN_CLASS};
        assert_eq!(look_forbidden_class("CabinetWClass"), Some(LOOK_FORBIDDEN_CLASS));
        // Win32 class names are matched case-insensitively for Explorer.
        assert_eq!(look_forbidden_class("cabinetwclass"), Some(LOOK_FORBIDDEN_CLASS));
        assert_eq!(look_forbidden_class("#32770"), Some(LOOK_FORBIDDEN_CLASS));
        assert!(LOOK_FORBIDDEN_CLASS.contains("filenames"));
    }

    #[test]
    fn look_allows_normal_app_classes() {
        use super::look_forbidden_class;
        for c in ["MSPaintApp", "Notepad", "Outlook Host", "ExploreWClass", ""] {
            assert_eq!(look_forbidden_class(c), None, "{c} should be capturable");
        }
    }
}
