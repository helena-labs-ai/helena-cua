//! Windows half: real keyboard input with `SendInput`, behind a foreground guard.

use crate::plan_text;
use std::mem::size_of;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Keys whose scan code needs the extended flag: without it Windows reads the numeric pad.
fn is_extended(vk: u16) -> bool {
    matches!(vk, 0x25..=0x28 | 0x2E | 0x5B)
}

/// A named key carries its scan code, as a real keyboard does: web pages that read
/// `KeyboardEvent.code` get an empty string without it and ignore the key.
fn kb(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let (scan, flags) = if vk != 0 && scan == 0 {
        let code = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
        (code, if is_extended(vk) { flags | KEYEVENTF_EXTENDEDKEY } else { flags })
    } else {
        (scan, flags)
    };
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

/// Hold one key for `time`, as long as `h` stays in front. The key is always released, even on a
/// panic: a key left down would keep acting on whatever window comes next.
/// Returns false if the window left the front before the end.
pub fn hold(vk: u16, time: Duration, h: HWND) -> bool {
    struct Up(u16);
    impl Drop for Up {
        fn drop(&mut self) {
            send(&[kb(self.0, 0, KEYEVENTF_KEYUP)]);
        }
    }
    let _up = Up(vk);
    let end = Instant::now() + time;
    send(&[kb(vk, 0, KEYBD_EVENT_FLAGS(0))]);
    loop {
        if foreground() != h {
            return false;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(4)));
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_keys_carry_their_scan_code() {
        for (vk, scan, ext) in [(0x20u16, 0x39u16, false), (0x25, 0x4B, true), (0x27, 0x4D, true), (0x0D, 0x1C, false)] {
            let k = unsafe { kb(vk, 0, KEYEVENTF_KEYUP).Anonymous.ki };
            assert_eq!((k.wVk.0, k.wScan), (vk, scan));
            assert_eq!(k.dwFlags.contains(KEYEVENTF_EXTENDEDKEY), ext);
            assert!(k.dwFlags.contains(KEYEVENTF_KEYUP));
        }
        // A typed character stays a Unicode packet.
        let k = unsafe { kb(0, 0xE9, KEYEVENTF_UNICODE).Anonymous.ki };
        assert_eq!((k.wVk.0, k.wScan, k.dwFlags), (0, 0xE9, KEYEVENTF_UNICODE));
    }
}
