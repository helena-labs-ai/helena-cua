//! Real mouse input with `SendInput`. Every point is checked twice: the pixel must belong to our
//! window, and the pointer must be where we left it. If a person moves the mouse, we let go.

use crate::sun::Picture;
use crate::win::foreground;
use std::mem::size_of;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GENERIC_READ, HWND, POINT, RECT};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Work in real pixels whatever the display scaling (Per-Monitor V2 with fallback). Call once, first.
pub fn real_pixels() {
    let _ = crate::dpi::enable_per_monitor_v2();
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
    let (nx, ny) = crate::dpi::virtual_screen().normalize_mouse(x, y);
    send(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, nx, ny);
}

/// Our window is in front and nothing covers it at this point.
pub fn owns(h: HWND, x: i32, y: i32) -> bool {
    unsafe { foreground() == h && GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) == h }
}

/// Sample points every 32 px over a window rectangle, 8 px inside it: a maximized window
/// overhangs its monitor by its invisible resize border.
fn cover_grid(r: RECT) -> Vec<(i32, i32)> {
    let axis = |lo: i32, hi: i32| -> Vec<i32> {
        let (lo, hi) = (lo + 8, hi - 9);
        if hi < lo {
            return vec![];
        }
        (lo..hi).step_by(32).chain([hi]).collect()
    };
    let xs = axis(r.left, r.right);
    axis(r.top, r.bottom).into_iter().flat_map(|y| xs.iter().map(move |&x| (x, y)).collect::<Vec<_>>()).collect()
}

/// First on-screen sample point of `r` where another window (dialog, always-on-top window) is above `h`,
/// or where `h` is no longer in front. A screen capture of `r` would show that other window.
pub fn covered_at(h: HWND, r: RECT) -> Option<(i32, i32)> {
    let mons = crate::dpi::monitors();
    cover_grid(r)
        .into_iter()
        .filter(|&(x, y)| {
            mons.iter().any(|m| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom)
        })
        .find(|&(x, y)| !owns(h, x, y))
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

#[cfg(test)]
mod cover_tests {
    use super::*;

    #[test]
    fn grid_stays_inside_and_leaves_no_gap_over_32_px() {
        let r = RECT { left: -8, top: -8, right: 1048, bottom: 700 };
        let g = cover_grid(r);
        assert!(g.iter().all(|&(x, y)| (0..1040).contains(&x) && (0..692).contains(&y)));
        assert!(g.contains(&(0, 0)) && g.contains(&(1039, 691)));
        let mut xs: Vec<i32> = g.iter().map(|p| p.0).collect();
        xs.sort_unstable();
        xs.dedup();
        assert!(xs.windows(2).all(|w| w[1] - w[0] <= 32));
        assert!(cover_grid(RECT { left: 0, top: 0, right: 10, bottom: 10 }).is_empty());
    }
}
