//! hc_focus — read-only probe. Prints JSON lines; never sends a key or a click.
//!
//!   hc_focus focus              element with the keyboard focus + verdicts for Enter and Space
//!   hc_focus fields <title>     text fields of a (background) window and their values
//!   hc_focus context            focused element + its dialog, walking up the tree only
//!   hc_focus watch <seconds>    focus every 250 ms, one line per change

#[cfg(windows)]
fn main() {
    use hc_uia::{decide, json_str, win::Uia, Key};
    use std::time::{Duration, Instant};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let uia = match Uia::new() {
        Ok(u) => u,
        Err(e) => {
            println!("{{\"error\":{}}}", json_str(&e.to_string()));
            std::process::exit(1);
        }
    };
    let focus_line = |uia: &Uia| {
        let t = Instant::now();
        let f = uia.focused();
        let us = t.elapsed().as_micros();
        let en = decide(Key::Enter, f.as_ref());
        let sp = decide(Key::Space, f.as_ref());
        format!(
            "{{\"focus\":{},\"read_us\":{},\"enter\":{{\"verdict\":\"{}\",\"why\":{}}},\"space\":{{\"verdict\":\"{}\",\"why\":{}}}}}",
            f.as_ref().map(|e| e.to_json()).unwrap_or_else(|| "null".into()),
            us,
            en.kind(),
            json_str(en.reason()),
            sp.kind(),
            json_str(sp.reason())
        )
    };
    match args.first().map(String::as_str) {
        Some("fields") => {
            let part = args.get(1).cloned().unwrap_or_default();
            let t = Instant::now();
            match uia.fields_of_window(&part) {
                None => println!("{{\"window\":null,\"query\":{}}}", json_str(&part)),
                Some((title, fields)) => {
                    let list: Vec<String> = fields.iter().map(|e| e.to_json()).collect();
                    println!(
                        "{{\"window\":{},\"read_us\":{},\"fields\":[{}]}}",
                        json_str(&title),
                        t.elapsed().as_micros(),
                        list.join(",")
                    );
                }
            }
        }
        Some("context") => {
            let t = Instant::now();
            let c = uia.focus_context();
            let us = t.elapsed().as_micros();
            match c {
                None => println!("{{\"focus\":null,\"read_us\":{}}}", us),
                Some((e, d)) => println!(
                    "{{\"focus\":{},\"dialog\":{},\"read_us\":{},\"enter\":\"{}\"}}",
                    e.to_json(),
                    d.map(|x| json_str(&x)).unwrap_or_else(|| "null".into()),
                    us,
                    decide(Key::Enter, Some(&e)).kind()
                ),
            }
        }
        Some("watch") => {
            let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(10);
            let end = Instant::now() + Duration::from_secs(secs);
            let mut last = String::new();
            while Instant::now() < end {
                let f = uia.focused().map(|e| format!("{}|{}|{}", e.name, e.role.name(), e.automation_id));
                let key = f.unwrap_or_default();
                if key != last {
                    println!("{}", focus_line(&uia));
                    last = key;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
        _ => println!("{}", focus_line(&uia)),
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("hc_focus reads UI Automation and only runs on Windows; the policy is tested with `cargo test`.");
    std::process::exit(2);
}
