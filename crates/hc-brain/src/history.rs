//! Append-only turn history with relative gesture age (`t-1`, `t-2`, ...) and automatic
//! folding of older image turns into compact one-line placeholders.

/// Metadata for an image attached on a turn (never holds raw image bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageMeta {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bytes: usize,
    pub crop: Option<[i32; 4]>,
}

/// One executed gesture recorded inside a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryGesture {
    pub line: String,
    pub kind: String,
    pub detail: String,
}

/// One immutable turn entry in the append-only history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryTurn {
    pub turn: usize,
    pub gestures: Vec<HistoryGesture>,
    pub image: Option<ImageMeta>,
}

/// Append-only history of completed turns.
///
/// Entries are strictly appended (never rewritten or removed). When rendered for a later turn,
/// each entry shows its relative age (`t-1`, `t-2`, ...) and any image older than the most
/// recent `keep_recent_images` image-bearing turns folds into a one-line placeholder.
#[derive(Debug, Clone)]
pub struct History {
    turns: Vec<HistoryTurn>,
    keep_recent_images: usize,
}

impl Default for History {
    fn default() -> Self {
        Self::new(1)
    }
}

impl History {
    pub fn new(keep_recent_images: usize) -> Self {
        Self { turns: Vec::new(), keep_recent_images }
    }

    /// Append a completed turn. Turn numbers must be strictly increasing.
    pub fn push(&mut self, entry: HistoryTurn) {
        if let Some(last) = self.turns.last() {
            assert!(
                entry.turn > last.turn,
                "history is append-only with strictly increasing turn numbers ({} <= {})",
                entry.turn,
                last.turn
            );
        }
        self.turns.push(entry);
    }

    pub fn len(&self) -> usize {
        self.turns.len()
    }

    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }

    pub fn turns(&self) -> &[HistoryTurn] {
        &self.turns
    }

    /// Format the age of `record_turn` relative to `current_turn` (e.g. `t-1`, `t-2`).
    pub fn format_age(current_turn: usize, record_turn: usize) -> String {
        format!("t-{}", current_turn.saturating_sub(record_turn))
    }

    /// Returns `true` if the turn at `record_turn` had an image that is now folded (older than
    /// the `keep_recent_images` most recent image-bearing turns).
    pub fn is_image_folded(&self, record_turn: usize) -> bool {
        let mut active_seen = 0usize;
        for entry in self.turns.iter().rev() {
            if entry.image.is_some() {
                if entry.turn == record_turn {
                    return active_seen >= self.keep_recent_images;
                }
                active_seen += 1;
            }
        }
        false
    }

    /// Format a compact one-line placeholder for a folded image turn.
    pub fn format_folded_image(turn: usize, meta: &ImageMeta) -> String {
        let kb = meta.bytes.div_ceil(1024);
        match (meta.width, meta.height, meta.crop) {
            (Some(w), Some(h), Some(c)) => format!(
                "[folded image from turn #{turn}: {w}x{h} crop [{},{},{},{}], {kb} KB]",
                c[0], c[1], c[2], c[3]
            ),
            (Some(w), Some(h), None) => format!("[folded image from turn #{turn}: {w}x{h}, {kb} KB]"),
            (_, _, Some(c)) => format!(
                "[folded image from turn #{turn}: crop [{},{},{},{}], {kb} KB]",
                c[0], c[1], c[2], c[3]
            ),
            _ => format!("[folded image from turn #{turn}: {kb} KB]"),
        }
    }

    /// Render the full append-only history relative to `current_turn`.
    pub fn render_summary(&self, current_turn: usize) -> String {
        self.render_filtered(current_turn, |_| true)
    }

    /// Render older turns (anything before `current_turn - 1`) plus any folded image placeholder,
    /// avoiding duplication with the immediately preceding turn's `RESULTS` block.
    pub fn render_older(&self, current_turn: usize) -> String {
        self.render_filtered(current_turn, |e| {
            current_turn.saturating_sub(e.turn) >= 2 || self.is_image_folded(e.turn)
        })
    }

    fn render_filtered<F: Fn(&HistoryTurn) -> bool>(&self, current_turn: usize, pred: F) -> String {
        let mut out = String::new();
        for entry in &self.turns {
            if !pred(entry) {
                continue;
            }
            let age = Self::format_age(current_turn, entry.turn);
            if let Some(meta) = &entry.image {
                if self.is_image_folded(entry.turn) {
                    out.push_str(&format!("[{age}] {}
", Self::format_folded_image(entry.turn, meta)));
                } else {
                    let kb = meta.bytes.div_ceil(1024);
                    out.push_str(&format!("[{age}] [active image from turn #{}: {kb} KB]
", entry.turn));
                }
            }
            if current_turn.saturating_sub(entry.turn) >= 2 || pred(entry) && entry.image.is_none() {
                for g in &entry.gestures {
                    out.push_str(&format!("[{age}] {} -> {}: {}
", g.line, g.kind, g.detail));
                }
            }
        }
        out
    }
}

/// Extract `(width, height)` from a PNG byte slice's IHDR chunk without decoding pixels.
pub fn png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    const SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if png.len() < 24 || png[0..8] != SIG || &png[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    Some((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_turn(turn: usize, action: &str, img_bytes: Option<usize>) -> HistoryTurn {
        HistoryTurn {
            turn,
            gestures: vec![HistoryGesture {
                line: action.into(),
                kind: "confirmed".into(),
                detail: "ok".into(),
            }],
            image: img_bytes.map(|bytes| ImageMeta {
                width: Some(960),
                height: Some(540),
                bytes,
                crop: None,
            }),
        }
    }

    #[test]
    fn append_only_preserves_order_and_ages() {
        let mut h = History::new(1);
        h.push(mk_turn(1, "open paint", None));
        h.push(mk_turn(2, "draw 10 10 50 50", Some(28_000)));
        h.push(mk_turn(3, "draw 50 50 90 90", Some(31_000)));
        assert_eq!(h.len(), 3);
        assert_eq!(History::format_age(4, 3), "t-1");
        assert_eq!(History::format_age(4, 2), "t-2");
        assert_eq!(History::format_age(4, 1), "t-3");

        let s = h.render_summary(4);
        assert!(s.contains("[t-3] open paint -> confirmed: ok"));
        assert!(s.contains("[t-2] [folded image from turn #2: 960x540, 28 KB]"));
        assert!(s.contains("[t-1] [active image from turn #3: 31 KB]"));
    }

    #[test]
    fn folds_only_older_images_keeping_most_recent_n() {
        let mut h = History::new(1);
        h.push(mk_turn(1, "look", Some(20_480)));
        assert!(!h.is_image_folded(1));

        h.push(mk_turn(2, "look dirty", Some(10_240)));
        assert!(h.is_image_folded(1));
        assert!(!h.is_image_folded(2));

        // With keep_recent_images = 2, both turn 2 and turn 3 stay active while turn 1 folds.
        let mut h2 = History::new(2);
        h2.push(mk_turn(1, "look", Some(20_480)));
        h2.push(mk_turn(2, "look", Some(15_360)));
        h2.push(mk_turn(3, "look", Some(12_288)));
        assert!(h2.is_image_folded(1));
        assert!(!h2.is_image_folded(2));
        assert!(!h2.is_image_folded(3));
    }

    #[test]
    fn render_older_skips_immediate_previous_turn_gestures() {
        let mut h = History::new(1);
        h.push(mk_turn(1, "open notepad", None));
        assert!(h.render_older(2).is_empty());

        h.push(mk_turn(2, "type hello", Some(10_240)));
        let older = h.render_older(3);
        assert!(older.contains("[t-2] open notepad"));
        assert!(!older.contains("type hello"));
    }

    #[test]
    fn png_dimensions_reads_ihdr() {
        let mut fake = vec![137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13];
        fake.extend_from_slice(b"IHDR");
        fake.extend_from_slice(&960u32.to_be_bytes());
        fake.extend_from_slice(&540u32.to_be_bytes());
        assert_eq!(png_dimensions(&fake), Some((960, 540)));
        assert_eq!(png_dimensions(b"not a png"), None);
    }

    #[test]
    #[should_panic(expected = "append-only")]
    fn push_rejects_non_monotonic_turn() {
        let mut h = History::new(1);
        h.push(mk_turn(2, "a", None));
        h.push(mk_turn(2, "b", None));
    }
}
