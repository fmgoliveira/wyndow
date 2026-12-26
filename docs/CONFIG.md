# Config

Every key with its default and an example: [CONFIG_REFERENCE.md](CONFIG_REFERENCE.md).

Path: D13. Format: YAML. The JSON Schema is generated from the Rust types (`cargo run -p wyndow -- schema > docs/config.schema.json`) and must be regenerated in any PR that changes a config type.

The file is read again about 100 ms after it is saved (also by editors that save by renaming), and on `wm-reload-config`; `config_reload_commands` run after each successful reload. `ipc` changes need a restart.

Loading: unknown keys → warning (logged, `config_reloaded` IPC event carries it, a toast) and ignored. Invalid values → the whole load fails; at startup Wyndow runs on the last config that loaded, or on the built-in defaults if there is none (no keybindings; the tray menu works), and a toast says so until a config loads, whatever `overlays.toasts` says. On hot reload it keeps the old config. The last good copy is `%LOCALAPPDATA%\wyndow\last-good-<hash of the config's path>.yaml`. A failure with nothing to fall back to is logged, and shown in a message box when nothing reads stderr.

## GlazeWM keys

Everything in `docs/reference/glazewm-config.yaml` must load and behave as in GlazeWM 3.x.

| Key | Status | Notes |
|---|---|---|
| `general.startup_commands`, `shutdown_commands`, `config_reload_commands` | Supported | Run in order; `shell-exec` uses `ShellExecuteW` |
| `general.focus_follows_cursor` | Supported | Uses the Events thread's existing hooks; no polling (T12) |
| `general.toggle_workspace_on_refocus` | Supported | |
| `general.cursor_jump.enabled`, `.trigger` | Supported | `monitor_focus` / `window_focus` |
| `general.restore_workspaces` | Supported (Wyndow key) | Default `true`: after any restart, open windows go back to their workspaces (T42, D52). `false` turns it off and clears the record |
| `general.bind_workspaces` | Supported (Wyndow key) | Default `true`. `false` ignores every `bind_to_monitor` (T50, D60) |
| `general.hide_method` | Supported | `cloak`; `hide` accepted, treated as `cloak`, warning |
| `general.show_all_in_taskbar` | Supported | `true`: cloaked windows stay in the taskbar; `false`: their buttons are removed with `ITaskbarList` while hidden (D29) |
| `gaps.scale_with_dpi`, `inner_gap`, `outer_gap` | Supported | Feed `gap.*` tokens |
| `window_effects.focused_window.*`, `other_windows.*` (`border`, `hide_title_bar`, `corner_style`, `transparency`) | Supported | Feed `color.*`, `corner.style`, `opacity.*` tokens (T19) |
| `window_behavior.initial_state`, `state_defaults.floating.{centered, shown_on_top}`, `state_defaults.fullscreen.{maximized, shown_on_top}` | Supported | |
| `workspaces[].name` | Supported | Plus optional GlazeWM keys `display_name`, `bind_to_monitor` (a position as in GlazeWM; Wyndow also takes a name, `id:`, `internal`, `primary` or a list, see [the reference](CONFIG_REFERENCE.md#binding-to-monitors)), `keep_alive`; plus Wyndow keys `layout`, `scroll` |
| `window_rules[].commands`, `.match[]` with `window_process`, `window_class`, `window_title` and `equals`/`includes`/`regex`/`not_equals`/`not_regex` | Supported | First matching `ignore` wins; other commands run in order |
| `binding_modes[]` | Supported | |
| `keybindings[]` | Supported | Key names as GlazeWM (`lwin`, `shift`, `alt`, `ctrl`, letters, digits, arrows, `space`, `enter`, `escape`, `f1`–`f24`, ...) |

Note: the owner's file has rules like `regex: "* Remote Desktop Connection"`, and `regex: "*Properties"`, which are not valid regex. Per D24 they log a warning and never match.

## Commands

GlazeWM syntax. Unknown command in a keybinding or rule → warning, that binding/rule is skipped. Unknown command over IPC → error reply.

| Command | Source | Task |
|---|---|---|
| `focus --direction <left\|right\|up\|down>` | GlazeWM | T11 |
| `focus --workspace <name>`, `--next-active-workspace`, `--prev-active-workspace`, `--next-workspace`, `--prev-workspace`, `--recent-workspace` | GlazeWM | T12 |
| `move --direction <dir>` | GlazeWM | T11, T21 |
| `move --workspace <name>` | GlazeWM | T12 |
| `move-workspace --direction <dir>` | GlazeWM | T12 |
| `resize --width <±n%\|±npx>`, `--height ...` | GlazeWM | T11 |
| `toggle-floating [--centered]`, `toggle-tiling`, `toggle-fullscreen`, `toggle-minimized`, `set-floating`, `set-tiling` | GlazeWM | T11 |
| `toggle-sticky`, `set-sticky [--off]` | Wyndow ([sticky windows](CONFIG_REFERENCE.md#sticky-windows)) | T49 |
| `close` | GlazeWM | T11 (animated in T26) |
| `ignore` (rules only) | GlazeWM | T10 |
| `toggle-tiling-direction` | GlazeWM, mapped | T21: presel on the axis opposite to the focused window's parent split |
| `wm-enable-binding-mode --name`, `wm-disable-binding-mode --name` | GlazeWM | T06 |
| `wm-toggle-pause`, `wm-exit`, `wm-reload-config`, `wm-redraw`, `wm-cycle-focus` | GlazeWM | T11 |
| `shell-exec <cmd>` | GlazeWM | T11 |
| `presel --direction <dir>`, `presel --cancel` | Wyndow | T21 |
| `equalize`, `rotate` | Wyndow | T21 |
| `toggle-layout <tree\|scroll>` | Wyndow | T30 |
| `scroll --direction <left\|right>`, `scroll --to-focused` | Wyndow | T31 |
| `toggle-scratchpad --name <n>`, `move --scratchpad <n>` | Wyndow | T33 |
| `toggle-overview` | Wyndow | T41 |
| `settle --ms <n> [--max <n>] [--enforce <ms>] [--retries <n>]` (rules only) | Wyndow | T16 |
| `set-animation <proxy\|direct\|none>` (rules only) | Wyndow | T29 |

No new command has a default binding (D18).

## Wyndow keys

Defaults shown. Tokens (`theme:`) are listed in `docs/design/tokens.yaml`.

```yaml
theme: {}                    # token overrides as flat keys, e.g. color.accent: "#ff9900"

layout:
  split: dwindle             # dwindle | proportional | longest (D6)
  default_split_ratio: 0.5   # 0.1..0.9
  presel_repeat_cancels: true # the same presel direction again cancels it

workspaces:
  - name: "1"
    layout: tree             # tree | scroll               (D7)
    scroll:
      column_width: 50%      # 10%..100%
      center_focused: on_overflow   # never | always | on_overflow
      expand_lone_window: true      # a window alone on the strip is 100% wide

animations:
  enabled: true              # default false if Windows animation effects are off
  events: {}                 # per-event overrides of tokens.yaml `events`, same shape

scratchpads:
  - name: term
    edge: top                # top | bottom | left | right | center
    size: [70%, 70%]
    hide_on_focus_loss: true

overlays:
  presel: true
  resize_guide: true
  binding_mode_pill: true
  scroll_previews: true
  toasts: errors             # errors (failed reloads and warnings) | all (also success) | none
  workspace_preview:
    blur: true               # what is behind shows through the backdrop, blurred
    interactive: true        # clicks go there, and windows can be dragged (T48)

ipc:
  pipe: true                 # \\.\pipe\wyndow             (T13)
  glazewm_compat: true       # WebSocket 127.0.0.1:6123 for Nutch (T22, D17)

gestures:                             # touchpad swipes that the content follows (T52)
  enabled: false                      # off: the touchpad is not read
  workspace_switch: { enabled: true, fingers: 3 }  # up and down; fingers 3 or 4
  scroll: { enabled: true, fingers: 3 }            # left and right, on a scrolling workspace
  overview: { enabled: true, fingers: 4 }          # up opens, down closes; not the same fingers as workspace_switch
  natural: true                       # the content moves with the fingers

perf:
  device_idle_release: 30s
  keep_device_warm: false

window_behavior:
  settle:                    # new windows (D11); milliseconds
    ms: 150                  # shown once the size has not changed for this long; 0 skips the wait
    max_ms: 800              # shown after this long however it behaves
    enforce_ms: 2000         # for this long after, a window that moves itself is put back
    enforce_retries: 3       # at most this many times, then its size is accepted
```

Animations (`docs/DESIGN.md#motion`): `animations.enabled` defaults to Windows' "Animation effects" setting, followed while running. An event with a bezier curve and a duration of 0 does not animate, and `border.fade_ms: 0` sets border colours at once. `set-animation none` places that window instantly; `direct` moves the real window instead of a proxy, at most 60 times a second, for move and resize only (D32). The default is `proxy`.

`equalize` gives every tiled window of the focused workspace the same share. `toggle-tiling-direction` is a presel across the focused window's split (right or below; a lone window counts as split side by side) and, used again, cancels it. With `layout.presel_repeat_cancels` (the default), `presel --direction <dir>` towards the side already chosen on the focused window cancels the presel too, as `presel --cancel` does; another side replaces it. When off, repeating it keeps the presel.

Scrolling workspaces (`layout: scroll`, or `toggle-layout`): a new window is a column of its own, left or right of the column under the cursor by the half the cursor is in, else right of the focused one. A window whose column is not wholly on screen is hidden. `focus --direction` goes up and down within a column and left and right between columns. `move --direction up`/`down` swaps within the column; `left`/`right` moves a stacked window out into a column of its own, and a window alone in its column into the next one. From the edge, both go on to the next monitor. `resize --width` changes the column's width and `--height` the window's share of the column. `scroll --direction left`/`right` moves the view and the focus by a column, and `scroll --to-focused` brings the view back to the focused one. `equalize` evens the heights in the focused column; `presel`, `toggle-tiling-direction` and `rotate` do nothing.

`toggle-layout <name>` switches the focused workspace to that layout, or to the other one if it is already in use. Going to `scroll`, tiles one above another become a column and the rest columns of their own, left to right. Going to `tree`, each column is split top to bottom, the columns side by side in equal shares.

With `scroll.expand_lone_window` (the default) a window alone on a strip takes the whole width, and `resize --width` does nothing to it; its column width applies again once there is a second window.

Wheel bindings: `wheel_up`, `wheel_down`, `wheel_left` and `wheel_right` are key names in `keybindings` and binding modes, and need a modifier. One step of the wheel runs the commands once, and the app under the cursor does not see it. The mouse is watched only while a wheel binding's modifiers are held.

Workspace overview: `toggle-overview` covers the monitor under the cursor with its active workspaces, top to bottom in config order, as live thumbnails, the displayed one framed. Bind it to a hold (`lwin..`) to see it while the key is down. It zooms out of the displayed workspace and back into it (events `overview_open`, `overview_close`). A scrolling workspace shows its columns side by side as they are, including those off screen. While it is shown, shortcuts keep working and it follows (changes under it do not animate). A click on a workspace or a window closes it and goes there; a column of a strip is scrolled into view. A window dragged onto another workspace's card moves there without changing what is displayed, and the overview stays open; dragged onto a window, on any card, it splits that tile as a title-bar drag does, and the preview shows where it would land. A floating or fullscreen window only changes workspace. A click beside every card closes it, and so does `Esc`, which is the overview's while it is shown, unless a binding with other modifiers has it. During a drag, `Esc` or letting go outside every card cancels, and a held overview whose key is released closes after the drop. It covers one monitor, so there is no dragging to another. With `overlays.workspace_preview.interactive: false` clicks do nothing and `Esc` goes to the app.

`center_focused`: `never` scrolls only as far as needed to see the focused column; `always` keeps it in the middle; `on_overflow` centres it when it cannot be seen together with the column focused before it.

Scratchpads: `move --scratchpad <n>`, as a command or in a rule, puts a window in one without showing it; `toggle-scratchpad --name <n>` shows it centred on the focused monitor at its `size`, sliding from its `edge`, and hides it again. One is shown at a time, and an empty one is not shown. While it has the focus, new windows open in it. Windows leave it by `move --workspace`. With `hide_on_focus_loss` (the default) it hides when the focus goes elsewhere; asking for the workspace behind it also goes back there. It is not one of the numbered workspaces: `focus --workspace`, the `workspaces` query and the GlazeWM WebSocket leave it out.

Dragging a tiled window by its title bar re-inserts it: where it would land is shown, splitting the tile under the cursor (as the others stand once it has left) on the half the cursor is in, and letting go puts it there, on any monitor. Let go over a workspace with no windows, it moves there; anywhere else it goes back. A floating window just moves.

Borderless fullscreen windows, such as games, are managed as fullscreen (D41): focus, `close` and moving to a workspace work, `move --direction` takes them to the next monitor, and `resize` does nothing.

Window effects: `corner_style` applies per focus state, as in GlazeWM (a `theme:` `corner.style` covers both). Windows borders have no transparency, so a focused floating window's `color.floating` is mixed over `color.inactive`.

`layout.split` decides where a new window goes in the tile under the cursor. `dwindle`: a wide tile splits side by side and a tall one stacked, and the new window takes the half the cursor is in. `proportional`: the edge nearest the cursor, relative to the tile's size, picks side and axis. `longest`: split along the longer side, new window right or bottom.

Window-rule additions use the `commands` list: `settle ...`, `set-animation ...`, `move --scratchpad <n>`.

A new window that will tile is hidden, holds its place in the layout, and is placed and shown once settled; it takes the focus unless another window was focused in the meantime. `settle --ms <n>` in a rule replaces `ms`, and its other arguments replace the matching global values. Windows already open when Wyndow starts, and windows shown again after being hidden, are not settled.

Minimum sizes are learned, not configured: a window that stays larger than its tile keeps that size on that axis, and the split gives way. If two sides of a split cannot both have theirs, the newest of those windows floats. Shrinking a window with the mouse or `resize` forgets its minimum.
