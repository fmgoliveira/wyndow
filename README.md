# Wyndow

A tiling window manager for Windows 11 that replaces GlazeWM. Wyndow is built to use as little RAM and CPU as possible, tile every app correctly on its first open (Firefox-based browsers included), and place windows based on the cursor instead of fixed layouts. It also animates every change.

**Status:** core tiling (Phase 1) is in: Wyndow tiles windows, runs the GlazeWM config's keybindings and workspaces, and has a pipe API (`docs/IPC.md`). Animations, effects, hot reload and monitor hotplug are not in yet. Work follows `tasks/` (one GitHub issue per task).

- New windows split the window under the cursor (Hyprland dwindle style). There are no layout modes and no tabs.
- Each workspace can switch to a scrolling strip of columns, and each monitor scrolls on its own.
- Every animation has its own curve and duration. Windows are animated through live DWM thumbnails, so apps don't repaint every frame.
- Your GlazeWM `config.yaml` loads as is, and edits reload live.
- Scratchpads, floating and ignore rules, and GlazeWM workspace behaviour are all included.
- No bar is built in. Nutch works with it through a GlazeWM-compatible IPC subset.

Start with `CLAUDE.md`, then `docs/DECISIONS.md`, `docs/ARCHITECTURE.md`, `docs/DESIGN.md`, `docs/CONFIG.md` and `tasks/README.md`.
