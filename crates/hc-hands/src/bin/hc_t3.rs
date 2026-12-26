//! hc_t3 — benchmark task T3 replayed by script, no model: open a given folder in File
//! Explorer, check which folder the window really shows, close that window.
//!
//! WARNING: sends REAL keyboard input (never the mouse). Only the window this run opened is
//! typed into or closed; Explorer windows that were already there are left alone.
//!
//! Usage: `hc_t3 [folder] [expected folder]`. A different expected folder is the negative
//! control: the run must then report `fail`.

#[cfg(windows)]
fn main() {
    use hc_hands::{file_url, from_typecheck, parse_chord, shell::*, win::*, Outcome};
    use hc_uia::{check_typed, decide, json_str, win::Uia, Key, Verdict};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::HWND;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = args.first().cloned().unwrap_or_else(|| r"C:\Windows\Web".into());
    let expected = args.get(1).cloned().unwrap_or_else(|| folder.clone());
    if !std::path::Path::new(&folder).is_dir() {
        println!("{{\"result\":\"fail\",\"detail\":\"not a folder\"}}");
        std::process::exit(2);
    }
    let uia = Uia::new().expect("UI Automation");
    let t0 = Instant::now();
    let ms = |t: Instant| t.elapsed().as_millis();
    let step = |name: &str, o: &Outcome, t: Instant| {
        println!(
            "{{\"step\":{},\"outcome\":\"{}\",\"detail\":{},\"t_ms\":{}}}",
            json_str(name), o.kind(), json_str(o.detail()), ms(t)
        );
    };

    // 1. Open a new Explorer window: ours is the handle that was not there before.
    let before: Vec<isize> = explorer_windows().iter().map(|w| w.0).collect();
    let _ = Command::new("explorer.exe")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let mut ours = None;
    wait_until(Duration::from_secs(10), || {
        ours = explorer_windows().iter().map(|w| w.0).find(|h| !before.contains(h));
        ours.is_some()
    });
    let Some(raw) = ours else {
        step("open", &Outcome::SuspectedNoop("no new Explorer window".into()), t0);
        println!("{{\"result\":\"fail\",\"total_ms\":{}}}", ms(t0));
        std::process::exit(1);
    };
    let h = HWND(raw as *mut core::ffi::c_void);

    let run = || -> bool {
        if !bring_front(h) {
            step("open", &Outcome::Refused(format!("our window is not in front (front: {})", title(foreground()))), t0);
            return false;
        }
        step("open", &Outcome::Confirmed(format!("new window {:?}", title(h))), t0);

        // 2-3. Ctrl+L, wait for a *stable* focus in the address bar, type the folder, read it
        // back. A window still loading can take the focus back (seen once in five runs), so the
        // focus is re-checked before every character and the pair is retried. Enter has not been
        // sent yet: retrying is harmless.
        let in_field = || foreground() == h && uia.focused().is_some_and(|e| e.role.is_text_input() && !e.read_only);
        let mut focus = None;
        let mut typed = false;
        for attempt in 1..=4 {
            let t = Instant::now();
            if foreground() != h {
                step("address_bar", &Outcome::Refused("our window left the foreground".into()), t);
                return false;
            }
            chord(&parse_chord("ctrl+l").unwrap());
            let got = wait_until(Duration::from_millis(1200), in_field);
            let hold = Instant::now();
            let mut stable = got;
            while stable && hold.elapsed() < Duration::from_millis(250) {
                std::thread::sleep(Duration::from_millis(25));
                stable = in_field();
            }
            if !stable {
                step("address_bar", &Outcome::SuspectedNoop(format!("try {attempt}: focus {}", if got { "lost" } else { "not taken" })), t);
                continue;
            }
            step("address_bar", &Outcome::Confirmed(format!("try {attempt}: text field focused and stable")), t);

            let t = Instant::now();
            chord(&parse_chord("ctrl+a").unwrap());
            for c in folder.chars() {
                if !in_field() {
                    break;
                }
                let _ = type_text(&c.to_string(), Duration::from_millis(20));
            }
            wait_until(Duration::from_millis(600), || {
                uia.focused().and_then(|e| e.value).is_some_and(|v| v == folder)
            });
            focus = uia.focused();
            let o = from_typecheck(&check_typed(&folder, Some(""), focus.as_ref().and_then(|e| e.value.as_deref())));
            step("type_path", &o, t);
            if o.is_success() {
                typed = true;
                break;
            }
        }
        if !typed {
            return false;
        }

        // 4. Enter, only if the policy allows it on what has the focus right now.
        let t = Instant::now();
        match decide(Key::Enter, focus.as_ref()) {
            Verdict::Allow(why) if foreground() == h => {
                chord(&[0x0D]);
                step("enter_policy", &Outcome::Confirmed(format!("allow: {why}")), t);
            }
            v => {
                step("enter_policy", &Outcome::Refused(format!("{}: {}", v.kind(), v.reason())), t);
                return false;
            }
        }

        // 5. The proof is the folder the shell reports for this window, not its title.
        let t = Instant::now();
        let want = file_url(&expected);
        let mut got = String::new();
        let good = wait_until(Duration::from_secs(5), || {
            got = explorer_windows().into_iter().find(|w| w.0 == raw).map(|w| w.1).unwrap_or_default();
            got.eq_ignore_ascii_case(&want)
        });
        let o = if good {
            Outcome::Confirmed(format!("window shows {got}"))
        } else {
            Outcome::Partial(format!("window shows {got:?}, wanted {want}"))
        };
        step("folder_check", &o, t);
        good
    };
    let ok = run();

    // 6. Close our window only, whatever happened above.
    let t = Instant::now();
    close_window(h);
    let closed = wait_until(Duration::from_secs(3), || !exists(h));
    let left: Vec<isize> = explorer_windows().iter().map(|w| w.0).collect();
    let kept = before.iter().all(|b| left.contains(b));
    let o = if closed && kept {
        Outcome::Confirmed(format!("our window closed, {} earlier one(s) untouched", before.len()))
    } else {
        Outcome::Partial(format!("closed: {closed}, earlier windows still there: {kept}"))
    };
    step("close", &o, t);
    println!(
        "{{\"result\":\"{}\",\"total_ms\":{},\"mouse_used\":false}}",
        if ok && closed { "pass" } else { "fail" }, ms(t0)
    );
    std::process::exit(if ok && closed { 0 } else { 1 });
}

#[cfg(not(windows))]
fn main() {
    eprintln!("hc_t3 sends real keyboard input and only runs on Windows.");
    std::process::exit(2);
}
