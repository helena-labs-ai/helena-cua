//! A picture of one rectangle of the screen, only if our window is in front and nothing covers it.

use crate::mouse::owns;
use crate::sun::Picture;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::*;

pub fn capture(h: HWND, r: RECT) -> Result<Picture, String> {
    let (w, hh) = (r.right - r.left, r.bottom - r.top);
    if !(8..=8000).contains(&w) || !(8..=8000).contains(&hh) {
        return Err(format!("nothing to look at ({w}x{hh})"));
    }
    // 3x3 points (corners, edge midpoints, center): fast occlusion guard against overlapping windows.
    for i in 0..9 {
        let (x, y) = (r.left + 1 + (w - 3) * (i % 3) / 2, r.top + 1 + (hh - 3) * (i / 3) / 2);
        if !owns(h, x, y) {
            return Err(format!("something covers the canvas at {x},{y}"));
        }
    }
    let mut bgra = vec![0u8; (w * hh * 4) as usize];
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, hh);
        let old = SelectObject(mem, bmp);
        let copied = BitBlt(mem, 0, 0, w, hh, screen, r.left, r.top, SRCCOPY).is_ok();
        SelectObject(mem, old);
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -hh; // top row first
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let rows = GetDIBits(mem, bmp, 0, hh as u32, Some(bgra.as_mut_ptr().cast()), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        if !copied || rows != hh {
            return Err("screen copy failed".into());
        }
    }
    Ok(Picture { w: w as usize, h: hh as usize, bgra })
}
