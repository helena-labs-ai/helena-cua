//! File Explorer windows, read through the shell's own list (`IShellWindows`): which folder a
//! given window really shows. Independent from the window title and from UI Automation.

use windows::core::Interface;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Shell::{IShellWindows, IWebBrowser2, ShellWindows};
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, PostMessageW, WM_CLOSE};

/// (window handle, location URL) of every open Explorer tab. COM must be initialised.
pub fn explorer_windows() -> Vec<(isize, String)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(list) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) else {
            return out;
        };
        for i in 0..list.Count().unwrap_or(0) {
            let Ok(d) = list.Item(&i.into()) else { continue };
            let Ok(b) = d.cast::<IWebBrowser2>() else { continue };
            let Ok(h) = b.HWND() else { continue };
            out.push((h.0 as isize, b.LocationURL().map(|u| u.to_string()).unwrap_or_default()));
        }
    }
    out
}

/// Ask one window to close (`WM_CLOSE`, no keyboard, no focus needed).
pub fn close_window(h: HWND) {
    unsafe {
        let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

pub fn exists(h: HWND) -> bool {
    unsafe { IsWindow(h).as_bool() }
}
