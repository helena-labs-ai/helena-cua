# Phase 2: T3 (open a folder in File Explorer) by script (2026-12-26)

`hc_t3`, no model, keyboard only, Windows 11 (French). Task: open a new Explorer window, go to
`C:\Windows\Web` through the address bar, check, close that window.

**Result: 10/10 pass, 1.1 to 2.3 s each.** Baseline (Freefall alone, same task): fail, the trailing
newline of the path was rejected by its safety gate.

- **Proof:** the folder reported by the shell for *our* window handle (`IShellWindows`), not the
  window title.
- **Negative control:** same run told to expect `C:\Windows\Media` → reports `fail`, as it must.
- A path with a space (`E:\Projets IA`) passed once, with the first version of the script.
- Explorer windows already open are never typed into nor closed.

## What failed first

The first version passed 1/1, then 4/5. In the failed run the address bar got the focus at once,
then lost it, most likely while the new window was still loading. The typed text could not be read
back (`unverifiable`), so Enter was never sent. Fix: the focus must stay in the field for 250 ms, it is
re-checked before every character, and the step is retried. The same early loss of focus then
happened in 2 of the 10 final runs, and both recovered on the second try.

## Known cost

In the other 8 runs the first Ctrl+L had no effect within 1.2 s and a second one was needed. That
wait is about half of the run time; it can be shortened.
