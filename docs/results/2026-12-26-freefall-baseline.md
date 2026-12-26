# Baseline: Freefall alone on the fixed bench (2026-12-26)

Setup: Freefall (Windows port), `--mode drive`, pilot and risk judge both Claude Sonnet 5.6,
default safety gate (`FREEFALL_LOW_RISK_FOCUS=0.05`), no human at the keyboard to answer
confirmations. One attempt per task, 150 s budget. Success is checked from outside
(file on disk, Explorer window location), never from the agent's own report.

| Task | Result | Wall time | Turns | Commands | Judge calls | Where it stopped |
|---|---|---|---|---|---|---|
| Paint: draw a sun, save as `hc_bench_sun` | FAIL | 28.9 s | 5 | 38 | 9 (19.2 s) | `press return` in the Save dialog: confirmation needed, nobody to answer |
| Notepad: type a line, Ctrl+S | FAIL | 15.6 s | 4 | 8 | 4 (9.3 s) | `type "..."` with spaces: counted as pressing the focused element, rejected |
| Explorer: open `C:\Windows\Web` | FAIL | 6.9 s / 4.6 s (rerun) | 3 / 1 | 4 / 4 | 1 | `type "C:\\Windows\\Web\n"`: the trailing newline is a Return, rejected |

**Score: 0 / 3.**

## What this says

1. The pilot's plans were sensible every time (draw, Ctrl+S, type name, Return; Win+E, Ctrl+L,
   type path). The failures come from the safety gate, not from the model.
2. The gate treats a space or a line break inside typed text like pressing whatever has focus.
   With an unknown focus and no human to confirm, ordinary typing is refused. The low-risk
   exception only covers a bare Return/Space, and only below a judged risk of 0.05.
3. Corrupted typing observed once: the Notepad file ended as `helena-cua kkkkkkkk` instead of
   `helena-cua bench ok` (eight characters replaced by `k`). Not investigated yet.
4. Judge latency dominates: on the Paint task, 19.2 s of the 28.9 s are spent in judge calls.

## Consequences for helena-cua

- Know the focus instead of guessing it: read the focused element from UI Automation before a
  Return or a space, so a filename box or an address bar is not treated like a Send button.
- Typing into a known text field must not be gated like a button press; a trailing newline is
  a separate, explicit `press return` with its own check.
- Fewer judge calls: rule out obviously safe actions locally, call the judge only when the
  target is unknown or its name is risky.
- Verify each typed string by reading the field value back (UIA ValuePattern).

The gate was not loosened for this baseline (no `--no-confirm`): the point is to measure
Freefall as it ships with our patches.
