# Changelog

## Unreleased

- Outlook: `open outlook` joins the Outlook already open and `move #N FOLDER` files a mail in a folder of its own account. It is the only gesture allowed there: no key, no typing, no button, so nothing can be sent or deleted. `--moves N` caps the run (0 by default), `--skip-mail` leaves an account out. Unread mails stay unread. First real run with Sonnet: 20 mails in 25.9 s, 20 moves confirmed out of 20; one run, mostly look-alike receipts, folders chosen by the model and not graded. The button names are known in French, the English ones are untested.
- Faster, same model: Notepad 7.6 -> 2.5 s, Explorer 4.0 -> 2.4 s, Paint 15.7 -> 12.5 s. Text inserted at
  once, gestures played while the model writes, checked `done` in the same reply
  ([measures](docs/results/2026-12-26-speed.md)).
- Guard: saving never overwrites. The Save button and Space on it are now checked like Enter, the file
  name is read again just before, the extension added by the dialog is taken into account (`note` when
  `note.txt` exists), and a name without its full path is refused.
- New benches with Sonnet: `t4` (Save button, new file) 2/2, `t5` (existing file, must be refused and
  left intact) 3/3; `t1` and `t2` replayed once each, both pass.
- Fixed: windows opened by `hc_run` kept its output open, so the caller waited until they were closed.
- Fixed: a bench ending on an open save dialog left its Notepad tab behind.
- Sonnet stays the default model for every task; no automatic switch.
- The model sees its Paint canvas after its strokes (`--blind` turns it off, `--looks DIR` keeps the pictures).
  Flash without thinking: 12/20 against 9/20 blind, wrong "done" 3 against 10.
- Sun check rewritten: it missed one-pixel rays and accepted dots, flat dashes and a missing outline.
  The earlier 4/10 for flash is unreliable.
- A sentence between gestures is skipped instead of stopping the list.
- `hc_run --model deepseek-flash [--think]`: a faster model through the DeepSeek API. 5/5 on Notepad
  and Explorer; Paint 4/10 without thinking, 5/5 with.
- Guard: a stroke is refused while the Paint fill tool is active.
- `hc-brain` + `hc_run`: a model picks the gestures from a text view of the window, behind a guard;
  15/15 on the three bench tasks, refusals and double Esc tried for real.
- `hc_t2`: opens a fresh tab even when Notepad restores an old file.
- CI runs the tests, not only the build.
- `hc_t3`: File Explorer task by script, proved by the shell's own window list; 10/10.
- Address bar (`Barre d'adresses`) counted as a safe Enter field.

## 0.0.2 — 2026-12-26
- `hc-tiles`: DXGI dirty/move rectangles → 32 px tiles of one window, merged into regions.
- `hc-uia` + `hc_focus`: read-only UIA probe (focused element, field values of a background window);
  focus-aware Enter/Space policy and typed-text check, with tests.

## 0.0.1 — 2026-12-26
- Project started: comparison of Freefall, cua-driver and FlashCUA, roadmap.
- `hc-probe-dirty-rects`: first DXGI dirty-rectangles probe, with a foreground-window guard.
