//! helena-cua probe J1: DXGI Desktop Duplication + GetFrameDirtyRects while a stroke is drawn in Paint.
//!
//! WARNING: this probe sends REAL mouse and keyboard input (one horizontal stroke, then Ctrl+Z).
//! It refuses to send anything unless Paint is the foreground window. Leave the mouse alone
//! for ~5 seconds while it runs. Measurements only, no screenshots are written to disk.
use std::mem::size_of;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn mouse(flags: MOUSE_EVENT_FLAGS) {
    let inp = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(&[inp], size_of::<INPUT>() as i32); }
}
fn key(vk: VIRTUAL_KEY, up: bool) {
    let f = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    let inp = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: f, time: 0, dwExtraInfo: 0 } } };
    unsafe { SendInput(&[inp], size_of::<INPUT>() as i32); }
}

struct Frame { t: f64, acc: u32, ptr_only: bool, rects: Vec<RECT>, meta_us: f64 }

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut device: Option<ID3D11Device> = None;
        D3D11CreateDevice(None::<&IDXGIAdapter>, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
        let device = device.unwrap();
        let dxgi: IDXGIDevice = device.cast()?;
        let adapter = dxgi.GetAdapter()?;
        let output = adapter.EnumOutputs(0)?;
        let desc = output.GetDesc()?;
        let dc = desc.DesktopCoordinates;
        let (sw, sh) = ((dc.right - dc.left) as i64, (dc.bottom - dc.top) as i64);
        let out1: IDXGIOutput1 = output.cast()?;
        let dup = out1.DuplicateOutput(&device)?;
        println!("ecran {}x{} origine {},{}", sw, sh, dc.left, dc.top);

        let paint = FindWindowW(w!("MSPaintApp"), PCWSTR::null())?;
        let mut wr = RECT::default();
        GetWindowRect(paint, &mut wr)?;
        let (cx, cy) = ((wr.left + wr.right) / 2, (wr.top + wr.bottom) / 2 + 40);
        println!("paint {:?} trait y={} x={}..{}", (wr.left, wr.top, wr.right, wr.bottom), cy, cx - 140, cx + 140);
        let mut saved = POINT::default();
        let _ = GetCursorPos(&mut saved);

        // Safety: never send input to a window we did not verify (lesson from the first run,
        // where the stroke and Ctrl+Z went to the browser in front).
        // Windows refuses SetForegroundWindow to a background process unless it just got input:
        // a bare Alt tap lifts the lock (no stroke, no shortcut is sent).
        key(VK_MENU, false); key(VK_MENU, true);
        let _ = ShowWindow(paint, SW_RESTORE);
        let _ = SetForegroundWindow(paint);
        std::thread::sleep(Duration::from_millis(400));
        if GetForegroundWindow() != paint {
            eprintln!("abort: Paint is not the foreground window, no input sent");
            std::process::exit(2);
        }

        let start = Instant::now();
        let pts: Arc<Mutex<Vec<(f64, i32, i32)>>> = Arc::new(Mutex::new(Vec::new()));
        let marks: Arc<Mutex<Vec<(String, f64)>>> = Arc::new(Mutex::new(Vec::new()));
        let paint_raw = paint.0 as usize;
        let (p2, m2) = (pts.clone(), marks.clone());
        let th = std::thread::spawn(move || {
            let el = |s: Instant| s.elapsed().as_secs_f64() * 1000.0;
            std::thread::sleep(Duration::from_millis(1500));
            let h = HWND(paint_raw as *mut core::ffi::c_void);
            key(VK_MENU, false); key(VK_MENU, true);
            let _ = SetForegroundWindow(h);
            std::thread::sleep(Duration::from_millis(400));
            if GetForegroundWindow() != h {
                m2.lock().unwrap().push(("aborted".into(), el(start)));
                return;
            }
            m2.lock().unwrap().push(("trait_debut".into(), el(start)));
            let _ = SetCursorPos(cx - 140, cy);
            mouse(MOUSEEVENTF_LEFTDOWN);
            for i in 0..=40 {
                let x = cx - 140 + i * 7;
                let _ = SetCursorPos(x, cy);
                p2.lock().unwrap().push((el(start), x, cy));
                std::thread::sleep(Duration::from_millis(15));
            }
            mouse(MOUSEEVENTF_LEFTUP);
            m2.lock().unwrap().push(("trait_fin".into(), el(start)));
            let _ = SetCursorPos(saved.x, saved.y);
            std::thread::sleep(Duration::from_millis(800));
            m2.lock().unwrap().push(("ctrl_z".into(), el(start)));
            key(VK_CONTROL, false); key(VK_Z, false); key(VK_Z, true); key(VK_CONTROL, true);
        });

        let mut frames: Vec<Frame> = Vec::new();
        let mut timeouts = 0u32;
        while start.elapsed() < Duration::from_millis(4800) {
            let mut fi = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            match dup.AcquireNextFrame(50, &mut fi, &mut res) {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => { timeouts += 1; continue; }
                Err(e) => return Err(e),
                Ok(()) => {}
            }
            let t = start.elapsed().as_secs_f64() * 1000.0;
            let tm = Instant::now();
            let mut rects = Vec::new();
            if fi.TotalMetadataBufferSize > 0 {
                let mut buf = vec![RECT::default(); fi.TotalMetadataBufferSize as usize / size_of::<RECT>() + 1];
                let mut need = 0u32;
                if dup.GetFrameDirtyRects((buf.len() * size_of::<RECT>()) as u32, buf.as_mut_ptr(), &mut need).is_ok() {
                    buf.truncate(need as usize / size_of::<RECT>());
                    rects = buf;
                }
            }
            let meta_us = tm.elapsed().as_secs_f64() * 1e6;
            drop(res);
            dup.ReleaseFrame()?;
            frames.push(Frame { t, acc: fi.AccumulatedFrames, ptr_only: fi.LastPresentTime == 0, rects, meta_us });
        }
        th.join().ok();

        let marks = marks.lock().unwrap().clone();
        let pts = pts.lock().unwrap().clone();
        if marks.iter().any(|m| m.0 == "aborted") {
            eprintln!("abort: Paint lost the foreground before the stroke, no input sent");
            std::process::exit(2);
        }
        let mk = |n: &str| marks.iter().find(|m| m.0 == n).map(|m| m.1).unwrap_or(0.0);
        let (td, tf, tz) = (mk("trait_debut"), mk("trait_fin"), mk("ctrl_z"));
        let full = (sw * sh) as f64;
        let phase = |a: f64, b: f64, name: &str| {
            let fs: Vec<&Frame> = frames.iter().filter(|f| f.t >= a && f.t < b).collect();
            let img: Vec<&&Frame> = fs.iter().filter(|f| !f.ptr_only).collect();
            let nr: usize = img.iter().map(|f| f.rects.len()).sum();
            let area: f64 = img.iter().flat_map(|f| f.rects.iter()).map(|r| ((r.right - r.left) as f64) * ((r.bottom - r.top) as f64)).sum();
            let mut tiles = 0usize;
            for f in &img { let mut set = std::collections::HashSet::new();
                for r in &f.rects { for ty in (r.top / 32)..=((r.bottom - 1).max(r.top) / 32) { for tx in (r.left / 32)..=((r.right - 1).max(r.left) / 32) { set.insert((tx, ty)); } } }
                tiles += set.len(); }
            // same rects clipped to the Paint window: what helena-cua would actually look at
            let (wl, wt, wrr, wb) = (wr.left - dc.left, wr.top - dc.top, wr.right - dc.left, wr.bottom - dc.top);
            let win_area = ((wrr - wl) as f64) * ((wb - wt) as f64);
            let mut in_area = 0.0; let mut in_frames = 0usize;
            for f in &img { let mut a = 0.0;
                for r in &f.rects { let (l, t, rr, b) = (r.left.max(wl), r.top.max(wt), r.right.min(wrr), r.bottom.min(wb));
                    if rr > l && b > t { a += ((rr - l) as f64) * ((b - t) as f64); } }
                if a > 0.0 { in_frames += 1; in_area += a; } }
            println!("{:<8} dans Paint : {} images touchent la fenetre, {:.1} Ko de pixels changes au total ({:.2} % de la fenetre par image touchee)",
                name, in_frames, in_area * 4.0 / 1024.0, if in_frames == 0 { 0.0 } else { 100.0 * in_area / win_area / in_frames as f64 });
            let meta: Vec<f64> = img.iter().map(|f| f.meta_us).collect();
            let mmax = meta.iter().cloned().fold(0.0, f64::max);
            let dur = (b - a) / 1000.0;
            println!("{:<8} {:5.0} ms : {:3} images ({} curseur seul), {:4} rects, aire {:.3} % ecran/image en moy, tuiles 32px {} ({:.1} Ko au lieu de {:.0} Ko par image pleine x{}), metadonnees max {:.0} us",
                name, b - a, img.len(), fs.len() - img.len(), nr,
                if img.is_empty() { 0.0 } else { 100.0 * area / full / img.len() as f64 },
                tiles, tiles as f64 * 4.0, full * 4.0 / 1024.0, img.len(), mmax);
            let _ = dur;
        };
        println!("timeouts (ecran immobile 50 ms) : {}", timeouts);
        phase(0.0, td, "repos");
        phase(td, tf + 100.0, "trait");
        phase(tf + 100.0, tz, "apres");
        phase(tz, 4800.0, "ctrl+z");
        // latence geste -> premier rectangle sale qui contient le point
        let mut lat = Vec::new();
        for (t, x, y) in &pts {
            let (x, y) = (x - dc.left, y - dc.top);
            if let Some(f) = frames.iter().find(|f| f.t >= *t && f.rects.iter().any(|r| x >= r.left - 4 && x < r.right + 4 && y >= r.top - 4 && y < r.bottom + 4)) { lat.push(f.t - t); }
        }
        lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if !lat.is_empty() { println!("latence geste -> zone sale : {} / {} points vus, mediane {:.1} ms, p90 {:.1} ms, max {:.1} ms", lat.len(), pts.len(), lat[lat.len() / 2], lat[lat.len() * 9 / 10], lat[lat.len() - 1]); }
        else { println!("latence : aucun point du trait retrouve dans les zones sales ({} points)", pts.len()); }
        if let Some(f) = frames.iter().filter(|f| f.t >= td && f.t < tf + 100.0 && !f.rects.is_empty()).nth(3) { println!("exemple rects : {:?}", f.rects.iter().map(|r| (r.left, r.top, r.right - r.left, r.bottom - r.top)).collect::<Vec<_>>()); }
        let _ = frames.iter().map(|f| f.acc).max();
    }
    Ok(())
}
