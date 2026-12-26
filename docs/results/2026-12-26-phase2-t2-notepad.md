# Phase 2 — T2 (Notepad) replayed by script, no model

Date: 2026-12-26 · Windows 11, French UI · `hc_t2 30` (30 ms between characters) · keyboard only, mouse never used.

## Result

| run | result | total | typing fixes | save dialog | Enter | file on disk |
|---|---|---|---|---|---|---|
| 1 | pass | 3.94 s | 1 | found | allowed by policy | `helena-cua bench ok` |
| 2 | pass | 3.62 s | 1 | found | allowed by policy | `helena-cua bench ok` |
| 3 | pass | 3.61 s | 1 | found | allowed by policy | `helena-cua bench ok` |

Baseline (Freefall alone, same task): fail — spaces blocked by its Enter/Space guard, and the file
ended as `helena-cua kkkkkkkk` while the agent reported success.

Each step is graded on its effect read back with UI Automation (`confirmed` / `partial` /
`unverifiable` / `suspected_noop` / `refused`). Success = the file on disk holds the text, then the
tab is closed and no window shows the file any more.

## What the read-back caught on the way (all real runs, in order)

1. **New Notepad not in front.** The launched window stayed behind the browser; nothing was typed
   (`refused`). Fix: find the untitled window and bring it to the front (Alt-tap trick), check again.
2. **Unicode-packet space garbles the next character**: `bench ok` came out as `eench kk`
   (`partial`, stopped before saving). Fix: send the real Space key.
3. **The app rewrites text after a Space**: `bench ` became `Bench ` — most likely Notepad's
   autocorrect, not confirmed. Typing is now verified **character by character**; a single wrong
   character is erased and retyped, and a same-length case-only rewrite is undone with one Ctrl+Z.
   Each run needed exactly one such fix.
4. **Our own test harness bug**: a wait condition failed to parse, two runs started at once and
   fought over the same window. Both were stopped by the checks (`refused` / `partial`), nothing was
   saved. Lesson kept: never run two gesture scripts at the same time.

Every failed run emptied and closed the tab it opened (`cleanup: confirmed`), except one leftover
tab from the overlapping runs, which the cleaner refused to touch because the focused text was not
recognisably ours.

## Other numbers

- `hc_focus context` (focused element + its dialog, walking up the tree only): **22 ms**, against
  379 ms for the full walk of the Paint save dialog this morning, and it no longer reads the
  dialog's file list.
- Typing: ~1.25 s for 19 characters with per-character read-back.

## Not yet done

T1 (Paint) and T3 (Explorer) by script, 5 runs each as the roadmap asks; mouse gestures; UIA
invoke / set-focus actions.
