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

/// One answer being written: whole lines come out as soon as they are complete.
#[derive(Debug, Default)]
pub struct Stream {
    pending: String,
    streamed: bool,
    pub finished: bool,
    pub reply: Reply,
}

impl Stream {
    /// Take one event of `claude --output-format stream-json`.
    pub fn feed(&mut self, v: &Value) -> Result<(), String> {
        match v["type"].as_str() {
            Some("stream_event") => {
                if let Some(t) = v["event"]["delta"]["text"].as_str() {
                    self.streamed = true;
                    self.pending += t;
                }
            }
            Some("assistant") => {
                for b in v["message"]["content"].as_array().into_iter().flatten() {
                    self.reply.text += b["text"].as_str().unwrap_or("");
                }
            }
            Some("result") => {
                if v["is_error"].as_bool() == Some(true) {
                    return Err(format!("model error: {}", v["result"]));
                }
                let u = &v["usage"];
                let n = |k: &str| u[k].as_u64().unwrap_or(0);
                self.reply.fresh_in = n("input_tokens") + n("cache_creation_input_tokens");
                self.reply.cached_in = n("cache_read_input_tokens");
                self.reply.out = n("output_tokens");
                // No partial events: the whole answer comes out now.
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
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<(Instant, String)>,
    asked: Instant,
    now: Stream,
    /// The model that really answered.
    pub model: String,
}

impl Brain {
    pub fn start(model: &str, system: &str) -> std::io::Result<Brain> {
        let mut child = Command::new("claude")
            .args(["-p", "--model", model, "--effort", "low", "--system-prompt", system, "--tools", ""])
            .args(["--strict-mcp-config", "--setting-sources", "", "--no-session-persistence"])
            .args(["--disable-slash-commands", "--verbose"])
            .args(["--input-format", "stream-json", "--output-format", "stream-json", "--include-partial-messages"])
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take().expect("piped");
        let out = BufReader::new(child.stdout.take().expect("piped"));
        let (tx, lines) = channel();
        std::thread::spawn(move || out.lines().map_while(Result::ok).try_for_each(|l| tx.send((Instant::now(), l))));
        Ok(Brain { child, stdin, lines, asked: Instant::now(), now: Stream::default(), model: String::new() })
    }

    pub fn send(&mut self, text: &str, look: Option<&[u8]>) -> Result<(), String> {
        self.asked = Instant::now();
        self.now = Stream::default();
        let content = match look {
            None => json!(text),
            Some(png) => json!([
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": crate::pic::b64(png)}},
                {"type": "text", "text": text}]),
        };
        let msg = json!({"type": "user", "message": {"role": "user", "content": content}});
        writeln!(self.stdin, "{msg}").and_then(|_| self.stdin.flush()).map_err(|e| e.to_string())
    }

    fn pump(&mut self) -> Result<(), String> {
        let left = Duration::from_secs(90).saturating_sub(self.asked.elapsed());
        let (at, line) = self.lines.recv_timeout(left).map_err(|e| format!("no answer from the model: {e}"))?;
        let Ok(v) = serde_json::from_str::<Value>(&line) else { return Ok(()) };
        if v["type"] == "assistant" {
            self.model = v["message"]["model"].as_str().unwrap_or("").to_string();
        }
        self.now.feed(&v)?;
        // Stamped on arrival: gestures done while the model writes are not counted as model time.
        self.now.reply.ms = at.saturating_duration_since(self.asked).as_millis();
        Ok(())
    }

    /// The next line of the answer, as soon as the model has finished writing it. `None` = the end.
    pub fn line(&mut self) -> Result<Option<String>, String> {
        loop {
            if let Some(l) = self.now.line() {
                return Ok(Some(l));
            }
            if self.now.finished {
                return Ok(None);
            }
            self.pump()?;
        }
    }

    /// Wait for the end of the answer, lines not taken included.
    pub fn finish(&mut self) -> Result<Reply, String> {
        while !self.now.finished {
            self.pump()?;
        }
        Ok(self.now.reply.clone())
    }
}

impl Drop for Brain {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
