# T02 · Animation proxy and composition API

Measured on 2026-11-29 with `crates/spike-anim` (throwaway). The owner decided P2 from these results: variant A (`DECISIONS.md`).

## Setup

| | |
|---|---|
| Windows | 11 26H2, build 26300.10075 |
| GPU | Intel Arc (Core Ultra 7 155H) drives the panel; driver 32.0.101.8132. An RTX 4050 Laptop is also present |
| Display | 2880x1800 at 120 Hz, the only active monitor |
| Window managers | GlazeWM and komorebi not running |
| Motion | `spring.snappy` from `design/tokens.yaml`; visible rect 1100x900 to 1200x1000, there and back, then a 10.6 s loop |

Variant **A** is `DwmRegisterThumbnail` into a click-through top-most overlay, updated each compositor frame (`DCompositionWaitForCompositorClock`). Variant **B** is `DwmpCreateSharedThumbnailVisual` (`dwmapi.dll` ordinal 147) in a DirectComposition tree, animated by DWM. Variant C was not needed because B works. "Firefox" here is Zen, and Windows Terminal is replaced by WezTerm (the owner's apps).

## Results

Memory is the spike process, in MiB over a baseline of 1.25 private working set and 1.8 commit. "Warm" is 30 s after the last animation with overlay and device alive; "released" is 30 s after dropping them. CPU is percent of one core over the loop. Missed frames are per 300 composed frames, from `DCompositionGetStatistics` (about 1,280 frames per run).

| Variant, app | Works cloaked | Pop at end | First frame ms | Private WS during / warm / released | Commit during / warm / released | Process CPU % | Animating thread CPU % | dwm.exe CPU % during / idle | Missed /300 |
|---|---|---|---|---|---|---|---|---|---|
| A, Zen | yes, live | shadow only | 6.9 | +0.14 / +0.08 / +0.02 | +0.22 / +0.05 / -0.04 | 0.54 | 0.48 | 20.8 / 16.3 | 0 |
| B, Zen | yes, live | shadow only | 18.9 | +0.11 / +0.07 / +0.06 | +0.18 / +0.05 / +0.03 | 0.15 | 0.10 | 16.3 / 15.7 | 0 |
| A, WezTerm | yes, live | shadow only | 6.2 | +0.07 / -0.02 / -0.00 | +0.13 / -0.06 / -0.06 | 0.50 | 0.44 | 18.5 / 7.8 | 0 |
| B, WezTerm | yes, live | shadow only | 20.0 | +0.11 / +0.22 / +0.33 | +0.15 / +0.34 / +0.41 | 0.17 | 0.11 | 13.2 / 7.7 | 0 |
| A, Explorer | yes | shadow only | 11.0 | +0.07 / +0.09 / +0.06 | +0.09 / +0.12 / +0.01 | 0.51 | 0.45 | 16.8 / 7.0 | 0 |
| B, Explorer | yes | shadow only | 17.9 | +0.07 / +0.06 / +0.04 | +0.10 / +0.03 / +0.00 | 0.15 | 0.09 | 13.3 / 7.1 | 0 |
| A, VS Code | yes | shadow only | 6.9 | +0.05 / +0.09 / +0.05 | +0.08 / +0.05 / +0.00 | 0.52 | 0.48 | 17.0 / 7.2 | 0 |
| B, VS Code | yes | shadow only | 18.7 | +0.19 / +0.09 / +0.09 | +0.31 / +0.07 / +0.06 | 0.17 | 0.08 | 12.1 / 7.9 | 0 |
| A, Settings (UWP) | **stale** | **yes** | 13.2 | +0.14 / +0.07 / +0.04 | +0.17 / +0.09 / -0.02 | 0.56 | 0.49 | 18.2 / 8.5 | 0 |
| B, Settings (UWP) | **stale** | **yes** | 22.2 | +0.12 / +0.07 / +0.05 | +0.16 / +0.05 / +0.02 | 0.13 | 0.08 | 13.0 / 8.0 | 0 |

Notes on the table:

- **Cost of keeping the device warm** (warm minus released): at most about 0.1 MiB of private working set in either variant, which is within the noise of these runs. B needs no Direct3D device.
- "First frame" is from creating the overlay (first move only) and the proxy until `DwmFlush` returns.
- A never updated late (0 missed compositor ticks by its thread) on an otherwise idle PC. See the load test below.
- `dwm.exe` private working set moved by -134 to +53 MiB between samples, unrelated to the variant, so it is left out.
- The monitor runs at 120 Hz. The 144 Hz budget could not be measured.

## Under CPU load

22 normal-priority threads spinning (one per logical processor), moving the spike's own test window for about 1,280 frames.

| Variant | Animating thread priority | Late updates | Late per 300 | Composed frames missed |
|---|---|---|---|---|
| A | normal | 9 | about 2.1 | 0 |
| A | highest (`THREAD_PRIORITY_HIGHEST`) | 0 | 0 | 0 |
| B | normal (no per-frame work) | 0 | 0 | 0 |

"Late" counts compositor frames for which A's thread did not update in time, so the proxy stood still. At normal priority that is over the budget of 1 per 300.

## Clips

Zen, there and back: [variant A](clips/animation-zen-a.mp4), [variant B](clips/animation-zen-b.mp4). Recorded at 60 fps from the desktop with a plain backdrop behind the window.

## Findings

1. **Cloaked windows give live thumbnails** in both variants. Zen's `requestAnimationFrame` counter and WezTerm's output keep advancing while the window is cloaked.
2. **Win32 apps repaint at the new size while cloaked** (Zen, WezTerm, Explorer, VS Code), so the proxy shows the new layout stretched.
3. **Settings does not.** After the `SetWindowPos`, its proxy keeps the old layout with an unpainted band on the right and bottom for the whole animation, and the real layout fades in after uncloaking. Both variants. Only one UWP app was tried. It is caused by cloaking: with the window left visible (`-NoCloak`), the proxy shows the new layout while it moves. Leaving it visible is no fix, because the click-through overlay does not hide the real window, which then shows at its destination during the whole move.
4. **The proxy has no drop shadow.** The shadow disappears when the window is cloaked and comes back at the swap. No blank frame or jump was seen at the swap in the recordings.
5. **B cannot change its source rect.** `DwmUpdateThumbnailProperties` returns `E_INVALIDARG` for the shared thumbnail id, so after the resize the spike swaps in a new shared visual.
6. **B's requirements:** an `IDCompositionDesktopDevice` (`DCompositionCreateDevice2`; a version 1 device gives `E_NOINTERFACE`) and thumbnail flags `2`. The call is undocumented (D21).
7. Not tested for B: retargeting a running DirectComposition animation (D9), animating opacity (`window_open`), and the cropped scroll previews (D8), which finding 5 affects.

## Recommendation for P2: variant A

Both composed every frame, and their memory is the same. B uses less CPU while animating (about 0.15 % of a core against 0.5 %, and roughly half as much extra work in `dwm.exe`), which matters under D2. A is still recommended because:

- 0.5 % of one core during a move that lasts under half a second is far inside the 3 % Animator budget.
- A is public API. B depends on an undocumented ordinal and would need A as its fallback, so choosing B means keeping both.
- A can change source rect and opacity every frame. B has to rebuild its visual to change the source, and its retargeting and opacity are unproven.
- A had the earlier first frame (6 to 13 ms against 18 to 22 ms).

The case for B, besides CPU, is that DWM keeps animating when Wyndow's thread is delayed. Under full CPU load A needed a raised thread priority to keep up, so **recommending A includes running the Animator thread at highest priority** (both accepted by the owner).

## Naming

`ARCHITECTURE.md` names `DCompositionGetFrameStatistics`. The exported functions are `DCompositionGetFrameId`, `DCompositionGetStatistics` and `DCompositionGetTargetStatistics`.

## Reproduce

```
cargo build --release -p spike-anim
pwsh crates/spike-anim/measure.ps1
pwsh crates/spike-anim/measure.ps1 -Apps settings -NoCloak -Quick
pwsh crates/spike-anim/load.ps1
```
