<p align="center">
  <img src="docs/design/icon.png" alt="Wyndow icon" width="128" height="128">
</p>

<h1 align="center">Wyndow</h1>

<p align="center">
  A fast, animated tiling window manager for Windows 11, written in Rust.<br>
  It reads your GlazeWM config and places new windows where the cursor is.
</p>

<p align="center">
  <a href="https://github.com/fmgoliveira/wyndow/releases">Download</a> ·
  <a href="#getting-started">Getting started</a> ·
  <a href="docs/CONFIG_REFERENCE.md">Configuration</a> ·
  <a href="#troubleshooting">Troubleshooting</a> ·
  <a href="#known-limitations">Known limitations</a>
</p>

Wyndow started as a replacement for GlazeWM on its author's own PC, and tries to use as little memory and CPU as possible.

> [!IMPORTANT]
> **Wyndow is a personal project.** Its releases are stable and meant for daily use, and [what you build on them keeps working within 1.x](docs/STABILITY.md). Still, it is made by one person for their own PC and tested mainly on one laptop. It comes as is, without warranty or guaranteed support: read [Known limitations](#known-limitations) before relying on it.

https://github.com/user-attachments/assets/31652ef2-818e-4f82-af06-bf7b17c6e6c5

## Features

### Tiling

- **No layout modes.** A new window splits the tile under the cursor, Hyprland dwindle style.
- **Drag to rearrange.** Drag a tiled window by its title bar to re-insert it somewhere else.
- **Workspaces bound to monitors.** By position, by name (`"DELL U2723QE"`, `internal`, `primary`) or a list in order of preference, so docking does not scramble them.
- **Scrolling workspaces.** Any workspace can switch to a strip of columns, and each monitor scrolls on its own.
- **Scratchpads**, floating and ignore rules, presel, equalize and rotate.
- **Sticky windows.** A video or a timer can stay on screen across workspaces (`toggle-sticky`).

### Workspaces

- **Vertical, as in niri.** A later workspace comes in from below. The earlier one sinks back behind it, shrunk and shadowed.
- **Overview.** Hold `Win` to see the monitor's workspaces stacked, live, over a blurred background. It zooms out of the current one and back.
- **Mouse wheel bindings**, for example `Win` + wheel to change workspace and `Win` + `Shift` + wheel to scroll a strip.
- **Touchpad gestures.** Three fingers change workspace or scroll the strip, four open the overview, and the content follows them. Off by default (`gestures.enabled`).
- **Hold bindings.** `lwin..` or `lwin..300` runs commands when a modifier is held alone.

### Animations

- Opening, closing, moving, resizing, workspace switches, scrolling and focus are animated, each with its own curve or spring.
- Windows are animated through live DWM thumbnails.

### Configuration and scripting

- **GlazeWM compatible.** A GlazeWM 3 `config.yaml` loads as it is: workspaces, keybindings, binding modes, window rules and effects.
- **Live reload.** Save the config and it applies. A file with a mistake keeps the old config and tells you.
- **Scriptable** through a [command line client](#command-line) and a [named pipe](docs/IPC.md).
- **Bar support.** There is **no built-in bar**. Wyndow serves a [subset of GlazeWM's WebSocket IPC](docs/IPC.md#glazewm-compatible-websocket), enough for [Nutch](https://github.com/fmgoliveira/nutch).

### Performance

- One process, no async runtime, no polling.
- The [budgets](docs/ARCHITECTURE.md#budgets) for memory, CPU and latency are checked in CI.

## Getting started

### Requirements

- Windows 11 23H2 or later, x64.
- GlazeWM and komorebi must not be running: they manage the same windows, and GlazeWM uses the same port (6123).

### 1. Install

Download the installer from the [releases page](https://github.com/fmgoliveira/wyndow/releases), or [build from source](#build-from-source).

The installer:

- installs for your user only and needs no administrator rights;
- adds a Start menu entry;
- puts `wyndow` on your `PATH`, unless you untick it;
- puts the example config in `%LOCALAPPDATA%\Programs\Wyndow\config.example.yaml`.

> [!NOTE]
> The installer is not signed, so Windows SmartScreen may warn about it: choose **More info**, then **Run anyway**. Each release lists the installer's SHA-256 if you want to check the download.

### 2. Set up a config

Wyndow reads `%USERPROFILE%\.config\wyndow\config.yaml`.

**Coming from GlazeWM:** quit GlazeWM and start Wyndow. On the first start it copies `%USERPROFILE%\.glzr\glazewm\config.yaml` to its own path. GlazeWM's file is never written to.

**Starting fresh:** just run Wyndow. With no config it writes the [example config](docs/examples/config.yaml) to `%USERPROFILE%\.config\wyndow\config.yaml`, keybindings included, and says so in a toast. Edit that file; it is read again when you save.

### 3. Run

Run `wyndow`. It has no window of its own, only a tray icon whose menu:

- reloads or opens the config;
- pauses Wyndow;
- sets **Start with Windows** (off by default);
- exits.

## Keybindings

These come from the [example config](docs/examples/config.yaml). Change them as you like.

| Keys | Action |
|---|---|
| `Win` + arrows | Move the window |
| `Win` + `Shift` + arrows | Move the focus |
| `Win` + `1`…`9` | Show a workspace |
| `Win` + `Shift` + `1`…`9` | Send the window to a workspace |
| Hold `Win` | Workspace overview: click a workspace or window to go there, drag windows between workspaces, `Esc` to close |
| `Win` + `Shift` + `Space` | Float the window |
| `Win` + `T` | Tile the window |
| `Win` + `F` | Fullscreen |
| `Win` + `M` | Minimize |
| `Win` + `Ctrl` + `R` | Resize mode (arrows or `HJKL`, `Esc` to leave) |
| `Win` + `Shift` + `Q` | Close the window |
| `Win` + `Shift` + `P` | Pause |
| `Win` + `Shift` + `E` | Exit Wyndow |

## Configuration

- [Configuration reference](docs/CONFIG_REFERENCE.md): every key, its default and an example, and every command.
- [JSON Schema](docs/config.schema.json): for completion in your editor. The example config already points to it.
- `--config <path>` or the `WYNDOW_CONFIG` variable use another file.
- [The 1.x promise](docs/STABILITY.md): what will not break before 2.0.

## Command line

```
wyndow [--config <path>] [--verbose]
wyndow command <command...>      # wyndow command focus --direction left
wyndow query <monitors|workspaces|windows|focused|binding_modes|config_path>
wyndow subscribe <event...>
wyndow debug window [--hwnd <n>] # why a window is or is not managed
wyndow recover                   # show windows left hidden by a killed instance
wyndow schema                    # print the config's JSON Schema
wyndow --version                 # or -V
```

`wyndow.exe` has no console of its own, so PowerShell only waits for its output when it is used: `wyndow query windows | Out-String`. The protocol is in [docs/IPC.md](docs/IPC.md).

## Troubleshooting

The log is `%LOCALAPPDATA%\wyndow\wyndow.log`. Start with `--verbose` for more.

| Problem | What to do |
|---|---|
| Wyndow starts with a config error | It runs on the last config that loaded, or on the defaults (no keybindings; the tray menu works). The toast and the log name the mistake. Save a fixed file and the toast goes. |
| A window is not tiled, or tiles badly | Put the cursor over it and run `wyndow debug window \| Out-String`. The reply names the rule or reason. |
| Windows are missing after Wyndow was killed | Run `wyndow recover`. Starting Wyndow again does the same. |
| A launcher bound to the Windows key misbehaves (for example `Win` + arrow opens it) | Start it after Wyndow, for example from `general.startup_commands`, so that Wyndow's keyboard hook comes first. |
| Bars do not connect | Port 6123 is taken, usually by GlazeWM. Quit it and restart Wyndow. |

## Known limitations

- **Windows running as administrator are not managed.** Wyndow runs without elevation and Windows does not let it move them. They are left alone and logged once, and shortcuts may not work while one of them has the focus. Whether to offer an elevated start is not decided.
- **One performance budget is not met reliably:** the 99th percentile of the time from a window appearing to it being tiled has a budget of 5 ms. On the development laptop three runs gave 14.8, 3.4 and 0.7 ms, while the median stayed near 0.5 ms. A busy PC can delay the odd window by a frame.
- **Limited hardware testing.** Wyndow is developed and measured mainly on one laptop. Unusual multi-monitor and mixed-scaling setups are the likeliest place for bugs.
- **The GlazeWM IPC is a subset.** Only what Nutch uses is served; other GlazeWM clients, such as full-featured bars, may not work.
- **Config differences from GlazeWM:** windows are always hidden by cloaking (`hide_method: hide` is treated as `cloak`), and a `regex` that is not a valid regular expression never matches. Regexes are ASCII-only for classes such as `\w`.
- **Some apps are not animated:** UWP apps such as Settings move without animation.
- **Cloaking uses an undocumented Windows interface**, as GlazeWM does, so a Windows update can break it.

## Build from source

You need [rustup](https://rustup.rs) and the Visual Studio Build Tools with the C++ workload. The Rust version is pinned in `rust-toolchain.toml` and installed on first use.

```powershell
git clone https://github.com/fmgoliveira/wyndow
```

```powershell
cd wyndow
```

```powershell
cargo build --release -p wyndow
```

The program is `target\release\wyndow.exe`, a single file you can copy anywhere. [docs/RELEASING.md](docs/RELEASING.md#installer) says how to build the installer.

## Uninstall

- **Installed with the installer:** uninstall **Wyndow** from Settings, Apps. It exits Wyndow and removes the program, its `PATH` entry and its Start with Windows setting.
- **Built from source:** turn off **Start with Windows** in the tray menu, choose **Exit**, then delete `wyndow.exe`.

Either way the config stays in `%USERPROFILE%\.config\wyndow` and the log in `%LOCALAPPDATA%\wyndow`. Delete both folders to remove everything.

## Privacy

Wyndow has no telemetry and sends nothing over the internet. The [privacy policy](PRIVACY.md) says what it reads, logs and stores on your PC.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and, for vulnerabilities, [SECURITY.md](SECURITY.md). The design is written down: [decisions](docs/DECISIONS.md), [architecture](docs/ARCHITECTURE.md), [visual design](docs/DESIGN.md). Changes per version are in the [changelog](CHANGELOG.md).

## License

[MIT](LICENSE).
