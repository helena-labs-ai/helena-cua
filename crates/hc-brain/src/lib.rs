
//! hc-brain — the model picks gestures in a tiny line language; this half (pure logic, tested
//! anywhere) parses them and holds the rules that do not depend on the model's good will.

use std::collections::VecDeque;
use hc_uia::{decide, words, Element, Key, Role, Verdict};

#[cfg(windows)]
mod act;
#[cfg(windows)]
mod mail;
pub mod claude;
pub mod deepseek;
pub mod grok;
pub mod history;
pub mod journal;
pub mod judge;
pub mod mcp;
pub mod pic;
#[cfg(windows)]
pub mod desk;

/// Whichever model drives: Claude Code CLI (default), official `grok` CLI (subscription), or DeepSeek API.
pub enum Driver {
    Claude(claude::Brain),
    Grok(grok::Brain),
    DeepSeek(deepseek::Chat, claude::Reply, VecDeque<String>),
}

impl Driver {
    pub fn start(model: &str, system: &str, think: bool) -> Result<Driver, String> {
        Self::start_with_backend(None, model, system, think)
    }

    pub fn start_with_backend(backend: Option<&str>, model: &str, system: &str, think: bool) -> Result<Driver, String> {
        let chosen = match backend.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("grok") => "grok",
            Some("claude") => "claude",
            Some("deepseek") => "deepseek",
            Some(other) => return Err(format!("unknown backend {other:?} (expected claude, grok, or deepseek)")),
            None => {
                let m = model.trim().to_ascii_lowercase();
                if m.starts_with("grok") {
                    "grok"
                } else if m.starts_with("deepseek") {
                    "deepseek"
                } else {
                    "claude"
                }
            }
        };
        match chosen {
            "grok" => grok::Brain::start(model, system).map(Driver::Grok),
            "deepseek" => deepseek::Chat::start(model, system, think).map(|c| Driver::DeepSeek(c, claude::Reply::default(), VecDeque::new())),
            _ => claude::Brain::start(model, system).map(Driver::Claude).map_err(|e| format!("claude: {e}")),
        }
    }

    /// `look`: a PNG shown with the text. Then take the answer with `line` and `finish`.
    pub fn send(&mut self, text: &str, look: Option<&[u8]>) -> Result<(), String> {
        match self {
            Driver::Claude(b) => b.send(text, look),
            Driver::Grok(b) => b.send(text, look),
            Driver::DeepSeek(c, r, left) => {
                *r = c.ask(text, look)?;
                *left = r.text.lines().map(String::from).collect();
                Ok(())
            }
        }
    }

    /// Next line of the answer: with Claude or Grok, while the rest is still being written.
    pub fn line(&mut self) -> Result<Option<String>, String> {
        match self {
            Driver::Claude(b) => b.line(),
            Driver::Grok(b) => b.line(),
            Driver::DeepSeek(_, _, left) => Ok(left.pop_front()),
        }
    }

    pub fn finish(&mut self) -> Result<claude::Reply, String> {
        match self {
            Driver::Claude(b) => b.finish(),
            Driver::Grok(b) => b.finish(),
            Driver::DeepSeek(_, r, _) => Ok(r.clone()),
        }
    }

    pub fn model(&self) -> &str {
        match self {
            Driver::Claude(b) => &b.model,
            Driver::Grok(b) => &b.model,
            Driver::DeepSeek(c, ..) => &c.model,
        }
    }
}

pub const SYSTEM: &str = include_str!("system.txt");
/// Added to `SYSTEM` when the model is shown its drawing.
pub const LOOK: &str = include_str!("look.txt");

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Open(App),
    Key(String),
    Type(String),
    Press(usize),
    /// Focus a listed element by its id without activating it.
    Focus(usize),
    /// Set the text value of a listed input field (with keyboard fallback in file dialogs).
    Value(usize, String),
    /// Request a full canvas picture on demand.
    Look,
    /// Request a cropped picture of only the changed 32 px tile region (falls back to full).
    LookDirty,
    /// Request a cropped picture of `(x, y, w, h)` in canvas pixels.
    LookRegion(i32, i32, i32, i32),
    /// File one mail, by its number, into one of `FOLDERS` of its own account.
    Move(usize, &'static str),
    /// Canvas points; one point is a click.
    Stroke(Vec<(f64, f64)>),
    /// Hold one arrow for some milliseconds, in a game only.
    Hold(String, u64),
    Wait(u64),
    Done(String),
    Fail(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum App {
    Notepad,
    Paint,
    Explorer,
    /// One of `GAMES`, in a browser window of its own with an empty profile.
    Game(&'static str),
    /// The Outlook already open: the only application we join instead of starting.
    Outlook,
}

/// The only places a mail can go. `Inbox` puts it back. No trash, no junk, no other account.
pub const FOLDERS: &[&str] = &["À traiter", "Receipts", "Newsletters", "Notifications", "Personal", "Inbox"];

/// In Outlook, filing a mail is the whole vocabulary: no key, no typing, no button. So nothing can
/// be sent, deleted or answered, whatever a mail tells the model to do.
pub fn outlook_allows(a: &Action) -> bool {
    matches!(a, Action::Move(..))
}

/// A game that may be opened. The address is fixed here, never given by the model.
#[derive(Debug)]
pub struct Game {
    pub name: &'static str,
    pub title: &'static str,
    pub url: &'static str,
    /// Wait after each key, for a game that drops moves coming too fast.
    pub pause_ms: u64,
}

pub const GAMES: &[Game] = &[
    Game { name: "pixel-pursuit", title: "Pixel Pursuit", url: "https://helena-labs-ai.github.io/gaming/pixel-pursuit/index.html", pause_ms: 220 },
    // Test copy without the public leaderboard, served on this PC only.
    Game { name: "pacman", title: "Pacman Arcade", url: "http://127.0.0.1:7801/projects/gaming_check/pacman_cua/index.html", pause_ms: 0 },
    Game { name: "casse-briques", title: "Casse-Briques", url: "https://helena-labs-ai.github.io/gaming/casse-briques/index.html", pause_ms: 0 },
];

/// Longest hold: past it, the player must look again.
pub const HOLD_MAX_MS: u64 = 500;

const GAME_KEYS: &[&str] = &["up", "down", "left", "right"];

/// In a game, arrows, space and waiting are the whole vocabulary: no typing, no shortcut that
/// could leave the page.
pub fn game_allows(a: &Action) -> bool {
    match a {
        Action::Key(k) => k == "space" || GAME_KEYS.contains(&k.as_str()),
        Action::Hold(k, ms) => GAME_KEYS.contains(&k.as_str()) && *ms <= HOLD_MAX_MS,
        _ => false,
    }
}

/// Is this folder of the tree the one asked for? The inbox has a local name on some accounts.
pub fn same_folder(shown: &str, wanted: &str) -> bool {
    let shown = shown.trim();
    shown == wanted || (wanted == "Inbox" && shown == "Boîte de réception")
}

const KEYS: &[&str] = &[
    "ctrl+a", "ctrl+s", "ctrl+shift+s", "ctrl+z", "ctrl+y", "ctrl+l", "tab", "shift+tab", "enter",
    "esc", "space", "backspace", "delete",
];

/// One line, one gesture. Anything else is an error, never a guess.
pub fn parse_line(line: &str) -> Result<Action, String> {
    let line = line.trim_end_matches(['\r', '\n']).trim_start();
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    let nums = |s: &str| -> Result<Vec<f64>, String> {
        s.split([' ', ','])
            .filter(|x| !x.is_empty())
            .map(|x| x.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or(format!("not a number: {x:?}")))
            .collect()
    };
    match verb {
        "open" => match rest.trim() {
            "notepad" => Ok(Action::Open(App::Notepad)),
            "paint" => Ok(Action::Open(App::Paint)),
            "explorer" => Ok(Action::Open(App::Explorer)),
            "outlook" => Ok(Action::Open(App::Outlook)),
            g if g.starts_with("game ") => GAMES
                .iter()
                .find(|x| x.name == g[5..].trim())
                .map(|x| Action::Open(App::Game(x.name)))
                .ok_or(format!("game not allowed: {:?}", &g[5..])),
            a => Err(format!("application not allowed: {a:?}")),
        },
        "key" => {
            let k = rest.trim().to_ascii_lowercase();
            if KEYS.contains(&k.as_str()) || GAME_KEYS.contains(&k.as_str()) { Ok(Action::Key(k)) } else { Err(format!("key not allowed: {k:?}")) }
        }
        "hold" => {
            let (k, ms) = rest.trim().split_once(' ').ok_or("hold needs ARROW MS")?;
            let k = k.to_ascii_lowercase();
            if !GAME_KEYS.contains(&k.as_str()) {
                return Err(format!("only an arrow can be held: {k:?}"));
            }
            let ms = ms.trim().parse::<u64>().map_err(|_| "bad hold time")?;
            Ok(Action::Hold(k, ms.min(HOLD_MAX_MS)))
        }
        "type" if rest.is_empty() => Err("nothing to type".into()),
        "type" if rest.chars().any(char::is_control) => Err("control character in text".into()),
        "type" => Ok(Action::Type(rest.to_string())),
        "press" => rest.trim().trim_start_matches('#').parse().map(Action::Press).map_err(|_| format!("bad id {rest:?}")),
        "focus" => rest.trim().trim_start_matches('#').parse().map(Action::Focus).map_err(|_| format!("bad id {rest:?}")),
        "value" => {
            let (id, text) = rest.trim_start().split_once(' ').ok_or("value needs #N TEXT")?;
            if text.is_empty() {
                return Err("nothing to set".into());
            }
            if text.chars().any(char::is_control) {
                return Err("control character in text".into());
            }
            let n = id.trim_start_matches('#').parse().map_err(|_| format!("bad id {id:?}"))?;
            Ok(Action::Value(n, text.to_string()))
        }
        "look" => {
            let r = rest.trim();
            if r.is_empty() {
                Ok(Action::Look)
            } else if r.eq_ignore_ascii_case("dirty") {
                Ok(Action::LookDirty)
            } else {
                let parts: Result<Vec<i32>, String> = r
                    .split([' ', ','])
                    .filter(|x| !x.is_empty())
                    .map(|x| x.parse::<i32>().map_err(|_| format!("bad look coord: {x:?}")))
                    .collect();
                match parts?[..] {
                    [x, y, w, h] if x >= 0 && y >= 0 && w > 0 && h > 0 => Ok(Action::LookRegion(x, y, w, h)),
                    _ => Err("look needs nothing, dirty, or X Y W H (W>0, H>0)".into()),
                }
            }
        }
        "move" => {
            let (n, to) = rest.trim().split_once(' ').ok_or("move needs #N FOLDER")?;
            let n = n.trim_start_matches('#').parse().map_err(|_| format!("bad id {n:?}"))?;
            let to = FOLDERS.iter().find(|f| **f == to.trim()).ok_or(format!("folder not allowed: {to:?}"))?;
            Ok(Action::Move(n, to))
        }
        "click" => match nums(rest)?[..] {
            [x, y] => Ok(Action::Stroke(vec![(x, y)])),
            _ => Err("click needs X Y".into()),
        },
        "drag" => {
            let n = nums(rest)?;
            if n.len() < 4 || n.len() % 2 != 0 || n.len() > 400 {
                return Err("drag needs 2 to 200 points X,Y".into());
            }
            Ok(Action::Stroke(densify(&n.chunks(2).map(|p| (p[0], p[1])).collect::<Vec<_>>())?))
        }
        "circle" => match nums(rest)?[..] {
            [x, y, r] if (2.0..=2000.0).contains(&r) => {
                let n = (std::f64::consts::TAU * r / 6.0).ceil().max(12.0) as usize;
                // Three steps past the start, so that the outline is closed.
                let at = |i: usize| {
                    let a = std::f64::consts::TAU * i as f64 / n as f64;
                    (x + r * a.cos(), y + r * a.sin())
                };
                Ok(Action::Stroke((0..=n + 3).map(at).collect()))
            }
            _ => Err("circle needs X Y R, R from 2 to 2000".into()),
        },
        "wait" => rest.trim().parse::<u64>().map(|v| Action::Wait(v.min(2000))).map_err(|_| "bad wait".into()),
        "done" => Ok(Action::Done(rest.to_string())),
        "fail" => Ok(Action::Fail(rest.to_string())),
        // A bare "ctrl+l" can only mean one thing; the same key list applies.
        k if rest.is_empty() && KEYS.contains(&k) => Ok(Action::Key(k.to_string())),
        _ => Err(format!("unknown gesture: {line:?}")),
    }
}

/// A sentence said between gestures: skipped, it sends nothing. Anything that starts like a
/// gesture, or is too short to be a sentence, stays an error that stops the list.
pub fn is_prose(line: &str) -> bool {
    let line = line.trim();
    let first = line.split(' ').next().unwrap_or("");
    let verb = ["open", "key", "hold", "type", "press", "focus", "value", "look", "move", "click", "drag", "circle", "wait", "done", "fail"];
    line.split_whitespace().count() >= 5 && first.starts_with(|c: char| c.is_uppercase())
        && !verb.contains(&first.to_lowercase().as_str()) && parse_line(line).is_err()
}

/// Points at most 6 px apart: Paint misses the middle of a jump.
fn densify(p: &[(f64, f64)]) -> Result<Vec<(f64, f64)>, String> {
    let mut out = vec![p[0]];
    for w in p.windows(2) {
        let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
        let n = (dx.hypot(dy) / 6.0).ceil().max(1.0);
        if out.len() as f64 + n > 3000.0 {
            return Err("stroke too long".into());
        }
        (1..=n as usize).for_each(|i| out.push((w[0].0 + dx * i as f64 / n, w[0].1 + dy * i as f64 / n)));
    }
    Ok(out)
}

/// Answers and controls that destroy, overwrite, close or print: a person's decision.
const NEVER_PRESS: &[&str] = &[
    "oui", "yes", "remplacer", "replace", "overwrite", "fermer", "close", "imprimer", "print", "quitter", "exit",
];

/// May the model activate this element? `Err` = it needs a person.
pub fn may_press(e: &Element) -> Result<(), String> {
    if let Verdict::Ask(why) = decide(Key::Space, Some(e)) {
        return Err(format!("needs a person: {why}"));
    }
    if e.role == Role::TabItem || words(&e.name).iter().any(|w| NEVER_PRESS.contains(&w.as_str())) {
        return Err("needs a person: closes, replaces, prints or leaves our document".into());
    }
    Ok(())
}

/// Where the focus sits, for the Enter rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Enter in the address bar can also start a program.
    Explorer,
    /// Enter in a file dialog can overwrite a file.
    Dialog,
    Other,
}

/// Extensions a save dialog may add by itself to the typed name.
const ADDED: &[&str] = &["txt", "png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "heic", "webp"];

/// May a file dialog be confirmed with this file name? Only a full path can be checked: a bare name
/// lands in whatever folder the dialog shows. `None` = the field could not be read.
pub fn may_save(name: Option<&str>, exists: impl Fn(&str) -> bool) -> Result<(), String> {
    let Some(name) = name else {
        return Err("the file name could not be read".into());
    };
    let p = name.trim();
    if p.is_empty() {
        return Err("the file name is empty".into());
    }
    let b = p.as_bytes();
    let drive = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
    if !(drive || p.starts_with("\\\\")) || p.contains(['"', '*', '?', '<', '>', '|']) {
        return Err("type the full path, folder included and without quotes, so that it can be checked".into());
    }
    if exists(p) || ADDED.iter().any(|x| exists(&format!("{p}.{x}"))) {
        return Err("this file already exists: saving would overwrite it".into());
    }
    Ok(())
}

/// Does this element of a file dialog save? The confirm button has the id "1" in every language.
pub fn is_save_button(e: &Element) -> bool {
    let w = words(&e.name);
    let has = |l: &[&str]| w.iter().any(|x| l.contains(&x.as_str()));
    !e.role.is_text_input() && !has(&["ouvrir", "open"]) && (e.automation_id == "1" || has(&["enregistrer", "save"]))
}

/// Maximum risk score allowed for an automatic Enter when `decide` returns `Verdict::Judge`.
pub const ENTER_RISK_MAX: f32 = 0.05;

/// Assessment produced by a risk judge that evaluated the current screen/context.
#[derive(Debug, Clone, PartialEq)]
pub struct RiskAssessment {
    /// Risk score in [0.0, 1.0]. Only strictly below `ENTER_RISK_MAX` (0.05) passes automatically.
    pub risk: f32,
    /// True only if the judge actually saw a visual frame of the screen.
    pub saw_frame: bool,
    /// Short explanation from the judge.
    pub reason: String,
}

impl RiskAssessment {
    /// Parse a JSON object like `{"risk": 0.02, "reason": "search bar"}` returned by a vision judge.
    pub fn parse_json(raw: &str, saw_frame: bool) -> Result<Self, String> {
        let v: serde_json::Value = serde_json::from_str(raw.trim()).map_err(|e| format!("invalid judge json: {e}"))?;
        let risk = v.get("risk").and_then(|x| x.as_f64()).ok_or("missing numeric risk")? as f32;
        if !risk.is_finite() || !(0.0..=1.0).contains(&risk) {
            return Err(format!("risk out of [0, 1]: {risk}"));
        }
        let reason = v.get("reason").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        Ok(Self { risk, saw_frame, reason })
    }
}

/// May the model press Enter?
/// - `Verdict::Allow`: allowed (subject to Explorer/Dialog guards below).
/// - `Verdict::Ask`: always refused; a human must confirm, regardless of any judge.
/// - `Verdict::Judge`: allowed only if a judge saw the frame and rated the risk strictly below 0.05.
pub fn may_enter_with_judge(
    focus: Option<&Element>,
    place: Place,
    file_name: Option<&str>,
    judge: Option<&RiskAssessment>,
    is_dir: impl Fn(&str) -> bool,
    exists: impl Fn(&str) -> bool,
) -> Result<(), String> {
    match decide(Key::Enter, focus) {
        Verdict::Allow(_) => {}
        Verdict::Ask(why) => return Err(format!("needs a person: {why}")),
        Verdict::Judge(why) => match judge {
            None => return Err(format!("needs a person: {why} (no risk judge)")),
            Some(a) if !a.saw_frame => return Err(format!("needs a person: {why} (judge did not see a frame)")),
            Some(a) if !a.risk.is_finite() || a.risk < 0.0 || a.risk >= ENTER_RISK_MAX => {
                let extra = if a.reason.is_empty() { String::new() } else { format!(": {}", a.reason) };
                return Err(format!(
                    "needs a person: {why} (risk {:.3} >= {:.2}{extra})",
                    a.risk, ENTER_RISK_MAX
                ));
            }
            Some(_) => {}
        },
    }
    let value = focus.and_then(|e| e.value.clone()).unwrap_or_default();
    match place {
        Place::Explorer if !is_dir(&value) => Err("not an existing folder: Enter could start a program".into()),
        Place::Dialog => may_save(file_name, exists),
        _ => Ok(()),
    }
}

/// Convenience wrapper without a risk judge (`Verdict::Judge` is refused).
pub fn may_enter(
    focus: Option<&Element>,
    place: Place,
    file_name: Option<&str>,
    is_dir: impl Fn(&str) -> bool,
    exists: impl Fn(&str) -> bool,
) -> Result<(), String> {
    may_enter_with_judge(focus, place, file_name, None, is_dir, exists)
}

/// Dragging with the fill tool floods the picture instead of drawing. Reads the canvas line.
pub fn is_fill_tool(canvas: &str) -> bool {
    let tool = canvas.split("active tool:").nth(1).unwrap_or("").to_lowercase();
    ["remplissage", "fill"].iter().any(|w| tool.contains(w))
}

/// Lines that appeared and disappeared between two views of the same window.
pub fn diff(old: &[String], new: &[String]) -> (Vec<String>, Vec<String>) {
    let only = |a: &[String], b: &[String]| a.iter().filter(|x| !b.contains(x)).cloned().collect();
    (only(new, old), only(old, new))
}

#[cfg(test)]
mod tests;


