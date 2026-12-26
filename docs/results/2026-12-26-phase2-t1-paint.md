# Phase 2: T1 (draw a sun in Paint and save it) by script (2026-12-26)

`hc_t1`, no model, Windows 11 (French), Paint 11.2609. Task: open a new Paint window, draw an orange
circle and 8 rays, fill the disc in yellow, save as `hc_bench_sun_<time>.png`, close that window.

**Result: 10/10 pass, 5.7 to 5.9 s each.** Baseline (Freefall alone, same task): fail after 28.9 s.

![the saved file](t1-sun.png)

- **Proof:** the pixels of the saved PNG: every planned stroke has ink, the disc is yellow, the gaps
  between rays are white. Sending the strokes is graded `unverifiable`, never `confirmed`.
- **Negative control:** `--trap` skips one ray → `ray 2: 10 of 10 points have no ink`, `fail`.
- **Mouse:** real pointer, about 2.5 s per run, put back where it was. Tools and colours are chosen
  through UI Automation, without it. Each point must belong to our window, and the script is written to
  let go if someone else moves the pointer (that stop has not been tried with a real person yet).

## What failed first

1. Colour never confirmed: Paint writes `Couleur 1` with a no-break space. Names are now normalised.
2. Next version: one run with no readable PNG, one pass. Suspected cause, not proven: the check opened
   the file while Paint was still writing it. It now waits for the file name in Paint's title; the
   10 runs above were made after that change.

## Not covered

Paint in another language than French (English names are in the code, untested), other display scaling,
several monitors.
