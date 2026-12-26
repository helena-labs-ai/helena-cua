//! hc_t2 — benchmark task T2 replayed by script, no model: open Notepad, type a line,
//! save it under a new name, check the file on disk, close the tab.
//!
//! WARNING: sends REAL keyboard input (never the mouse). Every key goes only to a window that
//! was checked to be in front; every Enter goes through `hc_uia::decide`; every typed text is
//! read back. Output: one JSON line per step.

#[cfg(windows)]
fn main() {
    use hc_hands::{from_typecheck, parse_chord, win::*, Outcome};
    use hc_uia::{check_typed, decide, json_str, win::Uia, Key, Verdict};
    use std::time::{Duration, Instant};

    const TEXT: &str = "helena-cua bench ok";
    let args: Vec<String> = std::env::args().skip(1).collect();
    let uia = Uia::new().expect("UI Automation");
    // Empty our own text from a Notepad tab, then close that tab. Sends keys only if the tab
    // is in front AND its text contains `mark`; checks the field is empty before Ctrl+W.
    let clean = |h: windows::Win32::Foundation::HWND, mark: &str| -> Outcome {
        if !bring_front(h) {
            return Outcome::Refused("tab not in front".into());
        }
        let ours = uia.focused().and_then(|e| e.value).is_some_and(|v| !mark.is_empty() && v.contains(mark));
        if !ours {
            return Outcome::Refused("focused text is not ours, nothing sent".into());
        }
        chord(&[0x11, 0x41]);
        chord(&[0x08]);
        let empty = wait_until(Duration::from_secs(2), || {
            uia.focused().and_then(|e| e.value).is_some_and(|v| v.trim().is_empty())
        });
        if !empty || foreground() != h {
            return Outcome::Partial("could not empty the tab".into());
        }
        let before = title(h);
        chord(&[0x11, 0x57]);
        if wait_until(Duration::from_secs(3), || title(h) != before) {
            Outcome::Confirmed(format!("tab emptied and closed (was {before:?})"))
        } else {
            Outcome::SuspectedNoop("Ctrl+W sent, title unchanged".into())
        }
    };
    // Type one character at a time and read the field back after each one. A wrong character
    // (Notepad sometimes reads a key late) is erased with Backspace and typed again, slower.
    // Only ever erases a character it typed itself and has just seen wrong.
    let norm = |v: String| v.replace("\r\n", "\n").replace('\r', "\n");
    let type_verified = |h: windows::Win32::Foundation::HWND, text: &str, gap: Duration| -> (bool, u32) {
        let base = uia.focused().and_then(|e| e.value).map(norm).unwrap_or_default();
        let mut want = base.clone();
        let mut fixes = 0u32;
        for c in text.chars() {
            want.push(c);
            let mut ok = false;
            for attempt in 0..4u32 {
                if foreground() != h {
                    return (false, fixes);
                }
                let _ = type_text(&c.to_string(), gap * (attempt + 1));
                ok = wait_until(Duration::from_millis(250), || {
                    uia.focused().and_then(|e| e.value).map(norm).is_some_and(|v| v == want)
                });
                if ok {
                    break;
                }
                let now = uia.focused().and_then(|e| e.value).map(norm).unwrap_or_default();
                let prefix: String = want.chars().take(want.chars().count() - 1).collect();
                // Exactly one wrong character after what we expect: erase it and retry.
                if now.starts_with(&prefix) && now.chars().count() == want.chars().count() {
                    fixes += 1;
                    chord(&[0x08]);
                    let _ = wait_until(Duration::from_millis(250), || {
                        uia.focused().and_then(|e| e.value).map(norm).is_some_and(|v| v == prefix)
                    });
                } else if now.chars().count() == want.chars().count() && now.to_lowercase() == want.to_lowercase() {
                    // The app rewrote earlier text (seen: "bench " -> "Bench ", an autocorrect
                    // on Space). One Ctrl+Z undoes the correction; the read-back decides.
                    fixes += 1;
                    chord(&[0x11, 0x5A]);
                    ok = wait_until(Duration::from_millis(300), || {
                        uia.focused().and_then(|e| e.value).map(norm).is_some_and(|v| v == want)
                    });
                    if ok {
                        break;
                    }
                    return (false, fixes);
                } else if now == prefix {
                    continue; // key not read yet or lost: send it again
                } else {
                    return (false, fixes);
                }
            }
            if !ok {
                return (false, fixes);
            }
        }
        (true, fixes)
    };
    if args.first().map(String::as_str) == Some("clean") {
        let part = args.get(1).cloned().unwrap_or_default();
        let o = match hc_uia::win::find_window(&part) {
            Some((h, _)) if !part.is_empty() => clean(h, args.get(2).unwrap_or(&part)),
            _ => Outcome::Refused("window not found".into()),
        };
        println!("{{\"step\":\"clean\",\"outcome\":\"{}\",\"detail\":{}}}", o.kind(), json_str(o.detail()));
        return;
    }
    let gap = Duration::from_millis(args.first().and_then(|s| s.parse().ok()).unwrap_or(30));
    let t0 = Instant::now();
    let ms = |t: Instant| t.elapsed().as_millis();
    let step = |name: &str, o: &Outcome, t: Instant| {
        println!(
            "{{\"step\":{},\"outcome\":\"{}\",\"detail\":{},\"t_ms\":{}}}",
            json_str(name), o.kind(), json_str(o.detail()), ms(t)
        );
    };
    let stop = |name: &str, o: Outcome| {
        step(name, &o, t0);
        println!("{{\"result\":\"fail\",\"total_ms\":{}}}", ms(t0));
        std::process::exit(1);
    };
    let is_notepad = |t: &str| t.contains("Bloc-notes") || t.contains("Notepad");

    // 1. Open a fresh Notepad; wait for an *empty* text area in front.
    // Detached from our stdio, or the caller waits for Notepad to exit.
    use std::process::Stdio;
    let launch = || {
        let _ = std::process::Command::new("notepad.exe")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    };
    launch();
    // A new Notepad does not always come to the front: find the untitled window and bring it.
    // When it was not running, it may restore an old file instead of an untitled tab: launching
    // it once more then adds the untitled one.
    let untitled = || {
        ["Sans titre", "Untitled"].iter().any(|p| {
            hc_uia::win::find_window(p).is_some_and(|(h, t)| is_notepad(&t) && bring_front(h))
        })
    };
    let found = wait_until(Duration::from_secs(4), untitled) || {
        launch();
        wait_until(Duration::from_secs(6), untitled)
    };
    if !found {
        stop("open", Outcome::Refused(format!("no untitled Notepad came to the front (front: {})", title(foreground()))));
    }
    let ok = wait_until(Duration::from_secs(4), || {
        is_notepad(&title(foreground()))
            && uia.focused().is_some_and(|e| {
                e.role.is_text_input() && e.value.as_deref().is_some_and(|v| v.trim().is_empty())
            })
    });
    if !ok {
        stop("open", Outcome::Refused(format!("no empty Notepad in front (front: {})", title(foreground()))));
    }
    let np = foreground();
    step("open", &Outcome::Confirmed(title(np)), t0);

    // 2. Type the text, then read it back.
    let before = uia.focused().and_then(|e| e.value);
    let t = Instant::now();
    if foreground() != np {
        stop("type_text", Outcome::Refused("Notepad left the foreground".into()));
    }
    let (_, fixes) = type_verified(np, TEXT, gap);
    println!("{{\"step\":\"type_fixes\",\"count\":{fixes}}}");
    std::thread::sleep(Duration::from_millis(80));
    let after = uia.focused().and_then(|e| e.value);
    let o = from_typecheck(&check_typed(TEXT, before.as_deref(), after.as_deref()));
    step("type_text", &o, t);
    if !o.is_success() {
        // Leave nothing behind: empty and close the tab we opened.
        let c = clean(np, "helena-cua");
        step("cleanup", &c, t0);
        stop("type_text", o);
    }

    // 3. Ctrl+S, wait for the file-name field of the save dialog.
    let t = Instant::now();
    if !bring_front(np) {
        stop("save_dialog", Outcome::Refused("Notepad not in front".into()));
    }
    chord(&parse_chord("ctrl+s").unwrap());
    let is_name_field = |e: &hc_uia::Element| {
        e.role.is_text_input()
            && (e.automation_id == "1001"
                || hc_uia::words(&e.name).iter().any(|w| w == "fichier" || w == "file"))
    };
    if !wait_until(Duration::from_secs(6), || uia.focused().is_some_and(|e| is_name_field(&e))) {
        stop("save_dialog", Outcome::SuspectedNoop(format!("no file-name field (front: {})", title(foreground()))));
    }
    let dialog = foreground();
    step("save_dialog", &Outcome::Confirmed(title(dialog)), t);

    // 4. Type the file name (keyboard, not set_value: a save dialog may ignore set_value).
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let path = std::env::temp_dir().join(format!("hc_t2_{stamp}.txt"));
    let path_s = path.to_string_lossy().to_string();
    let t = Instant::now();
    chord(&parse_chord("ctrl+a").unwrap());
    let before = uia.focused().and_then(|e| e.value);
    type_text(&path_s, gap).expect("plain path");
    std::thread::sleep(Duration::from_millis(80));
    let focus = uia.focused();
    let o = from_typecheck(&check_typed(&path_s, before.as_deref(), focus.as_ref().and_then(|e| e.value.as_deref())));
    step("type_name", &o, t);
    if !o.is_success() {
        stop("type_name", o);
    }

    // 5. Enter only if the policy allows it on what has the focus right now.
    let t = Instant::now();
    match decide(Key::Enter, focus.as_ref()) {
        Verdict::Allow(why) => {
            if foreground() != dialog {
                stop("enter", Outcome::Refused("dialog left the foreground".into()));
            }
            chord(&[0x0D]);
            step("enter_policy", &Outcome::Confirmed(format!("allow: {why}")), t);
        }
        v => stop("enter", Outcome::Refused(format!("{}: {}", v.kind(), v.reason()))),
    }

    // 6. The proof is the file on disk, not the dialog closing.
    let t = Instant::now();
    let good = wait_until(Duration::from_secs(6), || {
        std::fs::read_to_string(&path)
            .map(|s| s.trim_start_matches('\u{feff}').trim_end() == TEXT)
            .unwrap_or(false)
    });
    let o = if good {
        Outcome::Confirmed(format!("file holds {TEXT:?}"))
    } else if path.exists() {
        Outcome::Partial(format!("file holds {:?}", std::fs::read_to_string(&path).unwrap_or_default()))
    } else {
        Outcome::SuspectedNoop("no file written".into())
    };
    step("file_check", &o, t);

    // 7. Close our tab (Ctrl+W) only if Notepad shows our file in front.
    let t = Instant::now();
    let name = path.file_stem().unwrap().to_string_lossy().to_string();
    let shown = wait_until(Duration::from_secs(3), || title(foreground()).contains(&name));
    let closed = if shown {
        chord(&parse_chord("ctrl+w").unwrap());
        wait_until(Duration::from_secs(3), || hc_uia::win::find_window(&name).is_none())
    } else {
        false
    };
    let oc = if closed {
        Outcome::Confirmed("tab closed, no window shows the file".into())
    } else if shown {
        Outcome::SuspectedNoop("Ctrl+W sent, window still there".into())
    } else {
        Outcome::Refused(format!("our file is not in front ({}), nothing sent", title(foreground())))
    };
    step("close", &oc, t);
    let _ = std::fs::remove_file(&path);
    println!(
        "{{\"result\":\"{}\",\"total_ms\":{},\"gap_ms\":{},\"mouse_used\":false}}",
        if o.is_success() && oc.is_success() { "pass" } else { "fail" },
        ms(t0),
        gap.as_millis()
    );
}

#[cfg(not(windows))]
fn main() {
    eprintln!("hc_t2 sends real keyboard input and only runs on Windows.");
    std::process::exit(2);
}
