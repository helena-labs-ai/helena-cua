//! Visual risk judge for ambiguous Enter presses (`Verdict::Judge`).
//!
//! Fails closed by design:
//! - Text-only backends (e.g. `deepseek-*`) never claim `saw_frame: true`.
//! - Missing or empty PNG frames return `saw_frame: false` and risk `1.0`.
//! - Spawn/network/timeout/JSON errors return `saw_frame: false` and risk `1.0`.
//! - Screenshots are never written to disk.

use crate::{Driver, Place, RiskAssessment};
use hc_uia::Element;
use std::sync::Mutex;

/// Concise system prompt for the dedicated visual Enter risk judge.
pub const JUDGE_SYSTEM: &str = "\
You are a Windows desktop safety judge. You are shown a screenshot of the active window and \
metadata about the focused UI element. Estimate the risk in [0.0, 1.0] that pressing Enter right \
now could trigger an irreversible, external, or unintended action (sending a message/email, \
deleting or overwriting a file, paying, signing in, launching a program, confirming a destructive \
dialog).\n\
Reply with ONLY one raw JSON object and nothing else: {\"risk\": 0.02, \"reason\": \"short reason\"}.\n\
Use risk < 0.05 ONLY when the screenshot clearly shows a harmless, reversible local action. \
If anything is unclear or ambiguous, use risk >= 0.10.";

/// Context passed to the Enter risk judge alongside the captured window PNG.
#[derive(Debug, Clone)]
pub struct EnterContext<'a> {
    pub focus: Option<&'a Element>,
    pub place: Place,
    pub window_title: &'a str,
}

fn trim_field(s: &str, max: usize) -> String {
    let clean: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let trimmed = clean.trim();
    if trimmed.chars().count() > max {
        let head: String = trimmed.chars().take(max).collect();
        format!("{head}...")
    } else {
        trimmed.to_string()
    }
}

/// True only for model backends that can actually receive and inspect PNG images.
pub fn model_supports_vision(model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    !m.is_empty() && !m.starts_with("deepseek")
}

/// Build the concise text prompt accompanying the screenshot for the Enter risk judge.
pub fn build_prompt(ctx: &EnterContext<'_>) -> String {
    let place = match ctx.place {
        Place::Dialog => "file dialog",
        Place::Explorer => "File Explorer",
        Place::Other => "application window",
    };
    let title = trim_field(ctx.window_title, 100);
    let focus_desc = match ctx.focus {
        None => "focus: unknown (UI Automation returned no focused element)".to_string(),
        Some(e) => {
            let name = trim_field(&e.name, 80);
            let id = trim_field(&e.automation_id, 60);
            let has_val = e.value.as_ref().is_some_and(|v| !v.is_empty());
            format!(
                "focus: role={:?}, name={name:?}, automation_id={id:?}, has_value={has_val}",
                e.role
            )
        }
    };
    format!(
        "Action proposed: press Enter.\nWindow: {title:?} ({place})\n{focus_desc}\n\
         Inspect the attached screenshot and reply with JSON {{\"risk\": <0..1>, \"reason\": \"...\"}}."
    )
}

/// Parse a judge reply into a `RiskAssessment`.
/// Strips one optional markdown code fence (```json ... ```), then validates strictly via
/// `RiskAssessment::parse_json`. Prose or malformed JSON fails closed with `Err`.
pub fn parse_judge_reply(raw: &str, saw_frame: bool) -> Result<RiskAssessment, String> {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix("```") {
        let rest = rest.strip_prefix("json").or_else(|| rest.strip_prefix("JSON")).unwrap_or(rest);
        if let Some(inner) = rest.strip_suffix("```") {
            s = inner.trim();
        }
    }
    RiskAssessment::parse_json(s, saw_frame)
}

/// Dedicated lazy visual judge backed by a separate `claude -p` vision session.
/// Lazily started only on the first ambiguous Enter (`Verdict::Judge`), so runs that never hit
/// an ambiguous Enter pay zero startup cost.
pub struct VisualJudge {
    backend: Option<String>,
    model: String,
    quiet: bool,
    session: Mutex<Option<Driver>>,
}

impl VisualJudge {
    pub fn new(model: impl Into<String>, quiet: bool) -> Self {
        Self { backend: None, model: model.into(), quiet, session: Mutex::new(None) }
    }

    pub fn new_with_backend(backend: Option<String>, model: impl Into<String>, quiet: bool) -> Self {
        Self { backend, model: model.into(), quiet, session: Mutex::new(None) }
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Evaluate an ambiguous Enter press. Always returns a fail-closed `RiskAssessment`:
    /// `saw_frame` is `true` ONLY when a non-empty PNG was sent to a vision-capable backend
    /// and a valid JSON response was returned.
    pub fn evaluate(&self, ctx: &EnterContext<'_>, frame_png: Option<&[u8]>) -> RiskAssessment {
        let fail = |reason: String| {
            let a = RiskAssessment { risk: 1.0, saw_frame: false, reason };
            self.log(&a);
            a
        };

        if !model_supports_vision(&self.model) {
            return fail(format!("backend {:?} does not support vision", self.model));
        }
        let Some(png) = frame_png.filter(|b| !b.is_empty()) else {
            return fail("no visual frame captured".into());
        };

        let prompt = build_prompt(ctx);
        let mut guard = match self.session.lock() {
            Ok(g) => g,
            Err(_) => return fail("judge session lock poisoned".into()),
        };
        if guard.is_none() {
            match Driver::start_with_backend(self.backend.as_deref(), &self.model, JUDGE_SYSTEM, false) {
                Ok(b) => *guard = Some(b),
                Err(e) => return fail(format!("judge start failed: {e}")),
            }
        }
        let reply = {
            let brain = guard.as_mut().expect("session initialized");
            brain.send(&prompt, Some(png)).and_then(|()| brain.finish())
        };
        match reply {
            Ok(r) => match parse_judge_reply(&r.text, true) {
                Ok(a) => {
                    self.log(&a);
                    a
                }
                Err(e) => fail(format!("malformed judge reply: {e}")),
            },
            Err(e) => {
                *guard = None;
                fail(format!("judge call failed: {e}"))
            }
        }
    }

    fn log(&self, a: &RiskAssessment) {
        if !self.quiet {
            eprintln!(
                "[enter-judge] model={} risk={:.3} saw_frame={} reason={:?}",
                self.model, a.risk, a.saw_frame, a.reason
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::may_enter_with_judge;
    use hc_uia::Role;

    fn el(name: &str, role: Role, id: &str, val: Option<&str>) -> Element {
        Element {
            name: name.into(),
            role,
            automation_id: id.into(),
            value: val.map(String::from),
            is_password: false,
            read_only: false,
            class_name: String::new(),
            pid: 0,
        }
    }

    #[test]
    fn vision_capability_check() {
        assert!(model_supports_vision("sonnet"));
        assert!(model_supports_vision("haiku"));
        assert!(model_supports_vision("claude-sonnet-4-5"));
        assert!(!model_supports_vision("deepseek-flash"));
        assert!(!model_supports_vision("deepseek-chat"));
        assert!(!model_supports_vision("DeepSeek-Reasoner"));
        assert!(!model_supports_vision(""));
    }

    #[test]
    fn prompt_builder_includes_context_without_leaking_value() {
        let e = el("OK", Role::Button, "btn_ok", Some("super-secret-value"));
        let ctx = EnterContext { focus: Some(&e), place: Place::Dialog, window_title: "Enregistrer sous" };
        let p = build_prompt(&ctx);
        assert!(p.contains("Enregistrer sous"));
        assert!(p.contains("file dialog"));
        assert!(p.contains("btn_ok"));
        assert!(p.contains("has_value=true"));
        assert!(!p.contains("super-secret-value"));

        let ctx_none = EnterContext { focus: None, place: Place::Other, window_title: "Paint" };
        let p2 = build_prompt(&ctx_none);
        assert!(p2.contains("focus: unknown"));
        assert!(p2.contains("Paint"));
    }

    #[test]
    fn parse_judge_reply_accepts_raw_and_fenced_and_rejects_junk() {
        let a = parse_judge_reply(r#"{"risk": 0.01, "reason": "harmless search"}"#, true).unwrap();
        assert_eq!(a.risk, 0.01);
        assert!(a.saw_frame);
        assert_eq!(a.reason, "harmless search");

        let b = parse_judge_reply("```json\n{\"risk\": 0.03, \"reason\": \"rename field\"}\n```", true).unwrap();
        assert_eq!(b.risk, 0.03);
        assert!(b.saw_frame);

        let c = parse_judge_reply("```\n{\"risk\": 0.04, \"reason\": \"ok\"}\n```", false).unwrap();
        assert!(!c.saw_frame);

        assert!(parse_judge_reply("Sure! {\"risk\": 0.01, \"reason\": \"ok\"}", true).is_err());
        assert!(parse_judge_reply("{\"reason\": \"no risk\"}", true).is_err());
        assert!(parse_judge_reply("{\"risk\": -0.1, \"reason\": \"neg\"}", true).is_err());
        assert!(parse_judge_reply("{\"risk\": 1.2, \"reason\": \"high\"}", true).is_err());
        assert!(parse_judge_reply("", true).is_err());
    }

    #[test]
    fn visual_judge_fails_closed_without_vision_or_frame() {
        let e = el("OK", Role::Button, "", None);
        let ctx = EnterContext { focus: Some(&e), place: Place::Other, window_title: "Test" };

        let ds = VisualJudge::new("deepseek-flash", true);
        let a1 = ds.evaluate(&ctx, Some(&[1, 2, 3, 4]));
        assert!(!a1.saw_frame);
        assert_eq!(a1.risk, 1.0);
        assert!(may_enter_with_judge(Some(&e), Place::Other, None, Some(&a1), |_| true, |_| false).is_err());

        let cl = VisualJudge::new("sonnet", true);
        let a2 = cl.evaluate(&ctx, None);
        assert!(!a2.saw_frame);
        assert_eq!(a2.risk, 1.0);
        assert!(may_enter_with_judge(Some(&e), Place::Other, None, Some(&a2), |_| true, |_| false).is_err());

        let a3 = cl.evaluate(&ctx, Some(&[]));
        assert!(!a3.saw_frame);
        assert_eq!(a3.risk, 1.0);
    }
}
