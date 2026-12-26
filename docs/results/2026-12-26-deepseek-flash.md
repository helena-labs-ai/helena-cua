# A faster model: deepseek-flash (2026-12-26)

Same bench as [phase 4](2026-12-26-phase4-model-drives.md), same guard, same text view, no
screenshot. `deepseek-flash` through its API, thinking off or on (`--think`), on one kept-alive
connection. Verdicts come from the file or the window, never from the model.

> **Correction, same day:** the T1 check missed one-pixel rays, so the 4/10 below is unreliable.
> See [the later measure](2026-12-26-look.md).

## Final build

| Task | Model | Pass | Time per run (s) |
|---|---|---|---|
| T3 Explorer | deepseek-flash | 5/5 | 4.1 · 4.6 · 3.8 · 3.7 · 5.0 |
| T2 Notepad | deepseek-flash | 5/5 | 6.3 · 6.0 · 6.4 · 6.5 · 6.1 |
| T1 Paint | deepseek-flash | **4/10** | 12.7 to 33.3 |
| T1 Paint | deepseek-flash, thinking | 5/5 | 24.2 · 16.8 · 18.2 · 17.5 · 27.2 |
| T1 Paint | claude-sonnet-5-5, low effort | 5/5 | 17.1 · 17.2 · 19.0 · 18.5 · 18.9 |

The T1 rows were run interleaved, with the same instructions. Sonnet's T2 and T3 were measured
earlier the same day, with the previous instructions: 7.8 to 10.1 s and 6.0 to 7.5 s.

Without thinking, one answer usually takes 0.5 to 1 s. The rest of the time is Windows and our own waits.
About 50 runs, failures included, moved the account balance by 0.03 USD.

## How T1 got there

1. First try, unchanged instructions: 0/5 without thinking, 1/3 with. The model wandered in the
   Shapes gallery menus and ran out of turns.
2. Instructions now say to draw freehand, to avoid that gallery and to send the drawing at once:
   2/5 without thinking, 2/2 with.
3. New guard rule: a stroke is refused while the fill tool is active. Table above.

## Read this before comparing

- The instructions were tuned on T1 itself, so T1 is no longer an unseen task for either model.
- Without thinking, the remaining failures include rays misplaced or missing, a fill that leaked and
  one run out of turns. In most of them the model still said "done": it cannot see its drawing.
- With `--model deepseek-*`, the task and the text view of the window go to DeepSeek.
  File lists of Explorer and of file dialogs are left out of that view, but the name of the
  focused item is not.
