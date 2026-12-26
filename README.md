# helena-cua

**A fast, honest computer-use agent for Windows, written in Rust.**
It reads the screen without full screenshots and never reports a gesture as done unless it saw the effect.

> Status: **early research**. A model now drives Notepad, Paint and File Explorer on its own, on
> three fixed tasks: 15 runs out of 15, each checked on the file or window
> ([results and limits](docs/results/2026-12-26-phase4-model-drives.md)). Nothing beyond that is tested.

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
   DXGI dirty rectangles, cut into 32 px tiles, for everything else.
2. **Still screen, no model call.** If nothing changed, nothing is sent.
3. **An effect or it did not happen.** Every gesture ends as *Confirmed*, *Partial*,
   *Unverifiable*, *SuspectedNoop* or *Refused*. Never a blind "done".
4. **The user keeps the mouse.** Real input is used only to draw or drag, and it is announced.
5. **Safe by default.** Risky targets (send, delete, pay, sign in) always need a human;
   Enter goes through alone only when a judge who saw the frame rates the risk below 0.05;
   double Esc stops everything.
6. **Short and cache-friendly.** Compact gestures, one per line (`click 511 413`), several per reply,
   append-only history so the prompt cache survives, old frames shrunk then collapsed.

## Architecture (planned)

```
hc-eyes  ── changed tiles + UIA diff ──▶  hc-brain  (action language, history, model)
   ▲                                          │ one action
   │ effect seen?                             ▼
hc-hands ◀── allowed action ──────────────  hc-guard (risk, confirmation, double Esc)
```

| Crate | Role | State |
|---|---|---|
| `hc-probe-dirty-rects` | measure DXGI dirty rectangles on a real desktop | first run done |
| `hc-eyes` | DXGI capture, tiles, UIA tree and diff | planned |
| `hc-uia` | focused element, field values, Enter/Space policy | working |
| `hc-hands` | `SendInput`, effect check, scripted bench | working |
| `hc-guard` | risk judge, confirmations | rules live in `hc-uia` and `hc-brain`, no judge yet |
| `hc-brain` | gesture language, guard, UIA view, model calls | working on 3 tasks |
| `hc-cli` | `helena-cua` command, logs, benchmark | planned |

## Try the probe

Requires Windows 10/11 and Rust (MSVC toolchain).

```powershell
git clone https://github.com/helena-labs-ai/helena-cua
cd helena-cua
cargo build --release
# open Paint, then (sends one real stroke + Ctrl+Z, refuses if Paint is not in front):
cargo run --release -p hc-probe-dirty-rects
```

## Let a model drive

Needs Claude Code installed and logged in (default model), or a DeepSeek API key. **Sends real keyboard and mouse input**; Esc twice stops it.
What the front window it opened shows (control names, focused text) is sent to the model.

```powershell
cargo run --release -p hc-brain --bin hc_run -- --bench t3
cargo run --release -p hc-brain --bin hc_run -- --task "In Notepad, write: hello"
# faster model, needs DEEPSEEK_API_KEY; add --think for drawing
cargo run --release -p hc-brain --bin hc_run -- --bench t3 --model deepseek-flash
```

[Sonnet and deepseek-flash compared](docs/results/2026-12-26-deepseek-flash.md): the fast one is
quicker on simple tasks, and needs thinking on to draw reliably.

## Benchmark

Three fixed tasks (Paint, Notepad, File Explorer), five runs each, success checked on the
resulting file or window. Measured: success, time, model calls, tokens, time the mouse is taken.
The baseline and every later run will be published in [`docs/results`](docs/results).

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
