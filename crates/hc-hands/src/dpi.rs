//! Per-Monitor V2 DPI awareness, virtual-screen metrics, and multi-monitor helpers.
//!
//! Pure coordinate, scale, and monitor-selection logic lives here and is tested on every
//! platform; Win32 enumeration and DPI queries live behind `#[cfg(windows)]`.

use hc_tiles::Rect;

/// Process DPI awareness level reported or enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DpiAwareness {
    PerMonitorV2,
    PerMonitorV1,
    System,
    Unaware,
}

/// Geometry and DPI metadata for one connected display monitor in virtual-desktop pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub device_name: String,
    pub rect: Rect,
    pub work_area: Rect,
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub scale: f32,
    pub primary: bool,
}

/// Bounding box of the entire Windows virtual desktop (may have negative `left` or `top`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualScreen {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl VirtualScreen {
    pub fn rect(self) -> Rect {
        Rect {
            left: self.left,
            top: self.top,
            right: self.left.saturating_add(self.width),
            bottom: self.top.saturating_add(self.height),
        }
    }

    /// Normalize virtual-desktop pixel `(x, y)` into the `[0, 65535]` range expected by
    /// `SendInput` with `MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK`.
    pub fn normalize_mouse(self, x: i32, y: i32) -> (i32, i32) {
        if self.width <= 0 || self.height <= 0 {
            return (0, 0);
        }
        let nx = (((x as i64 - self.left as i64) * 65536 + 32768) / self.width as i64).clamp(0, 65535) as i32;
        let ny = (((y as i64 - self.top as i64) * 65536 + 32768) / self.height as i64).clamp(0, 65535) as i32;
        (nx, ny)
    }
}

/// Convert a Windows DPI value (96 = 100%) to a scale factor. Returns 1.0 for 0.
pub fn dpi_to_scale(dpi: u32) -> f32 {
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

/// Scale logical (96-DPI) pixels into physical pixels for `dpi`.
pub fn scale_px(logical_px: i32, dpi: u32) -> i32 {
    ((logical_px as f64) * (dpi_to_scale(dpi) as f64)).round() as i32
}

/// Convert physical pixels at `dpi` back into logical (96-DPI) pixels.
pub fn unscale_px(physical_px: i32, dpi: u32) -> i32 {
    ((physical_px as f64) / (dpi_to_scale(dpi) as f64)).round() as i32
}

/// Area of the intersection between `a` and `b` (0 when disjoint or empty).
pub fn rect_intersection_area(a: Rect, b: Rect) -> i64 {
    let w = (a.right.min(b.right) - a.left.max(b.left)).max(0) as i64;
    let h = (a.bottom.min(b.bottom) - a.top.max(b.top)).max(0) as i64;
    w * h
}

/// True when `inner` is non-empty and lies completely inside `outer`.
pub fn rect_contains(outer: Rect, inner: Rect) -> bool {
    inner.right > inner.left
        && inner.bottom > inner.top
        && inner.left >= outer.left
        && inner.top >= outer.top
        && inner.right <= outer.right
        && inner.bottom <= outer.bottom
}

/// Result of matching a target window against the set of connected display outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMatch {
    /// Window lies completely inside `outputs[idx]` (safe for single-output DXGI readback).
    SingleFull(usize),
    /// Window spans multiple outputs or extends off-screen; `outputs[idx]` has the largest overlap.
    MultiSpan(usize),
    /// Window does not overlap any output.
    None,
}

/// Pick the best output for `window` by intersection area, distinguishing full containment
/// from multi-monitor spanning.
pub fn select_output_for_window(outputs: &[Rect], window: Rect) -> OutputMatch {
    if window.right <= window.left || window.bottom <= window.top {
        return OutputMatch::None;
    }
    let mut best: Option<(usize, i64)> = None;
    for (idx, &out) in outputs.iter().enumerate() {
        let area = rect_intersection_area(out, window);
        if area > 0 && best.is_none_or(|(_, best_area)| area > best_area) {
            best = Some((idx, area));
        }
    }
    match best {
        None => OutputMatch::None,
        Some((idx, _)) if rect_contains(outputs[idx], window) => OutputMatch::SingleFull(idx),
        Some((idx, _)) => OutputMatch::MultiSpan(idx),
    }
}

#[cfg(windows)]
mod win_dpi {
    use super::*;
    use std::mem::size_of;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, HDC, HMONITOR,
        MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, GetDpiForMonitor, GetDpiForWindow,
        GetThreadDpiAwarenessContext, SetProcessDpiAwareness, SetProcessDpiAwarenessContext,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, MDT_EFFECTIVE_DPI, PROCESS_PER_MONITOR_DPI_AWARE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, MONITORINFOF_PRIMARY, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    };

    fn to_rect(r: RECT) -> Rect {
        Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }

    fn current_awareness() -> DpiAwareness {
        unsafe {
            let ctx = GetThreadDpiAwarenessContext();
            if AreDpiAwarenessContextsEqual(ctx, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).as_bool() {
                DpiAwareness::PerMonitorV2
            } else if AreDpiAwarenessContextsEqual(ctx, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE).as_bool() {
                DpiAwareness::PerMonitorV1
            } else if AreDpiAwarenessContextsEqual(ctx, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE).as_bool() {
                DpiAwareness::System
            } else {
                DpiAwareness::Unaware
            }
        }
    }

    /// Enable Per-Monitor V2 DPI awareness with clean fallbacks to Per-Monitor V1.
    pub fn enable_per_monitor_v2() -> DpiAwareness {
        unsafe {
            if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() {
                return DpiAwareness::PerMonitorV2;
            }
            let cur = current_awareness();
            if cur == DpiAwareness::PerMonitorV2 {
                return cur;
            }
            if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE).is_ok() {
                return DpiAwareness::PerMonitorV1;
            }
            if SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE).is_ok() {
                return DpiAwareness::PerMonitorV1;
            }
            current_awareness()
        }
    }

    /// Bounding rectangle of the entire Windows virtual desktop.
    pub fn virtual_screen() -> VirtualScreen {
        unsafe {
            VirtualScreen {
                left: GetSystemMetrics(SM_XVIRTUALSCREEN),
                top: GetSystemMetrics(SM_YVIRTUALSCREEN),
                width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
                height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
            }
        }
    }

    /// Query the effective DPI for a window handle (defaults to 96 if unavailable).
    pub fn dpi_for_window(h: HWND) -> u32 {
        let d = unsafe { GetDpiForWindow(h) };
        if d == 0 { 96 } else { d }
    }

    /// Query the effective `(dpi_x, dpi_y)` for the monitor nearest to virtual-desktop point `(x, y)`.
    pub fn dpi_for_point(x: i32, y: i32) -> (u32, u32) {
        unsafe {
            let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            dpi_for_hmonitor(hmon)
        }
    }

    unsafe fn dpi_for_hmonitor(hmon: HMONITOR) -> (u32, u32) {
        let (mut dx, mut dy) = (0u32, 0u32);
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 && dy > 0 {
            (dx, dy)
        } else {
            (96, 96)
        }
    }

    unsafe extern "system" fn enum_monitor_cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let out = &mut *(data.0 as *mut Vec<MonitorInfo>);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut mi.monitorInfo).as_bool() {
            let nul = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(mi.szDevice.len());
            let device_name = String::from_utf16_lossy(&mi.szDevice[..nul]);
            let (dpi_x, dpi_y) = dpi_for_hmonitor(hmon);
            out.push(MonitorInfo {
                device_name,
                rect: to_rect(mi.monitorInfo.rcMonitor),
                work_area: to_rect(mi.monitorInfo.rcWork),
                dpi_x,
                dpi_y,
                scale: dpi_to_scale(dpi_x),
                primary: (mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0,
            });
        }
        BOOL(1)
    }

    /// Enumerate all connected display monitors with their virtual-desktop rects and DPI.
    pub fn monitors() -> Vec<MonitorInfo> {
        let mut out: Vec<MonitorInfo> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                HDC::default(),
                None,
                Some(enum_monitor_cb),
                LPARAM(&mut out as *mut _ as isize),
            );
        }
        out
    }
}

#[cfg(windows)]
pub use win_dpi::{
    dpi_for_point, dpi_for_window, enable_per_monitor_v2, monitors, virtual_screen,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_scale_conversions() {
        assert!((dpi_to_scale(96) - 1.0).abs() < 1e-6);
        assert!((dpi_to_scale(144) - 1.5).abs() < 1e-6);
        assert!((dpi_to_scale(192) - 2.0).abs() < 1e-6);
        assert!((dpi_to_scale(0) - 1.0).abs() < 1e-6);

        assert_eq!(scale_px(100, 96), 100);
        assert_eq!(scale_px(100, 144), 150);
        assert_eq!(scale_px(100, 192), 200);
        assert_eq!(unscale_px(150, 144), 100);
        assert_eq!(unscale_px(200, 192), 100);
    }

    #[test]
    fn virtual_mouse_normalization_supports_negative_monitors() {
        // Secondary 1920x1080 on the left (-1920..0) + primary 1920x1080 (0..1920).
        let vs = VirtualScreen { left: -1920, top: -200, width: 3840, height: 1280 };
        let (x_left, y_top) = vs.normalize_mouse(-1920, -200);
        assert!(x_left < 20 && y_top < 30, "got ({x_left}, {y_top})");

        let (x_mid, _) = vs.normalize_mouse(0, 440);
        assert!((x_mid - 32768).abs() <= 20, "expected ~32768, got {x_mid}");

        let (x_right, y_bot) = vs.normalize_mouse(1919, 1079);
        assert!(x_right > 65500 && x_right <= 65535);
        assert!(y_bot > 65480 && y_bot <= 65535);

        // Out-of-bounds points clamp cleanly.
        assert_eq!(vs.normalize_mouse(-99999, -99999), (0, 0));
        assert_eq!(vs.normalize_mouse(99999, 99999), (65535, 65535));

        // Zero-sized virtual screen does not divide by zero.
        let empty = VirtualScreen { left: 0, top: 0, width: 0, height: 0 };
        assert_eq!(empty.normalize_mouse(10, 10), (0, 0));
    }

    #[test]
    fn select_output_handles_negative_coords_and_spanning() {
        let outputs = [
            Rect { left: 0, top: 0, right: 1920, bottom: 1080 },       // primary
            Rect { left: -1920, top: 0, right: 0, bottom: 1080 },      // left secondary
            Rect { left: 1920, top: -360, right: 3840, bottom: 720 },  // right-top secondary
        ];

        // Fully on primary.
        let w_prim = Rect { left: 100, top: 100, right: 900, bottom: 700 };
        assert_eq!(select_output_for_window(&outputs, w_prim), OutputMatch::SingleFull(0));

        // Fully on negative-X secondary monitor.
        let w_left = Rect { left: -1600, top: 50, right: -400, bottom: 800 };
        assert_eq!(select_output_for_window(&outputs, w_left), OutputMatch::SingleFull(1));

        // Fully on negative-Y secondary monitor.
        let w_right = Rect { left: 2000, top: -300, right: 3000, bottom: 500 };
        assert_eq!(select_output_for_window(&outputs, w_right), OutputMatch::SingleFull(2));

        // Spanning primary and left secondary (mostly on left: 700px vs 300px).
        let w_span = Rect { left: -700, top: 100, right: 300, bottom: 600 };
        assert_eq!(select_output_for_window(&outputs, w_span), OutputMatch::MultiSpan(1));

        // Completely off-screen.
        let w_off = Rect { left: 5000, top: 5000, right: 5500, bottom: 5500 };
        assert_eq!(select_output_for_window(&outputs, w_off), OutputMatch::None);
    }
}
