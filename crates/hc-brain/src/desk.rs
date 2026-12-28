
//! Windows half, eyes: what the model sees, through UI Automation, without a screenshot.
//! Only windows opened during this run, or dialogs they own, are ever described.

use crate::{diff, App};
use hc_hands::{mouse, win::*};
use hc_uia::win::Uia;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::*;

pub(crate) static OWN_ESC: AtomicU64 = AtomicU64::new(0);

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Esc twice within 600 ms: let go of every key and button, end the run at once.
pub fn watch_double_esc() {
    std::thread::spawn(|| {
        let (mut down, mut last) = (false, 0u64);
        loop {
            let d = unsafe { GetAsyncKeyState(0x1B) } < 0;
            if d && !down && now() > OWN_ESC.load(Ordering::SeqCst) {
                if now() - last < 600 {
                    mouse::release_all();
                    println!("{{\"result\":\"stopped\",\"by\":\"double esc\",\"at\":{}}}", now());
                    std::process::exit(130);
                }
                last = now();
            }
            down = d;
            std::thread::sleep(Duration::from_millis(5));
        }
    });
}

pub fn class(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}

unsafe extern "system" fn visible_cb(h: HWND, l: LPARAM) -> BOOL {
    if IsWindowVisible(h).as_bool() {
        (*(l.0 as *mut Vec<isize>)).push(h.0 as isize);
    }
    BOOL(1)
}

/// Visible top-level windows of this class.
pub fn windows_of(wanted: &str) -> Vec<isize> {
    let mut v: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(visible_cb), LPARAM(&mut v as *mut _ as isize));
    }
    v.retain(|&h| class(HWND(h as *mut _)) == wanted);
    v
}

pub fn paints() -> Vec<isize> {
    windows_of("MSPaintApp")
}

pub(crate) struct Node {
    pub el: IUIAutomationElement,
    pub key: String,
    pub line: String,
    pub rect: RECT,
}

pub type EnterJudge = Box<dyn Fn(&crate::judge::EnterContext<'_>, Option<&[u8]>) -> Option<crate::RiskAssessment>>;

pub struct Desk {
    pub uia: Uia,
    /// Windows opened during this run.
    pub mine: Vec<(isize, App)>,
    pub mouse_ms: u128,
    /// Strokes were sent since the last picture.
    pub drawn: bool,
    /// The last gesture selected the whole field: typing replaces it.
    pub(crate) all_selected: bool,
    /// Key by key only, as before 26/12 (for measuring).
    pub slow_typing: bool,
    /// Mails that may still be moved in this run.
    pub moves_left: usize,
    /// Mails whose id starts like this are never shown nor touched (an account left out).
    pub skip_mail: Vec<String>,
    /// Mails that were unread when first listed.
    pub(crate) seen_unread: HashSet<String>,
    ids: HashMap<String, usize>,
    pub(crate) keys: Vec<String>,
    seen: HashMap<isize, Vec<String>>,
    /// DXGI dirty-rect watcher (with automatic GDI fallback) backed by `hc-tiles`.
    pub eyes: hc_hands::eyes::DxgiEyes,
    /// Most recent 32 px tile diff observed by `eyes`.
    pub last_diff: Option<hc_hands::eyes::FrameDiff>,
    /// Optional visual risk judge for ambiguous Enter presses (`Verdict::Judge`).
    pub enter_judge: Option<EnterJudge>,
    /// Cached Paint canvas `(hwnd, window_rect, canvas_rect, canvas_line)` to skip UIA walks between strokes.
    pub(crate) cached_canvas: Option<(isize, RECT, RECT, String)>,
    /// MCP sessions: never adopt a window that was already open before this session (Notepad reuse, Outlook).
    pub isolate_session: bool,
    /// Isolated MCP: Notepad windows this session launched, then refused because they restored
    /// previous tabs or content. Never added to mine, never closed (they may hold the user's notes).
    pub(crate) refused_notepad: Vec<isize>,
}

fn role_word(ct: i32) -> Option<&'static str> {
    Some(match ct {
        50000 => "button",
        50002 => "checkbox",
        50003 => "combobox",
        50004 => "field",
        50007 => "item",
        50011 => "menuitem",
        50013 => "radio",
        50030 => "document",
        50031 => "splitbutton",
        _ => return None,
    })
}

pub(crate) fn short(s: &str, n: usize) -> String {
    let s = s.replace(['\u{a0}', '\u{202f}'], " ").replace(['\r', '\n'], " | ");
    if s.chars().count() > n { s.chars().take(n).collect::<String>() + "..." } else { s }
}

impl Desk {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Desk {
        let uia = Uia::new().expect("UI Automation");
        Desk { uia, mine: vec![], mouse_ms: 0, drawn: false, all_selected: false, slow_typing: false, moves_left: 0, skip_mail: vec![], seen_unread: HashSet::new(), ids: HashMap::new(), keys: vec![], seen: HashMap::new(), eyes: hc_hands::eyes::DxgiEyes::new(), last_diff: None, enter_judge: None, cached_canvas: None, isolate_session: false, refused_notepad: vec![] }
    }

    /// The front window, if it is ours or a dialog of ours.
    pub fn front(&self) -> Option<(HWND, App)> {
        let f = foreground();
        let owner = unsafe { GetAncestor(f, GA_ROOTOWNER) };
        self.mine.iter().find(|m| m.0 == f.0 as isize || m.0 == owner.0 as isize).map(|m| (f, m.1))
    }

    /// One of our main windows is back in front, no dialog left open.
    pub fn settled(&self) -> bool {
        wait_until(Duration::from_millis(500), || {
            let f = foreground();
            class(f) != "#32770" && self.mine.iter().any(|m| m.0 == f.0 as isize)
        })
    }

    /// Visible, enabled, named controls, each with a number that stays the same all run long.
    pub(crate) fn nodes(&mut self, h: HWND) -> Vec<Node> {
        // Lists of files in Explorer and file dialogs are private and useless here: left out.
        let no_items = matches!(class(h).as_str(), "CabinetWClass" | "#32770");
        // In Outlook the mails are the only thing shown: no folder, no button, no open message.
        let mail = self.mine.iter().any(|m| m.0 == h.0 as isize && m.1 == App::Outlook) || class(h) == "Outlook Host";
        let auto = &self.uia.auto;
        let read = || -> windows::core::Result<IUIAutomationElementArray> {
            unsafe {
                let c = auto.CreateCacheRequest()?;
                for p in [
                    UIA_NamePropertyId, UIA_ControlTypePropertyId, UIA_AutomationIdPropertyId,
                    UIA_BoundingRectanglePropertyId, UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId,
                ] {
                    c.AddProperty(p)?;
                }
                let cond = auto.CreateTrueCondition()?;
                auto.ElementFromHandle(h)?.FindAllBuildCache(TreeScope_Descendants, &cond, &c)
            }
        };
        let mut out = Vec::new();
        let Ok(all) = read() else { return out };
        let mut count: HashMap<String, usize> = HashMap::new();
        for i in 0..unsafe { all.Length() }.unwrap_or(0) {
            let Ok(el) = (unsafe { all.GetElement(i) }) else { continue };
            let (ct, id, name, rect, off, on) = unsafe {
                (
                    el.CachedControlType().map(|c| c.0).unwrap_or(0),
                    el.CachedAutomationId().map(|s| s.to_string()).unwrap_or_default(),
                    short(&el.CachedName().map(|s| s.to_string()).unwrap_or_default(), if mail { 220 } else { 60 }),
                    el.CachedBoundingRectangle().unwrap_or_default(),
                    el.CachedIsOffscreen().is_ok_and(|b| b.as_bool()),
                    el.CachedIsEnabled().is_ok_and(|b| b.as_bool()),
                )
            };
            if off || (mail && (ct != 50007 || !id.starts_with("AQA") || self.skip_mail.iter().any(|p| id.starts_with(p)))) {
                continue;
            }
            if id == "image" && ct == 50026 {
                let line = format!("canvas {}x{} px, active tool: {name}", rect.right - rect.left, rect.bottom - rect.top);
                out.push(Node { el, key: "canvas".into(), line, rect });
                continue;
            }
            let Some(word) = role_word(ct) else { continue };
            if name.is_empty() || !on || (no_items && ct == 50007) {
                continue;
            }
            // A radio button may carry its state in its name: keep that out of its identity.
            // So does a mail ("unread").
            let base = format!("{}|{ct}|{id}|{}", h.0 as isize, if ct == 50013 || mail { "" } else { &name });
            let n = count.entry(base.clone()).or_insert(0);
            *n += 1;
            let key = format!("{base}|{n}");
            let next = self.keys.len() + 1;
            let num = *self.ids.entry(key.clone()).or_insert(next);
            if mail && num == next && crate::mail::unread(&name) {
                self.seen_unread.insert(key.clone());
            }
            if num == next {
                self.keys.push(key.clone());
            }
            out.push(Node { el, line: format!("#{num} {word} {name}"), key, rect });
        }
        out.truncate(140);
        out
    }

    /// Return the Paint canvas rect and description line, reusing the cached entry while the
    /// window handle and outer rect have not changed (invalidated on toolbar clicks / open / keys).
    pub(crate) fn canvas_cached(&mut self, h: HWND) -> Option<(RECT, String)> {
        let mut wr = RECT::default();
        let got_wr = unsafe { GetWindowRect(h, &mut wr).is_ok() };
        if got_wr {
            if let Some((ch, cwr, cr, line)) = &self.cached_canvas {
                if *ch == h.0 as isize && *cwr == wr {
                    return Some((*cr, line.clone()));
                }
            }
        }
        let node = self.nodes(h).into_iter().find(|n| n.key == "canvas")?;
        if got_wr {
            self.cached_canvas = Some((h.0 as isize, wr, node.rect, node.line.clone()));
        }
        Some((node.rect, node.line))
    }

    pub(crate) fn canvas(&mut self, h: HWND) -> Option<RECT> {
        self.canvas_cached(h).map(|(r, _)| r)
    }

    /// On-demand cropped PNG of a sub-rectangle `(x, y, w, h)` of the Paint canvas.
    pub fn look_region(&mut self, x: i32, y: i32, w: i32, h: i32) -> Result<Vec<u8>, String> {
        let (hwnd, app) = self.front().ok_or("the front window is not ours")?;
        if app != App::Paint || class(hwnd) != "MSPaintApp" {
            return Err("no canvas in front".into());
        }
        let r = self.canvas(hwnd).ok_or("canvas not found")?;
        if self.drawn {
            std::thread::sleep(Duration::from_millis(120));
        }
        let (diff, p) = self.eyes.capture_if_changed(hwnd, r, self.drawn)?;
        self.last_diff = Some(diff);
        self.drawn = false;
        crate::pic::png_crop(p.w, p.h, &p.bgra, hc_tiles::Rect { left: x, top: y, right: x + w, bottom: y + h })
    }

    /// Encode only the padded bounding box of the changed 32 px tiles on the Paint canvas.
    /// Returns `Ok(None)` when nothing changed.
    pub fn look_dirty(&mut self, pad: i32) -> Result<Option<crate::pic::CroppedPng>, String> {
        let (hwnd, app) = self.front().ok_or("the front window is not ours")?;
        if app != App::Paint || class(hwnd) != "MSPaintApp" {
            return Err("no canvas in front".into());
        }
        let r = self.canvas(hwnd).ok_or("canvas not found")?;
        if self.drawn {
            std::thread::sleep(Duration::from_millis(120));
        }
        let (diff, p) = self.eyes.capture_if_changed(hwnd, r, self.drawn)?;
        let regions = diff.regions.clone();
        self.last_diff = Some(diff);
        self.drawn = false;
        crate::pic::png_dirty(p.w, p.h, &p.bgra, &regions, pad)
    }

    /// The Paint canvas as a PNG, nothing around it. Only a Paint window opened during this run.
    pub fn look(&mut self) -> Result<Vec<u8>, String> {
        let (h, app) = self.front().ok_or("the front window is not ours")?;
        if app != App::Paint || class(h) != "MSPaintApp" {
            return Err("no canvas in front".into());
        }
        let r = self.canvas(h).ok_or("canvas not found")?;
        if self.drawn {
            std::thread::sleep(Duration::from_millis(120)); // let Paint show the last stroke
        }
        let (diff, p) = self.eyes.capture_if_changed(h, r, self.drawn)?;
        self.last_diff = Some(diff);
        self.drawn = false;
        crate::pic::png(p.w, p.h, &p.bgra)
    }

    /// Text view of the front window: whole the first time, then only what changed.
    pub fn observe(&mut self) -> String {
        let Some((h, app)) = self.front() else {
            return if self.mine.is_empty() {
                "No window of yours yet: use open.".into()
            } else {
                "The front window is not yours: gestures are blocked.".into()
            };
        };
        let mut s = format!("window: {:?}\n", short(&title(h), 120));
        if app == App::Outlook {
            s += &format!("mails you may still move: {}\n", self.moves_left);
        } else if let Some(e) = self.uia.focused() {
            s += &format!("focus: {} {:?}", e.role.name(), short(&e.name, 60));
            if let Some(v) = &e.value {
                s += &format!(" value {:?}", short(v, 300));
            }
            s.push('\n');
        }
        let lines: Vec<String> = self.nodes(h).into_iter().map(|n| n.line).collect();
        match self.seen.get(&(h.0 as isize)) {
            None => s += &format!("elements:\n{}\n", lines.join("\n")),
            Some(old) => {
                let (add, del) = diff(old, &lines);
                if add.is_empty() && del.is_empty() {
                    s += "elements: unchanged\n";
                }
                add.iter().for_each(|l| s += &format!("+ {l}\n"));
                del.iter().for_each(|l| s += &format!("- {l}\n"));
            }
        }
        self.seen.insert(h.0 as isize, lines);
        s
    }
}

/// Whether `open` may take over a window that already exists on the desktop.
/// Normal runs (`hc_run`, benches) may reuse the user's Notepad or join an open Outlook.
/// An isolated MCP session may only do so when that window is already one of its own.
pub fn may_adopt_existing(isolate_session: bool, already_ours: bool) -> bool {
    !isolate_session || already_ours
}

/// Refusal when an isolated open notepad finds a Notepad window the user already had open.
pub const NOTEPAD_BELONGS_TO_USER: &str = "an existing Notepad window belongs to the user, not this session";

/// Refusal when an isolated open notepad is retried while a Notepad this session launched,
/// then refused for restored tabs, is still open (it was left open to preserve the user's notes).
pub const NOTEPAD_REFUSED_RESTORED_STILL_OPEN: &str =
    "a Notepad window launched earlier in this session restored previous tabs and was left open to preserve your notes; close it manually before opening a clean session Notepad";

/// Pure decision for the refusal message of an isolated open notepad that finds existing
/// Notepad windows it may not adopt. existing: currently open Notepad windows;
/// refused: Notepad windows this session launched and then refused for restored tabs.
pub fn existing_notepad_refusal(existing: &[isize], refused: &[isize]) -> &'static str {
    if existing.iter().any(|w| refused.contains(w)) {
        NOTEPAD_REFUSED_RESTORED_STILL_OPEN
    } else {
        NOTEPAD_BELONGS_TO_USER
    }
}

#[cfg(test)]
mod existing_notepad_refusal_tests {
    use super::{existing_notepad_refusal, NOTEPAD_BELONGS_TO_USER, NOTEPAD_REFUSED_RESTORED_STILL_OPEN};

    #[test]
    fn preexisting_user_notepad_keeps_the_generic_refusal() {
        assert_eq!(existing_notepad_refusal(&[0x100], &[]), NOTEPAD_BELONGS_TO_USER);
        // A previously refused window that the user has since closed does not change the message.
        assert_eq!(existing_notepad_refusal(&[0x200], &[0x100]), NOTEPAD_BELONGS_TO_USER);
    }

    #[test]
    fn previously_refused_restored_notepad_gets_the_clearer_refusal() {
        assert_eq!(existing_notepad_refusal(&[0x100], &[0x100]), NOTEPAD_REFUSED_RESTORED_STILL_OPEN);
        assert_eq!(existing_notepad_refusal(&[0x200, 0x100], &[0x100]), NOTEPAD_REFUSED_RESTORED_STILL_OPEN);
        assert!(NOTEPAD_REFUSED_RESTORED_STILL_OPEN.contains("close it manually"));
    }
}

#[cfg(test)]
mod isolation_tests {
    use super::may_adopt_existing;

    #[test]
    fn isolated_session_never_adopts_a_foreign_existing_window() {
        // MCP session, pre-existing Notepad/Outlook that this session did not open: refused.
        assert!(!may_adopt_existing(true, false));
        // MCP session, window already opened by this session: reuse allowed.
        assert!(may_adopt_existing(true, true));
        // Normal hc_run / bench runs keep their existing reuse behaviour.
        assert!(may_adopt_existing(false, false));
        assert!(may_adopt_existing(false, true));
    }
}

/// Why an isolated MCP session refuses a Notepad that is not one clean, empty, untitled tab.
pub const NOTEPAD_NOT_CLEAN: &str =
    "refused: Notepad restored previous tabs or content, not a clean empty window";

/// Pure check on a Notepad UI Automation snapshot: `tab_count` TabItem nodes, and the value of
/// each Document/Edit editor (`None` when the text could not be read).
/// Language independent: tab and window titles ("Sans titre", "Untitled") are never inspected.
pub fn notepad_is_single_empty_tab(tab_count: usize, editor_values: &[Option<String>]) -> Result<(), String> {
    if tab_count > 1 {
        return Err(NOTEPAD_NOT_CLEAN.into());
    }
    // Fail closed: without a readable editor we cannot prove the window is empty.
    if editor_values.is_empty() {
        return Err(NOTEPAD_NOT_CLEAN.into());
    }
    for v in editor_values {
        match v {
            Some(text) if text.trim().is_empty() => {}
            _ => return Err(NOTEPAD_NOT_CLEAN.into()),
        }
    }
    Ok(())
}

impl Desk {
    /// Tab count and editor contents of a Notepad window, read straight from UI Automation
    /// (the filtered `nodes` list drops TabItem controls, so it cannot count tabs).
    pub(crate) fn notepad_snapshot(&self, h: HWND) -> (usize, Vec<Option<String>>) {
        let mut tabs = 0;
        let mut editors = Vec::new();
        let read = || -> windows::core::Result<IUIAutomationElementArray> {
            unsafe {
                let cond = self.uia.auto.CreateTrueCondition()?;
                self.uia.auto.ElementFromHandle(h)?.FindAll(TreeScope_Descendants, &cond)
            }
        };
        let Ok(all) = read() else { return (tabs, editors) };
        for i in 0..unsafe { all.Length() }.unwrap_or(0) {
            let Ok(el) = (unsafe { all.GetElement(i) }) else { continue };
            let e = hc_uia::win::describe(&el);
            match e.role {
                hc_uia::Role::TabItem => tabs += 1,
                hc_uia::Role::Document | hc_uia::Role::Edit => editors.push(e.value),
                _ => {}
            }
        }
        (tabs, editors)
    }
}

#[cfg(test)]
mod notepad_clean_tests {
    use super::{notepad_is_single_empty_tab, NOTEPAD_NOT_CLEAN};

    fn v(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn single_empty_tab_is_accepted_in_french_and_english() {
        // Windows 11 tabbed Notepad, one untitled tab, empty editor.
        assert_eq!(notepad_is_single_empty_tab(1, &[v("")]), Ok(()));
        // Same on an English Windows: nothing depends on the tab title.
        assert_eq!(notepad_is_single_empty_tab(1, &[v("\r\n")]), Ok(()));
        assert_eq!(notepad_is_single_empty_tab(1, &[v("   ")]), Ok(()));
    }

    #[test]
    fn classic_notepad_without_tabs_is_accepted_when_empty() {
        assert_eq!(notepad_is_single_empty_tab(0, &[v("")]), Ok(()));
    }

    #[test]
    fn restored_tabs_are_refused_even_if_the_active_tab_is_empty() {
        assert_eq!(notepad_is_single_empty_tab(2, &[v("")]), Err(NOTEPAD_NOT_CLEAN.into()));
        assert_eq!(notepad_is_single_empty_tab(3, &[v("")]), Err(NOTEPAD_NOT_CLEAN.into()));
    }

    #[test]
    fn single_tab_with_text_is_refused() {
        assert_eq!(notepad_is_single_empty_tab(1, &[v("helena-cua bench ok")]), Err(NOTEPAD_NOT_CLEAN.into()));
        assert_eq!(notepad_is_single_empty_tab(0, &[v("notes")]), Err(NOTEPAD_NOT_CLEAN.into()));
        // One empty editor plus one filled editor: refused.
        assert_eq!(notepad_is_single_empty_tab(1, &[v(""), v("x")]), Err(NOTEPAD_NOT_CLEAN.into()));
    }

    #[test]
    fn missing_or_unreadable_editor_fails_closed() {
        assert_eq!(notepad_is_single_empty_tab(1, &[]), Err(NOTEPAD_NOT_CLEAN.into()));
        assert_eq!(notepad_is_single_empty_tab(0, &[]), Err(NOTEPAD_NOT_CLEAN.into()));
        assert_eq!(notepad_is_single_empty_tab(1, &[None]), Err(NOTEPAD_NOT_CLEAN.into()));
    }
}
