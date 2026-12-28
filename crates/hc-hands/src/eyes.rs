//! DXGI dirty/move rectangle eyes backed by `hc-tiles`, with direct GPU staging readback
//! of only the changed tile regions, automatic access-loss recovery, and a GDI pixel-diff
//! fallback when DXGI Desktop Duplication is unavailable.
//!
//! Pure tile, box-clamping, and pixel-diff logic lives here and is tested on every platform;
//! the Windows DXGI/D3D11 session lives behind `#[cfg(windows)]`.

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

/// Clamped texture-space rectangle for `ID3D11DeviceContext::CopySubresourceRegion`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyBox {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl CopyBox {
    pub fn width(self) -> u32 {
        self.right.saturating_sub(self.left)
    }

    pub fn height(self) -> u32 {
        self.bottom.saturating_sub(self.top)
    }
}

/// Convert a window-relative dirty region into a clamped desktop-texture `CopyBox`.
/// Returns `None` when the region lies outside the texture or is empty.
pub fn region_to_desktop_box(
    window: Rect,
    region_rel: Rect,
    desktop_origin: (i32, i32),
    tex_w: u32,
    tex_h: u32,
) -> Option<CopyBox> {
    let win_w = (window.right - window.left).max(0);
    let win_h = (window.bottom - window.top).max(0);
    if win_w == 0 || win_h == 0 || tex_w == 0 || tex_h == 0 {
        return None;
    }
    let rel_l = region_rel.left.clamp(0, win_w);
    let rel_t = region_rel.top.clamp(0, win_h);
    let rel_r = region_rel.right.clamp(0, win_w);
    let rel_b = region_rel.bottom.clamp(0, win_h);
    if rel_l >= rel_r || rel_t >= rel_b {
        return None;
    }
    let abs_l = window.left.saturating_add(rel_l).saturating_sub(desktop_origin.0);
    let abs_t = window.top.saturating_add(rel_t).saturating_sub(desktop_origin.1);
    let abs_r = window.left.saturating_add(rel_r).saturating_sub(desktop_origin.0);
    let abs_b = window.top.saturating_add(rel_b).saturating_sub(desktop_origin.1);

    let max_x = tex_w as i32;
    let max_y = tex_h as i32;
    let left = abs_l.clamp(0, max_x) as u32;
    let top = abs_t.clamp(0, max_y) as u32;
    let right = abs_r.clamp(0, max_x) as u32;
    let bottom = abs_b.clamp(0, max_y) as u32;
    if left >= right || top >= bottom {
        None
    } else {
        Some(CopyBox { left, top, right, bottom })
    }
}

/// Patch a `w x h` BGRA rectangle from a strided source buffer (such as a mapped D3D11 staging
/// texture) into `dst` at `(dst_x, dst_y)`, safely clamping to both buffers.
#[allow(clippy::too_many_arguments)]
pub fn patch_bgra_region(
    dst: &mut Picture,
    dst_x: usize,
    dst_y: usize,
    src_bytes: &[u8],
    src_pitch: usize,
    src_x: usize,
    src_y: usize,
    w: usize,
    h: usize,
) {
    if w == 0 || h == 0 || dst_x >= dst.w || dst_y >= dst.h || src_pitch == 0 {
        return;
    }
    let copy_w = w.min(dst.w - dst_x);
    let copy_h = h.min(dst.h - dst_y);
    let row_bytes = copy_w * 4;
    let dst_pitch = dst.w * 4;

    for row in 0..copy_h {
        let s_off = (src_y + row).saturating_mul(src_pitch).saturating_add(src_x.saturating_mul(4));
        let d_off = (dst_y + row).saturating_mul(dst_pitch).saturating_add(dst_x.saturating_mul(4));
        if s_off + row_bytes > src_bytes.len() || d_off + row_bytes > dst.bgra.len() {
            break;
        }
        dst.bgra[d_off..d_off + row_bytes].copy_from_slice(&src_bytes[s_off..s_off + row_bytes]);
    }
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
    // `TileSet` answers in the coordinates of its window, here the desktop: bring them back to the
    // window, or the readback patches the wrong place and leaves a stale band on the left and top.
    let regions = tiles
        .regions()
        .into_iter()
        .map(|r| Rect {
            left: r.left - window.left,
            top: r.top - window.top,
            right: r.right - window.left,
            bottom: r.bottom - window.top,
        })
        .collect();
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
    use crate::dpi::{rect_contains, select_output_for_window, OutputMatch};
    use crate::see;
    use std::mem::size_of;
    use std::sync::Arc;
    use windows::core::Interface;
    use windows::Win32::Foundation::{HMODULE, HWND, RECT};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
        D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
        IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_INVALID_CALL, DXGI_ERROR_NOT_FOUND,
        DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_MOVE_RECT,
    };

    type PollResult = Result<(FrameDiff, Option<Arc<Picture>>), (bool, String)>;

    fn to_rect(r: RECT) -> Rect {
        Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct DxgiOutputInfo {
        adapter_idx: u32,
        output_idx: u32,
        desktop: Rect,
    }

    /// Enumerate all desktop-attached DXGI outputs across every graphics adapter.
    fn enumerate_dxgi_outputs() -> Vec<DxgiOutputInfo> {
        let mut out = Vec::new();
        unsafe {
            let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
                return out;
            };
            let mut ai = 0u32;
            loop {
                let adapter = match factory.EnumAdapters1(ai) {
                    Ok(a) => a,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(_) => break,
                };
                let mut oi = 0u32;
                loop {
                    let output = match adapter.EnumOutputs(oi) {
                        Ok(o) => o,
                        Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                        Err(_) => break,
                    };
                    if let Ok(desc) = output.GetDesc() {
                        if desc.AttachedToDesktop.as_bool() {
                            let desktop = to_rect(desc.DesktopCoordinates);
                            if desktop.right > desktop.left && desktop.bottom > desktop.top {
                                out.push(DxgiOutputInfo { adapter_idx: ai, output_idx: oi, desktop });
                            }
                        }
                    }
                    oi += 1;
                }
                ai += 1;
            }
        }
        out
    }

    struct StagingTex {
        w: u32,
        h: u32,
        fmt: DXGI_FORMAT,
        tex: ID3D11Texture2D,
    }

    struct DxgiSession {
        adapter_idx: u32,
        output_idx: u32,
        desktop: Rect,
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        dup: IDXGIOutputDuplication,
        origin_x: i32,
        origin_y: i32,
        staging: Option<StagingTex>,
    }

    impl DxgiSession {
        fn open_for(adapter_idx: u32, output_idx: u32) -> Result<Self, String> {
            unsafe {
                let factory: IDXGIFactory1 =
                    CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1: {e}"))?;
                let adapter1 = factory
                    .EnumAdapters1(adapter_idx)
                    .map_err(|e| format!("EnumAdapters1({adapter_idx}): {e}"))?;
                let adapter: IDXGIAdapter =
                    adapter1.cast().map_err(|e| format!("IDXGIAdapter: {e}"))?;
                let output = adapter1
                    .EnumOutputs(output_idx)
                    .map_err(|e| format!("EnumOutputs({output_idx}): {e}"))?;
                let desc = output.GetDesc().map_err(|e| format!("GetDesc: {e}"))?;
                let desktop = to_rect(desc.DesktopCoordinates);

                let mut device: Option<ID3D11Device> = None;
                let mut context: Option<ID3D11DeviceContext> = None;
                D3D11CreateDevice(
                    Some(&adapter),
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
                let device = device.ok_or_else(|| "D3D11CreateDevice returned None".to_string())?;
                let context = context.ok_or_else(|| "D3D11CreateDevice returned no context".to_string())?;
                let out1: IDXGIOutput1 = output.cast().map_err(|e| format!("IDXGIOutput1: {e}"))?;
                let dup = out1.DuplicateOutput(&device).map_err(|e| format!("DuplicateOutput: {e}"))?;
                Ok(Self {
                    adapter_idx,
                    output_idx,
                    desktop,
                    device,
                    context,
                    dup,
                    origin_x: desktop.left,
                    origin_y: desktop.top,
                    staging: None,
                })
            }
        }

        fn open_primary(outputs: &[DxgiOutputInfo]) -> Result<Self, String> {
            let origin_pt = Rect { left: 0, top: 0, right: 1, bottom: 1 };
            let target = outputs
                .iter()
                .find(|o| rect_contains(o.desktop, origin_pt))
                .or_else(|| outputs.first())
                .ok_or_else(|| "no attached DXGI outputs".to_string())?;
            Self::open_for(target.adapter_idx, target.output_idx)
        }

        fn ensure_staging(&mut self, w: u32, h: u32, fmt: DXGI_FORMAT) -> Result<ID3D11Texture2D, String> {
            if let Some(st) = &self.staging {
                if st.w == w && st.h == h && st.fmt == fmt {
                    return Ok(st.tex.clone());
                }
            }
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: fmt,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut tex))
                    .map_err(|e| format!("CreateTexture2D staging: {e}"))?;
            }
            let tex = tex.ok_or_else(|| "CreateTexture2D returned None".to_string())?;
            self.staging = Some(StagingTex { w, h, fmt, tex: tex.clone() });
            Ok(tex)
        }

        /// Copy only `regions` (or the full `window` when `base` is `None`) from `desktop_tex`
        /// into the reusable CPU-read staging texture and patch into `base` (zero extra allocation
        /// when `Arc::make_mut` has refcount 1).
        fn readback_regions(
            &mut self,
            desktop_tex: &ID3D11Texture2D,
            window: Rect,
            regions: &[Rect],
            base: Option<Arc<Picture>>,
        ) -> Result<Arc<Picture>, String> {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe {
                desktop_tex.GetDesc(&mut desc);
            }
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM && desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM_SRGB {
                return Err(format!("unsupported DXGI format {:?}", desc.Format));
            }
            let win_w = window.right - window.left;
            let win_h = window.bottom - window.top;
            if win_w <= 0 || win_h <= 0 {
                return Err("empty window rect".into());
            }
            // Window must lie completely within the duplicated output for direct GPU readback.
            let rel_l = window.left - self.origin_x;
            let rel_t = window.top - self.origin_y;
            let rel_r = window.right - self.origin_x;
            let rel_b = window.bottom - self.origin_y;
            if rel_l < 0 || rel_t < 0 || rel_r > desc.Width as i32 || rel_b > desc.Height as i32 {
                return Err("window outside duplicated output".into());
            }

            let staging = self.ensure_staging(desc.Width, desc.Height, desc.Format)?;
            let full_rel = Rect { left: 0, top: 0, right: win_w, bottom: win_h };
            let incremental = base.is_some() && !regions.is_empty();
            let to_copy: Vec<Rect> = if incremental { regions.to_vec() } else { vec![full_rel] };

            let mut boxes: Vec<(Rect, CopyBox)> = Vec::with_capacity(to_copy.len());
            for r in to_copy {
                if let Some(b) = region_to_desktop_box(window, r, (self.origin_x, self.origin_y), desc.Width, desc.Height) {
                    boxes.push((r, b));
                }
            }
            if boxes.is_empty() {
                if let Some(pic) = base {
                    return Ok(pic);
                }
                return Err("no valid copy boxes".into());
            }

            unsafe {
                for &(_, b) in &boxes {
                    let src_box = D3D11_BOX {
                        left: b.left,
                        top: b.top,
                        front: 0,
                        right: b.right,
                        bottom: b.bottom,
                        back: 1,
                    };
                    self.context.CopySubresourceRegion(
                        &staging,
                        0,
                        b.left,
                        b.top,
                        0,
                        desktop_tex,
                        0,
                        Some(&src_box),
                    );
                }

                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                self.context
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|e| format!("Map staging: {e}"))?;

                let pitch = mapped.RowPitch as usize;
                let total_bytes = pitch.saturating_mul(desc.Height as usize);
                let src_slice = std::slice::from_raw_parts(mapped.pData as *const u8, total_bytes);

                let mut pic = base.unwrap_or_else(|| {
                    Arc::new(Picture {
                        w: win_w as usize,
                        h: win_h as usize,
                        bgra: vec![0u8; (win_w as usize) * (win_h as usize) * 4],
                    })
                });
                let pic_mut = Arc::make_mut(&mut pic);
                for &(_, b) in &boxes {
                    let dst_x = (b.left as i32 - rel_l).max(0) as usize;
                    let dst_y = (b.top as i32 - rel_t).max(0) as usize;
                    patch_bgra_region(
                        pic_mut,
                        dst_x,
                        dst_y,
                        src_slice,
                        pitch,
                        b.left as usize,
                        b.top as usize,
                        b.width() as usize,
                        b.height() as usize,
                    );
                }

                self.context.Unmap(&staging, 0);
                Ok(pic)
            }
        }
    }

    /// Multi-monitor DXGI Desktop Duplication watcher with direct GPU tile readback,
    /// automatic output switching & access-loss recovery, and GDI fallback.
    pub struct DxgiEyes {
        outputs: Vec<DxgiOutputInfo>,
        session: Option<DxgiSession>,
        cached: Option<(Rect, Arc<Picture>)>,
        pub recoveries: u32,
        pub gpu_readbacks: u32,
        pub output_switches: u32,
    }

    impl Default for DxgiEyes {
        fn default() -> Self {
            Self::new()
        }
    }

    impl DxgiEyes {
        /// Enumerate all DXGI outputs and open the primary output if possible;
        /// falls back cleanly to GDI if unavailable.
        pub fn new() -> Self {
            let outputs = enumerate_dxgi_outputs();
            let session = DxgiSession::open_primary(&outputs).ok();
            Self {
                outputs,
                session,
                cached: None,
                recoveries: 0,
                gpu_readbacks: 0,
                output_switches: 0,
            }
        }

        pub fn has_dxgi(&self) -> bool {
            self.session.is_some()
        }

        /// Number of desktop-attached DXGI outputs discovered across all adapters.
        pub fn output_count(&self) -> usize {
            self.outputs.len()
        }

        /// Ensure `self.session` duplicates the output fully containing `window`.
        /// Returns `Ok(true)` when DXGI can cover `window` on a single output, `Ok(false)` when
        /// the window spans multiple monitors or lies outside all outputs (caller falls back to GDI).
        fn ensure_session_for(&mut self, window: Rect) -> Result<bool, String> {
            let rects: Vec<Rect> = self.outputs.iter().map(|o| o.desktop).collect();
            let mut matched = select_output_for_window(&rects, window);
            if matches!(matched, OutputMatch::None) {
                self.outputs = enumerate_dxgi_outputs();
                let refreshed: Vec<Rect> = self.outputs.iter().map(|o| o.desktop).collect();
                matched = select_output_for_window(&refreshed, window);
            }
            let target = match matched {
                OutputMatch::SingleFull(idx) => self.outputs[idx],
                OutputMatch::MultiSpan(_) | OutputMatch::None => return Ok(false),
            };
            if let Some(s) = &self.session {
                if s.adapter_idx == target.adapter_idx
                    && s.output_idx == target.output_idx
                    && rect_contains(s.desktop, window)
                {
                    return Ok(true);
                }
            }
            let had_session = self.session.is_some();
            // Drop old duplication before opening another on the same or different output.
            self.session = None;
            let new_sess = DxgiSession::open_for(target.adapter_idx, target.output_idx)?;
            self.session = Some(new_sess);
            if had_session {
                self.output_switches += 1;
            }
            Ok(true)
        }

        /// Poll DXGI dirty and move rectangles for `window` (in virtual-desktop coordinates).
        /// Returns `Ok(FrameDiff)` on DXGI success or timeout; `Err` if DXGI is unavailable
        /// or the window spans multiple monitors (after attempting one automatic recovery on access loss).
        pub fn poll_window(&mut self, window: Rect, timeout_ms: u32) -> Result<FrameDiff, String> {
            if !self.ensure_session_for(window)? {
                return Err("window spans multiple monitors or lies outside DXGI outputs".into());
            }
            match self.poll_once(window, timeout_ms, false, None) {
                Ok((diff, _)) => Ok(diff),
                Err((lost, msg)) if lost => {
                    self.session = None;
                    self.recoveries += 1;
                    self.outputs = enumerate_dxgi_outputs();
                    if self.ensure_session_for(window).unwrap_or(false) {
                        Ok(diff_from_rects(window, &[window], &[]))
                    } else {
                        Err(msg)
                    }
                }
                Err((_, msg)) => Err(msg),
            }
        }

        fn poll_once(
            &mut self,
            window: Rect,
            timeout_ms: u32,
            want_pixels: bool,
            base: Option<Arc<Picture>>,
        ) -> PollResult {
            let s = self.session.as_mut().ok_or_else(|| (false, "no DXGI session".into()))?;
            let mut fi = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            unsafe {
                match s.dup.AcquireNextFrame(timeout_ms, &mut fi, &mut res) {
                    Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                        return Ok((FrameDiff::unchanged(window), None));
                    }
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

                let diff = diff_from_rects(window, &dirty_out, &moves_out);
                let mut pic_out = None;
                if want_pixels {
                    if let Some(r_res) = res.as_ref() {
                        if let Ok(tex) = r_res.cast::<ID3D11Texture2D>() {
                            if let Ok(pic) = s.readback_regions(&tex, window, &diff.regions, base) {
                                pic_out = Some(pic);
                            }
                        }
                    }
                }

                drop(res);
                let _ = s.dup.ReleaseFrame();
                Ok((diff, pic_out))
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

        /// Capture `r` of window `h`, picking the DXGI output covering `r` (including negative
        /// virtual-desktop coordinates on secondary monitors), using direct GPU staging readback
        /// of ONLY the dirty `hc-tiles` regions whenever DXGI has a frame available, skipping
        /// readback when zero tiles changed and the cache matches, and falling back cleanly to
        /// GDI `BitBlt` when the window spans multiple monitors, on access loss, or on unsupported layouts.
        pub fn capture_if_changed(
            &mut self,
            h: HWND,
            r: RECT,
            force: bool,
        ) -> Result<(FrameDiff, Arc<Picture>), String> {
            let win = to_rect(r);
            let can_dxgi = self.ensure_session_for(win).unwrap_or(false);

            let base_for_gpu = match &self.cached {
                Some((cached_rect, cached_pic)) if *cached_rect == win => Some(Arc::clone(cached_pic)),
                _ => None,
            };

            let dxgi_res = if can_dxgi && self.session.is_some() {
                match self.poll_once(win, 0, true, base_for_gpu) {
                    Ok(v) => Some(v),
                    Err((lost, _)) if lost => {
                        self.session = None;
                        self.recoveries += 1;
                        self.outputs = enumerate_dxgi_outputs();
                        let _ = self.ensure_session_for(win);
                        None
                    }
                    Err(_) => None,
                }
            } else {
                None
            };

            if let Some((diff, gpu_pic)) = dxgi_res {
                if !force && diff.is_unchanged() {
                    if let Some((cached_rect, cached_pic)) = &self.cached {
                        if *cached_rect == win {
                            return Ok((diff, Arc::clone(cached_pic)));
                        }
                    }
                }
                if let Some(pic) = gpu_pic {
                    self.gpu_readbacks += 1;
                    let final_diff = if !diff.is_unchanged() {
                        diff
                    } else {
                        diff_from_rects(win, &[win], &[])
                    };
                    self.cached = Some((win, Arc::clone(&pic)));
                    return Ok((final_diff, pic));
                }
            }

            // GDI fallback (no new DXGI frame on forced capture, DXGI unavailable, or multi-monitor span).
            let pic = Arc::new(see::capture(h, r)?);
            let diff = match &self.cached {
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
                    FrameDiff { source: CaptureSource::GdiFallback, ..diff_from_rects(win, &[win], &[]) }
                }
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
    fn diff_from_rects_merges_dirty_and_move_tiles() {
        let win = Rect { left: 100, top: 200, right: 356, bottom: 456 };
        let dirty = [Rect { left: 110, top: 210, right: 120, bottom: 220 }];
        let moves = [MoveRect {
            src_x: 132,
            src_y: 200,
            dst: Rect { left: 164, top: 200, right: 196, bottom: 232 },
        }];
        let d = diff_from_rects(win, &dirty, &moves);
        assert_eq!(d.source, CaptureSource::Dxgi);
        assert!(d.changed_tiles >= 3);
        assert!(!d.regions.is_empty());
    }

    #[test]
    fn diff_from_rects_regions_are_window_relative() {
        let win = Rect { left: 60, top: 40, right: 960, bottom: 940 };
        let d = diff_from_rects(win, &[Rect { left: 61, top: 41, right: 70, bottom: 50 }], &[]);
        assert_eq!(d.regions, vec![Rect { left: 0, top: 0, right: 32, bottom: 32 }]);
        let b = region_to_desktop_box(win, d.regions[0], (0, 0), 1920, 1200).unwrap();
        assert_eq!(b, CopyBox { left: 60, top: 40, right: 92, bottom: 72 });
    }

    #[test]
    fn diff_from_rects_ignores_outside_window() {
        let win = Rect { left: 100, top: 100, right: 200, bottom: 200 };
        let dirty = [Rect { left: 0, top: 0, right: 50, bottom: 50 }];
        let d = diff_from_rects(win, &dirty, &[]);
        assert_eq!(d.source, CaptureSource::Unchanged);
        assert!(d.is_unchanged());
    }

    #[test]
    fn diff_pictures_detects_changed_tiles_and_ignores_noise() {
        let a = solid(64, 64, 255, 255, 255);
        let mut b = a.clone();
        set_px(&mut b, 5, 5, 253, 255, 255);
        assert_eq!(diff_pictures(&a, &b, 4).changed_pixels, 0);

        set_px(&mut b, 40, 40, 0, 0, 0);
        let d = diff_pictures(&a, &b, 4);
        assert_eq!(d.changed_pixels, 1);
        assert_eq!(d.changed_tiles, 1);
        assert_eq!(d.regions, vec![Rect { left: 32, top: 32, right: 64, bottom: 64 }]);
    }

    #[test]
    fn grade_stroke_covers_all_outcomes() {
        let a = solid(64, 64, 255, 255, 255);
        let mut b = a.clone();
        for x in 10..20 {
            set_px(&mut b, x, 15, 0, 0, 0);
        }
        assert!(matches!(grade_stroke(10, Some(&a), Some(&b), Some(1)), Outcome::Confirmed(_)));
        assert!(matches!(grade_stroke(10, Some(&a), Some(&a), Some(0)), Outcome::SuspectedNoop(_)));
        assert!(matches!(grade_stroke(10, Some(&a), Some(&a), Some(2)), Outcome::Partial(_)));
        assert!(matches!(grade_stroke(10, None, None, None), Outcome::Unverifiable(_)));
    }

    #[test]
    fn region_to_desktop_box_clamps_and_offsets_cleanly() {
        let win = Rect { left: 100, top: 200, right: 400, bottom: 500 };
        let reg = Rect { left: 32, top: 64, right: 128, bottom: 160 };
        let b = region_to_desktop_box(win, reg, (0, 0), 1920, 1080).unwrap();
        assert_eq!(b, CopyBox { left: 132, top: 264, right: 228, bottom: 360 });

        // With non-zero desktop origin and clamping at texture edge.
        let b2 = region_to_desktop_box(win, Rect { left: 0, top: 0, right: 500, bottom: 500 }, (50, 100), 300, 350).unwrap();
        assert_eq!(b2, CopyBox { left: 50, top: 100, right: 300, bottom: 350 });

        // Outside texture returns None.
        assert!(region_to_desktop_box(win, reg, (1000, 1000), 100, 100).is_none());
    }

    #[test]
    fn patch_bgra_region_copies_strided_subrect_only() {
        let mut dst = solid(8, 8, 255, 255, 255);
        // Simulate a 16px-wide staging texture with extra row padding (pitch = 80 bytes).
        let src_pitch = 80usize;
        let mut src = vec![0u8; src_pitch * 12];
        // Fill source subrect at (x=4..7, y=2..5) with pure blue (B=10, G=20, R=30, A=255).
        for y in 2..5 {
            for x in 4..7 {
                let off = y * src_pitch + x * 4;
                src[off] = 10;
                src[off + 1] = 20;
                src[off + 2] = 30;
                src[off + 3] = 255;
            }
        }
        patch_bgra_region(&mut dst, 1, 2, &src, src_pitch, 4, 2, 3, 3);
        // Patched pixels hold (10, 20, 30), untouched pixels stay (255, 255, 255).
        let p_in = (2 * 8 + 1) * 4;
        assert_eq!(&dst.bgra[p_in..p_in + 4], &[10, 20, 30, 255]);
        let p_in2 = (4 * 8 + 3) * 4;
        assert_eq!(&dst.bgra[p_in2..p_in2 + 4], &[10, 20, 30, 255]);
        let p_out = 0;
        assert_eq!(&dst.bgra[p_out..p_out + 4], &[255, 255, 255, 255]);
    }

    #[test]
    fn region_to_desktop_box_handles_negative_secondary_monitor_origin() {
        // Secondary monitor positioned at (-1920, -200)..(0, 880).
        let win = Rect { left: -1600, top: -120, right: -1000, bottom: 280 };
        let reg = Rect { left: 64, top: 32, right: 192, bottom: 160 };
        let b = region_to_desktop_box(win, reg, (-1920, -200), 1920, 1080).unwrap();
        // (-1600 + 64) - (-1920) = 384; (-120 + 32) - (-200) = 112
        assert_eq!(b, CopyBox { left: 384, top: 112, right: 512, bottom: 240 });
    }
}

