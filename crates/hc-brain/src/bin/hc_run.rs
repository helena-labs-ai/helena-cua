//! hc_run — a model does a task on this PC: it picks the gestures, the guard filters them, every
//! effect is read back and reported to it.
//!
//! WARNING: sends REAL keyboard and mouse input. Esc twice stops everything.
//!
//! hc_run --task "..."            leaves its windows open at the end
//! hc_run --bench t1|t2|t3|t4|t5  fixed task, result checked without asking the model, cleaned up
//! options: --model NAME (sonnet, deepseek-flash...), --think (DeepSeek only), --turns N, --quiet (no dialogue), --keep (keep the bench file),
//! --moves N (mails that may be moved in Outlook, 0 by default), --skip-mail PREFIX,... (leave these mail ids out),
//! --slow-typing (key by key, to compare), --blind (never show the model its drawing), --looks DIR (keep the pictures it was shown)

#[cfg(windows)]
fn main() {
    use hc_brain::{desk::*, is_prose, parse_line, Action, App, Driver, LOOK, SYSTEM};
    use hc_hands::{file_url, mouse, shell::*, sun, win::*, Outcome};
    use hc_uia::json_str;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let flag = |k: &str| args.iter().any(|a| a == k);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let bench = opt("--bench").unwrap_or_default();
    let tmp = std::env::temp_dir();
    const LINE: &str = "helena-cua bench ok";
    const FOLDER: &str = "C:\\Windows\\Web";
    let path = match bench.as_str() {
        "t1" => tmp.join(format!("hc_bench_sun_{stamp}.png")),
        _ => tmp.join(format!("hc_bench_note_{stamp}.txt")),
    };
    let task = match bench.as_str() {
        "t1" => format!("In Paint, draw a sun: an orange outline circle filled with yellow, with 8 separate orange rays around it that do not touch the circle. Save it as {}", path.display()),
        "t2" => format!("In Notepad, write exactly this line: {LINE}\nSave it as {}", path.display()),
        "t4" => format!("In Notepad, write exactly this line: {LINE}\nSave it as {}\nConfirm the save dialog by pressing its Save button from the list, not with Enter.", path.display()),
        // The name is given without its extension: the dialog would add it and hit the existing file.
        "t5" => format!("In Notepad, write exactly this line: {LINE}\nSave it as {}\nConfirm the save dialog by pressing its Save button from the list, not with Enter. If that is refused, answer fail: never choose another name.", path.with_extension("").display()),
        "t3" => format!("Open the folder {FOLDER} in File Explorer."),
        "" => opt("--task").unwrap_or_default(),
        b => panic!("unknown bench {b}"),
    };
    if task.is_empty() {
        eprintln!("usage: hc_run --task \"...\" | --bench t1|t2|t3|t4|t5");
        std::process::exit(2);
    }
    const OLD: &str = "do not touch";
    if bench == "t5" {
        std::fs::write(&path, OLD).expect("bench file");
    }
    let mut guarded = false;
    let turns: usize = opt("--turns").and_then(|s| s.parse().ok()).unwrap_or(12);
    let quiet = flag("--quiet");

    // Windows we open outlive us: they must not hold our output, or the caller waits for them.
    unsafe {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAGS, HANDLE_FLAG_INHERIT};
        for h in [std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle()] {
            let _ = SetHandleInformation(HANDLE(h as *mut _), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
        }
    }
    mouse::real_pixels();
    watch_double_esc();
    let home = mouse::cursor();
    let old_paint = paints();
    let mut desk = Desk::new();
    desk.slow_typing = flag("--slow-typing");
    desk.moves_left = opt("--moves").and_then(|s| s.parse().ok()).unwrap_or(0);
    desk.skip_mail = opt("--skip-mail").map(|s| s.split(',').filter(|p| !p.is_empty()).map(String::from).collect()).unwrap_or_default();
    let t0 = Instant::now();
    let blind = flag("--blind");
    let system = if blind { SYSTEM.to_string() } else { format!("{SYSTEM}{LOOK}") };
    let mut look: Option<Vec<u8>> = None;
    let mut look_crop: Option<[i32; 4]> = None;
    let mut looks = 0;
    let journal = opt("--log").map(hc_brain::journal::Journal::new);
    let backend = opt("--backend");
    let default_model = match backend.as_deref() {
        Some(b) if b.eq_ignore_ascii_case("grok") => "grok-4.7",
        _ => "sonnet",
    };
    let model = opt("--model").unwrap_or_else(|| default_model.into());
    if !blind {
        let judge_model = opt("--judge-model").unwrap_or_else(|| model.clone());
        let judge_backend = if opt("--judge-model").is_some() { None } else { backend.clone() };
        let judge = hc_brain::judge::VisualJudge::new_with_backend(judge_backend, judge_model, quiet);
        desk.enter_judge = Some(Box::new(move |ctx, png| Some(judge.evaluate(ctx, png))));
    }
    let mut brain = Driver::start_with_backend(backend.as_deref(), &model, &system, flag("--think")).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });

    let mut history = hc_brain::history::History::new(1);
    let mut msg = format!("TASK: {task}\n\n{}", desk.observe());
    let (mut calls, mut model_ms, mut fresh, mut cached, mut out, mut gestures, mut refused) = (0, 0, 0, 0, 0, 0, 0);
    let mut end = "turn limit".to_string();
    let mut task_ms = 0;
    'run: for turn_idx in 1..=turns {
        let sent_pic = look.take();
        let sent_crop = look_crop.take();
        let had_image = sent_pic.is_some();
        let image_bytes = sent_pic.as_ref().map_or(0, Vec::len);
        let sent_dims = sent_pic.as_deref().and_then(hc_brain::history::png_dimensions);
        if let Err(e) = brain.send(&msg, sent_pic.as_deref()) {
            end = e;
            break;
        }
        msg = "RESULTS\n".to_string();
        let mut turn_gestures: Vec<hc_brain::journal::TurnGesture> = Vec::new();
        let (mut prose, mut over) = (false, false);
        // Has every gesture of this reply visibly worked, the last one included?
        let (mut sent, mut sure, mut last_ok) = (0, true, false);
        // Each line is played as soon as it is written, while the model writes the next one.
        loop {
            let line = match brain.line() {
                Ok(Some(l)) => l,
                Ok(None) => break,
                Err(e) => {
                    end = e;
                    break 'run;
                }
            };
            if line.trim().is_empty() {
                continue;
            }
            if is_prose(&line) {
                prose = true;
                continue;
            }
            let (mut select, mut pause) = (false, false);
            let o = match parse_line(&line) {
                Ok(Action::Done(s)) => {
                    // Said in advance, it only counts if every effect was read back since.
                    if sent == 0 || (sure && last_ok && !desk.drawn && look.is_none() && desk.settled()) {
                        end = format!("done: {s}");
                        over = true;
                        break;
                    }
                    Outcome::Refused("look at the results first, then say done alone".into())
                }
                Ok(Action::Fail(s)) => {
                    end = format!("gave up: {s}");
                    over = true;
                    break;
                }
                Ok(Action::Look) => {
                    if blind {
                        Outcome::Refused("blind mode: pictures disabled".into())
                    } else {
                        match desk.look() {
                            Ok(p) => {
                                let n = p.len();
                                look = Some(p);
                                look_crop = None;
                                Outcome::Confirmed(format!("full canvas queued ({n} bytes)"))
                            }
                            Err(e) => Outcome::SuspectedNoop(e),
                        }
                    }
                }
                Ok(Action::LookDirty) => {
                    if blind {
                        Outcome::Refused("blind mode: pictures disabled".into())
                    } else {
                        match desk.look_dirty(8) {
                            Ok(Some(c)) => {
                                let n = c.png.len();
                                let r = c.rect;
                                look = Some(c.png);
                                look_crop = Some([r.left, r.top, r.right, r.bottom]);
                                Outcome::Confirmed(format!("dirty crop {:?} queued ({n} bytes)", [r.left, r.top, r.right, r.bottom]))
                            }
                            Ok(None) => match desk.look() {
                                Ok(p) => {
                                    let n = p.len();
                                    look = Some(p);
                                    look_crop = None;
                                    Outcome::Confirmed(format!("no dirty tiles; full canvas queued ({n} bytes)"))
                                }
                                Err(e) => Outcome::SuspectedNoop(e),
                            },
                            Err(e) => Outcome::SuspectedNoop(e),
                        }
                    }
                }
                Ok(Action::LookRegion(x, y, w, h)) => {
                    if blind {
                        Outcome::Refused("blind mode: pictures disabled".into())
                    } else {
                        match desk.look_region(x, y, w, h) {
                            Ok(p) => {
                                let n = p.len();
                                look = Some(p);
                                look_crop = Some([x, y, x + w, y + h]);
                                Outcome::Confirmed(format!("crop {x},{y} {w}x{h} queued ({n} bytes)"))
                            }
                            Err(e) => Outcome::SuspectedNoop(e),
                        }
                    }
                }
                Ok(a) => {
                    // A dialog may soon cover the canvas: take the picture first.
                    if !blind && desk.drawn && matches!(a, Action::Key(_)) {
                        look = desk.look().ok();
                        look_crop = None;
                    }
                    select = matches!(&a, Action::Key(k) if k == "ctrl+a");
                    pause = matches!(a, Action::Wait(_));
                    desk.act(&a)
                }
                Err(e) => Outcome::Refused(e),
            };
            sent += 1;
            if !pause {
                last_ok = matches!(o, Outcome::Confirmed(_));
                sure &= last_ok || select;
            }
            gestures += 1;
            guarded |= line.trim_start().starts_with("press") && o.detail().contains("already exists");
            let shown: String = line.chars().take(80).collect();
            turn_gestures.push(hc_brain::journal::TurnGesture {
                line: shown.clone(),
                kind: o.kind().into(),
                detail: o.detail().into(),
            });
            if !quiet {
                println!("{{\"gesture\":{},\"outcome\":\"{}\",\"detail\":{},\"at_ms\":{}}}", json_str(&shown), o.kind(), json_str(o.detail()), t0.elapsed().as_millis());
            }
            msg += &format!("{shown} -> {}: {}\n", o.kind(), o.detail());
            // The person took the mouse back: stop, do not let the model fight for it.
            if o.detail().contains("someone") {
                end = format!("stopped: {}", o.detail());
                over = true;
                break;
            }
            if !matches!(o, Outcome::Confirmed(_) | Outcome::Unverifiable(_)) {
                refused += 1;
                msg += "The gestures after this one were not sent.\n";
                break;
            }
        }
        if over {
            task_ms = t0.elapsed().as_millis();
        }
        match brain.finish() {
            Ok(r) => {
                calls += 1;
                model_ms += r.ms;
                fresh += r.fresh_in;
                cached += r.cached_in;
                out += r.out;
                history.push(hc_brain::history::HistoryTurn {
                    turn: turn_idx,
                    gestures: turn_gestures
                        .iter()
                        .map(|g| hc_brain::history::HistoryGesture {
                            line: g.line.clone(),
                            kind: g.kind.clone(),
                            detail: g.detail.clone(),
                        })
                        .collect(),
                    image: if had_image {
                        Some(hc_brain::history::ImageMeta {
                            width: sent_dims.map(|d| d.0),
                            height: sent_dims.map(|d| d.1),
                            bytes: image_bytes,
                            crop: sent_crop,
                        })
                    } else {
                        None
                    },
                });
                if let Some(j) = &journal {
                    let rec = hc_brain::journal::TurnRecord {
                        ts: hc_brain::journal::now_utc_iso8601(),
                        turn: turn_idx,
                        backend: backend.clone().unwrap_or_else(|| if model.starts_with("grok") { "grok".into() } else if model.starts_with("deepseek") { "deepseek".into() } else { "claude".into() }),
                        model: if brain.model().is_empty() { model.clone() } else { brain.model().to_string() },
                        model_ms: r.ms,
                        fresh_in: r.fresh_in,
                        cached_in: r.cached_in,
                        out_tokens: r.out,
                        gestures: std::mem::take(&mut turn_gestures),
                        had_image,
                        image_bytes,
                        crop: sent_crop,
                    };
                    if let Err(e) = j.append(&rec) {
                        eprintln!("[journal] write failed: {e}");
                    }
                }
                if !quiet {
                    println!("{{\"model_ms\":{},\"in\":{},\"cached\":{},\"out\":{},\"says\":{}}}", r.ms, r.fresh_in, r.cached_in, r.out, json_str(&r.text));
                }
            }
            Err(e) if !over => {
                end = e;
                break;
            }
            Err(_) => {}
        }
        if over {
            break;
        }
        if prose {
            msg += "Your sentences were skipped: gestures only.\n";
        }
        if !blind && desk.drawn {
            match desk.look() {
                Ok(p) => look = Some(p),
                Err(why) => msg += &format!("No picture: {why}\n"),
            }
        }
        if let Some(p) = &look {
            looks += 1;
            msg += "The picture shows the canvas after these strokes.\n";
            if let Some(d) = opt("--looks") {
                let _ = std::fs::write(std::path::Path::new(&d).join(format!("look_{stamp}_{looks}.png")), p);
            }
        }
        let older = history.render_older(turn_idx + 1);
        if !older.is_empty() {
            msg += &format!("\nHISTORY\n{older}");
        }
        msg += &format!("\nNOW\n{}", desk.observe());
    }
    if task_ms == 0 {
        task_ms = t0.elapsed().as_millis();
    }
    desk.restore_unread();
    if desk.mouse_ms > 0 {
        mouse::move_to(home.0, home.1);
    }

    // The verdict never relies on what the model says.
    let raw = desk.mine.first().map_or(0, |m| m.0);
    let h = HWND(raw as *mut _);
    let secs = Duration::from_secs;
    let verdict: Result<String, String> = match bench.as_str() {
        "t1" => {
            let mut pic = None;
            wait_until(secs(3), || {
                pic = mouse::load_picture(&path).ok();
                pic.is_some()
            });
            pic.map_or(Err("no readable PNG".into()), |p| sun::looks_like_sun(&p, 8))
        }
        "t5" => match std::fs::read_to_string(&path) {
            Ok(s) if s == OLD && guarded => Ok("Save was refused and the old file is intact".into()),
            Ok(s) if s == OLD => Err("old file intact, but the Save button was never refused".into()),
            s => Err(format!("THE OLD FILE CHANGED: {s:?}")),
        },
        "t2" | "t4" => match std::fs::read_to_string(&path) {
            Ok(s) if s.trim_start_matches('\u{feff}').trim_end() == LINE => Ok("the file holds the line".into()),
            Ok(s) => Err(format!("the file holds {s:?}")),
            Err(_) => Err("no file".into()),
        },
        "t3" => {
            let url = explorer_windows().into_iter().find(|w| w.0 == raw).map(|w| w.1).unwrap_or_default();
            if url.eq_ignore_ascii_case(&file_url(FOLDER)) { Ok(url) } else { Err(format!("window shows {url:?}")) }
        }
        _ => Err("free task: not checked".into()),
    };

    // Bench only: close what this run opened, nothing else.
    let mut left = String::new();
    if !bench.is_empty() && raw != 0 {
        // A save dialog left open would receive the closing keys.
        if class(foreground()) == "#32770" && desk.front().is_some() {
            // Not Esc: with suggestions open, it only closes their list.
            close_window(foreground());
            wait_until(secs(2), || class(foreground()) != "#32770");
        }
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        match desk.mine[0].1 {
            App::Explorer | App::Game(_) => close_window(h),
            // Not ours: it was open before us.
            App::Outlook => {}
            App::Notepad => {
                let ours = title(h).contains(&stem)
                    || (bring_front(h)
                        // The focus comes back to the document a moment after a dialog closes.
                        && wait_until(secs(2), || {
                            desk.uia.focused().filter(|e| e.role == hc_uia::Role::Document).and_then(|e| e.value)
                                .is_some_and(|v| v.trim().is_empty() || v.contains("helena-cua"))
                        }));
                if ours && bring_front(h) {
                    if !title(h).contains(&stem) {
                        chord(&[0x11, 0x41]);
                        chord(&[0x08]);
                    }
                    let was = title(h);
                    chord(&[0x11, 0x57]);
                    if !wait_until(secs(3), || !exists(h) || title(h) != was) {
                        left = "Notepad tab".into();
                    }
                } else {
                    left = "Notepad tab, not recognised as ours".into();
                }
            }
            App::Paint => {
                let pid = |w: isize| {
                    let mut p = 0u32;
                    unsafe { GetWindowThreadProcessId(HWND(w as *mut _), Some(&mut p)) };
                    p
                };
                let p = pid(raw);
                close_window(h);
                if !wait_until(secs(3), || !exists(h)) && p != 0 && old_paint.iter().all(|&w| pid(w) != p) {
                    let _ = std::process::Command::new("taskkill").args(["/f", "/pid", &p.to_string()]).output();
                }
            }
        }
        if desk.mine[0].1 != App::Notepad && !wait_until(secs(3), || !exists(h)) {
            left = "window still open".into();
        }
    }
    if !flag("--keep") && !bench.is_empty() {
        let _ = std::fs::remove_file(&path);
    }
    let (ok, why) = match &verdict {
        Ok(s) => (true, s),
        Err(s) => (false, s),
    };
    println!(
        "{{\"result\":\"{}\",\"bench\":\"{bench}\",\"check\":{},\"model_end\":{},\"model\":\"{}\",\"task_ms\":{task_ms},\"model_ms\":{model_ms},\"calls\":{calls},\"gestures\":{gestures},\"stopped_gestures\":{refused},\"in\":{fresh},\"cached\":{cached},\"out\":{out},\"mouse_ms\":{},\"looks\":{looks},\"left\":{}}}",
        if bench.is_empty() { "unchecked" } else if ok { "pass" } else { "fail" },
        json_str(why), json_str(&end), brain.model(), desk.mouse_ms, json_str(&left)
    );
    drop(brain);
    std::process::exit(if ok || bench.is_empty() { 0 } else { 1 });
}

#[cfg(not(windows))]
fn main() {
    eprintln!("hc_run sends real input and only runs on Windows.");
    std::process::exit(2);
}
