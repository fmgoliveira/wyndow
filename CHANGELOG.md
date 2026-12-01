# Changelog

## 0.1.1 (2026-12-01)

- IPC: workspaces report their `layout` and `presel`, and a `presel_changed` event says when a presel is armed or taken away.
- Borderless fullscreen windows, such as games, are managed instead of ignored.
- `presel --direction` towards the side already chosen cancels the presel; `layout.presel_repeat_cancels: false` turns this off.

## 0.1.0 (2026-11-30)

First public version.

- Tiling with cursor-directed placement (dwindle, proportional or longest), drag to re-insert and minimum sizes.
- Workspaces with GlazeWM semantics, multiple monitors, scrolling workspaces and scratchpads.
- GlazeWM 3 config compatibility, live reload and a JSON Schema.
- Animations through DWM thumbnails; border, corner, transparency and title bar effects.
- Overlays for presel, resizing, binding modes and errors.
- Command line client, named-pipe IPC and a GlazeWM-compatible WebSocket for Nutch.
- Tray icon, Start with Windows, and window restore after a crash.
- Per-user installer.
