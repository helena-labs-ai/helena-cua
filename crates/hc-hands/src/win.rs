//! Windows half: real keyboard input with `SendInput`, behind a foreground guard.

use crate::plan_text;
use std::mem::size_of;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn kb(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    }
}

fn send(inputs: &[INPUT]) -> u32 {
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) }
}

/// Press the keys of a chord together (modifiers held), release in reverse. One `SendInput`
/// call, so nothing can slip between Ctrl and S.
pub fn chord(vks: &[u16]) -> bool {
    let mut v: Vec<INPUT> = vks.iter().map(|&k| kb(k, 0, KEYBD_EVENT_FLAGS(0))).collect();
    v.extend(vks.iter().rev().map(|&k| kb(k, 0, KEYEVENTF_KEYUP)));
    send(&v) as usize == v.len()
}

/// Type `text` one character at a time (down, up, pause). Bursts make the Windows 11 Notepad
/// repeat the last character; a short gap between characters avoids it.
/// Returns the number of characters sent, or the first refused control character.
pub fn type_text(text: &str, gap: Duration) -> Result<usize, char> {
    let plan = plan_text(text)?;
    for units in &plan {
        if units[..] == [0x20] {
            // Measured on Windows 11 Notepad: a Unicode-packet space garbles the next
            // character ("bench ok" -> "eench kk"); the real Space key does not.
            send(&[kb(0x20, 0, KEYBD_EVENT_FLAGS(0))]);
            send(&[kb(0x20, 0, KEYEVENTF_KEYUP)]);
        } else {
            for &u in units {
                send(&[kb(0, u, KEYEVENTF_UNICODE)]);
                send(&[kb(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]);
            }
        }
        // The character right after a space came out wrong on Notepad (late read of the
        // next key): give the field a longer pause there.
        std::thread::sleep(if units[..] == [0x20] { gap * 5 } else { gap });
    }
    Ok(plan.len())
}

pub fn foreground() -> HWND {
    unsafe { GetForegroundWindow() }
}

pub fn title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// Bring `h` to the front and check it really is. Windows refuses `SetForegroundWindow` to a
/// background process unless it just got input: a bare Alt tap lifts that lock.
pub fn bring_front(h: HWND) -> bool {
    if foreground() == h {
        return true;
    }
    unsafe {
        chord(&[0x12]);
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
    wait_until(Duration::from_millis(1500), || foreground() == h)
}

/// Poll `f` every 25 ms until it is true or `timeout` passes.
pub fn wait_until<F: FnMut() -> bool>(timeout: Duration, mut f: F) -> bool {
    let end = Instant::now() + timeout;
    loop {
        if f() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}
