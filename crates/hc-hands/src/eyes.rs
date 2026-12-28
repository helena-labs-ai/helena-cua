//! DXGI dirty/move rectangle eyes backed by `hc-tiles`, with automatic access-loss recovery
//! and a GDI pixel-diff fallback when DXGI Desktop Duplication is unavailable.
//!
//! Pure tile and pixel-diff logic lives here and is tested on every platform; the Windows DXGI
//! session lives behind `#[cfg(windows)]`.

use crate::sun::Picture;
use crate::Outcome;
use hc_tiles::{MoveRect, Rect, TileSet};

/// How the latest frame change was detected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureSource {
    /// DXGI Desktop Duplication reported dirty or moved rectangles.
    Dxgi,
    /// DXGI was unavailable or lost access; compared pixels from a GDI capture.
    GdiFallback,
    /// No tile inside the target window changed since the previous check.
    Unchanged,
}

/// Summary of what changed inside one window, expressed in 32 px tiles (`hc-tiles`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameDiff {
    pub window: Rect,
    pub changed_tiles: usize,
    /// Merged 32 px tile regions in window-relative coordinates (from `TileSet::regions`).
    pub regions: Vec<Rect>,
    pub source: CaptureSource,
}

impl FrameDiff {
    pub fn unchanged(window: Rect) -> Self {
        Self { window, changed_tiles: 0, regions: Vec::new(), source: CaptureSource::Unchanged }
    }

    pub fn is_unchanged(&self) -> bool {
        self.changed_tiles == 0
    }
}

/// Pixel-level diff between two captures of the same region, projected onto 32 px tiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PixelDiff {
    pub changed_pixels: usize,
    pub total_pixels: usize,
    pub changed_tiles: usize,
    pub regions: Vec<Rect>,
}

/// Project DXGI dirty and move rectangles (in desktop coordinates) onto 32 px tiles of `window`.
pub fn diff_from_rects(window: Rect, dirty: &[Rect], moves: &[MoveRect]) -> FrameDiff {
    let mut tiles = TileSet::new(window);
    for &r in dirty {
        tiles.add_dirty(r);
    }
    for &m in moves {
        tiles.add_move(m);
    }
    let changed_tiles = tiles.len();
    let regions = tiles.regions();
    let source = if changed_tiles == 0 { CaptureSource::Unchanged } else { CaptureSource::Dxgi };
    FrameDiff { window, changed_tiles, regions, source }
}

/// Compare two BGRA pictures pixel by pixel (channel tolerance `tol`) and group changed pixels
/// into 32 px tiles via `hc_tiles::TileSet`.
pub fn diff_pictures(before: &Picture, after: &Picture, tol: u8) -> PixelDiff {
    let w = after.w;
    let h = after.h;
    let total_pixels = w.saturating_mul(h);
    let win = Rect { left: 0, top: 0, right: w as i32, bottom: h as i32 };
    let mut tiles = TileSet::new(win);
    if before.w != after.w || before.h != after.h || before.bgra.len() != after.bgra.len() {
        tiles.add_dirty(win);
        return PixelDiff {
            changed_pixels: total_pixels,
            total_pixels,
            changed_tiles: tiles.len(),
            regions: tiles.regions(),
        };
    }
    let mut changed_pixels = 0usize;
    for y in 0..h {
        let row = y * w * 4;
        for x in 0..w {
            let i = row + x * 4;
            let db = before.bgra[i].abs_diff(after.bgra[i]);
            let dg = before.bgra[i + 1].abs_diff(after.bgra[i + 1]);
            let dr = before.bgra[i + 2].abs_diff(after.bgra[i + 2]);
            if db > tol || dg > tol || dr > tol {
                changed_pixels += 1;
                tiles.add_dirty(Rect { left: x as i32, top: y as i32, right: x as i32 + 1, bottom: y as i32 + 1 });
            }
        }
    }
    PixelDiff {
        changed_pixels,
        total_pixels,
        changed_tiles: tiles.len(),
        regions: tiles.regions(),
    }
}

/// Grade a drawing stroke on a canvas from before/after captures and optional DXGI dirty tile count.
pub fn grade_stroke(
    pts_count: usize,
    before: Option<&Picture>,
    after: Option<&Picture>,
    dxgi_tiles: Option<usize>,
) -> Outcome {
    if let (Some(b), Some(a)) = (before, after) {
        let d = diff_pictures(b, a, 4);
        if d.changed_pixels == 0 {
            if let Some(t) = dxgi_tiles.filter(|&t| t > 0) {
                return Outcome::Partial(format!(
                    "{pts_count} points sent, {t} DXGI tiles dirty but captured canvas pixels unchanged"
                ));
            }
            return Outcome::SuspectedNoop(format!("{pts_count} points sent, canvas pixels unchanged"));
        }
        // A multi-point stroke that moved fewer than 3 pixels probably misfired or was clipped.
        if pts_count >= 4 && d.changed_pixels < 3 {
            return Outcome::Partial(format!(
                "{pts_count} points sent, only {} px changed ({} tiles)",
                d.changed_pixels, d.changed_tiles
            ));
        }
        return Outcome::Confirmed(format!(
            "{pts_count} points drawn, {} px changed across {} tiles ({} regions)",
            d.changed_pixels,
            d.changed_tiles,
            d.regions.len()
        ));
    }
    if let Some(t) = dxgi_tiles.filter(|&t| t > 0) {
        return Outcome::Partial(format!(
            "{pts_count} points sent, {t} DXGI tiles dirty (pixel readback unavailable)"
        ));
    }
    Outcome::Unverifiable(format!("{pts_count} points sent to the canvas (readback unavailable)"))
}

#[cfg(windows)]
mod win_dxgi {
    use super::*;
    use crate::see;
    use std::mem::size_of;
    use std::sync::Arc;
    use windows::core::Interface;
    use windows::Win32::Foundation::{HMODULE, HWND, RECT};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
    };
    use windows::Win32::Graphics::Dxgi::{
        IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
        DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_INVALID_CALL, DXGI_ERROR_WAIT_TIMEOUT,
        DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_MOVE_RECT,
    };

    fn to_rect(r: RECT) -> Rect {
        Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }

    struct DxgiSession {
        _device: ID3D11Device,
        dup: IDXGIOutputDuplication,
        origin_x: i32,
        origin_y: i32,
    }

    impl DxgiSession {
        fn open() -> Result<Self, String> {
            unsafe {
                let mut device: Option<ID3D11Device> = None;
                D3D11CreateDevice(
                    None::<&windows::Win32::Graphics::Dxgi::IDXGIAdapter>,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )
                .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
                let device = device.ok_or_else(|| "D3D11CreateDevice returned None".to_string())?;
                let dxgi: IDXGIDevice = device.cast().map_err(|e| format!("IDXGIDevice: {e}"))?;
                let adapter = dxgi.GetAdapter().map_err(|e| format!("GetAdapter: {e}"))?;
                let output = adapter.EnumOutputs(0).map_err(|e| format!("EnumOutputs(0): {e}"))?;
                let desc = output.GetDesc().map_err(|e| format!("GetDesc: {e}"))?;
                let out1: IDXGIOutput1 = output.cast().map_err(|e| format!("IDXGIOutput1: {e}"))?;
                let dup = out1.DuplicateOutput(&device).map_err(|e| format!("DuplicateOutput: {e}"))?;
                Ok(Self {
                    _device: device,
                    dup,
                    origin_x: desc.DesktopCoordinates.left,
                    origin_y: desc.DesktopCoordinates.top,
                })
            }
        }
    }

    /// DXGI Desktop Duplication watcher with automatic access-loss recovery and GDI fallback.
    pub struct DxgiEyes {
        session: Option<DxgiSession>,
        cached: Option<(Rect, Arc<Picture>)>,
        pub recoveries: u32,
    }

    impl Default for DxgiEyes {
        fn default() -> Self {
            Self::new()
        }
    }

    impl DxgiEyes {
        /// Open a DXGI session if possible; falls back cleanly to GDI if unavailable.
        pub fn new() -> Self {
            Self { session: DxgiSession::open().ok(), cached: None, recoveries: 0 }
        }

        pub fn has_dxgi(&self) -> bool {
            self.session.is_some()
        }

        /// Poll DXGI dirty and move rectangles for `window` (in desktop coordinates).
        /// Returns `Ok(FrameDiff)` on DXGI success or timeout; `Err` if DXGI is unavailable
        /// (after attempting one automatic recovery on access loss).
        pub fn poll_window(&mut self, window: Rect, timeout_ms: u32) -> Result<FrameDiff, String> {
            if self.session.is_none() {
                if let Ok(s) = DxgiSession::open() {
                    self.session = Some(s);
                } else {
                    return Err("DXGI unavailable".into());
                }
            }
            match self.poll_once(window, timeout_ms) {
                Ok(diff) => Ok(diff),
                Err((lost, msg)) if lost => {
                    self.session = None;
                    self.recoveries += 1;
                    if let Ok(s) = DxgiSession::open() {
                        self.session = Some(s);
                        let mut tiles = TileSet::new(window);
                        tiles.add_dirty(window);
                        Ok(FrameDiff {
                            window,
                            changed_tiles: tiles.len(),
                            regions: tiles.regions(),
                            source: CaptureSource::Dxgi,
                        })
                    } else {
                        Err(msg)
                    }
                }
                Err((_, msg)) => Err(msg),
            }
        }

        fn poll_once(&mut self, window: Rect, timeout_ms: u32) -> Result<FrameDiff, (bool, String)> {
            let s = self.session.as_ref().ok_or_else(|| (false, "no DXGI session".into()))?;
            let mut fi = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            unsafe {
                match s.dup.AcquireNextFrame(timeout_ms, &mut fi, &mut res) {
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(FrameDiff::unchanged(window)),
                    Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST || e.code() == DXGI_ERROR_INVALID_CALL => {
                        return Err((true, format!("DXGI access lost: {e}")));
                    }
                    Err(e) => return Err((false, format!("AcquireNextFrame: {e}"))),
                    Ok(()) => {}
                }

                let mut dirty_out = Vec::new();
                let mut moves_out = Vec::new();
                if fi.TotalMetadataBufferSize > 0 {
                    let meta_bytes = fi.TotalMetadataBufferSize as usize;
                    let mut mbuf = vec![DXGI_OUTDUPL_MOVE_RECT::default(); meta_bytes / size_of::<DXGI_OUTDUPL_MOVE_RECT>() + 1];
                    let mut mneed = 0u32;
                    if s.dup
                        .GetFrameMoveRects((mbuf.len() * size_of::<DXGI_OUTDUPL_MOVE_RECT>()) as u32, mbuf.as_mut_ptr(), &mut mneed)
                        .is_ok()
                    {
                        mbuf.truncate(mneed as usize / size_of::<DXGI_OUTDUPL_MOVE_RECT>());
                        for m in mbuf {
                            moves_out.push(MoveRect {
                                src_x: m.SourcePoint.x + s.origin_x,
                                src_y: m.SourcePoint.y + s.origin_y,
                                dst: Rect {
                                    left: m.DestinationRect.left + s.origin_x,
                                    top: m.DestinationRect.top + s.origin_y,
                                    right: m.DestinationRect.right + s.origin_x,
                                    bottom: m.DestinationRect.bottom + s.origin_y,
                                },
                            });
                        }
                    }

                    let mut dbuf = vec![RECT::default(); meta_bytes / size_of::<RECT>() + 1];
                    let mut dneed = 0u32;
                    if s.dup
                        .GetFrameDirtyRects((dbuf.len() * size_of::<RECT>()) as u32, dbuf.as_mut_ptr(), &mut dneed)
                        .is_ok()
                    {
                        dbuf.truncate(dneed as usize / size_of::<RECT>());
                        for r in dbuf {
                            dirty_out.push(Rect {
                                left: r.left + s.origin_x,
                                top: r.top + s.origin_y,
                                right: r.right + s.origin_x,
                                bottom: r.bottom + s.origin_y,
                            });
                        }
                    }
                }
                drop(res);
                let _ = s.dup.ReleaseFrame();
                Ok(diff_from_rects(window, &dirty_out, &moves_out))
            }
        }

        /// Drain any pending DXGI frames before an action so subsequent `poll_window` only sees new changes.
        pub fn drain(&mut self, window: Rect) {
            for _ in 0..4 {
                match self.poll_window(window, 0) {
                    Ok(d) if d.is_unchanged() => break,
                    Ok(_) => continue,
                    Err(_) => break,
                }
            }
        }

        /// Capture `r` of window `h`, skipping a redundant GDI full-frame copy when DXGI reports
        /// zero changed tiles and a cached capture of the exact same rectangle already exists.
        /// Set `force` to true when the caller knows it just drew and wants a fresh readback.
        pub fn capture_if_changed(
            &mut self,
            h: HWND,
            r: RECT,
            force: bool,
        ) -> Result<(FrameDiff, Arc<Picture>), String> {
            let win = to_rect(r);
            let dxgi_diff = self.poll_window(win, 0).ok();
            if !force {
                if let (Some(diff), Some((cached_rect, cached_pic))) = (&dxgi_diff, &self.cached) {
                    if *cached_rect == win && diff.is_unchanged() {
                        return Ok((diff.clone(), Arc::clone(cached_pic)));
                    }
                }
            }
            let pic = Arc::new(see::capture(h, r)?);
            let diff = match dxgi_diff {
                Some(d) if !d.is_unchanged() => d,
                _ => match &self.cached {
                    Some((prev_rect, prev_pic)) if *prev_rect == win => {
                        let pd = diff_pictures(prev_pic, &pic, 4);
                        FrameDiff {
                            window: win,
                            changed_tiles: pd.changed_tiles,
                            regions: pd.regions,
                            source: if pd.changed_tiles == 0 {
                                CaptureSource::Unchanged
                            } else {
                                CaptureSource::GdiFallback
                            },
                        }
                    }
                    _ => {
                        let mut tiles = TileSet::new(win);
                        tiles.add_dirty(win);
                        FrameDiff {
                            window: win,
                            changed_tiles: tiles.len(),
                            regions: tiles.regions(),
                            source: CaptureSource::GdiFallback,
                        }
                    }
                },
            };
            self.cached = Some((win, Arc::clone(&pic)));
            Ok((diff, pic))
        }
    }
}

#[cfg(windows)]
pub use win_dxgi::DxgiEyes;

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, b: u8, g: u8, r: u8) -> Picture {
        let mut bgra = vec![0u8; w * h * 4];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[0] = b;
            px[1] = g;
            px[2] = r;
            px[3] = 255;
        }
        Picture { w, h, bgra }
    }

    fn set_px(p: &mut Picture, x: usize, y: usize, b: u8, g: u8, r: u8) {
        let i = (y * p.w + x) * 4;
        p.bgra[i] = b;
        p.bgra[i + 1] = g;
        p.bgra[i + 2] = r;
        p.bgra[i + 3] = 255;
    }

    #[test]
    fn diff_from_rects_ignores_outside_window() {
        let win = Rect { left: 100, top: 100, right: 300, bottom: 300 };
        let outside = Rect { left: 0, top: 0, right: 50, bottom: 50 };
        let d = diff_from_rects(win, &[outside], &[]);
        assert!(d.is_unchanged());
        assert_eq!(d.source, CaptureSource::Unchanged);
        assert!(d.regions.is_empty());
    }

    #[test]
    fn diff_from_rects_merges_dirty_and_move_tiles() {
        let win = Rect { left: 100, top: 100, right: 300, bottom: 300 };
        let dirty = Rect { left: 110, top: 110, right: 120, bottom: 120 };
        let mv = MoveRect {
            src_x: 110,
            src_y: 110,
            dst: Rect { left: 140, top: 110, right: 150, bottom: 120 },
        };
        let d = diff_from_rects(win, &[dirty], &[mv]);
        assert!(!d.is_unchanged());
        assert_eq!(d.source, CaptureSource::Dxgi);
        assert_eq!(d.changed_tiles, 2);
        assert_eq!(d.regions.len(), 1);
    }

    #[test]
    fn diff_pictures_detects_changed_tiles_and_ignores_noise() {
        let before = solid(64, 64, 255, 255, 255);
        let mut noisy = before.clone();
        set_px(&mut noisy, 5, 5, 253, 255, 255);
        let dn = diff_pictures(&before, &noisy, 4);
        assert_eq!(dn.changed_pixels, 0);
        assert_eq!(dn.changed_tiles, 0);

        let mut drawn = before.clone();
        for x in 10..20 {
            set_px(&mut drawn, x, 10, 0, 0, 255);
        }
        let dd = diff_pictures(&before, &drawn, 4);
        assert_eq!(dd.changed_pixels, 10);
        assert_eq!(dd.changed_tiles, 1);
        assert_eq!(dd.regions.len(), 1);
    }

    #[test]
    fn grade_stroke_covers_all_outcomes() {
        let white = solid(64, 64, 255, 255, 255);
        assert!(matches!(grade_stroke(10, Some(&white), Some(&white), Some(0)), Outcome::SuspectedNoop(_)));

        let mut with_line = white.clone();
        for x in 10..22 {
            set_px(&mut with_line, x, 20, 0, 0, 0);
        }
        assert!(matches!(grade_stroke(12, Some(&white), Some(&with_line), Some(1)), Outcome::Confirmed(_)));

        let mut tiny = white.clone();
        set_px(&mut tiny, 10, 20, 0, 0, 0);
        assert!(matches!(grade_stroke(12, Some(&white), Some(&tiny), Some(1)), Outcome::Partial(_)));
        assert!(matches!(grade_stroke(1, Some(&white), Some(&tiny), Some(1)), Outcome::Confirmed(_)));
        assert!(matches!(grade_stroke(10, None, None, Some(2)), Outcome::Partial(_)));
        assert!(matches!(grade_stroke(10, None, None, None), Outcome::Unverifiable(_)));
    }
}
