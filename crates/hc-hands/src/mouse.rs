//! Real mouse input with `SendInput`. Every point is checked twice: the pixel must belong to our
//! window, and the pointer must be where we left it. If a person moves the mouse, we let go.

use crate::sun::Picture;
use crate::win::foreground;
use std::mem::size_of;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GENERIC_READ, HWND, POINT};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Work in real pixels whatever the display scaling. Call once, first.
pub fn real_pixels() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn cursor() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

fn send(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32) {
    let i = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    unsafe {
        SendInput(&[i], size_of::<INPUT>() as i32);
    }
}

pub fn move_to(x: i32, y: i32) {
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN) as i64,
            GetSystemMetrics(SM_YVIRTUALSCREEN) as i64,
            GetSystemMetrics(SM_CXVIRTUALSCREEN) as i64,
            GetSystemMetrics(SM_CYVIRTUALSCREEN) as i64,
        )
    };
    let nx = ((x as i64 - vx) * 65536 + 32768) / vw;
    let ny = ((y as i64 - vy) * 65536 + 32768) / vh;
    send(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, nx as i32, ny as i32);
}

/// Our window is in front and nothing covers it at this point.
pub fn owns(h: HWND, x: i32, y: i32) -> bool {
    unsafe { foreground() == h && GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) == h }
}

fn goto(h: HWND, x: i32, y: i32) -> Result<(), String> {
    if !owns(h, x, y) {
        return Err(format!("point {x},{y} is not ours"));
    }
    move_to(x, y);
    std::thread::sleep(Duration::from_millis(8));
    let (cx, cy) = cursor();
    if (cx - x).abs() > 3 || (cy - y).abs() > 3 {
        return Err(format!("pointer at {cx},{cy} instead of {x},{y}: someone else moved it"));
    }
    Ok(())
}

/// Press at the first point, follow the others, release. The button is always released.
pub fn drag(h: HWND, pts: &[(i32, i32)]) -> Result<(), String> {
    let Some(&(x, y)) = pts.first() else { return Err("empty stroke".into()) };
    if unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0 {
        return Err("the left button is already held by someone".into());
    }
    goto(h, x, y)?;
    send(MOUSEEVENTF_LEFTDOWN, 0, 0);
    std::thread::sleep(Duration::from_millis(20));
    let r = pts[1..].iter().try_for_each(|&(x, y)| goto(h, x, y));
    std::thread::sleep(Duration::from_millis(20));
    send(MOUSEEVENTF_LEFTUP, 0, 0);
    std::thread::sleep(Duration::from_millis(30));
    r
}

/// Emergency stop: release the left button (if held) and every modifier.
pub fn release_all() {
    if unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0 {
        send(MOUSEEVENTF_LEFTUP, 0, 0);
    }
    for vk in [VK_CONTROL, VK_SHIFT, VK_MENU] {
        let ki = KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: KEYEVENTF_KEYUP, time: 0, dwExtraInfo: 0 };
        let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
        unsafe {
            SendInput(&[i], size_of::<INPUT>() as i32);
        }
    }
}

pub fn click(h: HWND, x: i32, y: i32) -> Result<(), String> {
    drag(h, &[(x, y)])
}

/// Decode an image file with the decoder built into Windows.
pub fn load_picture(path: &std::path::Path) -> windows::core::Result<Picture> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let d = f.CreateDecoderFromFilename(PCWSTR(wide.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let src = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &d.GetFrame(0)?)?;
        let (mut w, mut h) = (0u32, 0u32);
        src.GetSize(&mut w, &mut h)?;
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        src.CopyPixels(std::ptr::null(), w * 4, &mut bgra)?;
        Ok(Picture { w: w as usize, h: h as usize, bgra })
    }
}
