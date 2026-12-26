//! hc_t1 — benchmark task T1 replayed by script, no model: open Paint, draw a sun, save it as
//! PNG under a new name, check the pixels of the file, close our window.
//!
//! WARNING: takes the REAL mouse and keyboard for a few seconds. It stops as soon as the pointer
//! is moved by someone else or our window is no longer in front. Tools and colours are chosen
//! through UI Automation, without the mouse. Output: one JSON line per step.
//!
//! `--trap` leaves one ray out but still checks for the full sun: the result must be `fail`.
//! `--keep` keeps the PNG and prints its path.

#[cfg(windows)]
fn main() {
    use hc_hands::{from_typecheck, mouse, parse_chord, shell::*, sun, win::*, Outcome};
    use hc_uia::{check_typed, decide, json_str, win::Uia, Key, Verdict};
    use std::time::{Duration, Instant};
    use windows::core::Interface;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let mut b = [0u16; 64];
        let n = GetClassNameW(h, &mut b) as usize;
        if IsWindowVisible(h).as_bool() && String::from_utf16_lossy(&b[..n]) == "MSPaintApp" {
            (*(l.0 as *mut Vec<isize>)).push(h.0 as isize);
        }
        BOOL(1)
    }
    let paints = || {
        let mut v: Vec<isize> = Vec::new();
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
        }
        v
    };

    let args: Vec<String> = std::env::args().skip(1).collect();
    let trap = args.iter().any(|a| a == "--trap");
    let keep = args.iter().any(|a| a == "--keep");
    mouse::real_pixels();
    let uia = Uia::new().expect("UI Automation");
    let t0 = Instant::now();
    let ms = |t: Instant| t.elapsed().as_millis();
    let step = |name: &str, o: &Outcome, t: Instant| {
        println!(
            "{{\"step\":\"{name}\",\"outcome\":\"{}\",\"detail\":{},\"t_ms\":{}}}",
            o.kind(), json_str(o.detail()), ms(t)
        );
    };

    // 1. A new Paint window, never one that was already open.
    let t = Instant::now();
    let before = paints();
    let mut child = std::process::Command::new("cmd").args(["/c", "start", "", "mspaint"]).spawn().expect("start");
    let _ = child.wait();
    let mut raw = 0isize;
    if !wait_until(Duration::from_secs(12), || {
        raw = paints().into_iter().find(|w| !before.contains(w)).unwrap_or(0);
        raw != 0
    }) {
        step("open", &Outcome::SuspectedNoop("no new Paint window".into()), t);
        println!("{{\"result\":\"fail\",\"total_ms\":{}}}", ms(t0));
        std::process::exit(1);
    }
    let h = HWND(raw as *mut _);
    step("open", &Outcome::Confirmed(format!("new window, {} already open", before.len())), t);

    let home = mouse::cursor();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let path = std::env::temp_dir().join(format!("hc_bench_sun_{stamp}.png"));
    let path_s = path.to_string_lossy().to_string();

    // Paint writes "Couleur 1" with a no-break space.
    let plain = |s: String| s.replace(['\u{a0}', '\u{202f}'], " ");
    // Elements of our window that match `f(automation id, name, control type)`.
    let find = |f: &dyn Fn(&str, &str, i32) -> bool| -> Option<IUIAutomationElement> {
        unsafe {
            let root = uia.auto.ElementFromHandle(h).ok()?;
            let all = root.FindAll(TreeScope_Descendants, &uia.auto.CreateTrueCondition().ok()?).ok()?;
            (0..all.Length().ok()?).filter_map(|i| all.GetElement(i).ok()).find(|e| {
                let id = e.CurrentAutomationId().map(|s| s.to_string()).unwrap_or_default();
                let name = e.CurrentName().map(|s| plain(s.to_string())).unwrap_or_default();
                f(&id, &name, e.CurrentControlType().map(|c| c.0).unwrap_or(0))
            })
        }
    };
    let press = |e: &IUIAutomationElement| unsafe {
        if let Ok(p) = e.GetCurrentPattern(UIA_SelectionItemPatternId).and_then(|p| p.cast::<IUIAutomationSelectionItemPattern>()) {
            p.Select().is_ok()
        } else if let Ok(p) = e.GetCurrentPattern(UIA_TogglePatternId).and_then(|p| p.cast::<IUIAutomationTogglePattern>()) {
            p.CurrentToggleState().is_ok_and(|s| s == ToggleState_On) || p.Toggle().is_ok()
        } else if let Ok(p) = e.GetCurrentPattern(UIA_InvokePatternId).and_then(|p| p.cast::<IUIAutomationInvokePattern>()) {
            p.Invoke().is_ok()
        } else {
            false
        }
    };
    let name_of = |e: IUIAutomationElement| unsafe { e.CurrentName() }.map(|s| plain(s.to_string()).to_lowercase()).unwrap_or_default();
    // The canvas is named after the active tool, colour 1 after the active colour.
    let tool = || find(&|id, _, ct| id == "image" && ct == 50026).map(name_of).unwrap_or_default();
    let colour = || {
        find(&|_, n, ct| ct == 50013 && (n.starts_with("Couleur 1") || n.starts_with("Color 1") || n.starts_with("Colour 1")))
            .map(name_of)
            .unwrap_or_default()
    };
    let pick_colour = |names: [&str; 2]| -> Outcome {
        let Some(e) = find(&|_, n, ct| ct == 50007 && names.contains(&n)) else {
            return Outcome::Refused(format!("colour {} not found", names[0]));
        };
        press(&e);
        let ok = wait_until(Duration::from_millis(1500), || {
            let c = colour();
            names.iter().any(|n| c.ends_with(&n.to_lowercase()))
        });
        if ok { Outcome::Confirmed(colour()) } else { Outcome::SuspectedNoop(colour()) }
    };

    let run = || -> bool {
        // 2. Paint in front, canvas there and its place on screen stable.
        let t = Instant::now();
        let canvas = || {
            find(&|id, _, ct| id == "image" && ct == 50026)
                .and_then(|e| unsafe { e.CurrentBoundingRectangle() }.ok())
                .filter(|r| r.right - r.left > 100 && r.bottom - r.top > 100)
        };
        let mut rect: Option<RECT> = None;
        let ready = bring_front(h)
            && wait_until(Duration::from_secs(8), || {
                let a = canvas();
                std::thread::sleep(Duration::from_millis(200));
                rect = canvas();
                a.is_some() && a == rect
            });
        let Some(r) = rect.filter(|_| ready) else {
            step("canvas", &Outcome::Refused("canvas not found, or Paint not in front".into()), t);
            return false;
        };
        let (w, hh) = (r.right - r.left, r.bottom - r.top);
        let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let outer = (w.min(hh) as f64 * 0.32).min(170.0).round();
        step("canvas", &Outcome::Confirmed(format!("{w}x{hh} px")), t);

        // 3. Brush and orange, through UI Automation.
        let t = Instant::now();
        if let Some(b) = find(&|id, _, _| id == "BrushesSplitButton") {
            press(&b);
        }
        let is_brush = |n: &str| n.contains("pinceau") || n.contains("brush");
        let o = if wait_until(Duration::from_millis(1500), || is_brush(&tool())) {
            Outcome::Confirmed(tool())
        } else {
            Outcome::SuspectedNoop(tool())
        };
        step("brush", &o, t);
        if !o.is_success() {
            return false;
        }
        let t = Instant::now();
        let o = pick_colour(["Orange", "Orange"]);
        step("orange", &o, t);
        if !o.is_success() {
            return false;
        }

        // 4. The strokes, with the real mouse.
        let t = Instant::now();
        let mut strokes = sun::plan(outer);
        if trap {
            strokes.remove(2);
        }
        for (i, s) in strokes.iter().enumerate() {
            let pts: Vec<(i32, i32)> = s.iter().map(|(x, y)| (cx + x.round() as i32, cy + y.round() as i32)).collect();
            if let Err(why) = mouse::drag(h, &pts) {
                step("draw", &Outcome::Refused(format!("stroke {i}: {why}")), t);
                return false;
            }
        }
        // Only the file can confirm a drawing.
        step("draw", &Outcome::Unverifiable(format!("{} strokes sent, pixels checked after saving", strokes.len())), t);

        // 5. Yellow, fill tool, one click in the disc.
        let t = Instant::now();
        let o = pick_colour(["Jaune", "Yellow"]);
        step("yellow", &o, t);
        if !o.is_success() {
            return false;
        }
        let t = Instant::now();
        if let Some(b) = find(&|_, n, ct| ct == 50000 && ["Remplissage", "Fill"].contains(&n)) {
            press(&b);
        }
        let o = if wait_until(Duration::from_millis(1500), || !is_brush(&tool())) {
            match mouse::click(h, cx, cy) {
                Ok(()) => Outcome::Unverifiable("clicked in the disc, pixels checked after saving".into()),
                Err(why) => Outcome::Refused(why),
            }
        } else {
            Outcome::SuspectedNoop(tool())
        };
        step("fill", &o, t);
        if o.kind() != "unverifiable" {
            return false;
        }
        mouse::move_to(home.0, home.1);

        // 6. Ctrl+S, file name read back, Enter only if the policy allows it.
        let t = Instant::now();
        if foreground() != h {
            step("save_dialog", &Outcome::Refused("Paint not in front".into()), t);
            return false;
        }
        chord(&parse_chord("ctrl+s").unwrap());
        let name_field = || uia.focused().is_some_and(|e| e.role.is_text_input() && e.automation_id == "1001");
        if !wait_until(Duration::from_secs(6), || name_field()) {
            step("save_dialog", &Outcome::SuspectedNoop(format!("no file-name field (front: {})", title(foreground()))), t);
            return false;
        }
        let dialog = foreground();
        step("save_dialog", &Outcome::Confirmed(title(dialog)), t);
        let mut typed = false;
        for _ in 0..3 {
            let t = Instant::now();
            chord(&parse_chord("ctrl+a").unwrap());
            for c in path_s.chars() {
                if foreground() != dialog || !name_field() {
                    break;
                }
                let _ = type_text(&c.to_string(), Duration::from_millis(15));
            }
            wait_until(Duration::from_millis(600), || uia.focused().and_then(|e| e.value).is_some_and(|v| v == path_s));
            let got = uia.focused().and_then(|e| e.value);
            let mut o = from_typecheck(&check_typed(&path_s, Some(""), got.as_deref()));
            if o.is_success() && got.as_deref() != Some(path_s.as_str()) {
                o = Outcome::Partial(format!("field holds {got:?}"));
            }
            step("type_name", &o, t);
            if o.is_success() {
                typed = true;
                break;
            }
        }
        if !typed {
            return false;
        }
        let t = Instant::now();
        match decide(Key::Enter, uia.focused().as_ref()) {
            Verdict::Allow(why) if foreground() == dialog => {
                chord(&[0x0D]);
                step("enter_policy", &Outcome::Confirmed(format!("allow: {why}")), t);
            }
            v => {
                step("enter_policy", &Outcome::Refused(format!("{}: {}", v.kind(), v.reason())), t);
                return false;
            }
        }

        // 7. The proof: the pixels of the file.
        let t = Instant::now();
        // Do not open the file before Paint shows its name in the title: reading it while Paint
        // is still writing is the suspected cause of one lost save.
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        if !wait_until(Duration::from_secs(8), || title(h).contains(&stem)) {
            let why = format!("title {:?}, front {:?}, file there: {}", title(h), title(foreground()), path.exists());
            step("saved", &Outcome::SuspectedNoop(why), t);
            return false;
        }
        let mut pic = None;
        wait_until(Duration::from_secs(6), || {
            pic = mouse::load_picture(&path).ok();
            pic.is_some()
        });
        let o = match pic {
            None => Outcome::SuspectedNoop("no readable PNG written".into()),
            Some(p) => match sun::check(&p, outer) {
                Ok(s) => Outcome::Confirmed(s),
                Err(s) => Outcome::Partial(s),
            },
        };
        step("pixel_check", &o, t);
        o.is_success()
    };
    let ok = run();
    mouse::move_to(home.0, home.1);

    // 8. Close our window only. Unsaved (a failed run): end its process, if it is ours alone.
    let t = Instant::now();
    let mut how = "closed";
    if path.exists() {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        wait_until(Duration::from_secs(3), || title(h).contains(&name));
        close_window(h);
    }
    let pid_of = |w: isize| {
        let mut p = 0u32;
        unsafe { GetWindowThreadProcessId(HWND(w as *mut _), Some(&mut p)) };
        p
    };
    if !wait_until(Duration::from_secs(if path.exists() { 4 } else { 0 }), || !exists(h)) {
        let pid = pid_of(raw);
        if pid != 0 && before.iter().all(|&b| pid_of(b) != pid) {
            how = "process ended (unsaved drawing of ours)";
            let _ = std::process::Command::new("taskkill").args(["/f", "/pid", &pid.to_string()]).output();
        }
    }
    let closed = wait_until(Duration::from_secs(3), || !exists(h));
    let left = paints();
    let kept = before.iter().all(|b| left.contains(b));
    let o = if closed && kept {
        Outcome::Confirmed(format!("{how}, {} earlier one(s) untouched", before.len()))
    } else {
        Outcome::Partial(format!("closed: {closed}, earlier windows still there: {kept}"))
    };
    step("close", &o, t);
    if keep {
        println!("{{\"png\":{}}}", json_str(&path_s));
    } else {
        let _ = std::fs::remove_file(&path);
    }
    let pass = ok && closed && kept;
    println!(
        "{{\"result\":\"{}\",\"total_ms\":{},\"mouse_used\":true}}",
        if pass { "pass" } else { "fail" }, ms(t0)
    );
    std::process::exit(if pass { 0 } else { 1 });
}

#[cfg(not(windows))]
fn main() {
    eprintln!("hc_t1 takes the real mouse and keyboard and only runs on Windows.");
    std::process::exit(2);
}
