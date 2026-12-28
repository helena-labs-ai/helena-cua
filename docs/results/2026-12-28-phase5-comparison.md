# Phase 5: Full Benchmark Suite & Before/After Comparison (2026-12-28)

Live benchmark on Windows 11 (French, ASUS PC, `\.DISPLAY1` 1920×1200 @ 96 DPI), release build `ws/target/release/hc_run.exe` on branch `grok/helena-cua-updates`.

- **Claude backend (default)**: `claude-sonnet-5-5` via persistent `claude -p` subscription CLI — **3 full passes** of `t1`, `t2`, `t3` (**9/9 PASS**).
- **Grok backend**: `grok-4.7-build-fast` via `--backend grok` subscription CLI (`XAI_API_KEY` stripped) — **1 fresh pass** of `t1`, `t2`, `t3` (**3/3 PASS**).
- **External verification**: every verdict is checked independently on disk (PNG pixel check for Paint sun, file content for Notepad, Explorer shell location URL) — never from the model's own `done`.
- **Clean teardown**: Paint and Notepad closed between runs and verified at 0 leftover processes after the suite.

## Before / After Comparison Table

| Task | Freefall baseline (2026-12-26) | Phase 4 initial (2026-12-26, 5 passes) | Branch baseline (`helena-cua`) | Current Claude 3-pass (min / **median** / max) | Delta vs Phase 4 median | Delta vs branch baseline | Current Grok `grok-4.7-build-fast` (1 pass) |
|---|---|---|---|---|---|---|---|
| **T1** Paint (draw sun + save) | FAIL · 28.9 s (judge 19.2 s) | 5/5 · 16.6 / **17.8** / 32.8 s | 15.5 s | **3/3** · 10.82 / **12.36** / 14.01 s | **-30.5%** | **-20.2%** (best **-30.2%**) | **PASS** · 31.43 s (model 24.10 s, mouse 2.38 s) |
| **T2** Notepad (type line + save) | FAIL · 15.6 s (judge 9.3 s) | 5/5 · 7.8 / **9.5** / 10.1 s | 3.7 s | **3/3** · 3.59 / **3.68** / 4.09 s | **-61.2%** | **-0.5%** (best **-3.1%**) | **PASS** · 16.32 s (model 14.44 s) |
| **T3** Explorer (open `C:\Windows\Web`) | FAIL · 6.9 s (rerun 4.6 s) | 5/5 · 6.0 / **6.5** / 7.5 s | 2.5 s | **3/3** · 2.39 / **2.50** / 2.58 s | **-61.5%** | **0.0%** (best **-4.2%**) | **PASS** · 8.75 s (model 7.45 s) |
| **Total score** | **0 / 3** | **15 / 15** | **3 / 3** | **9 / 9** | — | — | **3 / 3** |

## Detailed Per-Run Measurements

### Claude (`claude-sonnet-5-5`) — 3 Passes (9/9 PASS)

| Pass | Task | Result | `task_ms` | `model_ms` | `mouse_ms` | Calls | Gestures | Refused | Looks | Tokens (in / cached / out) | External check |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---|---|
| 1 | `t1` | PASS | 14,009 | 6,825 | 2,442 | 4 | 23 | 1 | 1 | 3,913 / 9,371 / 558 | yellow disc r=99 px, 8 rays |
| 1 | `t2` | PASS | 4,091 | 2,129 | 0 | 1 | 6 | 0 | 0 | 635 / 1,313 / 79 | file holds the line |
| 1 | `t3` | PASS | 2,394 | 1,486 | 0 | 1 | 4 | 0 | 0 | 2 / 1,905 / 34 | `file:///C:/Windows/Web` |
| 2 | `t1` | PASS | 12,364 | 5,554 | 2,112 | 4 | 22 | 1 | 2 | 4,979 / 10,422 / 294 | yellow disc r=99 px, 8 rays |
| 2 | `t2` | PASS | 3,682 | 1,617 | 0 | 1 | 6 | 0 | 0 | 635 / 1,313 / 79 | file holds the line |
| 2 | `t3` | PASS | 2,582 | 1,558 | 0 | 1 | 4 | 0 | 0 | 2 / 1,905 / 34 | `file:///C:/Windows/Web` |
| 3 | `t1` | PASS | 10,818 | 4,182 | 2,111 | 3 | 22 | 0 | 1 | 3,357 / 6,071 / 237 | yellow disc r=98 px, 8 rays |
| 3 | `t2` | PASS | 3,585 | 1,589 | 0 | 1 | 6 | 0 | 0 | 635 / 1,313 / 79 | file holds the line |
| 3 | `t3` | PASS | 2,501 | 1,419 | 0 | 1 | 4 | 0 | 0 | 2 / 1,905 / 34 | `file:///C:/Windows/Web` |

### Grok (`grok-4.7-build-fast`, `--backend grok`) — 1 Pass (3/3 PASS)

| Pass | Task | Result | `task_ms` | `model_ms` | `mouse_ms` | Calls | Gestures | Refused | Looks | Tokens (in / cached / out) | External check |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---|---|
| 1 | `t1` | PASS | 31,434 | 24,099 | 2,383 | 4 | 23 | 1 | 1 | 45,304 / 48,896 / 2,437 | yellow disc r=90 px, 8 rays |
| 1 | `t2` | PASS | 16,320 | 14,444 | 0 | 2 | 7 | 1 | 0 | 43,432 / 2,304 / 1,476 | file holds the line |
| 1 | `t3` | PASS | 8,749 | 7,453 | 0 | 2 | 5 | 1 | 0 | 44,651 / 0 / 588 | `file:///C:/Windows/Web` |

*Note*: Local execution overhead on Grok (`task_ms - model_ms`) matches Claude closely (`t1` 7.3 s incl. 2.38 s mouse, `t2` 1.88 s, `t3` 1.30 s); the wall-time gap is driven by `grok` CLI startup and context tokens.

## Optimizations & Features Landed on `grok/helena-cua-updates`

- **Direct DXGI GPU tile readback (`hc-hands::eyes`)**: reusable `ID3D11Texture2D` staging texture + `CopySubresourceRegion` strictly on changed `hc-tiles` regions, patched in-place into cached BGRA via `Arc::make_mut`, with automatic GDI `BitBlt` fallback.
- **Zero-clone `Arc<Picture>` cache (`hc-hands::eyes`)**: eliminates full BGRA buffer copies on unchanged frames.
- **Cached Paint canvas rect (`hc-brain::desk`, `act.rs`)**: `Desk::canvas_cached` avoids repeated UIA tree walks between strokes, invalidated on toolbar/window changes.
- **3×3 occlusion check (`hc-hands::see`)**: reduced from 81 (9×9) to 9 points (corners, edge midpoints, center).
- **UIA `focus` & `value` actions + cropped `look` (`hc-brain`)**: `focus #id`, `value #id <text>` (with safe keyboard fallback in `#32770` file dialogs), `look dirty`, and `look X Y W H` via `pic::png_crop` / `pic::png_dirty`.
- **Append-only history with image folding (`hc-brain::history`)**: monotonic turn log, relative gesture ages (`t-1`, `t-2`, …), PNG IHDR dimension readout, automatic folding of older images into compact one-line summaries.
- **Per-turn JSONL journal (`hc-brain::journal`)**: `--log <path>` structured telemetry without storing raw images/base64 by default.
- **Visual risk judge hook (`hc-brain::judge`)**: lazy-started `VisualJudge` wired to `Desk::enter_judge`, fail-closed without vision.
- **Per-Monitor V2 DPI & multi-monitor support (`hc-hands::dpi`, `eyes.rs`, `mouse.rs`)**: Per-Monitor V2 awareness with clean fallback, monitor/DPI enumeration, virtual-desktop mouse normalization (including negative X/Y secondary monitors), and multi-adapter/multi-output DXGI enumeration with automatic output switching and GDI fallback when spanning monitors.
- **MCP JSON-RPC 2.0 stdio server (`hc-brain::mcp`, `hc_mcp.exe`)**: standards-compliant MCP server exposing `helena_monitors`, `helena_windows`, `helena_snapshot`, `helena_look`, and `helena_act` behind `Desk` safety guardrails.
- **Official Grok CLI subscription backend (`hc-brain::grok`)**: `--backend grok` support alongside Claude Code CLI and DeepSeek.
- **CI & hygiene**: 0 Clippy warnings (`-D warnings`), 89 unit/integration tests across the workspace, normalized LF/CRLF line endings via `.gitattributes`.
