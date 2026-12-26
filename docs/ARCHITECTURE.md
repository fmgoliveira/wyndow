# Architecture

Wyndow is one process with three blocking threads at idle (four while animating) and no async runtime. Every thread waits on a kernel object when there is nothing to do, so idle CPU is zero by construction.

## Workspace layout

| Crate | Kind | Contents | `unsafe` |
|---|---|---|---|
| `crates/wyndow` | bin `wyndow.exe` | `main`, thread wiring, CLI client (`wyndow command ...`, `wyndow query ...`, `wyndow debug window`) | No |
| `crates/wyndow-core` | lib | Pure logic, no Win32: `model` (monitors, workspaces, windows, states), `layout` (tree and scroll strip to rects), `config` (types, YAML, GlazeWM shim, validation, schema), `command` (parser and AST), `rules` (window matching), `anim` (curves, springs, timelines), `ipc::proto` (message types) | No |
| `crates/wyndow-platform` | lib | Every Win32/DWM/COM call behind safe wrappers: `window`, `monitor`, `cursor`, `place`, `cloak`, `restore`, `session`, `taskbar`, `hooks`, `wait`, `input`, `shell`, `pipe`, `process`, `trace`, `dwm`, `fs_watch`, `timer`, `composition`, `overlay`, `thumbnail`, `preview`, `overview`, `overview_pointer`, `sign`, `border`, `tray`, `autostart` | Yes, only here |
| `crates/wyndow-bench` | bin | Perf harness (T15): spawns test windows, scripts input, writes JSON | Minimal, for test windows |

`wyndow-core` builds and tests on any OS; CI runs everything on `windows-latest`.

## Crates

Allowed without asking: `windows` (Win32, DWM, DComp, Composition features as needed), `crossbeam-channel`, `slotmap`, `serde`, `serde_json`, `serde_yaml_ng` (or another maintained serde YAML crate: ask if this one is unsuitable), `schemars`, `tungstenite` (blocking, no TLS), `log`, `bitflags`, `smallvec`, `regex-lite` (D26), `thiserror`, `criterion` (dev), `insta` (dev). Anything else: ask.

## Threads

| Thread | Blocks on | Does | Alive |
|---|---|---|---|
| Input | `MsgWaitForMultipleObjectsEx` (with a timeout only while the preview's modifier is held or a touchpad swipe is under way, and for 30 ms after a touchpad report that may wait), with a `WH_KEYBOARD_LL` hook installed on this thread | Matches key chords against a precompiled table and sends `Cmd` to Core. The callback must return in < 50 µs and never allocate. A Raw Input listener on the same thread notices keys the hook missed (Windows silently removes slow hooks) and re-installs it. With `gestures.enabled`, it also reads the precision touchpad through Raw Input and recognises swipes (`wyndow-core::gesture`, pure): a report with fewer than three fingers and no swipe under way returns at once. After such a report it rests: raw input is left to queue for 30 ms and is then read in one go, so a moving finger does not wake it for each report. Hook calls and messages are still served at once, and three fingers or a tracked swipe go back to reading each report. This one-shot wait while a finger is down is the one exception to "no timers" (D62): it is not set again unless something queued, and with no touch the thread does not wake. | Always |
| Events | `MsgWaitForMultipleObjectsEx` | Out-of-context `SetWinEventHook` callbacks become typed `Event`s for Core. The same wait also serves the named pipe and the WebSocket (overlapped I/O), the config directory watch (`ReadDirectoryChangesW`) and the settle/enforce waitable timer. It also has the tray icon (`platform::tray`). It owns the windows of the scroll edge previews (`platform::preview`), which Core asks for through an event the same wait serves. | Always |
| Core | `crossbeam_channel::Receiver::recv` | Owns all state, runs rules and layout, issues `SetWindowPos` batches (`BeginDeferWindowPos`), sends animation jobs to Animator and events to IPC subscribers | Always |
| Animator | The composition clock (`DCompositionWaitForCompositorClock`) while something moves, then an event or its overlays' messages (`MsgWaitForMultipleObjectsEx`) | Steps animations, owns the GPU/composition devices and the per-monitor overlay windows; releases them `perf.device_idle_release` after the last job. Runs at `THREAD_PRIORITY_HIGHEST` (P2) | From the first animation until `perf.device_idle_release` after the last |

Input, Events and Core run at `THREAD_PRIORITY_ABOVE_NORMAL`: a new window's own start-up loads the processor exactly when its event arrives.

Message types (`wyndow-core`): `Event` (from Events), `Cmd` (from Input, IPC, CLI), `AnimJob` / `AnimDone` (Core ⇄ Animator), `IpcOut` (Core → Events thread for clients). All are small and `Send`; hot-path ones are `Copy`.

## Data flow

1. A WinEvent or a hotkey arrives on Events or Input and becomes an `Event` or `Cmd`.
2. Core updates the model, computes the new rects with `layout` (pure), and diffs them against the current rects.
3. Windows whose rect changed get one batched `SetWindowPos`. If animations are on, Core first sends an `AnimJob` with the from/to rects; the Animator owns the visual transition (D10) and reports `AnimDone`.
4. Core pushes `IpcOut` events to subscribed clients.

An animation goes: Core plans the jobs of a commit (`wyndow-core::anim::plan`, pure); the Animator puts a proxy over each window and answers; Core cloaks and places the real windows; Core says go. At the end the Animator reports `AnimDone`, Core uncloaks, and the Animator then drops the proxy. Core is the only one that cloaks or places a window, so the restore record (T14) covers animations; the Animator moves real windows only for `set-animation direct`. A border fade (T28) is the same thread setting `DWMWA_BORDER_COLOR` each frame.

A workspace swipe (T52) is the same, with the fingers as the clock. Input writes the progress to a shared atomic and tells Core only when a swipe begins, turns past its start, ends or is lost. Core plans the jobs on a copy of the model, cloaks what it must, and the Animator draws the proxies at the progress it reads each frame. The model changes only when the fingers let go and the swipe goes through; otherwise the proxies spring back and Core uncloaks. The overview follows the same finger on the Events thread, which draws a frame at each report (the finger sets an event). Nothing changes until then, so a crash mid-swipe leaves only cloaks, which the restore record undoes.

Moves Wyndow caused are recorded (hwnd + target rect + deadline) so their `EVENT_OBJECT_LOCATIONCHANGE` echoes are dropped in the WinEvent callback instead of reaching Core.

## Windows APIs per feature

| Feature | API |
|---|---|
| Window lifecycle | `SetWinEventHook(WINEVENT_OUTOFCONTEXT)`: `EVENT_OBJECT_SHOW`, `EVENT_OBJECT_HIDE` (apps that close to the tray), `EVENT_OBJECT_DESTROY`, `EVENT_OBJECT_CLOAKED/UNCLOAKED`, `EVENT_SYSTEM_FOREGROUND`, `EVENT_SYSTEM_MINIMIZESTART/END`, `EVENT_SYSTEM_MOVESIZESTART/END`, `EVENT_OBJECT_LOCATIONCHANGE` (filtered to managed top-level windows), `EVENT_OBJECT_NAMECHANGE` (title rules) |
| Window placement | `BeginDeferWindowPos`/`DeferWindowPos`/`EndDeferWindowPos`, `SWP_NOACTIVATE \| SWP_NOZORDER \| SWP_NOOWNERZORDER`; frame correction from `DWMWA_EXTENDED_FRAME_BOUNDS` |
| Hiding workspaces | Cloak through the shell's undocumented interface, as GlazeWM does (`platform::cloak`, D21); fallback `ShowWindow(SW_HIDE)` |
| Hotkeys | `WH_KEYBOARD_LL` (needed for `lwin` chords), Raw Input as a watchdog; `WH_MOUSE_LL` only while a wheel binding's modifiers are held |
| Touchpad swipes | `RegisterRawInputDevices` (digitizer page, touchpad usage), `HidP_*` to read each contact; only with `gestures.enabled` |
| Cursor | `GetCursorPos`, `WindowFromPoint` → `GetAncestor(GA_ROOT)` |
| Monitors | `EnumDisplayMonitors`, `GetMonitorInfoW`, `GetDpiForMonitor`, `WM_DISPLAYCHANGE` / `WM_DPICHANGED` / `WM_SETTINGCHANGE` on an unshown top-level window (a message-only window gets no broadcasts) |
| Borders and corners | `DwmSetWindowAttribute`: `DWMWA_BORDER_COLOR`, `DWMWA_WINDOW_CORNER_PREFERENCE` |
| Transparency | `SetLayeredWindowAttributes` (only when configured) |
| Animation proxies | `DwmRegisterThumbnail` / `DwmUpdateThumbnailProperties` (P2) |
| Frame clock | `DCompositionWaitForCompositorClock`, `DCompositionGetFrameStatistics` |
| Config watch | `ReadDirectoryChangesW` (overlapped) on the config's folder |
| IPC | Named pipe `\\.\pipe\wyndow` (overlapped), WebSocket on `127.0.0.1:6123` via `tungstenite` over a non-blocking socket registered with `WSAEventSelect` |
| Crash recovery | A 4 KB memory-mapped file `%LOCALAPPDATA%\wyndow\restore.bin` with every cloaked/moved hwnd and its original rect. A second, 16 KB one, `session.bin`, holds each window's workspace, so a restart puts it back (T42): workspaces by name hash and monitors by device path hash, windows by handle, process id and start time |

## Budgets

Every budget is a CI gate from T15 on, except where its row says otherwise (`wyndow-bench --ci`). Numbers are starting targets: T02/T03 measure the real floor, and budgets are tightened from there, never loosened without an entry in `DECISIONS.md`.

| Metric | Budget | How it's measured |
|---|---|---|
| Idle wakeups | 0 per second from Wyndow threads over 60 s with no input and no window events | `wyndow-bench idle`: thread cycle time and context switches via `QueryThreadCycleTime` + ETW (WPR CPU profile) in the manual run |
| Idle CPU | < 0.01 % over 10 min | Process CPU time delta over the run |
| Idle RAM | Private working set ≤ 12 MB, commit ≤ 20 MB, with 30 managed windows, no animation devices alive | `GetProcessMemoryInfo` after 60 s idle |
| RAM while animating | ≤ +25 MB over idle; back to idle ≤ `device_idle_release` + 5 s after the last animation | Same, during and after a scripted burst |
| Hotkey → first `SetWindowPos` | p99 ≤ 2 ms | Internal trace spans (hook timestamp → issue), 1,000 scripted presses |
| Window shown → tiled (`settle_ms: 0`) | p99 ≤ 5 ms, on real hardware (`tools/perf.ps1`) | Trace spans, a test app opening 200 windows. CI reports it and does not fail on it: shared runners are too noisy (D55) |
| Window shown → tiled, median | ≤ 1.5 ms, in CI and on real hardware | The same run (`wyndow-bench open-close`) |
| Layout compute | ≤ 50 µs for 50 windows | `criterion` bench in `wyndow-core` |
| Animation frames | ≤ 1 missed frame per 300 at 144 Hz; Animator ≤ 3 % of one core | `DCompositionGetFrameStatistics` + thread CPU time over a scripted 10 s burst (manual run on real hardware) |
| Startup | All existing windows managed ≤ 150 ms | Trace span `main` → first layout applied |
| Binary | `wyndow.exe` ≤ 4 MB, release, LTO, stripped | CI artifact size |
| Threads | 3 at idle, 4 while animating | Thread count check in the harness |

Rules that keep them: no polling; no allocation on hot paths; one `DeferWindowPos` batch per layout; skip unchanged rects; filter `LOCATIONCHANGE` in the callback; heavy subsystems (GPU devices, overlays) start lazily and are released when idle.
