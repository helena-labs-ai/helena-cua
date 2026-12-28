//! Per-turn JSONL journal (`--log <path>`). Records structured turn metadata, actions, and
//! outcomes without ever storing raw screenshot PNG bytes or base64 payloads.

use serde_json::json;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// One parsed action line and its graded outcome for a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnGesture {
    pub line: String,
    pub kind: String,
    pub detail: String,
}

/// One completed model turn recorded as a single JSONL line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnRecord {
    pub ts: String,
    pub turn: usize,
    pub backend: String,
    pub model: String,
    pub model_ms: u128,
    pub fresh_in: u64,
    pub cached_in: u64,
    pub out_tokens: u64,
    pub gestures: Vec<TurnGesture>,
    pub had_image: bool,
    pub image_bytes: usize,
    /// `[left, top, right, bottom]` when a cropped region was sent, `None` otherwise.
    pub crop: Option<[i32; 4]>,
}

/// Format Unix seconds as a UTC ISO-8601 timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn utc_iso8601(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // Howard Hinnant's civil_from_days algorithm (exact for all Gregorian dates).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{yr:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

pub fn now_utc_iso8601() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    utc_iso8601(secs)
}

impl TurnRecord {
    /// Serialize to a single compact JSON line (no raw image data).
    pub fn to_json_line(&self) -> String {
        let gestures: Vec<_> = self
            .gestures
            .iter()
            .map(|g| json!({"action": g.line, "outcome": g.kind, "detail": g.detail}))
            .collect();
        json!({
            "ts": self.ts,
            "turn": self.turn,
            "backend": self.backend,
            "model": self.model,
            "model_ms": self.model_ms,
            "in": self.fresh_in,
            "cached": self.cached_in,
            "out": self.out_tokens,
            "gestures": gestures,
            "had_image": self.had_image,
            "image_bytes": self.image_bytes,
            "crop": self.crop,
        })
        .to_string()
    }
}

/// Append-only JSONL file writer.
pub struct Journal {
    path: PathBuf,
}

impl Journal {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn append(&self, rec: &TurnRecord) -> std::io::Result<()> {
        let mut f = OpenOptions::new().create(true).append(true).open(&self.path)?;
        writeln!(f, "{}", rec.to_json_line())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_iso8601_formats_known_timestamps() {
        assert_eq!(utc_iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_iso8601(1_735_689_600), "2025-01-01T00:00:00Z");
    }

    #[test]
    fn turn_record_jsonl_has_metadata_and_no_raw_image_bytes() {
        let rec = TurnRecord {
            ts: utc_iso8601(1_735_689_600),
            turn: 1,
            backend: "claude".into(),
            model: "claude-sonnet-5-5".into(),
            model_ms: 1420,
            fresh_in: 600,
            cached_in: 1200,
            out_tokens: 80,
            gestures: vec![TurnGesture {
                line: "open notepad".into(),
                kind: "confirmed".into(),
                detail: "new window".into(),
            }],
            had_image: true,
            image_bytes: 12_345,
            crop: Some([10, 20, 110, 120]),
        };
        let line = rec.to_json_line();
        assert!(!line.contains('\n'));
        assert!(!line.contains("iVBOR"));
        assert!(!line.contains("base64"));
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["turn"], 1);
        assert_eq!(v["had_image"], true);
        assert_eq!(v["image_bytes"], 12_345);
        assert_eq!(v["crop"], json!([10, 20, 110, 120]));
        assert_eq!(v["gestures"][0]["outcome"], "confirmed");

        let tmp = std::env::temp_dir().join(format!("hc_journal_test_{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let j = Journal::new(&tmp);
        j.append(&rec).unwrap();
        let content = std::fs::read_to_string(&tmp).unwrap();
        assert_eq!(content.lines().count(), 1);
        let _ = std::fs::remove_file(&tmp);
    }
}
