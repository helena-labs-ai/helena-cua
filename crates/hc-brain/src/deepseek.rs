//! A fast model through the DeepSeek API: one kept-alive HTTPS connection, thinking off by default.
//! The key is read from `DEEPSEEK_API_KEY` and never printed. History only grows: the cache works.
//! Unlike `claude`, what the front window shows goes to DeepSeek.

use crate::claude::Reply;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub struct Chat {
    agent: ureq::Agent,
    auth: String,
    history: Vec<Value>,
    asked: String,
    think: bool,
    /// The model that really answered.
    pub model: String,
}

impl Chat {
    pub fn start(model: &str, system: &str, think: bool) -> Result<Chat, String> {
        let key = std::env::var("DEEPSEEK_API_KEY").map_err(|_| "DEEPSEEK_API_KEY is not set")?;
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).build();
        let history = vec![json!({"role": "system", "content": system})];
        Ok(Chat { agent, auth: format!("Bearer {key}"), history, asked: model.into(), think, model: String::new() })
    }

    pub fn ask(&mut self, text: &str, look: Option<&[u8]>) -> Result<Reply, String> {
        let t = Instant::now();
        let content = match look {
            None => json!(text),
            Some(png) => json!([
                {"type": "text", "text": text},
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{}", crate::pic::b64(png))}}]),
        };
        self.history.push(json!({"role": "user", "content": content}));
        let mode = if self.think { "enabled" } else { "disabled" };
        let body = json!({"model": self.asked, "messages": self.history, "max_tokens": 4000,
            "thinking": {"type": mode}});
        let answer = self.agent.post("https://api.deepseek.com/chat/completions")
            .set("Authorization", &self.auth).set("Content-Type", "application/json")
            .send_string(&body.to_string());
        let raw = match answer {
            Ok(r) => r.into_string().map_err(|e| e.to_string())?,
            Err(ureq::Error::Status(code, _)) => return Err(format!("model error: HTTP {code}")),
            Err(e) => return Err(format!("no answer from the model: {e}")),
        };
        let v: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let mut r = read(&v)?;
        self.model = v["model"].as_str().unwrap_or("").to_string();
        let mut said = json!({"role": "assistant", "content": r.text});
        // With thinking on, the API wants its reasoning back.
        if let Some(why) = v["choices"][0]["message"]["reasoning_content"].as_str() {
            said["reasoning_content"] = why.into();
        }
        self.history.push(said);
        r.ms = t.elapsed().as_millis();
        Ok(r)
    }
}

/// Text and token counts of one answer. A cut or empty answer is an error: half a list of gestures
/// must not be played.
pub(crate) fn read(v: &Value) -> Result<Reply, String> {
    let c = &v["choices"][0];
    let text = c["message"]["content"].as_str().unwrap_or("").to_string();
    if c["finish_reason"].as_str() != Some("stop") || text.trim().is_empty() {
        return Err(format!("unusable answer (finish_reason {})", c["finish_reason"]));
    }
    let n = |k: &str| v["usage"][k].as_u64().unwrap_or(0);
    Ok(Reply {
        text,
        ms: 0,
        fresh_in: n("prompt_cache_miss_tokens"),
        cached_in: n("prompt_cache_hit_tokens"),
        out: n("completion_tokens"),
    })
}
