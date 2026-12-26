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
