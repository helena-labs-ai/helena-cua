# 2026-12-26 — first dirty-rects probe

Setup: Windows 11, one 1920×1200 display, Rust 1.100, `windows` 0.58, release build (7 s).

| Measure | Value |
|---|---|
| Cost of reading dirty-rect metadata | ≤ 28 µs per frame |
| Frames delivered at "rest" | ~270 per second |
| Area changed per frame at "rest" | 16.9 % of the screen |
| Stroke-to-dirty-rect latency | **not valid** (see below) |

## What we learned
- Reading the metadata is essentially free: the idea of watching changed regions holds.
- A desktop is never still. An animated web page in the foreground kept ~17 % of the screen
  dirty on every frame. Rectangles must be filtered to the target window, or captured per
  window (Windows.Graphics.Capture), otherwise the signal is noise.
- The run is **not conclusive**: Paint did not come to the foreground, so the stroke and the
  Ctrl+Z went to the browser. The reported 935 ms median latency is a false match between the
  stroke points and unrelated dirty regions.

## Fixed since
- The probe now verifies the foreground window before and right before sending input,
  and exits with code 2 without sending anything otherwise.

## Next
- Keep only rectangles inside the target window.
- Compare with Windows.Graphics.Capture (`DirtyRegion` per window).
- Rerun with Paint really in front; publish the numbers as they come.

## Run 2 (same day, foreground guard + per-window clipping)

Paint was brought to the foreground (Alt tap + `SetForegroundWindow`, then checked with
`GetForegroundWindow`) before any input. Paint window: 1048 x 864 px on a 1920 x 1200 screen.

| phase | duration | frames (whole screen) | frames touching Paint | changed pixels inside Paint |
|---|---|---|---|---|
| idle (includes Paint activation) | 1902 ms | 460 | 10 | 6.3 MB |
| stroke | 741 ms | 177 | 11 | 10.6 MB |
| after stroke | 700 ms | 168 | **0** | 0 |
| Ctrl+Z | 1457 ms | 350 | 2 | 2.6 MB |

- The whole-screen noise (about 240 frames/s, ~12 % of the screen) comes from another window
  (rects at x 20..379, outside Paint). Clipped to the target window it disappears:
  **0 frames touch Paint once the stroke is done**, so "nothing changed, do not call the model"
  is reliable per window.
- Paint repaints in large blocks (27 % of its window per touched frame while drawing), so 32 px
  tiles save little on Paint itself; the gain is in skipping idle frames, not in smaller frames.
- All 41 stroke points fell inside a dirty rect; median 195 ms, p90 444 ms. Rects are large,
  so this is an upper-bound match, not a precise input-to-photon latency.
- Metadata cost stays under 50 us per frame.
- Not checked: no screenshot was taken, so the stroke and the undo are inferred from the dirty rects.
