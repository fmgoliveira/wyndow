# Decisions

Status: **Decided** is final. **Default** was chosen while planning and is not contradicted by the owner; implement it, but the owner may change it. **Pending** must not be implemented until resolved: ask in the issue (`QUESTION:` comment, `needs-decision` label).

| # | Topic | Status | Decision |
|---|-------|--------|----------|
| D1 | Purpose | Decided | Replace GlazeWM for the owner's daily use. Parity target: everything `docs/reference/glazewm-config.yaml` uses. |
| D2 | Priorities | Decided | In order: (1) RAM and CPU (budgets in `ARCHITECTURE.md#budgets` are CI gates), (2) every app tiles correctly on first open, (3) layout-free tiling, (4) animations. When two conflict, the higher one wins. |
| D3 | Platform | Decided | Windows 11 23H2 or later, x64. No Windows 10 code paths. Native DWM borders and corners. |
| D4 | Language | Decided | Rust (edition 2024, toolchain pinned in `rust-toolchain.toml`), `windows` crate. No async runtime. |
| D5 | Placement | Decided | No fixed layouts (no BSP/columns/rows modes) and no tabbed or stacked containers. A new tiling window splits the tiled window under the cursor, Hyprland dwindle style. Windows opened from a shortcut or as a default app follow the same rule. |
| D6 | Split side | Decided | `layout.split: dwindle` (default, as Hyprland): the tile's shape picks the axis (wide: side by side, tall: stacked) and the half holding the cursor takes the new window. `proportional`: the edge nearest the cursor, relative to the tile's size, picks side and axis. `longest`: split along the longer side, new window right/bottom. Ratio `layout.default_split_ratio` = 0.5. |
| D7 | Scrolling | Decided | Komorebi/niri-style strip of columns as a **per-workspace** toggle (`layout: scroll`). Each monitor has its own viewport. A window is never placed outside its own monitor's rect. |
| D8 | Partial columns | Decided | In scroll mode, a column that is partly visible is cloaked and shown as a live DWM thumbnail cropped to the monitor edge. Clicking it scrolls it into view. Fully off-screen columns are cloaked with no thumbnail. |
| D9 | Animations | Decided | Every event animates: open, close, move, resize, swap, workspace switch, scroll, scratchpad toggle, focus border colour. Each has its own curve (cubic bezier or spring) and duration. Smooth at the highest refresh rate in use (144 Hz+). |
| D10 | Animation technique | Decided | Animate a live **DWM thumbnail proxy** of the window, never the window itself. The real window is cloaked, gets one `SetWindowPos` to its final rect, and is uncloaked when the animation ends. The proxy API is decided in P2. |
| D11 | Firefox-style windows | Decided | New windows are cloaked on show, tiled once their size has settled (`settle_ms`, default 150; cap `settle_max_ms`, default 800), then re-enforced if the app moves itself (`enforce_ms` 2000, `enforce_retries` 3). Details in T16. |
| D12 | Config | Decided | YAML. The owner's GlazeWM config loads with no edits through a compatibility layer. New keys: `theme`, `layout`, `animations`, `scratchpads`, `overlays`, `ipc`, `perf`, plus per-workspace `layout`/`scroll` and new commands. Hot reload: parse and validate the whole file before swapping; a bad file keeps the old config. JSON Schema generated from the Rust types (`schemars`). |
| D13 | Config path | Default | `%USERPROFILE%\.config\wyndow\config.yaml` (override with `--config` or `WYNDOW_CONFIG`). If it does not exist on start and `%USERPROFILE%\.glzr\glazewm\config.yaml` does, copy that file to the Wyndow path once and log it. Never write to GlazeWM's file. |
| D14 | Keep from GlazeWM | Decided | Workspace semantics, floating rules, ignore rules, the float-toggle shortcut, binding modes, command syntax, `cloak` hiding. |
| D15 | Scratchpad | Decided | Named special workspaces (Hyprland style) that slide over the current monitor on `toggle-scratchpad --name <n>`. The word "shelf" is not used anywhere. |
| D16 | Bar | Decided | No built-in bar. The owner's bar is Nutch (github.com/fmgoliveira/nutch). |
| D17 | Bar IPC | Decided | A WebSocket on `127.0.0.1:6123` speaking the subset of GlazeWM's IPC that Nutch uses (T22), so Nutch works unchanged. Wyndow's own named-pipe API (T13) is the long-term interface. Komorebi's protocol is not implemented. |
| D18 | Default keybindings | Decided | Only the bindings in the user's config exist. New commands (presel, scratchpad, scroll, toggle-layout, equalize, rotate) have **no default bindings**; `docs/examples/config.yaml` shows them commented out. |
| D19 | Borders | Decided | Native `DWMWA_BORDER_COLOR` (fixed thin width). `border.width` above native needs an overlay per window and is opt-in (T35). |
| D20 | Process model | Decided | One process, `wyndow.exe`, which is also the CLI client. Threads per `ARCHITECTURE.md#threads`. A settings app, if ever, is a separate process. |
| D21 | Undocumented Windows interfaces | Default | Allowed where no public API exists, isolated in `platform`, with failure logged and a documented fallback: cloaking other processes' windows (as GlazeWM does). |
| D22 | Logging | Default | `log` facade with a small file logger to `%LOCALAPPDATA%\wyndow\wyndow.log`, rotated at 1 MB, level `info` (`--verbose` = `debug`). Never log window titles at `info`. |
| D23 | Single instance | Default | A named mutex `Local\wyndow`. A second `wyndow.exe` with no subcommand exits with a message; with a subcommand it acts as the CLI client. |
| D24 | Invalid regex in rules | Decided | A `regex`/`not_regex` that does not compile (e.g. `*Properties`) logs a warning naming the rule and never matches. No glob fallback; such rules are fixed in the config. |
| D25 | Idle wakeups | Decided | The idle budget counts time with no input and no window events. Wakeups caused by other processes' window events (about 0.44 per second measured in T03, `research/hooks-and-cloak.md`) are within it. |
| D26 | Regex crate | Decided | `regex-lite` for window rules: smaller than `regex`; no Unicode classes, so `\w` and friends are ASCII only. |
| D27 | New window placement | Decided | A new window goes to the workspace displayed on the cursor's monitor. If the cursor is not over a tiled window there, the focused one is split along its longer side, new window right or bottom. |
| D28 | Moving floating windows | Decided | `move --direction` nudges a floating window as GlazeWM does, onto the next monitor from an edge. |
| D29 | Taskbar and IPC names | Decided | `show_all_in_taskbar: false` removes hidden windows' buttons with `ITaskbarList`. IPC replies use GlazeWM's field names (`docs/IPC.md`). |
| D30 | UWP animation | Default | UWP windows (class `ApplicationFrameWindow`) are never animated: they do not repaint while cloaked (`research/animation.md`). |
| D31 | A window that does not close | Default | `close` hides the window, animates it out and posts `WM_CLOSE`. It is shown again at once as soon as it opens a window it owns, or after 500 ms if it is still there. |
| D32 | `set-animation direct` | Default | Applies to move, resize and swap. Open, close and workspace switch are instant for such windows. |
| D33 | Thread priority | Default | Input, Events and Core run at `THREAD_PRIORITY_ABOVE_NORMAL`, so a busy processor does not delay a key press or a new window by a time slice. The Animator stays at highest (P2). |
| D34 | Moving in a strip | Decided | `move --direction left`/`right` takes a stacked window out into its own column and puts a lone one into the next column. `up`/`down` swaps within the column (T30). |
| D35 | Strip commands | Decided | `toggle-layout <name>` switches back when the named layout is in use. `resize` changes the column width or the share in the stack. `scroll --direction` moves view and focus a column. `equalize` evens the focused column; `presel`, `toggle-tiling-direction` and `rotate` do nothing. |
| D36 | Scratchpad behaviour | Decided | Shown centred, one at a time; an empty one is not shown; windows opened while it has the focus join it; `move --workspace` takes a window out (T33). |
| D37 | Resize guide | Decided | In the `resize` binding mode, lines on the splits that resizing the focused window would move, one for width and one for height, each with the first side's share (T32). |
| D38 | Thick borders | Decided | `border.width` as a number draws just inside the window's edge, so it stays on screen with no outer gap, over a few pixels of the app. Square-cornered while the window animates (T35). |
| P1 | License | Pending | None while the repo is private. |
| P2 | Composition API for proxies and overlays | Decided | Public `DwmRegisterThumbnail`, updated every compositor frame from the Animator thread, which runs at `THREAD_PRIORITY_HIGHEST`. `DwmpCreateSharedThumbnailVisual` is not used. Measurements in `research/animation.md` (T02). |
| P3 | Elevated windows | Pending | A non-elevated WM cannot move elevated windows. Whether to offer an elevated launch (scheduled task) is not decided. Until then, elevated windows are treated as ignored and logged once. |
| P4 | Mouse drag of tiled windows | Decided | Title-bar drag, no modifier. The preview shows where the window would land: it splits the tile under the cursor, as the others stand once it has left, on the half the cursor is in. Dropping there re-inserts it, also on another monitor. A drop onto a workspace with no windows moves it there; anywhere else it snaps back. Floating windows drag as before (T36). | Dragging a tiled window to re-insert it (with the insert-preview overlay) is designed in `DESIGN.md` but its behaviour (drop targets, modifier key) is not decided. T36 must ask first. |
| P5 | Tray icon and autostart | Pending | Not discussed. GlazeWM has a tray icon. Do not add one without asking. |
| P6 | Settings app | Pending | Later, separate process. Not scheduled. |
