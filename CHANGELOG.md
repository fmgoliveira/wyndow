# Changelog

## 1.1.0 (2026-12-26)

The first stable release. It includes everything under 1.0.0, which was published only as a release candidate.

- `gestures.enabled: true`: a three-finger swipe up or down changes workspace, and the workspace follows your fingers. Left or right moves along a scrolling workspace, and four fingers up opens the overview. Needs a precision touchpad; off by default. While one or two fingers are down, reports are read in batches to save CPU, so a swipe may be picked up 30 ms later.
- The overview takes the mouse: click a workspace or a window to go there, drag a window to another workspace or beside another window, and `Esc` closes it. `overlays.workspace_preview.interactive: false` turns this off.
- A column out of view on a scrolling workspace no longer shows itself after it is placed anew while animations are on.
- Sticky windows: `toggle-sticky` and `set-sticky [--off]` keep a floating window, such as a video or a timer, on screen whichever workspace its monitor shows. Window rules can set it, and IPC windows report `sticky`.
- `bind_to_monitor` also takes a monitor's name, `id:<part of its device path>`, `internal`, `primary` or a list of these, and bound workspaces move when monitors connect or disconnect. `general.bind_workspaces: false` turns all bindings off. `wyndow query monitors` reports `name`, `id` and `internal`. Numbers mean what they did.

## 1.0.0 (release candidate only, 2026-12-25)

- A promise of stability: config keys, commands, the command line and IPC do not break within 1.x (`docs/STABILITY.md`).
- Windows go back to their workspaces after a restart, upgrade or crash; `general.restore_workspaces: false` turns this off.
- A broken config no longer stops Wyndow from starting: it uses the last one that worked, or the defaults, and says so.
- First run: with no Wyndow or GlazeWM config, the example config is created, so keybindings work from the start.
- `wyndow --version` and `-V`.
- The performance check fails in CI only for what shared machines can measure: the median time to tile a new window has a budget of 1.5 ms there, and the 99th percentile is checked on real hardware (`tools/perf.ps1 -Only open-close`).
- Releases: release candidates are GitHub pre-releases, winget is submitted by hand, the installer is tested on every release build, and `scripts/rc-report.ps1` was added.

## 0.2.0 (2026-12-05)

- Workspaces change top to bottom. The default `workspace_switch` style is `depth`: the earlier workspace goes behind the other, shrunk and shadowed. Empty workspaces animate too. `slide`, `fade` and `none` remain.
- `toggle-overview`: an animated, live overview of a monitor's workspaces.
- Hold bindings (`lwin..`, `lwin..300`) and `general.hold_duration_ms`.
- Mouse wheel keys `wheel_up`, `wheel_down`, `wheel_left`, `wheel_right`.
- A window alone on a scrolling workspace takes the whole width (`scroll.expand_lone_window`).
- A launcher bound to the Windows key no longer opens when the key was used for something else.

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
