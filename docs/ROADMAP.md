# Roadmap

Every phase ends on a **measured** criterion. No phase starts before the previous one passes.

## Fixed benchmark
- **T1** draw a sun in Paint and save it under a given name
- **T2** type a text in Notepad and save it
- **T3** open a given folder in File Explorer

Per task, 5 runs: success (checked on the file or window, not on the agent's word), duration,
model calls, tokens, time the user's mouse is taken, confirmations asked.

## Phase 0 — baseline and feasibility
- [x] Read and compare Freefall, cua-driver, FlashCUA → [COMPARISON.md](COMPARISON.md)
- [x] Dirty-rects probe, first run → [results](results/2026-12-26-dirty-rects-probe.md)
- [x] Probe refuses to send input to an unverified window
- [x] Probe v2: filter rectangles to the target window
- [ ] Compare with Windows.Graphics.Capture
- [x] Benchmark scripts T1–T3 with automatic result checks
- [x] Baseline: Freefall on T1–T3: 0/3, blocked by its safety gate; judge calls = 19.2 s of 28.9 s on T1 ([results](results/2026-12-26-freefall-baseline.md))
- **Exit:** baseline numbers, and rectangles cover 100 % of a stroke. Fallback: tile diff in memory.

## Phase 1 — eyes (`hc-eyes`)
- [ ] DXGI capture with recovery after access loss
- [x] Rectangles → 32 px tiles of one window, merged into regions (`hc-tiles`, 18 + 1 tests)
- [ ] Encode only changed tiles
- [x] Focused element and field values read by UIA, no screenshot, no input (`hc-uia`) → [results](results/2026-12-26-uia-focus.md)
- [x] Filtered, diffable UIA tree with stable ids (`hc-brain::desk`)
- [ ] DPI scaling and multiple monitors
- **Exit:** still screen = zero frames produced; Notepad tree + one change read under 50 ms (target).

## Phase 2 — hands (`hc-hands`)
- [x] UIA actions: invoke, select, toggle, expand (`hc-brain`)
- [ ] UIA actions: focus, value
- [x] `SendInput`: Unicode typing char by char with read-back, shortcuts (`hc-hands`)
- [x] `SendInput`: click, drag, only inside the Paint canvas
- [x] Typed-text check: re-read the field, detect no-effect and garbled typing (`hc_uia::check_typed`)
- [x] Effect check after each gesture: Confirmed / Partial / Unverifiable / SuspectedNoop / Refused (typing, keys)
- [x] T2 replayed by script: 3/3 pass, ~3.6 s → [results](results/2026-12-26-phase2-t2-notepad.md)
- [x] T3 replayed by script: 10/10 pass, 1.1–2.3 s → [results](results/2026-12-26-phase2-t3-explorer.md)
- [x] T1 replayed by script (mouse): 10/10 pass, 5.7–5.9 s → [results](results/2026-12-26-phase2-t1-paint.md)
- [x] T2 by script: 7 passes in 8 runs; the failure (restored tab) is fixed and replayed
- [ ] Type file names with the keyboard (a `set_value` name was ignored by a save dialog)
- **Exit:** T1–T3 replayed by script, no model, 5/5, zero false "Confirmed".

## Phase 3 — guard (`hc-guard`), before any model drives
- [x] Focus-aware Enter/Space policy: allow / judge / ask (`hc_uia::decide`, 11 tests incl. the three baseline blocks)
- [x] Risky names (send, delete, pay, sign in) always need a human: refused before input
- [x] Input only to windows opened during the run; Enter never overwrites a file or starts a program
- [x] Save button, Space and Enter in a file dialog: refused if the file exists, with or without its extension, or if the path is not complete
- [ ] Low-risk Enter only below 0.05 and only if a judge saw the frame
- [x] Double Esc releases every key and button and ends the run
- **Exit:** tests for every refusal; emergency stop under 300 ms.

## Phase 4 — brain (`hc-brain`)
- [x] Claude Code login: one process per run, prompt cache works; images not tried
- [x] Action-language parser with tests, several gestures per reply
- [x] Default model: Sonnet for everything, no automatic switch (decided 2026-12-26); `--model` still picks another
- [ ] Append-only history, gesture age, shrunk then collapsed old frames
- [ ] Per-turn log, screenshots **not** stored by default
- [x] T1–T3 driven end to end: 15/15 → [results](results/2026-12-26-phase4-model-drives.md)
- [ ] Let the model look at the canvas (one cropped picture on demand)
- **Exit:** T1–T3 driven end to end.

## Phase 5 — comparison
- [ ] Same benchmark, same measures as phase 0
- **Target:** success ≥ baseline, less time and fewer tokens, mouse taken only for T1.
  Published as is, even if worse.

## Later
Live mode with mid-course correction · optional local voice · MCP server.

## Known risks
DXGI is blind on the secure desktop (lock screen, UAC) · some apps only accept real input ·
UIA is poor in games and canvases (pixels fallback) · the model is probably most of the latency.
