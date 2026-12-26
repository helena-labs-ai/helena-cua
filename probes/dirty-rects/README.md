# Probe: DXGI dirty rectangles

Question: can helena-cua watch the screen through the list of rectangles that changed,
instead of grabbing full screenshots?

What it does: duplicates the primary output with DXGI Desktop Duplication, records
`GetFrameDirtyRects` for ~5 s while it draws one stroke in Paint and undoes it (Ctrl+Z),
then prints frames, changed area, 32 px tiles and metadata cost per phase.

```powershell
# open Paint (mspaint) first, then:
cargo run --release -p hc-probe-dirty-rects
```

**It sends real input.** It refuses to do so (exit code 2) unless Paint is the foreground window.
Do not touch the mouse while it runs. Nothing is written to disk.

First results: [docs/results/2026-12-26-dirty-rects-probe.md](../../docs/results/2026-12-26-dirty-rects-probe.md).
