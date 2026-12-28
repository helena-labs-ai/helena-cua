//! The model, through the official `grok` CLI (Grok Build) signed in with the user's
//! grok.com subscription. `XAI_API_KEY` and `GROK_API_KEY` are always stripped from the
//! child environment so the CLI never bills an API key.
//! Turns reuse the same `session_id` via `-r` so prompt caching works across turns.

use crate::claude::Reply;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Resolve the `grok` CLI executable cleanly on Windows even before a shell refreshes PATH.
pub fn resolve_grok_exe() -> String {
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        for rel in [[".grok", "bin", "grok.exe"], [".local", "bin", "grok.exe"]] {
            let mut p = PathBuf::from(&home);
            for part in rel {
                p.push(part);
            }
            if p.is_file() {
                return p.to_string_lossy().into_owned();
            }
        }
    }
    "grok".to_string()
}

/// Maximum base64 length passed inside `--prompt-json` so Windows `CreateProcess` never hits
/// the 32,767-character command-line limit (`os error 206`).
pub const MAX_ARGV_B64: usize = 22_000;

/// Re-encode (and downscale if needed) a PNG so its base64 fits within `max_b64` bytes.
pub fn shrink_png_for_argv(png_bytes: &[u8], max_b64: usize) -> Vec<u8> {
    if png_bytes.len().div_ceil(3) * 4 <= max_b64 {
        return png_bytes.to_vec();
    }
    let mut dec = png::Decoder::new(png_bytes);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let Ok(mut reader) = dec.read_info() else {
        return png_bytes.to_vec();
    };
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let Ok(info) = reader.next_frame(&mut buf) else {
        return png_bytes.to_vec();
    };
    let (w, h) = (info.width as usize, info.height as usize);
    let bpp = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        _ => return png_bytes.to_vec(),
    };
    let src = &buf[..info.buffer_size()];
    let mut best = png_bytes.to_vec();
    for scale in [1usize, 2, 3, 4, 6, 8] {
        let (nw, nh) = ((w / scale).max(1), (h / scale).max(1));
        let mut rgb = Vec::with_capacity(nw * nh * 3);
        for y in 0..nh {
            let sy = (y * scale).min(h - 1);
            for x in 0..nw {
                let sx = (x * scale).min(w - 1);
                let i = (sy * w + sx) * bpp;
                match bpp {
                    3 | 4 => rgb.extend_from_slice(&src[i..i + 3]),
                    _ => rgb.extend_from_slice(&[src[i], src[i], src[i]]),
                }
            }
        }
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, nw as u32, nh as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_compression(png::Compression::Best);
            if let Ok(mut wr) = enc.write_header() {
                if wr.write_image_data(&rgb).is_err() {
                    continue;
                }
            } else {
                continue;
            }
        }
        best = out;
        if best.len().div_ceil(3) * 4 <= max_b64 {
            return best;
        }
    }
    best
}

/// Build the ACP JSON content-blocks payload expected by `grok --prompt-json`.
pub fn build_prompt_json(text: &str, png: Option<&[u8]>) -> String {
    let blocks = match png {
        Some(bytes) if !bytes.is_empty() => {
            let fitted = shrink_png_for_argv(bytes, MAX_ARGV_B64);
            json!([
                {"type": "image", "data": crate::pic::b64(&fitted), "mimeType": "image/png"},
                {"type": "text", "text": text}
            ])
        }
        _ => json!([{"type": "text", "text": text}]),
    };
    blocks.to_string()
}

/// Build the exact CLI argument list for one `grok` headless turn.
pub fn build_args(
    model: &str,
    system: &str,
    session_id: Option<&str>,
    text: &str,
    png: Option<&[u8]>,
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "--no-memory".into(),
        "--no-subagents".into(),
        "--no-plan".into(),
        "--disable-web-search".into(),
        "--max-turns".into(),
        "1".into(),
        "--reasoning-effort".into(),
        "low".into(),
        "--system-prompt-override".into(),
        system.into(),
        "--rules".into(),
        "Do NOT call any built-in tools (Read, Shell, Grep, etc.) and do NOT read any SKILL.md files. Reply ONLY with plain helena-cua action lines.".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--include-partial-messages".into(),
    ];
    let m = model.trim();
    if !m.is_empty() && !m.eq_ignore_ascii_case("grok") {
        args.push("-m".into());
        args.push(m.into());
    }
    if let Some(sid) = session_id.filter(|s| !s.is_empty()) {
        args.push("-r".into());
        args.push(sid.into());
    }
    if let Some(bytes) = png.filter(|b| !b.is_empty()) {
        args.push("--prompt-json".into());
        args.push(build_prompt_json(text, Some(bytes)));
    } else {
        args.push("-p".into());
        args.push(text.into());
    }
    args
}

/// One answer being streamed by `grok --output-format stream-json --include-partial-messages`.
#[derive(Debug, Default)]
pub struct Stream {
    pending: String,
    streamed: bool,
    pub finished: bool,
    pub session_id: Option<String>,
    pub model: String,
    pub reply: Reply,
}

impl Stream {
    /// Feed one JSON line from `grok --output-format stream-json`.
    pub fn feed(&mut self, v: &Value) -> Result<(), String> {
        if let Some(sid) = v["session_id"].as_str().filter(|s| !s.is_empty()) {
            self.session_id = Some(sid.to_string());
        }
        match v["type"].as_str() {
            Some("system") if v["subtype"].as_str() == Some("init") => {
                if let Some(m) = v["model"].as_str().filter(|s| !s.is_empty()) {
                    self.model = m.to_string();
                }
            }
            Some("assistant") => {
                let mut chunk = String::new();
                for b in v["message"]["content"].as_array().into_iter().flatten() {
                    if b["type"].as_str() == Some("text") {
                        chunk += b["text"].as_str().unwrap_or("");
                    }
                }
                // Incremental deltas include `timestamp_ms`; the final whole message does not.
                if v.get("timestamp_ms").is_some() {
                    if !chunk.is_empty() {
                        self.streamed = true;
                        self.pending += &chunk;
                    }
                } else if !chunk.is_empty() {
                    self.reply.text += &chunk;
                }
            }
            Some("result") => {
                if v["is_error"].as_bool() == Some(true) {
                    return Err(format!("grok error: {}", v["result"]));
                }
                if self.reply.text.is_empty() {
                    if let Some(t) = v["result"].as_str() {
                        self.reply.text = t.to_string();
                    }
                }
                let u = &v["usage"];
                let n = |k: &str| u[k].as_u64().unwrap_or(0);
                self.reply.fresh_in = n("inputTokens") + n("cacheWriteTokens");
                self.reply.cached_in = n("cacheReadTokens");
                self.reply.out = n("outputTokens");
                if !self.streamed {
                    self.pending = self.reply.text.clone();
                }
                self.finished = true;
            }
            _ => {}
        }
        Ok(())
    }

    /// The next complete line. A line still being written is never given out.
    pub fn line(&mut self) -> Option<String> {
        if let Some(p) = self.pending.find('\n') {
            return Some(self.pending.drain(..=p).collect::<String>().trim_end().to_string());
        }
        (self.finished && !self.pending.is_empty()).then(|| std::mem::take(&mut self.pending))
    }
}

pub struct Brain {
    exe: String,
    asked_model: String,
    system: String,
    session_id: Option<String>,
    child: Option<Child>,
    lines: Option<Receiver<(Instant, String)>>,
    stderr_buf: Arc<Mutex<String>>,
    asked: Instant,
    now: Stream,
    /// The model that really answered.
    pub model: String,
}

impl Brain {
    pub fn start(model: &str, system: &str) -> Result<Brain, String> {
        let exe = resolve_grok_exe();
        Ok(Brain {
            exe,
            asked_model: model.to_string(),
            system: system.to_string(),
            session_id: None,
            child: None,
            lines: None,
            stderr_buf: Arc::new(Mutex::new(String::new())),
            asked: Instant::now(),
            now: Stream::default(),
            model: String::new(),
        })
    }

    fn reap(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.lines = None;
    }

    pub fn send(&mut self, text: &str, look: Option<&[u8]>) -> Result<(), String> {
        self.reap();
        self.asked = Instant::now();
        self.now = Stream::default();
        let args = build_args(&self.asked_model, &self.system, self.session_id.as_deref(), text, look);
        let mut child = Command::new(&self.exe)
            .args(&args)
            // Always use the user's grok.com subscription, never API key billing.
            .env_remove("XAI_API_KEY")
            .env_remove("GROK_API_KEY")
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("grok spawn ({}): {e}", self.exe))?;
        let out = BufReader::new(child.stdout.take().expect("piped"));
        let mut err = child.stderr.take().expect("piped");
        let err_buf = Arc::new(Mutex::new(String::new()));
        let err_clone = Arc::clone(&err_buf);
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s);
            if let Ok(mut g) = err_clone.lock() {
                *g = s;
            }
        });
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            let _ = out.lines().map_while(Result::ok).try_for_each(|l| tx.send((Instant::now(), l)));
        });
        self.child = Some(child);
        self.lines = Some(lines);
        self.stderr_buf = err_buf;
        Ok(())
    }

    fn pump(&mut self) -> Result<(), String> {
        let rx = self.lines.as_ref().ok_or("grok: no active turn")?;
        let left = Duration::from_secs(120).saturating_sub(self.asked.elapsed());
        let (at, line) = match rx.recv_timeout(left) {
            Ok(v) => v,
            Err(e) => {
                let detail = self.stderr_buf.lock().ok().map(|s| s.trim().to_string()).unwrap_or_default();
                if detail.is_empty() {
                    return Err(format!("no answer from grok: {e}"));
                }
                return Err(format!("no answer from grok: {e} ({detail})"));
            }
        };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            return Ok(());
        };
        self.now.feed(&v)?;
        if let Some(sid) = &self.now.session_id {
            self.session_id = Some(sid.clone());
        }
        if !self.now.model.is_empty() {
            self.model = self.now.model.clone();
        }
        self.now.reply.ms = at.saturating_duration_since(self.asked).as_millis();
        Ok(())
    }

    pub fn line(&mut self) -> Result<Option<String>, String> {
        loop {
            if let Some(l) = self.now.line() {
                return Ok(Some(l));
            }
            if self.now.finished {
                self.reap();
                return Ok(None);
            }
            self.pump()?;
        }
    }

    pub fn finish(&mut self) -> Result<Reply, String> {
        while !self.now.finished {
            self.pump()?;
        }
        self.reap();
        Ok(self.now.reply.clone())
    }
}

impl Drop for Brain {
    fn drop(&mut self) {
        self.reap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_parses_deltas_and_usage() {
        let init = json!({"type":"system","subtype":"init","session_id":"sid-1","model":"grok-4.7"});
        let d1 = json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"open note"}]},"timestamp_ms":100});
        let d2 = json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"pad\ntype hi"}]},"timestamp_ms":110});
        let whole = json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"open notepad\ntype hi"}]}});
        let end = json!({"type":"result","is_error":false,"result":"open notepad\ntype hi","session_id":"sid-1","usage":{"inputTokens":250,"cacheWriteTokens":10,"cacheReadTokens":19000,"outputTokens":42}});

        let mut s = Stream::default();
        s.feed(&init).unwrap();
        assert_eq!(s.model, "grok-4.7");
        assert_eq!(s.session_id.as_deref(), Some("sid-1"));
        s.feed(&d1).unwrap();
        assert_eq!(s.line(), None);
        s.feed(&d2).unwrap();
        assert_eq!(s.line().as_deref(), Some("open notepad"));
        assert_eq!(s.line(), None);
        s.feed(&whole).unwrap();
        assert_eq!(s.line(), None);
        s.feed(&end).unwrap();
        assert_eq!(s.line().as_deref(), Some("type hi"));
        assert_eq!(s.line(), None);
        assert!(s.finished);
        assert_eq!((s.reply.fresh_in, s.reply.cached_in, s.reply.out), (260, 19000, 42));
    }

    #[test]
    fn stream_handles_non_partial_and_error() {
        let whole = json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"open explorer\ndone ok"}]}});
        let end = json!({"type":"result","is_error":false,"result":"open explorer\ndone ok","usage":{"inputTokens":100,"outputTokens":12}});
        let mut s = Stream::default();
        s.feed(&whole).unwrap();
        assert_eq!(s.line(), None);
        s.feed(&end).unwrap();
        assert_eq!(s.line().as_deref(), Some("open explorer"));
        assert_eq!(s.line().as_deref(), Some("done ok"));
        assert_eq!(s.line(), None);
        assert!(Stream::default().feed(&json!({"type":"result","is_error":true,"result":"boom"})).is_err());
    }

    #[test]
    fn build_prompt_json_and_args() {
        let pj = build_prompt_json("describe", Some(&[1, 2, 3]));
        let v: Value = serde_json::from_str(&pj).unwrap();
        let arr = v.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["type"], "image");
        assert_eq!(arr[0]["mimeType"], "image/png");
        assert_eq!(arr[1]["text"], "describe");

        let a = build_args("grok-4.7", "sys", Some("sid-9"), "hello", None);
        assert!(a.contains(&"--no-memory".to_string()));
        assert!(a.contains(&"--no-subagents".to_string()));
        assert!(a.contains(&"--no-plan".to_string()));
        assert!(a.contains(&"--disable-web-search".to_string()));
        assert!(a.windows(2).any(|w| w == ["--max-turns", "1"]));
        assert!(a.contains(&"--rules".to_string()));
        assert!(a.windows(2).any(|w| w == ["-m", "grok-4.7"]));
        assert!(a.windows(2).any(|w| w == ["-r", "sid-9"]));
        assert!(a.windows(2).any(|w| w == ["-p", "hello"]));

        let a_img = build_args("grok", "sys", None, "look", Some(&[9, 8]));
        assert!(!a_img.contains(&"-m".to_string()));
        assert!(a_img.contains(&"--prompt-json".to_string()));
    }

    #[test]
    fn shrink_png_fits_windows_argv_limit() {
        // Build a noisy 240x160 BGRA image whose uncompressed PNG exceeds a small budget.
        let (w, h) = (240usize, 160usize);
        let mut bgra = vec![0u8; w * h * 4];
        for (i, px) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[0] = ((i * 37) & 0xff) as u8;
            px[1] = ((i * 73) & 0xff) as u8;
            px[2] = ((i * 19) & 0xff) as u8;
            px[3] = 255;
        }
        let big = crate::pic::png(w, h, &bgra).unwrap();
        assert!(big.len() > 20_000);
        let small = shrink_png_for_argv(&big, 12_000);
        assert!(small.len().div_ceil(3) * 4 <= 12_000);
        // Result must still be a valid PNG.
        assert_eq!(&small[..4], b"\x89PNG");
    }
}
