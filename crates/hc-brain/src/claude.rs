//! The model, through the Claude Code login already on this PC: one `claude -p` process kept
//! open for the whole run, no API key, no tools, no settings, nothing saved to disk.
//! The conversation only ever grows, so the prompt cache does its work.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

#[derive(Debug, Default, Clone)]
pub struct Reply {
    pub text: String,
    pub ms: u128,
    pub fresh_in: u64,
    pub cached_in: u64,
    pub out: u64,
}

pub struct Brain {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    /// The model that really answered.
    pub model: String,
}

impl Brain {
    pub fn start(model: &str, system: &str) -> std::io::Result<Brain> {
        let mut child = Command::new("claude")
            .args(["-p", "--model", model, "--effort", "low", "--system-prompt", system, "--tools", ""])
            .args(["--strict-mcp-config", "--setting-sources", "", "--no-session-persistence"])
            .args(["--disable-slash-commands", "--verbose"])
            .args(["--input-format", "stream-json", "--output-format", "stream-json"])
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take().expect("piped");
        let out = BufReader::new(child.stdout.take().expect("piped"));
        let (tx, lines) = channel();
        std::thread::spawn(move || out.lines().map_while(Result::ok).try_for_each(|l| tx.send(l)));
        Ok(Brain { child, stdin, lines, model: String::new() })
    }

    pub fn ask(&mut self, text: &str, look: Option<&[u8]>) -> Result<Reply, String> {
        let t = Instant::now();
        let content = match look {
            None => json!(text),
            Some(png) => json!([
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": crate::pic::b64(png)}},
                {"type": "text", "text": text}]),
        };
        let msg = json!({"type": "user", "message": {"role": "user", "content": content}});
        writeln!(self.stdin, "{msg}").and_then(|_| self.stdin.flush()).map_err(|e| e.to_string())?;
        let mut r = Reply::default();
        loop {
            let left = Duration::from_secs(90).saturating_sub(t.elapsed());
            let line = self.lines.recv_timeout(left).map_err(|e| format!("no answer from the model: {e}"))?;
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            match v["type"].as_str() {
                Some("assistant") => {
                    self.model = v["message"]["model"].as_str().unwrap_or("").to_string();
                    for b in v["message"]["content"].as_array().into_iter().flatten() {
                        r.text += b["text"].as_str().unwrap_or("");
                    }
                }
                Some("result") => {
                    if v["is_error"].as_bool() == Some(true) {
                        return Err(format!("model error: {}", v["result"]));
                    }
                    let u = &v["usage"];
                    let n = |k: &str| u[k].as_u64().unwrap_or(0);
                    r.fresh_in = n("input_tokens") + n("cache_creation_input_tokens");
                    r.cached_in = n("cache_read_input_tokens");
                    r.out = n("output_tokens");
                    r.ms = t.elapsed().as_millis();
                    return Ok(r);
                }
                _ => {}
            }
        }
    }
}

impl Drop for Brain {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
