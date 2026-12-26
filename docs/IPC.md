# IPC

Wyndow serves a named pipe, `\\.\pipe\wyndow`, to the current user on this PC only. `ipc.pipe: false` turns it off. The [GlazeWM-compatible WebSocket](#glazewm-compatible-websocket) for Nutch is separate.

Each message is one line of UTF-8 JSON ending in `\n`. A client may send any number of requests on one connection. Up to 16 clients can be connected at once. A client that stops reading is disconnected once 1 MB is queued for it.

## CLI

```
wyndow command <command...>      # e.g. wyndow command focus --direction left
wyndow query <what>
wyndow subscribe <event...>      # prints one line per event until interrupted
wyndow debug window [--hwnd <n>] # what Wyndow knows about a window, laid out to be read
```

Each prints the reply line, and exits with code 1 on an error or when Wyndow is not running. `wyndow.exe` has no console window of its own, so PowerShell does not wait for it unless its output is used: pipe it (`wyndow query windows | ConvertFrom-Json`) or end it with `| Out-String` when the exit code matters.

## Requests

A request has exactly one of `command`, `query` or `subscribe`.

### `command`

Any command of `docs/CONFIG.md#commands`, acting on the focused window. The reply is sent after the screen is updated.

```json
{"command": "focus --direction left"}
{"ok": true}

{"command": "frobnicate"}
{"ok": false, "error": "unknown command `frobnicate`"}
```

### `query`

```json
{"query": "monitors"}
{"ok": true, "data": {"monitors": [Monitor]}}

{"query": "workspaces"}
{"ok": true, "data": {"workspaces": [Workspace]}}

{"query": "windows"}
{"ok": true, "data": {"windows": [Window]}}

{"query": "focused"}
{"ok": true, "data": {"focused": Window | Workspace}}

{"query": "binding_modes"}
{"ok": true, "data": {"bindingModes": [{"name": "resize", "displayName": null}]}}

{"query": "config_path"}
{"ok": true, "data": {"configPath": "C:\\Users\\me\\.config\\wyndow\\config.yaml"}}
```

### `debug_window`

The window `handle` names (a number; the CLI also takes `0x…`), else the one under the cursor. For writing window rules.

```json
{"query": "debug_window", "handle": 197204}
{"ok": true, "data": {"handle": 197204, "processName": "zen", "processId": 4242, "className": "MozillaWindowClass", "title": "…",
  "style": "0x14cf0000", "exStyle": "0x00000100", "elevated": false,
  "verdict": "managed", "reason": "it is managed",
  "rules": [{"rule": "window_rules[2]", "match": ["process equals \"zen\""], "commands": ["…"], "ran": true}],
  "currentRect": {"x": 0, "y": 0, "width": 960, "height": 1040}, "targetRect": {"x": 0, "y": 0, "width": 960, "height": 1040},
  "state": {"type": "tiling"}, "workspace": "1", "pending": false, "cloaked": false, "minSize": [0, 0],
  "history": [{"msAgo": 912, "event": "managed", "width": 1280, "height": 900}]}}
```

`verdict` is `managed`, `ignored` (by a rule, named in `reason`), `left` (and `reason` says why), `elevated` or `not yet managed`. `history` holds the last ten settle and enforce events, oldest first: `managed`, `settling`, `resized`, `settled`, `put_back`, `accepted`, `too_large`. A window that is not managed has no `state`, `workspace`, `targetRect` and the other fields about one.

### `subscribe`

After the reply, the connection receives one line per matching event. Sending `subscribe` again adds events.

```json
{"subscribe": ["focus_changed", "workspace_activated"]}
{"ok": true}
{"event": "focus_changed", "data": {"focusedContainer": Window}}
```

## Containers

Field names follow GlazeWM's. Rects are physical pixels.

```json
Window = {
  "type": "window", "handle": 197204, "title": "…", "className": "…",
  "processName": "zen", "workspace": "1",
  "state": {"type": "tiling"},
  "displayState": "shown", "hasFocus": true, "sticky": false,
  "x": 0, "y": 0, "width": 960, "height": 1040
}
```

`sticky` says the window was made sticky (`toggle-sticky`): while it floats it is on whichever workspace its monitor shows. The GlazeWM WebSocket does not report it.

`state` is `{"type": "tiling"}`, `{"type": "floating", "centered": true, "shownOnTop": false}`, `{"type": "fullscreen", "maximized": true, "shownOnTop": false}` or `{"type": "minimized"}`. `displayState` is `shown`, `hidden` (on a workspace that is not displayed) or `minimized`.

```json
Workspace = {
  "type": "workspace", "name": "1", "displayName": null,
  "monitor": "\\\\.\\DISPLAY1", "isDisplayed": true, "hasFocus": true,
  "layout": "tree", "presel": null,
  "children": [Window], "x": 0, "y": 0, "width": 1920, "height": 1040
}

Monitor = {
  "type": "monitor", "deviceName": "\\\\.\\DISPLAY1",
  "name": "DELL U2723QE", "id": "\\\\?\\DISPLAY#DEL41C5#…", "internal": false, "dpi": 96,
  "primary": true, "hasFocus": true, "children": [Workspace],
  "x": 0, "y": 0, "width": 1920, "height": 1080
}
```

`name` is what Windows' display settings call the monitor (often empty for a laptop's own screen), `id` its device path, and `internal` says it is a laptop's own screen: the values [`bind_to_monitor`](CONFIG_REFERENCE.md#binding-to-monitors) matches. The GlazeWM WebSocket does not report them.

`children` of a workspace is in focus order, most recently focused first.

`layout` is `tree` or `scroll`. `presel` is where the next window will go, when `presel --direction` or `toggle-tiling-direction` asked for that on one of the workspace's windows, and `null` otherwise:

```json
Presel = {"handle": 197204, "direction": "down"}
```

`handle` is the window the next one goes beside, and `direction` is the side: `left`, `right`, `up` or `down`. `toggle-tiling-direction` asks for `right` or `down`.

## Events

| Event | `data` |
|---|---|
| `focus_changed` | `{"focusedContainer": Window \| Workspace}` |
| `workspace_activated` | `{"activatedWorkspace": Workspace}` |
| `workspace_deactivated` | `{"deactivatedName": "3"}` |
| `workspace_updated` | `{"updatedWorkspace": Workspace}` |
| `window_managed` | `{"managedWindow": Window}` |
| `window_unmanaged` | `{"unmanagedHandle": 197204}` |
| `layout_changed` | `{"workspace": Workspace}` |
| `binding_mode_changed` | `{"newBindingModes": [{"name": "resize", "displayName": null}]}` |
| `config_reloaded` | `{"ok": true, "warnings": ["…"]}`, or `{"ok": false, "errors": ["key.path: …"]}` when the file was rejected |
| `paused_changed` | `{"isPaused": true}` |
| `scratchpad_toggled` | `{"scratchpadName": "term", "isShown": true}` |
| `presel_changed` | `{"presel": Presel \| null}` |

`toggle-layout` sends `layout_changed`, which is also sent when tiles move or resize: compare `workspace.layout` to see a switch. `presel_changed` is sent when a presel is armed, changed, cancelled, used, or dropped because the focus moved or the layout changed.

## GlazeWM-compatible WebSocket

`ws://127.0.0.1:6123` speaks the part of GlazeWM 3.10's IPC that Nutch uses (D17), so Nutch works unchanged. `ipc.glazewm_compat: false` turns it off. If the port is taken (GlazeWM is running), Wyndow logs an error and runs without it until restarted.

A handshake with an `Origin` header is refused with `403`: browsers always send one, so no web page can send commands. A client that stops reading is disconnected once 1 MB is queued for it; a message over 64 KB closes the connection.

Messages are text. Each gets one reply, which echoes it as `clientMessage`:

| Message | `data` of the reply |
|---|---|
| `sub -e <events...>` | `{}`; events follow |
| `query monitors` | `{"monitors": [...]}` |
| `command <command...>` | `null`; any command of `docs/CONFIG.md#commands`, sent after the screen is updated |

```json
{"messageType": "client_response", "clientMessage": "command focus --workspace 3",
 "data": null, "error": null, "success": true}
```

Anything else gets `"success": false` and an `error` string.

`query monitors` has only what Nutch reads:

```json
{"monitors": [{"type": "monitor", "deviceName": "\\\\.\\DISPLAY1", "children": [
  {"type": "workspace", "name": "1", "isDisplayed": true, "hasFocus": true,
   "children": [{"type": "window"}]}
]}]}
```

The events are `focus_changed`, `workspace_activated`, `workspace_deactivated` and `workspace_updated`. They say only that something happened; query the monitors again for what. A window that appears or goes also sends `workspace_updated`. Several changes of one kind at once send one message.

```json
{"messageType": "event_subscription", "data": {"eventType": "focus_changed"},
 "error": null, "success": true}
```

## Debug builds

A debug build also accepts the commands `debug-panic` (panics, to test the restore) and `debug-unhook` (removes the keyboard hook, to test the watchdog).
