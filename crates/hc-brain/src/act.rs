
//! Windows half, hands: each gesture passes the guard, is sent, then its effect is read back.

use crate::desk::{class, existing_notepad_refusal, may_adopt_existing, now, paints, short, windows_of, Desk, OWN_ESC};
use crate::{diff, is_fill_tool, is_save_button, may_enter_with_judge, may_press, may_save, outlook_allows, Action, App, Place};
use hc_hands::{mouse, parse_chord, shell, win::*, Outcome};
use hc_uia::{check_typed, decide, win::{describe, find_window}, Element, Key, Role, TypeCheck, Verdict};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, SendMessageTimeoutW, GA_ROOT, SMTO_ABORTIFHUNG};

const MS: fn(u64) -> Duration = Duration::from_millis;

fn start(cmd: &str) {
    let _ = Command::new("cmd").args(["/c", "start", "", cmd])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
}

impl Desk {
    pub fn act(&mut self, a: &Action) -> Outcome {
        match a {
            Action::Open(app) => return self.open(*app),
            Action::Wait(ms) => {
                std::thread::sleep(MS(*ms));
                return Outcome::Unverifiable("waited".into());
            }
            _ => {}
        }
        let Some((h, app)) = self.front() else {
            return Outcome::Refused("the front window is not one we opened".into());
        };
        if app == App::Outlook && !outlook_allows(a) {
            return Outcome::Refused("in Outlook only move #N FOLDER is allowed".into());
        }
        if let App::Game(name) = app {
            if !crate::game_allows(a) {
                return Outcome::Refused("in a game only the arrows, space and wait are allowed".into());
            }
            if foreground() != h {
                return Outcome::Refused("our window left the front".into());
            }
            match a {
                Action::Key(k) => {
                    chord(&parse_chord(k).expect("every listed key parses"));
                }
                Action::Hold(k, ms) => {
                    let vk = parse_chord(k).expect("every arrow parses")[0];
                    if !hold(vk, MS(*ms), h) {
                        return Outcome::Partial("released early: our window left the front".into());
                    }
                }
                _ => unreachable!("filtered by game_allows"),
            }
            let pause = crate::GAMES.iter().find(|g| g.name == name).map_or(0, |g| g.pause_ms);
            std::thread::sleep(MS(pause));
            return Outcome::Unverifiable("sent to the game: look to see its effect".into());
        }
        if matches!(a, Action::Hold(..)) {
            return Outcome::Refused("holding a key is only for a game".into());
        }
        if matches!(a, Action::Key(k) if crate::GAME_KEYS.contains(&k.as_str())) {
            return Outcome::Refused("arrows are only for a game".into());
        }
        let replace = std::mem::take(&mut self.all_selected);
        match a {
            Action::Key(k) => {
                self.all_selected = matches!(k.as_str(), "ctrl+a" | "ctrl+l");
                // Undo and redo change the drawing too: a new picture is due.
                self.drawn |= app == App::Paint && matches!(k.as_str(), "ctrl+z" | "ctrl+y");
                self.key(h, app, k)
            }
            Action::Type(t) => self.type_in(h, t, replace),
            Action::Press(n) => self.press(h, *n),
            Action::Focus(n) => self.focus_node(h, *n),
            Action::Value(n, t) => self.set_value_node(h, *n, t),
            Action::Move(n, to) if app == App::Outlook => self.move_mail(h, *n, to),
            Action::Move(..) => Outcome::Refused("move is only for Outlook".into()),
            Action::Stroke(p) => self.stroke(h, app, p),
            _ => Outcome::Refused("not a gesture".into()),
        }
    }

    fn open(&mut self, app: App) -> Outcome {
        if self.mine.iter().any(|m| m.1 == app) {
            return Outcome::Refused("already opened in this run".into());
        }
        let explorers = || shell::explorer_windows().iter().map(|w| w.0).collect::<Vec<isize>>();
        let mut raw = 0isize;
        match app {
            App::Paint => {
                let old = paints();
                start("mspaint");
                wait_until(MS(12000), || {
                    raw = paints().into_iter().find(|w| !old.contains(w)).unwrap_or(0);
                    raw != 0
                });
            }
            App::Game(name) => {
                let Some(game) = crate::GAMES.iter().find(|g| g.name == name) else {
                    return Outcome::Refused("unknown game".into());
                };
                let old = windows_of("Chrome_WidgetWin_1");
                let profile = std::env::temp_dir().join("helena-cua-game");
                let started = Command::new(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe")
                    .arg(format!("--app={}", game.url))
                    .arg(format!("--user-data-dir={}", profile.display()))
                    .args(["--no-first-run", "--no-default-browser-check", "--disable-sync", "--disable-features=Translate,msEdgeTranslate", "--window-size=900,900", "--window-position=60,40"])
                    .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
                if let Err(e) = started {
                    return Outcome::Refused(format!("Edge did not start: {e}"));
                }
                wait_until(MS(15000), || {
                    raw = windows_of("Chrome_WidgetWin_1").into_iter()
                        .find(|w| !old.contains(w) && title(HWND(*w as *mut _)).starts_with(game.title))
                        .unwrap_or(0);
                    raw != 0
                });
            }
            App::Outlook => {
                raw = windows_of("Outlook Host").first().copied().unwrap_or(0);
                if raw == 0 {
                    return Outcome::Refused("Outlook is not open".into());
                }
                let ours = self.mine.iter().any(|m| m.0 == raw);
                if !may_adopt_existing(self.isolate_session, ours) {
                    return Outcome::Refused("an existing Outlook window belongs to the user, not this session".into());
                }
            }
            App::Explorer => {
                let old = explorers();
                start("explorer");
                wait_until(MS(10000), || {
                    raw = explorers().into_iter().find(|w| !old.contains(w)).unwrap_or(0);
                    raw != 0
                });
            }
            App::Notepad => {
                let mut find_untitled = || {
                    raw = ["Sans titre", "Untitled"].iter()
                        .filter_map(|p| find_window(p))
                        .find(|(_, t)| t.contains("Bloc-notes") || t.contains("Notepad"))
                        .map_or(0, |(h, _)| h.0 as isize);
                    raw != 0
                };
                let any_notepad = || windows_of("Notepad").into_iter().next().map(|h| HWND(h as *mut _));
                // Isolated MCP session: never adopt (or send Ctrl+N to) a Notepad the user already had open.
                if self.isolate_session {
                    let existing = windows_of("Notepad");
                    let all_ours = existing.iter().all(|w| self.mine.iter().any(|m| m.0 == *w));
                    if !existing.is_empty() && !may_adopt_existing(self.isolate_session, all_ours) {
                        // Clearer message when that window is one this session launched and refused for restored tabs.
                        let why = existing_notepad_refusal(&existing, &self.refused_notepad);
                        return Outcome::Refused(why.into());
                    }
                }
                // Reuse an existing Notepad window if open; otherwise launch Notepad once.
                if any_notepad().is_none() {
                    start("notepad");
                    // A restored session without an untitled tab for 700 ms will not open one by itself.
                    let mut restored: Option<Instant> = None;
                    wait_until(MS(4000), || {
                        if find_untitled() {
                            return true;
                        }
                        if any_notepad().is_some() {
                            return restored.get_or_insert_with(Instant::now).elapsed() >= MS(700);
                        }
                        false
                    });
                }
                if !find_untitled() {
                    // Open a new untitled tab in the existing window via Ctrl+N instead of spawning a second instance.
                    if let Some(h) = any_notepad() {
                        if bring_front(h) {
                            chord(&parse_chord("ctrl+n").expect("ctrl+n parses"));
                            wait_until(MS(6000), &mut find_untitled);
                        }
                    }
                }
            }
        }
        if raw == 0 {
            return Outcome::SuspectedNoop("no new window".into());
        }
        let h = HWND(raw as *mut _);
        if !bring_front(h) {
            return Outcome::Refused("the new window did not come to the front".into());
        }
        let ready = match app {
            App::Notepad => wait_until(MS(4000), || {
                let empty = |e: Element| e.role.is_text_input() && e.value.is_some_and(|v| v.trim().is_empty());
                foreground() == h && self.uia.focused().is_some_and(empty)
            }),
            App::Paint => {
                let mut last = RECT::default();
                wait_until(MS(8000), || {
                    let r = self.canvas(h).unwrap_or_default();
                    let ok = r.right - r.left > 100 && r == last;
                    last = r;
                    std::thread::sleep(MS(150));
                    ok
                })
            }
            App::Outlook => wait_until(MS(5000), || !self.nodes(h).is_empty()),
            App::Explorer | App::Game(_) => {
                std::thread::sleep(MS(400));
                true
            }
        };
        if !ready {
            return Outcome::Refused("the new window is not empty or not ready".into());
        }
        // Isolated MCP session: a freshly launched Notepad may restore the user's previous tabs.
        // Only one clean, empty tab may become ours.
        if app == App::Notepad && self.isolate_session {
            let mut verdict = Err(crate::desk::NOTEPAD_NOT_CLEAN.to_string());
            wait_until(MS(3000), || {
                let (tabs, editors) = self.notepad_snapshot(h);
                verdict = crate::desk::notepad_is_single_empty_tab(tabs, &editors);
                // Retry only while UI Automation has not exposed the editor yet.
                verdict.is_ok() || !editors.is_empty()
            });
            if let Err(why) = verdict {
                // Remember it (without owning or closing it) so a retry explains why it is still there.
                if !self.refused_notepad.contains(&raw) {
                    self.refused_notepad.push(raw);
                }
                return Outcome::Refused(why);
            }
        }
        self.cached_canvas = None;
        self.mine.push((raw, app));
        Outcome::Confirmed(format!("new window {:?}", title(h)))
    }

    fn writable(&self, h: HWND) -> bool {
        let ok = |e: Element| e.role.is_text_input() && !e.read_only && !e.is_password;
        foreground() == h && self.uia.focused().is_some_and(ok)
    }

    /// Everything a key can visibly change, in one comparable string.
    fn state(&self) -> String {
        let f = foreground();
        let e = self.uia.focused().map(|e| format!("{:?} {} {} {:?}", e.role, e.automation_id, e.name, e.value));
        format!("{} {} {}", f.0 as isize, title(f), e.unwrap_or_default())
    }

    fn key(&mut self, h: HWND, app: App, k: &str) -> Outcome {
        let focus = self.uia.focused();
        let place = match (class(h).as_str(), app) {
            ("#32770", _) => Place::Dialog,
            (_, App::Explorer) => Place::Explorer,
            _ => Place::Other,
        };
        match k {
            "enter" => {
                let name = if place == Place::Dialog { self.file_name(h) } else { None };
                let assessment = if matches!(decide(Key::Enter, focus.as_ref()), Verdict::Judge(_)) {
                    if let Some(judge) = self.enter_judge.as_ref() {
                        let mut wr = RECT::default();
                        let frame_png: Option<Vec<u8>> = unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(h, &mut wr).is_ok() }
                            .then(|| hc_hands::see::capture(h, wr).ok())
                            .flatten()
                            .and_then(|p| crate::pic::png(p.w, p.h, &p.bgra).ok());
                        let win_title = title(h);
                        let ctx = crate::judge::EnterContext { focus: focus.as_ref(), place, window_title: &win_title };
                        judge(&ctx, frame_png.as_deref())
                    } else {
                        None
                    }
                } else {
                    None
                };
                let r = may_enter_with_judge(
                    focus.as_ref(),
                    place,
                    name.as_deref(),
                    assessment.as_ref(),
                    |v| Path::new(v).is_dir(),
                    |v| Path::new(v).exists(),
                );
                if let Err(why) = r {
                    return Outcome::Refused(why);
                }
            }
            "space" => match decide(Key::Space, focus.as_ref()) {
                Verdict::Allow(_) if place == Place::Dialog && focus.as_ref().is_some_and(is_save_button) => {
                    if let Err(why) = may_save(self.file_name(h).as_deref(), |v| Path::new(v).exists()) {
                        return Outcome::Refused(why);
                    }
                }
                Verdict::Allow(_) => {}
                v => return Outcome::Refused(format!("needs a person: {}", v.reason())),
            },
            // Outside a text field these two delete files or objects.
            "backspace" | "delete" if !self.writable(h) => return Outcome::Refused("only inside a text field".into()),
            "esc" => OWN_ESC.store(now() + 200, Ordering::SeqCst),
            _ => {}
        }
        let before = self.state();
        if foreground() != h {
            return Outcome::Refused("our window left the front".into());
        }
        chord(&parse_chord(k).expect("every listed key parses"));
        let strong = ["ctrl+s", "ctrl+shift+s", "ctrl+l", "enter"].contains(&k);
        let changed = wait_until(MS(if strong { 3000 } else if k == "ctrl+a" { 40 } else { 300 }), || self.state() != before);
        if changed && strong {
            // Let a dialog open or close, or a folder load, before the next gesture.
            let mut last = self.state();
            wait_until(MS(2000), || {
                std::thread::sleep(MS(120));
                let s = self.state();
                let same = s == last;
                last = s;
                same
            });
        }
        let name = self.uia.focused().map(|e| short(&e.name, 40)).unwrap_or_default();
        let what = format!("front {:?}, focus {name:?}", short(&title(foreground()), 80));
        if changed || (k == "ctrl+l" && self.writable(h)) {
            Outcome::Confirmed(what)
        } else if strong {
            Outcome::SuspectedNoop(format!("nothing changed: {what}"))
        } else {
            Outcome::Unverifiable("sent, no visible change".into())
        }
    }

    /// The file-name field of a file dialog, read again right before confirming.
    fn file_name(&self, h: HWND) -> Option<String> {
        unsafe {
            let auto = &self.uia.auto;
            let all = auto.ElementFromHandle(h).ok()?
                .FindAll(TreeScope_Descendants, &auto.CreateTrueCondition().ok()?).ok()?;
            (0..all.Length().ok()?)
                .filter_map(|i| all.GetElement(i).ok())
                .filter(|e| e.CurrentControlType().is_ok_and(|c| c == UIA_EditControlTypeId))
                .find(|e| e.CurrentAutomationId().is_ok_and(|s| s == "1001"))
                .and_then(|e| describe(&e).value)
        }
    }

    fn value(&self) -> String {
        let v = self.uia.focused().and_then(|e| e.value).unwrap_or_default();
        v.replace("\r\n", "\n").replace('\r', "\n")
    }

    /// Put the whole text at the caret of a classic edit control with one message: same effect as
    /// typing (the selection is replaced, undo works), clipboard untouched. `None` = nothing was
    /// changed, type it instead.
    fn insert(&self, h: HWND, text: &str) -> Option<Outcome> {
        const EM_REPLACESEL: u32 = 0x00C2;
        let el = unsafe { self.uia.auto.GetFocusedElement() }.ok()?;
        let field = unsafe { el.CurrentNativeWindowHandle() }.ok()?;
        let kind = class(field);
        if field.0.is_null() || !(kind == "Edit" || kind.starts_with("RichEdit")) || unsafe { GetAncestor(field, GA_ROOT) } != h {
            return None;
        }
        let e = describe(&el);
        if !e.role.is_text_input() || e.read_only || e.is_password || foreground() != h {
            return None;
        }
        let value = || describe(&el).value.map(|v| v.replace("\r\n", "\n").replace('\r', "\n"));
        let before = value()?;
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        unsafe {
            SendMessageTimeoutW(field, EM_REPLACESEL, WPARAM(1), LPARAM(wide.as_ptr() as isize), SMTO_ABORTIFHUNG, 2000, None);
        }
        let mut after = String::new();
        let landed = wait_until(MS(600), || {
            after = value().unwrap_or_default();
            after == text || check_typed(text, Some(&before), Some(&after)) == TypeCheck::Landed
        });
        let what = if e.role == Role::Document { "document" } else { "field" };
        let holds = format!("{what} holds {:?}", short(&after, 200));
        if landed {
            Some(Outcome::Confirmed(holds))
        } else if after == before {
            None
        } else {
            Some(Outcome::Partial(holds))
        }
    }

    /// Same idea for a modern field, which can only be replaced as a whole.
    fn set_value(&self, text: &str) -> Option<Outcome> {
        let before = self.value();
        unsafe {
            let el = self.uia.auto.GetFocusedElement().ok()?;
            let p = el.GetCurrentPattern(UIA_ValuePatternId).ok()?.cast::<IUIAutomationValuePattern>().ok()?;
            p.SetValue(&windows::core::BSTR::from(text)).ok()?;
        }
        if wait_until(MS(400), || self.value() == text) {
            return Some(Outcome::Confirmed(format!("field holds {:?}", short(text, 200))));
        }
        let after = self.value();
        (after != before).then(|| Outcome::Partial(format!("field holds {:?}", short(&after, 200))))
    }

    fn type_in(&mut self, h: HWND, text: &str, replace: bool) -> Outcome {
        if !self.slow_typing {
            if let Some(o) = self.insert(h, text) {
                return o;
            }
        }
        // A window still loading can take the focus back: ask for 250 ms of stable focus.
        let mut since: Option<Instant> = None;
        let stable = wait_until(MS(2000), || {
            if !self.writable(h) {
                since = None;
                return false;
            }
            since.get_or_insert_with(Instant::now).elapsed() >= MS(250)
        });
        if !stable {
            return Outcome::Refused("no writable text field has the focus".into());
        }
        let before = self.value();
        if self.uia.focused().is_some_and(|e| e.role == Role::Document) {
            return self.type_document(h, text, before);
        }
        if !self.slow_typing && (replace || before.is_empty()) {
            if let Some(o) = self.set_value(text) {
                return o;
            }
        }
        for c in text.chars() {
            if !self.writable(h) {
                return Outcome::Partial("the field lost the focus while typing".into());
            }
            let _ = type_text(&c.to_string(), MS(20));
        }
        wait_until(MS(600), || self.value() == text);
        let after = self.value();
        let holds = format!("field holds {:?}", short(&after, 200));
        if after == text || check_typed(text, Some(&before), Some(&after)) == TypeCheck::Landed {
            Outcome::Confirmed(holds)
        } else {
            Outcome::Partial(holds)
        }
    }

    /// Editor: read back after every character, undo autocorrections and late keys.
    fn type_document(&mut self, h: HWND, text: &str, before: String) -> Outcome {
        let mut want = before;
        for c in text.chars() {
            let prefix = want.clone();
            want.push(c);
            let mut ok = false;
            for attempt in 1..=4u64 {
                if !self.writable(h) {
                    return Outcome::Partial("the document lost the focus while typing".into());
                }
                let _ = type_text(&c.to_string(), MS(30 * attempt));
                ok = wait_until(MS(250), || self.value() == want);
                let got = self.value();
                if ok || got == want {
                    ok = true;
                    break;
                }
                let same_len = got.chars().count() == want.chars().count();
                if got == prefix {
                    continue;
                } else if same_len && got.starts_with(&prefix) {
                    chord(&[0x08]);
                    wait_until(MS(250), || self.value() == prefix);
                } else {
                    if same_len && got.to_lowercase() == want.to_lowercase() {
                        chord(&[0x11, 0x5A]);
                        ok = wait_until(MS(300), || self.value() == want);
                    }
                    break;
                }
            }
            if !ok {
                return Outcome::Partial(format!("document holds {:?}", short(&self.value(), 200)));
            }
        }
        Outcome::Confirmed(format!("document holds {:?}", short(&want, 200)))
    }

    fn press(&mut self, h: HWND, n: usize) -> Outcome {
        let Some(key) = n.checked_sub(1).and_then(|i| self.keys.get(i)).cloned() else {
            return Outcome::Refused(format!("no element #{n}"));
        };
        let nodes = self.nodes(h);
        let Some(node) = nodes.iter().find(|x| x.key == key) else {
            return Outcome::Refused(format!("#{n} is not in the front window any more"));
        };
        let el = describe(&node.el);
        if let Err(why) = may_press(&el) {
            return Outcome::Refused(why);
        }
        if class(h) == "#32770" && is_save_button(&el) {
            if let Err(why) = may_save(self.file_name(h).as_deref(), |v| Path::new(v).exists()) {
                return Outcome::Refused(why);
            }
        }
        let old: Vec<String> = nodes.iter().map(|x| x.line.clone()).collect();
        self.cached_canvas = None;
        if !activate(&node.el) {
            return Outcome::SuspectedNoop(format!("{}: cannot be activated", node.line));
        }
        let mut add = vec![];
        let changed = wait_until(MS(900), || {
            let new: Vec<String> = self.nodes(foreground()).into_iter().map(|x| x.line).collect();
            add = diff(&old, &new).0;
            !add.is_empty()
        });
        add.truncate(3);
        if changed {
            Outcome::Confirmed(format!("{}; now {}", node.line, add.join(" / ")))
        } else {
            Outcome::Unverifiable(format!("{}: no visible change, maybe already active", node.line))
        }
    }

    fn focus_node(&mut self, h: HWND, id: usize) -> Outcome {
        let Some(key) = id.checked_sub(1).and_then(|i| self.keys.get(i)).cloned() else {
            return Outcome::Refused(format!("unknown element #{id}"));
        };
        let Some(node) = self.nodes(h).into_iter().find(|n| n.key == key) else {
            return Outcome::Refused(format!("#{id} is no longer on screen"));
        };
        let el = describe(&node.el);
        if el.is_password {
            return Outcome::Refused("password field".into());
        }
        let ok = unsafe { node.el.SetFocus().is_ok() };
        if !ok {
            return Outcome::SuspectedNoop(format!("{}: cannot be focused", node.line));
        }
        let matched = wait_until(MS(600), || {
            self.uia.focused().is_some_and(|f| f.role == el.role && f.name == el.name && f.automation_id == el.automation_id)
        });
        if matched {
            Outcome::Confirmed(format!("focused {}", node.line))
        } else {
            Outcome::SuspectedNoop(format!("{}: focus did not move there", node.line))
        }
    }

    fn set_value_node(&mut self, h: HWND, id: usize, text: &str) -> Outcome {
        let Some(key) = id.checked_sub(1).and_then(|i| self.keys.get(i)).cloned() else {
            return Outcome::Refused(format!("unknown element #{id}"));
        };
        let Some(node) = self.nodes(h).into_iter().find(|n| n.key == key) else {
            return Outcome::Refused(format!("#{id} is no longer on screen"));
        };
        let el = describe(&node.el);
        if !el.role.is_text_input() || el.read_only || el.is_password {
            return Outcome::Refused(format!("{}: not a writable text field", node.line));
        }
        // Windows file dialogs (#32770) frequently ignore UIA ValuePattern::SetValue; type with keyboard directly.
        let in_file_dialog = class(h) == "#32770" || el.automation_id == "1001";
        if !in_file_dialog {
            let uia_ok = unsafe {
                node.el
                    .GetCurrentPattern(UIA_ValuePatternId)
                    .and_then(|p| p.cast::<IUIAutomationValuePattern>())
                    .is_ok_and(|vp| vp.SetValue(&windows::core::BSTR::from(text)).is_ok())
            };
            if uia_ok && describe(&node.el).value.as_deref() == Some(text) {
                return Outcome::Confirmed(format!("value set on {}: {:?}", node.line, short(text, 120)));
            }
        }
        // Fallback: focus the field, select all, and type via SendInput with read-back verification.
        let _ = unsafe { node.el.SetFocus() };
        let _ = wait_until(MS(400), || self.writable(h));
        if !self.writable(h) {
            return Outcome::SuspectedNoop(format!("{}: could not focus field for keyboard fallback", node.line));
        }
        chord(&parse_chord("ctrl+a").expect("ctrl+a"));
        std::thread::sleep(MS(40));
        self.type_in(h, text, true)
    }

    fn stroke(&mut self, h: HWND, app: App, pts: &[(f64, f64)]) -> Outcome {
        if app != App::Paint || class(h) != "MSPaintApp" {
            return Outcome::Refused("the mouse is only for the Paint canvas".into());
        }
        let Some((r, canvas_line)) = self.canvas_cached(h) else {
            return Outcome::Refused("canvas not found".into());
        };
        if pts.len() > 1 && is_fill_tool(&canvas_line) {
            return Outcome::Refused("the fill tool is active, it cannot draw a line: press the pencil or a brush first".into());
        }
        let (w, hh) = ((r.right - r.left) as f64, (r.bottom - r.top) as f64);
        if pts.iter().any(|&(x, y)| x < 1.0 || y < 1.0 || x > w - 2.0 || y > hh - 2.0) {
            return Outcome::Refused(format!("a point is outside the canvas ({w}x{hh})"));
        }
        let px: Vec<(i32, i32)> =
            pts.iter().map(|&(x, y)| (r.left + x.round() as i32, r.top + y.round() as i32)).collect();
        let win_rect = hc_tiles::Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        self.eyes.drain(win_rect);
        let before = hc_hands::see::capture(h, r).ok();
        let t = Instant::now();
        let res = mouse::drag(h, &px);
        self.mouse_ms += t.elapsed().as_millis();
        self.drawn = true;
        match res {
            Ok(()) => {
                std::thread::sleep(MS(60));
                let dxgi_diff = self.eyes.poll_window(win_rect, 40).ok();
                let dxgi_tiles = dxgi_diff.as_ref().map(|d| d.changed_tiles);
                if let Some(d) = dxgi_diff {
                    self.last_diff = Some(d);
                }
                let after = hc_hands::see::capture(h, r).ok();
                hc_hands::eyes::grade_stroke(px.len(), before.as_ref(), after.as_ref(), dxgi_tiles)
            }
            Err(why) => Outcome::Refused(why),
        }
    }
}

pub(crate) fn activate(e: &IUIAutomationElement) -> bool {
    unsafe {
        if let Ok(p) = e.GetCurrentPattern(UIA_SelectionItemPatternId).and_then(|p| p.cast::<IUIAutomationSelectionItemPattern>()) {
            p.Select().is_ok()
        } else if let Ok(p) = e.GetCurrentPattern(UIA_TogglePatternId).and_then(|p| p.cast::<IUIAutomationTogglePattern>()) {
            p.CurrentToggleState().is_ok_and(|s| s == ToggleState_On) || p.Toggle().is_ok()
        } else if let Ok(p) = e.GetCurrentPattern(UIA_InvokePatternId).and_then(|p| p.cast::<IUIAutomationInvokePattern>()) {
            p.Invoke().is_ok()
        } else if let Ok(p) = e.GetCurrentPattern(UIA_ExpandCollapsePatternId).and_then(|p| p.cast::<IUIAutomationExpandCollapsePattern>()) {
            p.Expand().is_ok()
        } else {
            false
        }
    }
}

