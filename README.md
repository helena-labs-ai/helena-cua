# helena-cua

**A fast, honest computer-use agent for Windows, written in Rust.**
It reads the screen without unnecessary full screenshots and never reports a gesture as done unless it saw the effect.

> Status: **working end-to-end on T1–T3 (15/15)**. The workspace ships four crates (`hc-brain`,
> `hc-hands`, `hc-uia`, `hc-tiles`) plus a DXGI probe, driving Paint, Notepad and File Explorer
> with verified outcomes and guardrails. Nothing beyond those three tasks is benchmarked yet. See [`docs/results`](docs/results) for measured runs.

helena-cua is the hands and eyes of [Helena](https://github.com/helena-labs-ai), a personal AI.
It is built in the open, and its numbers are published as they come, good or bad.

## Why another computer-use agent?

Most agents screenshot the whole screen, send it to a model, act, and assume it worked.
We measured where that breaks on a real Windows desktop:

- An agent reported **five successful strokes in Paint. Nothing was drawn** (background input is
  ignored by WinUI 3 apps, and posted Ctrl never reaches `GetKeyState`).
- A file name typed into a save dialog through accessibility was **silently ignored**.
- A desktop is **never still**: ~270 frames per second and 17 % of the screen dirty at "rest",
  because of one animated web page.

helena-cua is designed around those failures.

## Principles

1. **Read as little as possible.** UI Automation tree for buttons and fields (no pixels at all);
   DXGI dirty/move rectangles, cut into 32 px tiles (`hc-tiles`), with automatic access-loss
   recovery and GDI fallback (`hc-hands::eyes::DxgiEyes`).
2. **Still screen, no redundant capture.** If no tile changed inside the target window, the cached
   frame is reused.
3. **An effect or it did not happen.** Every gesture — including Paint canvas strokes — ends as
   *Confirmed*, *Partial*, *Unverifiable*, *SuspectedNoop* or *Refused*. Never a blind "done".
4. **The user keeps the mouse.** Real input is used only to draw or drag inside the Paint canvas.
5. **Safe by default.** Risky targets (send, delete, pay, sign in) always need a human;
   ambiguous Enter goes through alone only when a judge who saw the frame rates the risk below 0.05
   (`may_enter_with_judge`); double Esc stops everything.
6. **Short and cache-friendly.** Compact line-based action language, prompt-cache-friendly
   Claude Code / DeepSeek bridges.

## Architecture

```
hc-tiles + hc-uia + hc-hands::eyes ── changed tiles + UIA diff ──▶ hc-brain (parser, guard, drivers, hc_run)
                ▲                                                      │ allowed action
                │ 5-level effect check                                 ▼
                └─────────────────────── hc-hands (SendInput, GDI/DXGI, hc_t1..t3)
```

| Crate | Role | State |
|---|---|---|
| `hc-brain` | action language, guardrails (`may_press`, `may_save`, `may_enter_with_judge`), UIA diff tree & double Esc (`desk`), Outlook sorting (`mail`), Claude/DeepSeek drivers, `hc_run` binary | working (T1–T3 15/15) |
| `hc-hands` | `SendInput` keyboard/mouse gestures, 5-level `Outcome`, DXGI eyes + GDI fallback (`eyes`, `see`), Paint sun check (`sun`), Explorer helper (`shell`), `hc_t1`..`hc_t3` | working |
| `hc-uia` | read-only UIA focus & field values, Enter/Space policy (`decide`), typed-text check (`check_typed`), `hc_focus` binary | working |
| `hc-tiles` | DXGI dirty/move rectangles → 32 px tiles of one window, merged into regions | working & wired |
| `hc-probe-dirty-rects` | standalone DXGI dirty-rectangle measurement probe | working |

## Build and test

Requires Windows 10/11 and Rust (MSVC toolchain).

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets
cargo build --workspace --release
```

To run the standalone DXGI probe (open Paint first; sends one real stroke + Ctrl+Z and refuses if Paint is not in front):

```powershell
cargo run --release -p hc-probe-dirty-rects
```

## Benchmark

Three fixed tasks (Paint, Notepad, File Explorer), five runs each, success checked on the
resulting file or window. Measured: success, time, model calls, tokens, time the mouse is taken.
The baseline and later runs are published in [`docs/results`](docs/results).

## Documents

- [Roadmap](docs/ROADMAP.md): phases, exit criteria, tasks
- [Comparison](docs/COMPARISON.md): Freefall, cua-driver and FlashCUA, read side by side
- [Results](docs/results): measurements, including the ones that failed
- [Changelog](CHANGELOG.md)

## Acknowledgements

Ideas come from [cua-driver](https://github.com/trycua/cua) (MIT), FlashCUA (Apache-2.0)
and [Freefall](https://github.com/walidboulanouar/freefall). No code has been copied; see [NOTICE](NOTICE.md).

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
