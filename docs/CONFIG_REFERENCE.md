# Wyndow configuration reference

Every key of the config file, with its default and an example. `docs/CONFIG.md` is the design note behind it, and `docs/config.schema.json` is the machine-readable schema.

- [The file](#the-file)
- [`general`](#general)
- [`gaps`](#gaps)
- [`window_effects`](#window_effects)
- [`window_behavior`](#window_behavior)
- [`workspaces`](#workspaces)
- [`window_rules`](#window_rules)
- [`keybindings`](#keybindings) and [`binding_modes`](#binding_modes)
- [Commands](#commands)
- [`layout`](#layout)
- [`scratchpads`](#scratchpads)
- [`overlays`](#overlays)
- [`animations`](#animations)
- [`theme`](#theme)
- [`ipc`](#ipc)
- [`perf`](#perf)

## The file

`%USERPROFILE%\.config\wyndow\config.yaml`, or the path given by `--config` or `WYNDOW_CONFIG`. If it does not exist at the first start and `%USERPROFILE%\.glzr\glazewm\config.yaml` does, that file is copied there once; a GlazeWM 3 config works as it is. With no GlazeWM config either, the [example config](examples/config.yaml) is written there. A toast says which of the two happened, whatever `overlays.toasts` says. If the file cannot be written, Wyndow runs that text from memory; if GlazeWM's file cannot be read, it starts on the defaults and writes nothing. In both cases a toast stays until a config loads. A file that exists, even an empty one, is never touched, and nothing is ever created at a path given by `--config` or `WYNDOW_CONFIG`.

The format is YAML. Every key is optional unless it says otherwise, and an empty file is a valid config.

- The file is read again when you save it, with `wm-reload-config`, or from the tray menu. `ipc` changes need a restart.
- An unknown key is ignored with a warning, shown in a toast.
- An invalid value rejects the whole file. On a reload Wyndow keeps the old config and shows a toast. At startup it uses the last config that loaded, or the built-in defaults if there is none, and a toast stays until you save a config that loads. The defaults have no keybindings, but the tray menu works.

Value syntaxes used below:

| Kind | Examples |
|---|---|
| Length | `4px`, `2%` (of the monitor's width or height), `12` (pixels) |
| Share | `95%` or `0.95` |
| Duration | `180ms`, `30s`, `150` (milliseconds) |
| Colour | `"#8dbcff"`, `"#8dbcff99"` (with alpha), `"#000000@35%"`. Quote it: `#` starts a comment in YAML |

## `general`

| Key | Default | Meaning |
|---|---|---|
| `startup_commands` | `[]` | [Commands](#commands) run once Wyndow has started |
| `shutdown_commands` | `[]` | Run before it exits. Only `shell-exec` runs here |
| `config_reload_commands` | `[]` | Run after each successful reload |
| `focus_follows_cursor` | `false` | Focus the window under the cursor |
| `toggle_workspace_on_refocus` | `true` | Asking for the focused workspace goes back to the previous one |
| `cursor_jump.enabled` | `false` | Move the cursor with the focus |
| `cursor_jump.trigger` | `monitor_focus` | `monitor_focus`: when the focus changes monitor. `window_focus`: whenever it changes window |
| `hide_method` | `cloak` | How windows of other workspaces are hidden. `hide` is accepted and treated as `cloak`, with a warning |
| `show_all_in_taskbar` | `false` | `true` keeps the taskbar buttons of hidden windows |
| `hold_duration_ms` | `300` | How long a `..` binding is held when it names no duration |
| `restore_workspaces` | `true` | After any restart, windows that are still open go back to their workspaces |
| `bind_workspaces` | `true` | `false` ignores every [`bind_to_monitor`](#binding-to-monitors) |

With `restore_workspaces`, each monitor shows the workspace it showed before, with the layout kind `toggle-layout` gave it (otherwise the config's), and tiles return in the same order. Split directions, ratios, stacked columns and column widths are not kept. Floating windows stay where they are, and scratchpad windows go back into their scratchpad. `false` turns this off and clears what was recorded.

```yaml
general:
  startup_commands: ["shell-exec wt"]
  shutdown_commands: []
  config_reload_commands: []
  focus_follows_cursor: false
  toggle_workspace_on_refocus: false
  cursor_jump: { enabled: true, trigger: monitor_focus }
  hide_method: cloak
  show_all_in_taskbar: true
```

## `gaps`

| Key | Default | Meaning |
|---|---|---|
| `scale_with_dpi` | `true` | Gaps grow with the monitor's scaling |
| `inner_gap` | `4px` | Between two tiled windows |
| `outer_gap.top`, `.right`, `.bottom`, `.left` | `0px` | Between windows and the screen's edges |

```yaml
gaps:
  scale_with_dpi: true
  inner_gap: 8px
  outer_gap: { top: 40px, right: 8px, bottom: 8px, left: 8px }
```

## `window_effects`

Set separately for `focused_window` and `other_windows`.

| Key | Default | Meaning |
|---|---|---|
| `border.enabled` | `false` | Colour the window's border |
| `border.color` | `#8dbcff` focused, `#a1a1a1` others | |
| `hide_title_bar.enabled` | `false` | Remove the title bar. Some apps draw badly without it |
| `corner_style.enabled` | `false` | Set the corners instead of leaving Windows' own |
| `corner_style.style` | `rounded` | `square`, `rounded`, `small_rounded` |
| `transparency.enabled` | `false` | |
| `transparency.opacity` | `100%` | A share |

Windows borders have no transparency, so a translucent border colour is mixed with the one under it.

```yaml
window_effects:
  focused_window:
    border: { enabled: true, color: "#8dbcff" }
    hide_title_bar: { enabled: false }
    corner_style: { enabled: true, style: small_rounded }
    transparency: { enabled: false, opacity: 100% }
  other_windows:
    border: { enabled: true, color: "#a1a1a1" }
    transparency: { enabled: true, opacity: 90% }
```

## `window_behavior`

| Key | Default | Meaning |
|---|---|---|
| `initial_state` | `tiling` | `tiling` or `floating`, for new windows |
| `state_defaults.floating.centered` | `true` | Float windows in the middle of the screen |
| `state_defaults.floating.shown_on_top` | `false` | Keep floating windows above the rest |
| `state_defaults.fullscreen.maximized` | `true` | Maximize instead of covering the screen, where the window can |
| `state_defaults.fullscreen.shown_on_top` | `false` | |
| `settle.ms` | `150` | A new window stays hidden until its size has held this long. `0` places it at once |
| `settle.max_ms` | `800` | It is shown after this long however it behaves |
| `settle.enforce_ms` | `2000` | For this long afterwards, a window that moves itself is put back |
| `settle.enforce_retries` | `3` | At most this many times |

A window larger than its tile keeps its size and the layout gives way. There is nothing to configure.

```yaml
window_behavior:
  initial_state: tiling
  state_defaults:
    floating: { centered: true, shown_on_top: false }
    fullscreen: { maximized: false, shown_on_top: false }
  settle: { ms: 150, max_ms: 800, enforce_ms: 2000, enforce_retries: 3 }
```

## `workspaces`

A list. With none, each monitor gets a numbered one.

| Key | Default | Meaning |
|---|---|---|
| `name` | required | What commands and keybindings call it. Names must differ |
| `display_name` | none | What a bar shows instead |
| `bind_to_monitor` | none | The monitor it belongs on: see [below](#binding-to-monitors) |
| `keep_alive` | `false` | Keep it when it is empty |
| `layout` | `tree` | `tree`: new windows split the tile under the cursor. `scroll`: a scrolling strip of columns |
| `scroll.column_width` | `50%` | Width of a new column, `10%` to `100%` |
| `scroll.expand_lone_window` | `true` | A window alone on the strip takes the whole width |
| `scroll.center_focused` | `on_overflow` | `never` scrolls only as far as needed; `always` keeps the focused column in the middle; `on_overflow` centres it when it cannot be seen with the previous one |

```yaml
workspaces:
  - name: "1"
    display_name: web
    bind_to_monitor: 0
    keep_alive: true
  - name: "2"
    layout: scroll
    scroll: { column_width: 40%, center_focused: never }
```

In a scrolling workspace a column that is partly off screen shows as a dimmed preview, and clicking it scrolls to it.

### Binding to monitors

`bind_to_monitor` takes a number, a name, or a list of these in order of preference. The first that is connected wins; if none is, the workspace counts as unbound.

| Value | The monitor |
|---|---|
| `0`, `1`, … | By position, counted left to right, then top to bottom, as in GlazeWM. Docking or moving a screen changes these |
| `"DELL U2723QE"` | By the name Windows' display settings show, ignoring case |
| `"DELL U2723QE#2"` | The second of that name, from the left |
| `"id:DEL41C5"` | Part of its device path, which holds the model and the connection |
| `internal` | A laptop's own screen |
| `primary` | The main display |

`wyndow query monitors` shows each monitor's `name`, `id` and `internal`. A device path has backslashes, so quote an `id:` value with single quotes.

```yaml
workspaces:
  - name: "1"
    bind_to_monitor: ["DELL U2723QE", internal]
```

Whenever a monitor connects or disconnects, each open bound workspace goes to its best connected match, and to the primary only if none matches. When a monitor only disconnects, a number moves no workspace off a monitor that is still there, although the positions are counted anew. Rearranging screens or changing the main one moves nothing. A workspace moved by hand with `move-workspace` stays until monitors next connect or disconnect. Reloading the config moves no open workspace.

## `window_rules`

A list of `commands` and the windows they apply to. Rules run when a window appears, and again when its title changes.

| Key | Default | Meaning |
|---|---|---|
| `commands` | `[]` | [Commands](#commands) to run on the window |
| `match` | `[]` | The rule applies when **any** entry matches |
| `match[].window_process` | | Program name without `.exe` |
| `match[].window_class` | | Window class |
| `match[].window_title` | | Title |

Within one entry, **every** key given must match. Each key takes exactly one of `equals`, `includes`, `regex`, `not_equals`, `not_regex`. Matching is case-sensitive. A regex that does not compile logs a warning and never matches.

A matching `ignore` rule wins: Wyndow leaves the window alone. To find a window's process, class and title, put the cursor over it and run `wyndow debug window | Out-String`.

```yaml
window_rules:
  - commands: [ignore]
    match:
      - window_process: { equals: zebar }
      - window_process: { equals: EXCEL }
        window_class: { not_regex: XLMAIN }
  - commands: ["set-floating", "set-sticky"]
    match:
      - window_title: { regex: "[Pp]icture.in.[Pp]icture" }
  - commands: ["toggle-floating --centered"]
    match:
      - window_title: { includes: Calculator }
  - commands: ["set-animation none", "settle --ms 0"]
    match:
      - window_process: { equals: mpv }
```

## Sticky windows

A sticky window is a floating window shown on whichever workspace its monitor displays. It stays on its monitor, and does not move or animate when the workspace changes. Neither command has a default binding.

- `set-sticky` on a tiled window floats it first. On a fullscreen or minimized window it applies once the window floats again. A scratchpad window cannot be sticky.
- `set-sticky --off` leaves the window floating. `toggle-tiling`, `set-tiling`, `toggle-floating` back to a tile, `move --workspace` and `move --scratchpad` end the stickiness too. `move --direction` to another monitor keeps it, on that monitor.
- After a workspace change the new workspace's window has the focus, not the sticky one, unless there is no other.
- A workspace holding only a sticky window counts as empty.
- In the overview it is shown on the displayed workspace only. A click on it focuses it. Dragged onto another workspace it moves there and is no longer sticky; let go on its own workspace, nothing changes.
- It is always on top, whatever `state_defaults.floating.shown_on_top` says, or the next tile to get the focus would cover it. When it stops being sticky, and when Wyndow exits or is killed, it gets back the place it had; a window that was top-most by itself, such as a browser's picture-in-picture, stays so.
- It stays sticky after a restart (`general.restore_workspaces`).

## Touchpad swipes

To have the content follow your fingers, see [`gestures`](#gestures). Without it, Windows can turn a three- or four-finger swipe into a keyboard shortcut, and a shortcut can be a Wyndow binding. It is one step per swipe: nothing follows the fingers.

1. In Windows Settings, open Bluetooth & devices, Touchpad, then Advanced gestures.
2. For each swipe, choose Custom shortcut, record the keys and stop recording.
3. Bind the same keys in Wyndow. Keys without the Windows key are used here, so that Windows does not act on them while you record.

| Three-finger swipe | Record | Command |
|---|---|---|
| Up | `ctrl+alt+shift+up` | `focus --next-workspace` |
| Down | `ctrl+alt+shift+down` | `focus --prev-workspace` |
| Left | `ctrl+alt+shift+left` | `focus --direction right` |
| Right | `ctrl+alt+shift+right` | `focus --direction left` |

Four-finger swipe up can be `ctrl+alt+shift+o` with `toggle-overview`.

```yaml
keybindings:
  - commands: ["focus --next-workspace"]
    bindings: ["ctrl+alt+shift+up"]
  - commands: ["focus --prev-workspace"]
    bindings: ["ctrl+alt+shift+down"]
  - commands: ["focus --direction right"]
    bindings: ["ctrl+alt+shift+left"]
  - commands: ["focus --direction left"]
    bindings: ["ctrl+alt+shift+right"]
  - commands: ["toggle-overview"]
    bindings: ["ctrl+alt+shift+o"]
```

## `keybindings`

A list. There are no built-in bindings.

A binding that ends in `..` is a hold: the modifiers before it, held alone. `lwin..300` is the left Windows key for 300 ms; `lwin..` takes `general.hold_duration_ms`. Only modifiers can be held, up to 10000 ms. Any other key or the wheel pressed first cancels it. Its commands run once; an overview a hold opened closes when a held key is let go.

`toggle-overview` shows or closes the workspace overview of the monitor under the cursor. On a chord it stays until the command runs again. A click on a workspace or a window goes there, a window can be dragged to another workspace or beside another window, and `Esc` closes it (`overlays.workspace_preview.interactive`).

```yaml
keybindings:
  - commands: ["toggle-overview"]
    bindings: ["lwin.."]
```

| Key | Default | Meaning |
|---|---|---|
| `commands` | `[]` | Run in order; an error stops the rest |
| `bindings` | `[]` | Key chords that run them |

A chord is modifiers and one key joined by `+`, in any case:

- Modifiers: `shift`, `ctrl`, `alt`, `win` (either side), or `lshift`, `rshift`, `lctrl`, `rctrl`, `lalt`, `ralt`, `lwin`, `rwin`.
- Keys: `a` to `z`, `0` to `9`, `f1` to `f24`, `numpad0` to `numpad9`, `space`, `tab`, `enter`, `delete`, `escape`, `backspace`, `left`, `right`, `up`, `down`, `home`, `end`, `page_up`, `page_down`, `insert`, `print_screen`, `caps_lock`, `num_lock`, `scroll_lock`, `add`, `subtract`, `multiply`, `divide`, `decimal`, `volume_up`, `volume_down`, `volume_mute`, `media_next_track`, `media_prev_track`, `media_stop`, `media_play_pause`, `oem_plus`, `oem_comma`, `oem_minus`, `oem_period`, `oem_semicolon`, `oem_question`, `oem_tilde`, `oem_open_brackets`, `oem_close_brackets`, `oem_pipe`, `oem_quotes`, `oem_8`, `oem_102`, `muhenkan`, `henkan`.

```yaml
keybindings:
  - commands: ["focus --direction left"]
    bindings: ["lwin+shift+left", "lwin+shift+h"]
  - commands: ["move --workspace 2", "focus --workspace 2"]
    bindings: ["lwin+shift+2"]
```

## `binding_modes`

Sets of keybindings that replace the others while the mode is on. A pill at the top of the screen names it.

| Key | Default | Meaning |
|---|---|---|
| `name` | required | For `wm-enable-binding-mode --name` |
| `display_name` | none | Shown in the pill instead |
| `keybindings` | `[]` | As above |

A mode called `resize` also shows the resize guide.

```yaml
binding_modes:
  - name: resize
    display_name: Resize
    keybindings:
      - commands: ["resize --width -2%"]
        bindings: [h, left]
      - commands: ["resize --width +2%"]
        bindings: [l, right]
      - commands: ["wm-disable-binding-mode --name resize"]
        bindings: [escape, enter]
keybindings:
  - commands: ["wm-enable-binding-mode --name resize"]
    bindings: ["lwin+ctrl+r"]
```

## Commands

Used in `keybindings`, `window_rules`, the `*_commands` lists, and from the command line (`wyndow command <command>`). An unknown command is skipped with a warning.

| Command | What it does |
|---|---|
| `focus --direction <left\|right\|up\|down>` | Focus the neighbour, or the next monitor from an edge |
| `focus --workspace <name>` | Show a workspace |
| `focus --next-workspace`, `--prev-workspace` | The next or previous in the config |
| `focus --next-active-workspace`, `--prev-active-workspace` | The same, skipping empty ones |
| `focus --recent-workspace` | The one shown before |
| `move --direction <dir>` | Move the window. In a strip, left and right take a stacked window out into its own column, or put a lone one into the next |
| `move --workspace <name>` (or the other workspace targets) | Send the window to a workspace |
| `move --scratchpad <name>` | Put the window in a scratchpad |
| `move-workspace --direction <dir>` | Send the workspace to another monitor |
| `resize --width <±n%\|±npx>`, `--height <...>` | Resize the window, or its column in a strip |
| `toggle-floating [--centered]`, `set-floating [--centered]` | Float |
| `toggle-tiling`, `set-tiling` | Tile |
| `toggle-sticky`, `set-sticky [--off]` | Keep a window on screen across workspaces; see [sticky windows](#sticky-windows) |
| `toggle-fullscreen`, `toggle-minimized` | |
| `close` | Close the window |
| `toggle-tiling-direction` | Choose where the next window splits the focused one |
| `presel --direction <dir>`, `presel --cancel` | The same, towards a given side |
| `equalize` | Equal shares for all tiles; in a strip, for the focused column |
| `rotate` | Turn the focused window's split |
| `toggle-layout <tree\|scroll>` | Switch the workspace's layout; naming the current one switches back |
| `scroll --direction <left\|right>`, `scroll --to-focused` | Scroll a strip |
| `toggle-scratchpad --name <name>` | Show or hide a scratchpad |
| `toggle-overview` | Show or close the workspace overview |
| `shell-exec <program> [arguments]` | Start a program. `%VARIABLES%` are expanded; quote a path with spaces |
| `wm-enable-binding-mode --name <n>`, `wm-disable-binding-mode --name <n>` | |
| `wm-cycle-focus` | Focus tiling, floating, then fullscreen windows |
| `wm-toggle-pause` | Stop managing until run again |
| `wm-reload-config`, `wm-redraw`, `wm-exit` | |
| `ignore` | Rules only: leave the window alone |
| `settle --ms <n> [--max <n>] [--enforce <ms>] [--retries <n>]` | Rules only: this window's `settle` values |
| `set-animation <proxy\|direct\|none>` | Rules only. `direct` moves the real window, for move and resize; `none` never animates it |

## `layout`

| Key | Default | Meaning |
|---|---|---|
| `split` | `dwindle` | Where a new window goes in the tile under the cursor. `dwindle`: a wide tile splits side by side and a tall one stacked, on the cursor's half. `proportional`: on the edge nearest the cursor. `longest`: along the longer side, right or below |
| `default_split_ratio` | `0.5` | The left or top half's share, `0.1` to `0.9` |
| `presel_repeat_cancels` | `true` | `presel --direction` towards the side already chosen cancels the presel |

```yaml
layout: { split: dwindle, default_split_ratio: 0.5, presel_repeat_cancels: true }
```

Dragging a tiled window by its title bar moves it in the layout: a preview shows where it would land. There is nothing to configure.

## `scratchpads`

Hidden workspaces shown over the current one with `toggle-scratchpad`. A list.

| Key | Default | Meaning |
|---|---|---|
| `name` | required | |
| `edge` | `top` | The edge it slides from: `top`, `bottom`, `left`, `right`, `center` |
| `size` | `[70%, 70%]` | Width and height |
| `hide_on_focus_loss` | `true` | Hide it when the focus goes elsewhere |

```yaml
scratchpads:
  - name: term
    edge: top
    size: [70%, 60%]
    hide_on_focus_loss: true
window_rules:
  - commands: ["move --scratchpad term"]
    match:
      - window_process: { equals: wezterm-gui }
keybindings:
  - commands: ["toggle-scratchpad --name term"]
    bindings: ["lwin+enter"]
```

## `overlays`

| Key | Default | Meaning |
|---|---|---|
| `presel` | `true` | Show where `presel` will put the next window |
| `resize_guide` | `true` | Lines and percentages in the `resize` binding mode |
| `binding_mode_pill` | `true` | The mode's name at the top of the screen |
| `scroll_previews` | `true` | Previews of columns partly off screen |
| `toasts` | `errors` | `errors`: failed reloads and warnings. `all`: also successful reloads. `none` |

```yaml
overlays:
  presel: true
  resize_guide: true
  binding_mode_pill: false
  scroll_previews: true
  toasts: all
```

## `animations`

| Key | Default | Meaning |
|---|---|---|
| `enabled` | Windows' "Animation effects" setting | |
| `events.<event>` | see below | Overrides for one event |

Events: `window_open`, `window_close`, `window_move`, `window_resize`, `workspace_switch`, `scroll`, `scratchpad_in`, `scratchpad_out`, `focus_border`, `overview_open`, `overview_close`, `gesture_settle`.

| Event key | Meaning |
|---|---|
| `curve` | A name (`curve.standard`, `curve.emphasized`, `curve.decelerate`, `curve.accelerate`, `curve.linear`, `spring.snappy`, `spring.bouncy`, or without the prefix), four cubic bezier numbers, or `{stiffness, damping}` for a spring |
| `duration` | `fast` (120 ms), `base` (180 ms), `slow` (260 ms) or a duration. Springs have none. `0` turns the event off |
| `style` | `workspace_switch` only: `depth` (default; the earlier workspace sinks back, shrunk and darkened, behind the later one, which slides along `axis`), `slide`, `fade`, `none` |
| `shade` | `workspace_switch` `depth` only: how dark the workspace behind gets, 0 to 1. Default 0.6. `to.scale` (default 0.85) is how far it shrinks |
| `axis` | `workspace_switch` `depth` and `slide`: `vertical` (default; a later workspace comes in from below) or `horizontal` (from the right). Each monitor slides within its own area |
| `from`, `to` | `window_open` and `window_close`: `{scale, opacity}` |

| Event | Default |
|---|---|
| `window_open` | from scale 0.92, opacity 0; `decelerate`, `fast` |
| `window_close` | to scale 0.92, opacity 0; `accelerate`, `fast` |
| `window_move`, `window_resize`, `scroll` | `spring.snappy` |
| `workspace_switch` | `depth`, `emphasized`, `slow` |
| `scratchpad_in`, `scratchpad_out` | `decelerate` and `accelerate`, `base` |
| `focus_border` | `linear`, `border.fade_ms` |

```yaml
animations:
  enabled: true
  events:
    window_open: { from: { scale: 0.9, opacity: 0 }, curve: decelerate, duration: base }
    window_move: { curve: spring.bouncy }
    workspace_switch: { style: fade, curve: standard, duration: 150ms }
    scroll: { curve: { stiffness: 600, damping: 1.0 } }
```

## `theme`

Named values for colours, sizes and timing. Write the dotted name as one key. A value may refer to another as `$name`.

| Token | Default | Used for |
|---|---|---|
| `color.accent` | `#8dbcff` | Focused border, indicators |
| `color.inactive` | `#a1a1a1` | Other borders |
| `color.urgent` | `#ff8a80` | Reserved for windows asking for attention |
| `color.floating` | `$color.accent@60%` | Border of a focused floating window |
| `color.backdrop` | `#000000@35%` | Behind a scratchpad |
| `color.surface` | `#1e1f24@92%` | Pill and toast background |
| `color.on_surface` | `#e6e6e6` | Their text |
| `color.error` | `#ff6b6b` | The error toast's stripe |
| `border.width` | `native` | `native` is Windows' thin border. A length such as `3px` draws thicker ones just inside each window |
| `border.fade_ms` | `120` | Focus colour fade; `0` is instant |
| `corner.style` | `rounded` | |
| `radius.overlay` | `8px` | Corners of Wyndow's own surfaces |
| `gap.inner`, `gap.outer` | `4px`, `0px` | The `gaps` keys set these too |
| `gap.smart` | `false` | No gaps around a lone window |
| `opacity.focused`, `opacity.unfocused` | `100%` | |
| `scroll.column_width` | `50%` | Default column width |
| `scratchpad.size`, `scratchpad.edge` | `[70%, 70%]`, `top` | Scratchpad defaults |
| `overlay.presel_fill`, `overlay.presel_edge` | `$color.accent@20%`, `2px` | Presel and drag preview |
| `overlay.resize_guide` | `2px` | Guide line |
| `overlay.pill_height` | `28px` | Pill and toast height |
| `overlay.toast_timeout` | `4s` | |
| `overlay.scroll_preview_scrim` | `#000000@30%` | Dimming of a scroll preview |
| `text.family`, `text.size` | `Segoe UI Variable`, `12px` | |
| `curve.*`, `spring.*`, `duration.*` | as above | The curves and durations animations name |

```yaml
theme:
  color.accent: "#ff9900"
  color.floating: "$color.accent@50%"
  border.width: 3px
  gap.smart: true
  overlay.toast_timeout: 6s
  duration.fast: 100ms
```

## `gestures`

Touchpad swipes that the content follows. `overview` is not built yet. Needs a precision touchpad. Off by default, and then the touchpad is not read at all.

```yaml
gestures:
  enabled: true
  workspace_switch: { enabled: true, fingers: 3 }   # up and down
  scroll: { enabled: true, fingers: 3 }             # left and right, on a scrolling workspace
  overview: { enabled: true, fingers: 4 }           # up opens, down closes
  natural: true
```

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `false` | Read the touchpad for swipes |
| `workspace_switch.enabled`, `.fingers` | `true`, `3` | Swipe up or down to change workspace, in config order, without wrapping round |
| `scroll.enabled`, `.fingers` | `true`, `3` | Swipe left or right to move along a scrolling workspace: the strip follows the fingers, a quarter of the touchpad for one screen width, and lands on a column, which gets the focus |
| `overview.enabled`, `.fingers` | `true`, `4` | Swipe up for the overview, down to close it |
| `natural` | `true` | The content moves with the fingers. `false` reverses `workspace_switch` and `scroll` |

`fingers` is 3 or 4. `workspace_switch` and `overview` cannot use the same number. Turn Windows' own swipes for that number off first: Settings, Bluetooth & devices, Touchpad, set the swipes to Nothing. Wyndow says so if they are on, and does not change the setting.

## `ipc`

| Key | Default | Meaning |
|---|---|---|
| `pipe` | `true` | The `\\.\pipe\wyndow` pipe behind `wyndow command`, `query` and `subscribe` (`docs/IPC.md`) |
| `glazewm_compat` | `true` | The GlazeWM-compatible WebSocket on `127.0.0.1:6123`, which Nutch uses |

```yaml
ipc: { pipe: true, glazewm_compat: true }
```

## `perf`

| Key | Default | Meaning |
|---|---|---|
| `device_idle_release` | `30s` | How long after the last animation the graphics resources are freed |
| `keep_device_warm` | `false` | Never free them: more memory, no first-frame cost |

```yaml
perf: { device_idle_release: 30s, keep_device_warm: false }
```

## Not in the file

"Start with Windows" is a tick in the tray menu, stored in the registry under your user's `Run` key.

## Wheel bindings

`wheel_up`, `wheel_down`, `wheel_left`, `wheel_right` are key names in `keybindings`. They need a modifier.

```yaml
keybindings:
  - commands: ["focus --next-workspace"]
    bindings: ["lwin+wheel_down"]
  - commands: ["scroll --direction right"]
    bindings: ["lwin+shift+wheel_down"]
```

## `overlays.workspace_preview`

| Key | Default | Meaning |
|---|---|---|
| `blur` | `true` | What is behind shows through the backdrop, blurred. Windows draws it plain when its transparency effects are off |
| `interactive` | `true` | A click on a workspace or a window goes there; a window can be dragged to another workspace or onto a window to split its tile; `Esc` closes the overview. `false`: clicks do nothing and `Esc` goes to the app |

Its look is set by `theme:` tokens `overlay.preview_backdrop` (`#101114@55%`), `overlay.preview_spacing` (`8px`), `overlay.preview_corners` (`rounded`), `overlay.preview_row` (`28%`), `overlay.preview_gap` (`24px`), `overlay.preview_edge` (`3px`) and `color.accent`, `color.surface`.
