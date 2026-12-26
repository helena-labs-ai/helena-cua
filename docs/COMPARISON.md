# Reading three computer-use agents (2026-12-26)

Source code read: **Freefall** (Python + Swift + Rust client), **cua-driver** by trycua (Rust, MIT),
**FlashCUA** by Carnegie Mellon (Python + Swift, Apache-2.0). Points marked ✔ were checked by hand
in the source; the rest comes from a first read and may be imprecise.

| | Freefall | cua-driver | FlashCUA |
|---|---|---|---|
| Perception | screenshot 4 fps, 1280 px, JPEG; change gate on a luma grid; accessibility element table | capture ladder PrintWindow → DXGI → WGC → BitBlt; filtered **UI Automation tree** with `since=` diff; DXGI used, but **no dirty rects** ✔ | 10 fps, 32 px tiles, only changed tiles sent, nothing if nothing changed; only the latest frame full size ✔ |
| Action language | one command per line, executed on newline | JSON tool calls (click, type_text, set_value, drag…) | `«click!x,y»`, one action per reply, `«` pre-written by the harness ✔, re-writes malformed actions |
| Loop | 6 turns, no history (text digest), waits up to 1.5 s for a change | no loop: the client thinks | append-only history (prefix cache), "taken 0.42 s after your last action" ✔ |
| Verification | only at the end | **5 outcomes**: Confirmed / Partial / Unverifiable / SuspectedNoop / Refused ✔ | none: the model judges on the next frame |
| Safety | risk judge, risky names always confirmed, low-risk Enter, double Esc ✔ | timed permissions, capability manifest, deny by default | Esc, releases all keys on drop |
| Performance | no prompt caching ✔ | native Rust | ~100 ms/step **on a B300 GPU** (their numbers) |

## Why background input failed in Paint (explained by the code ✔)
A Ctrl posted with `PostMessage` does not update `GetKeyState`, so Ctrl+S arrives as a plain "s".
Paint is WinUI 3: its content island only listens to real input. We reproduced both: five strokes
reported as successful, nothing drawn.

## What helena-cua keeps
1. cua-driver's UIA eyes and hands, delivery ladder and 5 outcomes — but a gesture without
   re-reading the effect is *unverified*, never *done*.
2. DXGI dirty/move rectangles (unused by cua-driver) → read only changed regions, in 32 px tiles.
   UIA tree for buttons and fields (no pixels). Nothing changed → no model call.
3. FlashCUA's action language and rhythm: `«verb!args»`, one action per reply, age of the last
   gesture on every frame, `noop` until the effect shows, append-only history with prompt caching.
4. Freefall's safety: risky names always confirmed, risk judge, low-risk Enter, double Esc.
5. Real mouse (`SendInput`) only to draw or drag, and announced as such.

No code has been copied from these projects so far; see [NOTICE.md](../NOTICE.md).
